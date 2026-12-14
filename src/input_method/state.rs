use std::sync::{Arc, Mutex};
use tracing::{debug, warn};
use wayland_client::protocol::wl_keyboard::KeyState;
use wayland_client::{QueueHandle, WEnum, protocol::wl_seat};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ChangeCause, ContentHint, ContentPurpose,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2, zwp_input_method_v2::ZwpInputMethodV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use xkbcommon::xkb;

use crate::{config::GlobalAppState, systray::tray::TrayCommand};

#[cfg(feature = "text-suggestion")]
use wayland_client::protocol::{wl_compositor::WlCompositor, wl_shm::WlShm};

#[cfg(feature = "text-suggestion")]
use crate::candidate::{CandidateEngine, CandidateState};
#[cfg(feature = "text-suggestion")]
use crate::popup::{PopupRenderer, PopupSurface};

#[cfg(feature = "text-suggestion")]
const MAX_CANDIDATES: usize = 8;

#[derive(Debug)]
pub enum PendingOp<'a> {
    Push(&'a str),
    Pop(char),
    Clear(&'a str),
    Commit(&'a str),
    Observe(&'a str),
}

pub fn log_pending(state: &InputMethodState, op: PendingOp) {
    let chars: String = state.pending_chars.iter().collect();
    match op {
        PendingOp::Push(s) => debug!(
            "CHAR push {:?} | pending={:?} | own={} serial={} cause={:?}",
            s, chars, state.pending_own_commits, state.serial, state.pending_text_change_cause
        ),
        PendingOp::Pop(c) => debug!(
            "CHAR pop {:?} | pending={:?} | own={}",
            c, chars, state.pending_own_commits
        ),
        PendingOp::Clear(reason) => {
            if !state.pending_chars.is_empty() {
                warn!(
                    "CHAR CLEAR ({}) | lost={:?} | own={} serial={} cause={:?} last_commit_age={:?}",
                    reason,
                    chars,
                    state.pending_own_commits,
                    state.serial,
                    state.pending_text_change_cause,
                    state.last_own_commit_at.map(|t| t.elapsed()),
                );
            }
        }
        PendingOp::Commit(t) => debug!(
            "CHAR commit | text={:?} | pending={:?} | own={} serial={}",
            t, chars, state.pending_own_commits, state.serial
        ),
        PendingOp::Observe(tag) => debug!(
            "CHAR observe ({}) | pending={:?} | own={} serial={} cause={:?}",
            tag, chars, state.pending_own_commits, state.serial, state.pending_text_change_cause
        ),
    }
}

pub struct InputMethodState {
    pub seat: Option<wl_seat::WlSeat>,
    pub im_manager: Option<ZwpInputMethodManagerV2>,
    pub input_method: Option<ZwpInputMethodV2>,
    pub keyboard_grab: Option<ZwpInputMethodKeyboardGrabV2>,
    pub serial: u32,
    pub pending_chars: Vec<char>,
    pub xkb_context: xkb::Context,
    pub xkb_state: Option<xkb::State>,
    pub virtual_keyboard: Option<ZwpVirtualKeyboardV1>,
    pub queue_handle: Option<QueueHandle<InputMethodState>>,
    pub suppress_until_modifiers_sync: bool,
    pub repeat_rate: i32,
    pub repeat_delay: i32,
    pub repeat_key: u32,
    pub backspace_held_since: Option<std::time::Instant>,
    pub backspace_last_repeat: Option<std::time::Instant>,
    pub app_state: Arc<Mutex<GlobalAppState>>,
    pub notifier: tokio::sync::mpsc::UnboundedSender<TrayCommand>,
    pub surrounding_text: String,
    pub surrounding_cursor: i32,
    pub surrounding_anchor: i32,
    pub content_hint: ContentHint,
    pub content_purpose: ContentPurpose,
    pub pending_text_change_cause: Option<ChangeCause>,
    pub pending_own_commits: u32,
    pub last_own_commit_at: Option<std::time::Instant>,
    pub last_key_event_at: Option<std::time::Instant>,
    pub last_input_time: Option<(u32, std::time::Instant)>,
    pub pending_commit: bool,
    pub surrounding_initialized: bool,
    pub pending_forward_keys: Vec<(u32, u32, WEnum<KeyState>)>,
    pub pending_forward_deadline: Option<std::time::Instant>,
    pub ime_active: bool,

    #[cfg(feature = "text-suggestion")]
    pub compositor: Option<WlCompositor>,
    #[cfg(feature = "text-suggestion")]
    pub shm: Option<WlShm>,

    /// Current suggestions. The popup renderer can read this state later.
    #[cfg(feature = "text-suggestion")]
    pub candidate_state: CandidateState,
    #[cfg(feature = "text-suggestion")]
    candidate_engine: Option<Arc<CandidateEngine>>,
    #[cfg(feature = "text-suggestion")]
    pub popup_renderer: PopupRenderer,
    #[cfg(feature = "text-suggestion")]
    pub popup_surface: Option<PopupSurface>,
}

impl InputMethodState {
    pub fn new(
        app_state: Arc<Mutex<GlobalAppState>>,
        notifier: tokio::sync::mpsc::UnboundedSender<TrayCommand>,
    ) -> Self {
        Self {
            seat: None,
            im_manager: None,
            input_method: None,
            keyboard_grab: None,
            serial: 0,
            pending_chars: Vec::new(),
            xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            xkb_state: None,
            virtual_keyboard: None,
            queue_handle: None,
            suppress_until_modifiers_sync: false,
            repeat_rate: 0,
            repeat_delay: 600,
            repeat_key: 0,
            backspace_held_since: None,
            backspace_last_repeat: None,
            app_state,
            notifier,
            surrounding_text: String::new(),
            surrounding_cursor: -1,
            surrounding_anchor: -1,
            content_hint: ContentHint::None,
            content_purpose: ContentPurpose::Normal,
            pending_text_change_cause: None,
            pending_own_commits: 0,
            last_own_commit_at: None,
            last_key_event_at: None,
            last_input_time: None,
            pending_commit: false,
            surrounding_initialized: false,
            pending_forward_keys: Vec::new(),
            pending_forward_deadline: None,
            ime_active: false,

            #[cfg(feature = "text-suggestion")]
            compositor: None,
            #[cfg(feature = "text-suggestion")]
            shm: None,
            #[cfg(feature = "text-suggestion")]
            candidate_state: CandidateState::default(),
            #[cfg(feature = "text-suggestion")]
            candidate_engine: None,
            #[cfg(feature = "text-suggestion")]
            popup_renderer: PopupRenderer::new(),
            #[cfg(feature = "text-suggestion")]
            popup_surface: None,
        }
    }

    /// Install the engine once during application startup.
    #[cfg(feature = "text-suggestion")]
    pub fn set_candidate_engine(&mut self, engine: Arc<CandidateEngine>) {
        self.candidate_engine = Some(engine);
        self.refresh_candidates();
    }

    /// Recompute suggestions from the transformed Vietnamese preedit.
    #[cfg(feature = "text-suggestion")]
    pub fn refresh_candidates(&mut self) {
        let enabled = self.app_state.lock().unwrap().enable_text_suggestion;

        if !enabled {
            self.candidate_state.clear();
            self.hide_popup_surface();
            return;
        }

        let preedit = self.get_preedit();
        let candidates = self
            .candidate_engine
            .as_ref()
            .map(|engine| engine.suggest(&preedit, MAX_CANDIDATES))
            .unwrap_or_default();

        self.candidate_state.set_candidates(candidates);
        self.update_popup_surface();
    }

    /// Create the compositor-managed popup lazily, after input-method activation,
    /// then send the latest candidates to its renderer.
    #[cfg(feature = "text-suggestion")]
    pub fn update_popup_surface(&mut self) {
        if !self.ime_active {
            return;
        }
        let Some(qh) = self.queue_handle.clone() else {
            return;
        };

        if self.popup_surface.is_none()
            && let (Some(compositor), Some(shm), Some(input_method)) =
                (&self.compositor, &self.shm, &self.input_method)
        {
            match PopupSurface::new(compositor, shm, input_method, &qh) {
                Ok(popup) => {
                    debug!("Created zwp_input_popup_surface_v2");
                    self.popup_surface = Some(popup);
                }
                Err(error) => warn!("Could not create candidate popup surface: {error}"),
            }
        }

        if let Some(popup) = self.popup_surface.as_mut() {
            popup.update(&self.candidate_state, &mut self.popup_renderer, &qh);
        }
    }

    #[cfg(feature = "text-suggestion")]
    pub fn popup_frame_done(&mut self, callback_id: u64, qh: &QueueHandle<InputMethodState>) {
        if let Some(popup) = self.popup_surface.as_mut() {
            popup.on_frame(callback_id, &mut self.popup_renderer, qh);
        }
    }

    #[cfg(feature = "text-suggestion")]
    pub fn popup_buffer_released(&mut self, index: usize, qh: &QueueHandle<InputMethodState>) {
        if let Some(popup) = self.popup_surface.as_mut() {
            popup.on_buffer_release(index, &mut self.popup_renderer, qh);
        }
    }

    /// Detach the popup on deactivation while preserving its protocol role.
    /// The compositor will show the same input-popup surface again on activate.
    #[cfg(feature = "text-suggestion")]
    pub fn hide_popup_surface(&mut self) {
        if let Some(popup) = self.popup_surface.as_mut() {
            popup.hide_immediately();
        }
    }

    /// Destroy the popup role before the underlying wl_surface.
    #[cfg(feature = "text-suggestion")]
    pub fn destroy_popup_surface(&mut self) {
        if let Some(popup) = self.popup_surface.take() {
            popup.destroy();
            debug!("Destroyed zwp_input_popup_surface_v2");
        }
    }

    /// Return the user's explicitly chosen suggestion, otherwise preserve
    /// the text they actually typed. Merely displaying the first suggestion
    /// must not silently autocomplete the composition.
    pub fn get_commit_text(&self) -> String {
        #[cfg(feature = "text-suggestion")]
        {
            let enabled = self.app_state.lock().unwrap().enable_text_suggestion;

            if enabled
                && self.candidate_state.manually_selected()
                && let Some(candidate) = self.candidate_state.selected()
            {
                return candidate.text.clone();
            }
        }

        self.get_preedit()
    }

    pub fn get_preedit(&self) -> String {
        let mode = self.app_state.lock().unwrap().current_mode;

        let mut result = String::new();
        let transformer = mode.get_transformer();
        transformer.transform(self.pending_chars.clone(), &mut result);

        result
    }

    pub fn im_commit(&mut self) {
        if self.serial == 0 {
            debug!("im_commit deferred (serial=0, no Done yet)");
            self.pending_commit = true;
            return;
        }
        self.commit_now();
    }

    pub fn commit_now(&mut self) {
        let serial = self.serial;
        if let Some(im) = &self.input_method {
            im.commit(serial);
        }
        self.pending_own_commits = self.pending_own_commits.saturating_add(1);
        self.last_own_commit_at = Some(std::time::Instant::now());
    }

    pub fn clear_pending(&mut self, reason: &'static str) {
        if !self.pending_chars.is_empty() {
            log_pending(self, PendingOp::Clear(reason));
            self.pending_chars.clear();
        }
        #[cfg(feature = "text-suggestion")]
        {
            self.candidate_state.clear();
            self.update_popup_surface();
        }
    }
}
