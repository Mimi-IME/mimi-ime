use polling::{Event, Events, Poller};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};
use tracing::{debug, error, info, warn};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    backend::WaylandError,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ChangeCause;
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
    zwp_input_method_v2::{self, ZwpInputMethodV2},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

#[cfg(feature = "text-suggestion")]
use std::path::PathBuf;
#[cfg(feature = "text-suggestion")]
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::{self, WlSurface},
};
#[cfg(feature = "text-suggestion")]
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2;

use crate::config::GlobalAppState;
use crate::input_method::keyboard::{forward_key, handle_keyboard_event};
use crate::input_method::state::{InputMethodState, PendingOp, log_pending};
use crate::systray::tray::TrayCommand;

#[cfg(feature = "text-suggestion")]
use crate::candidate::CandidateEngine;

#[cfg(feature = "text-suggestion")]
const DICTIONARY_PATH_ENV: &str = "MIMIIME_VIETNAMESE_DICTIONARY";

#[cfg(feature = "text-suggestion")]
const DEFAULT_DICTIONARY_PATH_ENV: &str = "MIMIIME_DEFAULT_VIETNAMESE_DICTIONARY";

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for InputMethodState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" => {
                    state.seat =
                        Some(registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "zwp_input_method_manager_v2" => {
                    state.im_manager =
                        Some(registry.bind::<ZwpInputMethodManagerV2, _, _>(name, 1, qh, ()));
                }
                #[cfg(feature = "text-suggestion")]
                "wl_compositor" => {
                    state.compositor =
                        Some(registry.bind::<WlCompositor, _, _>(name, version.min(4), qh, ()));
                }
                #[cfg(feature = "text-suggestion")]
                "wl_shm" => {
                    state.shm = Some(registry.bind::<WlShm, _, _>(name, version.min(1), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &ZwpInputMethodManagerV2,
        _: zwp_input_method_manager_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for InputMethodState {
    fn event(
        state: &mut Self,
        im: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Activate => {
                state.ime_active = true;
                info!(
                    "IME Activated: pending_chars={} queued_keys={} own_commits={} serial={}",
                    state.pending_chars.len(),
                    state.pending_forward_keys.len(),
                    state.pending_own_commits,
                    state.serial,
                );
                debug!("IME Activated");
                log_pending(state, PendingOp::Observe("activate"));
                state.keyboard_grab = Some(im.grab_keyboard(qh, ()));

                #[cfg(feature = "text-suggestion")]
                state.refresh_candidates();

                state.surrounding_initialized = false;
                state.pending_forward_keys.clear();
                state.pending_forward_deadline = None;
            }
            zwp_input_method_v2::Event::Deactivate => {
                state.ime_active = false;

                #[cfg(feature = "text-suggestion")]
                state.hide_popup_surface();

                info!(
                    "IME Deactivated: pending_chars={} queued_keys={} own_commits={} serial={}",
                    state.pending_chars.len(),
                    state.pending_forward_keys.len(),
                    state.pending_own_commits,
                    state.serial,
                );
                debug!("IME Deactivated");
                if let Some(kb) = state.keyboard_grab.take() {
                    kb.release();
                }
                if !state.pending_chars.is_empty() {
                    let text = state.get_commit_text();
                    im.set_preedit_string(String::new(), 0, 0);
                    im.commit_string(text);
                    state.im_commit();
                    state.pending_commit = false;
                }
                state.clear_pending("deactivate");
                state.pending_forward_keys.clear();
                state.pending_forward_deadline = None;
            }
            zwp_input_method_v2::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                let cursor_i = cursor as i32;
                let anchor_i = anchor as i32;

                if state.surrounding_initialized && !state.pending_chars.is_empty() {
                    let in_flight = state.pending_own_commits > 0;
                    let text_changed = text != state.surrounding_text;
                    let cursor_changed = state.surrounding_cursor >= 0
                        && (cursor_i != state.surrounding_cursor
                            || anchor_i != state.surrounding_anchor);

                    let external_text_change = text_changed && !in_flight;
                    let external_cursor_change = cursor_changed && !in_flight;

                    if external_text_change || external_cursor_change {
                        let reason = if external_text_change {
                            "surrounding_text"
                        } else {
                            "surrounding_cursor"
                        };
                        state.clear_pending(reason);
                        if let Some(im) = &state.input_method {
                            im.set_preedit_string(String::new(), 0, 0);
                        }
                        state.im_commit();
                    }
                }

                state.surrounding_text = text;
                state.surrounding_cursor = cursor_i;
                state.surrounding_anchor = anchor_i;
                state.surrounding_initialized = true;
            }
            zwp_input_method_v2::Event::TextChangeCause { cause } => {
                debug!("TextChangeCause: {:?}", cause);
                match cause {
                    WEnum::Value(cause) => state.pending_text_change_cause = Some(cause),
                    WEnum::Unknown(v) => warn!("Unknown TextChangeCause value: {}", v),
                }
            }
            zwp_input_method_v2::Event::ContentType { hint, purpose } => {
                debug!("ContentType: hint={:?} purpose={:?}", hint, purpose);
                match hint {
                    WEnum::Value(hint) => state.content_hint = hint,
                    WEnum::Unknown(v) => warn!("Unknown ContentHint value: {}", v),
                }
                match purpose {
                    WEnum::Value(purpose) => state.content_purpose = purpose,
                    WEnum::Unknown(v) => warn!("Unknown ContentPurpose value: {}", v),
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                state.ime_active = false;

                #[cfg(feature = "text-suggestion")]
                state.destroy_popup_surface();

                warn!("Input method unavailable (seat taken by another IME?)");
                if let Some(kb) = state.keyboard_grab.take() {
                    kb.release();
                }
                state.clear_pending("unavailable");
            }
            zwp_input_method_v2::Event::Done => {
                state.serial += 1;
                debug!(
                    "IME Done: serial={} pending_chars={} pending_commit={} own_commits={} queued_keys={} cause={:?}",
                    state.serial,
                    state.pending_chars.len(),
                    state.pending_commit,
                    state.pending_own_commits,
                    state.pending_forward_keys.len(),
                    state.pending_text_change_cause,
                );

                let external_by_cause = matches!(
                    state.pending_text_change_cause.take(),
                    Some(ChangeCause::Other)
                );

                let mut skip_own_ack = false;
                if state.pending_commit {
                    state.pending_commit = false;
                    if !state.pending_chars.is_empty() {
                        debug!(
                            "Flushing deferred commit after first Done (serial={})",
                            state.serial
                        );
                        state.commit_now();
                        skip_own_ack = true;
                    } else {
                        debug!("Deferred commit dropped — pending_chars empty");
                    }
                }

                if let Some(t) = state.last_own_commit_at
                    && t.elapsed() > std::time::Duration::from_millis(500)
                {
                    debug!(
                        "Stale pending_own_commits={}, resetting",
                        state.pending_own_commits
                    );
                    state.pending_own_commits = 0;
                }

                let own_ack = !skip_own_ack && state.pending_own_commits > 0;
                if own_ack {
                    state.pending_own_commits -= 1;

                    if state.pending_own_commits == 0 && !state.pending_forward_keys.is_empty() {
                        let keys = std::mem::take(&mut state.pending_forward_keys);
                        debug!("All commits acked: forwarding {} deferred keys", keys.len());
                        for (time, key, key_state) in keys {
                            forward_key(state, time, key, key_state);
                        }
                        state.pending_forward_deadline = None;
                    }
                }

                let external = !own_ack && external_by_cause && state.pending_own_commits == 0;

                if external && !state.pending_chars.is_empty() {
                    debug!("External state change — clearing stale preedit");
                    state.clear_pending("done_external");
                    if let Some(im) = &state.input_method {
                        im.set_preedit_string(String::new(), 0, 0);
                    }
                    state.im_commit();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for InputMethodState {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        handle_keyboard_event(state, event);
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlCompositor, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlShm, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlShmPool, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &WlShmPool,
        _: wayland_client::protocol::wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlSurface, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlBuffer, usize> for InputMethodState {
    fn event(
        state: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        index: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.popup_buffer_released(*index, qh);
        }
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<WlCallback, u64> for InputMethodState {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        callback_id: &u64,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.popup_frame_done(*callback_id, qh);
        }
    }
}

#[cfg(feature = "text-suggestion")]
impl Dispatch<ZwpInputPopupSurfaceV2, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &ZwpInputPopupSurfaceV2,
        _: wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_popup_surface_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The compositor owns popup placement. text_input_rectangle is a
        // positioning hint/event; this IME does not need to reposition itself.
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardManagerV1,
        _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, ()> for InputMethodState {
    fn event(
        _: &mut Self,
        _: &ZwpVirtualKeyboardV1,
        _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

pub fn start_input_method(
    app_state: Arc<Mutex<GlobalAppState>>,
    notifier: tokio::sync::mpsc::UnboundedSender<TrayCommand>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Load once before entering the reconnect loop. A compositor reconnect must
    // not force MimiIME to parse and rebuild the dictionary again.
    #[cfg(feature = "text-suggestion")]
    let candidate_engine = {
        let dictionary_path = std::env::var_os(DICTIONARY_PATH_ENV)
            .or_else(|| std::env::var_os(DEFAULT_DICTIONARY_PATH_ENV))
            .map(PathBuf::from);

        match dictionary_path {
            Some(path) => match crate::app::load_candidate_engine(&path) {
                Ok(engine) => {
                    info!(
                        "Vietnamese candidate dictionary loaded: {} entries from {}",
                        engine.dictionary_len(),
                        path.display()
                    );
                    Some(engine)
                }
                Err(error) => {
                    warn!(
                        "Vietnamese candidate dictionary unavailable at {}: {}. IME will run without suggestions.",
                        path.display(),
                        error
                    );
                    None
                }
            },
            None => {
                warn!(
                    "No Vietnamese dictionary path configured. IME will run without suggestions."
                );
                None
            }
        }
    };

    loop {
        match try_connect(
            app_state.clone(),
            notifier.clone(),
            #[cfg(feature = "text-suggestion")]
            candidate_engine.clone(),
        ) {
            Ok(()) => {
                if !app_state.lock().unwrap().is_running {
                    info!("Application shutdown requested");
                    break;
                }
                warn!("Wayland connection lost, reconnecting...");
            }
            Err(e) => {
                if !app_state.lock().unwrap().is_running {
                    break;
                }
                warn!("Failed to connect to compositor: {}, retrying in 3s...", e);
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }
    }

    Ok(())
}

fn would_block(e: &WaylandError) -> bool {
    matches!(e, WaylandError::Io(io) if io.kind() == ErrorKind::WouldBlock)
}

fn try_connect(
    app_state: Arc<Mutex<GlobalAppState>>,
    notifier: tokio::sync::mpsc::UnboundedSender<TrayCommand>,
    #[cfg(feature = "text-suggestion")] candidate_engine: Option<Arc<CandidateEngine>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut event_queue) = registry_queue_init::<InputMethodState>(&conn)?;
    let qh = event_queue.handle();
    let mut state = InputMethodState::new(app_state, notifier);

    #[cfg(feature = "text-suggestion")]
    if let Some(engine) = candidate_engine {
        state.set_candidate_engine(engine);
    }

    state.queue_handle = Some(qh.clone());

    let mut vk_manager: Option<ZwpVirtualKeyboardManagerV1> = None;

    globals.contents().with_list(|list| {
        for global in list {
            match global.interface.as_str() {
                "wl_seat" => {
                    state.seat = Some(globals.registry().bind::<wl_seat::WlSeat, _, _>(
                        global.name,
                        global.version.min(7),
                        &qh,
                        (),
                    ));
                }
                "zwp_input_method_manager_v2" => {
                    state.im_manager =
                        Some(globals.registry().bind::<ZwpInputMethodManagerV2, _, _>(
                            global.name,
                            1,
                            &qh,
                            (),
                        ));
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    vk_manager = Some(
                        globals
                            .registry()
                            .bind::<ZwpVirtualKeyboardManagerV1, _, _>(global.name, 1, &qh, ()),
                    );
                }
                #[cfg(feature = "text-suggestion")]
                "wl_compositor" => {
                    state.compositor = Some(globals.registry().bind::<WlCompositor, _, _>(
                        global.name,
                        global.version.min(4),
                        &qh,
                        (),
                    ));
                }
                #[cfg(feature = "text-suggestion")]
                "wl_shm" => {
                    state.shm = Some(globals.registry().bind::<WlShm, _, _>(
                        global.name,
                        global.version.min(1),
                        &qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    });

    if let (Some(vk_mgr), Some(seat)) = (vk_manager, &state.seat) {
        state.virtual_keyboard = Some(vk_mgr.create_virtual_keyboard(seat, &qh, ()));
        debug!("virtual_keyboard created OK");
    } else {
        warn!("virtual_keyboard NOT created — missing vk_manager or seat");
    }

    if let (Some(mgr), Some(seat)) = (&state.im_manager, &state.seat) {
        state.input_method = Some(mgr.get_input_method(seat, &qh, ()));
    } else {
        error!("Compositor doesn't support zwp_input_method_v2");
        return Err("Compositor doesn't support zwp_input_method_v2".into());
    }

    // Setup poller watch Wayland fd.
    let poller = Poller::new()?;
    let wayland_fd = conn.as_fd();
    unsafe {
        poller.add(&wayland_fd, Event::readable(0))?;
    }
    let mut events = Events::new();
    info!("Wayland event loop starting");

    loop {
        event_queue.dispatch_pending(&mut state)?;

        crate::input_method::keyboard::tick_repeat(&mut state);
        crate::input_method::keyboard::tick_idle_commit(&mut state);
        crate::input_method::keyboard::tick_pending_forward(&mut state);

        let mut want_write = false;
        match event_queue.flush() {
            Ok(()) => {}
            Err(e) if would_block(&e) => want_write = true,
            Err(e) => return Err(e.into()),
        }

        if !state.app_state.lock().unwrap().is_running {
            break;
        }

        let timeout =
            if state.backspace_held_since.is_some() || state.pending_forward_deadline.is_some() {
                std::time::Duration::from_millis(10)
            } else {
                std::time::Duration::from_millis(100)
            };

        // polling uses oneshot interest, so re-arm it on every iteration
        let interest = if want_write {
            Event::all(0)
        } else {
            Event::readable(0)
        };
        poller.modify(wayland_fd, interest)?;

        events.clear();
        poller.wait(&mut events, Some(timeout))?;

        if !events.is_empty()
            && let Some(guard) = event_queue.prepare_read()
        {
            match guard.read() {
                Ok(_) => {}
                Err(e) if would_block(&e) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    // Cleanup.
    info!("Cleaning up Wayland objects");
    state.ime_active = false;

    #[cfg(feature = "text-suggestion")]
    {
        state.candidate_state.clear();
        state.destroy_popup_surface();
    }

    if let Some(kb) = state.keyboard_grab.take() {
        debug!("Releasing keyboard grab");
        kb.release();
    }
    if let Some(im) = state.input_method.take() {
        debug!("Destroying input method");
        im.destroy();
    }
    if let Some(vk) = state.virtual_keyboard.take() {
        debug!("Destroying virtual keyboard");
        vk.destroy();
    }
    event_queue.flush()?;
    info!("Wayland cleanup complete");

    Ok(())
}
