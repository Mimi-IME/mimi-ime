use std::os::fd::AsFd;
use tracing::{debug, error, info, trace, warn};
use wayland_client::{
    WEnum,
    protocol::wl_keyboard::{KeyState, KeymapFormat},
};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ContentPurpose;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_keyboard_grab_v2;
use xkbcommon::xkb;

use crate::config::InputMode;
use crate::input_method::state::{InputMethodState, PendingOp, log_pending};

const FORWARD_TIMEOUT_MS: u64 = 50;

#[cfg(feature = "text-suggestion")]
const ISO_LEFT_TAB_KEYSYM: u32 = 0xfe20;

pub fn defer_forward_key(
    state: &mut InputMethodState,
    time: u32,
    key: u32,
    key_state: WEnum<KeyState>,
) {
    state.pending_forward_keys.push((time, key, key_state));
    state.pending_forward_deadline =
        Some(std::time::Instant::now() + std::time::Duration::from_millis(FORWARD_TIMEOUT_MS));
}

pub fn tick_pending_forward(state: &mut InputMethodState) {
    let Some(deadline) = state.pending_forward_deadline else {
        return;
    };
    if std::time::Instant::now() < deadline {
        return;
    }
    warn!(
        "Deferred forward timeout, force-forwarding {} keys",
        state.pending_forward_keys.len()
    );
    let keys = std::mem::take(&mut state.pending_forward_keys);
    for (time, key, key_state) in keys {
        forward_key(state, time, key, key_state);
    }
    state.pending_forward_deadline = None;
}

pub fn tick_idle_commit(state: &mut InputMethodState) {
    let (enabled, delay_ms) = {
        let app_state = state.app_state.lock().unwrap();
        (app_state.enable_auto_commit, app_state.auto_commit_delay_ms)
    };

    if !enabled || state.pending_chars.is_empty() {
        return;
    }

    let Some(last) = state.last_key_event_at else {
        return;
    };

    if last.elapsed() < std::time::Duration::from_millis(delay_ms) {
        return;
    }

    debug!(
        "Idle commit after {}ms, committing composition",
        last.elapsed().as_millis()
    );

    let text = state.get_commit_text();

    log_pending(state, PendingOp::Commit(&text));
    state.commit_text(text);

    state.im_commit();
    state.clear_pending("idle_commit");
    state.last_key_event_at = None;
}

pub fn handle_keyboard_event(
    state: &mut InputMethodState,
    event: zwp_input_method_keyboard_grab_v2::Event,
) {
    match event {
        zwp_input_method_keyboard_grab_v2::Event::Keymap { format, fd, size } => {
            debug!("Keymap received, size: {}", size);
            handle_keymap(state, format, fd, size);
        }
        zwp_input_method_keyboard_grab_v2::Event::Modifiers {
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
            ..
        } => {
            state.suppress_until_modifiers_sync = false;
            trace!(
                "Modifiers: depressed={} latched={} locked={} group={}",
                mods_depressed, mods_latched, mods_locked, group
            );
            handle_modifiers(state, mods_depressed, mods_latched, mods_locked, group);
        }
        zwp_input_method_keyboard_grab_v2::Event::Key {
            time,
            key,
            state: key_state,
            ..
        } => {
            let received_at = std::time::Instant::now();
            state.last_key_event_at = Some(received_at);
            state.last_input_time = Some((time, received_at));
            if let Some(xkb_state) = &state.xkb_state {
                let keysym = xkb_state.key_get_one_sym(xkb::Keycode::new(key + 8));
                if keysym.raw() == xkb::keysyms::KEY_Return {
                    info!(
                        "ENTER received: key={} state={:?} pending_chars={} queued_keys={} own_commits={} serial={} pending_commit={}",
                        key,
                        key_state,
                        state.pending_chars.len(),
                        state.pending_forward_keys.len(),
                        state.pending_own_commits,
                        state.serial,
                        state.pending_commit,
                    );
                }
            }
            if state.suppress_until_modifiers_sync {
                debug!("Suppressing key {} until modifiers sync", key);
                state.suppress_until_modifiers_sync = false;
            }
            handle_key(state, time, key, key_state);
        }
        zwp_input_method_keyboard_grab_v2::Event::RepeatInfo { rate, delay } => {
            debug!("RepeatInfo: rate={} delay={}", rate, delay);
            state.repeat_rate = rate;
            state.repeat_delay = delay;
        }
        _ => {}
    }
}

pub fn tick_repeat(state: &mut InputMethodState) {
    let Some(held_since) = state.backspace_held_since else {
        return;
    };
    if state.repeat_rate <= 0 {
        state.backspace_held_since = None;
        return;
    }

    let now = std::time::Instant::now();
    let delay = std::time::Duration::from_millis(state.repeat_delay as u64);
    let interval = std::time::Duration::from_millis(1000 / state.repeat_rate as u64);

    if now.duration_since(held_since) < delay {
        return;
    }

    let last = state.backspace_last_repeat.unwrap_or(held_since + delay);

    if now.duration_since(last) >= interval {
        if !state.pending_chars.is_empty() {
            handle_backspace(state);
        } else {
            if let Some(vk) = &state.virtual_keyboard {
                let time = virtual_key_time(state);
                vk.key(time, state.repeat_key, 1);
                vk.key(time, state.repeat_key, 0);
            }
        }
        state.backspace_last_repeat = Some(now);
    }
}

fn handle_keymap(
    state: &mut InputMethodState,
    format: WEnum<KeymapFormat>,
    fd: std::os::fd::OwnedFd,
    size: u32,
) {
    if format != WEnum::Value(KeymapFormat::XkbV1) {
        warn!("Unsupported keymap format: {:?}", format);
        return;
    }

    let fd_for_vk = fd.try_clone().expect("Failed to clone fd");

    let keymap = unsafe {
        xkb::Keymap::new_from_fd(
            &state.xkb_context,
            fd,
            size as usize,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::COMPILE_NO_FLAGS,
        )
    };

    match keymap {
        Ok(Some(keymap)) => {
            debug!("Keymap loaded successfully");
            state.xkb_state = Some(xkb::State::new(&keymap));
        }
        Ok(None) => error!("Keymap is None"),
        Err(e) => error!("Failed to create keymap: {}", e),
    }

    if let Some(vk) = &state.virtual_keyboard {
        vk.keymap(1, fd_for_vk.as_fd(), size);
    }
}

fn handle_modifiers(
    state: &mut InputMethodState,
    mods_depressed: u32,
    mods_latched: u32,
    mods_locked: u32,
    group: u32,
) {
    if let Some(xkb_state) = &mut state.xkb_state {
        xkb_state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
    }
    if let Some(vk) = &state.virtual_keyboard {
        vk.modifiers(mods_depressed, mods_latched, mods_locked, group);
    }
}

fn handle_key(state: &mut InputMethodState, time: u32, key: u32, key_state: WEnum<KeyState>) {
    let is_pressed = key_state == WEnum::Value(KeyState::Pressed);

    let xkb_keystate = match &state.xkb_state {
        Some(s) => s,
        None => {
            warn!("handle_key called but xkb_state is None");
            return;
        }
    };

    let ctrl_active =
        xkb_keystate.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
    let alt_active = xkb_keystate.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE);

    let keycode = xkb::Keycode::new(key + 8);
    let keysym = xkb_keystate.key_get_one_sym(keycode);
    let ch = xkb_keystate.key_get_utf8(keycode);

    if is_pressed && check_hotkey(state, keysym, ctrl_active, alt_active) {
        toggle_mode(state);
        return;
    }

    if ctrl_active || alt_active {
        if is_pressed && !state.pending_chars.is_empty() {
            let text = state.get_commit_text();
            log_pending(state, PendingOp::Commit(&text));
            state.commit_text(text);
            state.im_commit();
            state.clear_pending("ctrl_alt");
        }
        forward_key(state, time, key, key_state);
        return;
    }

    if keysym.raw() == xkb::keysyms::KEY_BackSpace {
        if is_pressed {
            if !state.pending_chars.is_empty() {
                handle_backspace(state);
                state.backspace_held_since = Some(std::time::Instant::now());
                state.backspace_last_repeat = None;
                state.repeat_key = key;
            } else {
                forward_key(state, time, key, key_state);
            }
        } else {
            if state.backspace_held_since.is_none() {
                forward_key(state, time, key, key_state);
            }
            state.backspace_held_since = None;
            state.backspace_last_repeat = None;
        }
        return;
    }

    // Tab cycles candidates only when there is more than one suggestion.
    // Otherwise it keeps its normal meaning (focus navigation / indentation).
    #[cfg(feature = "text-suggestion")]
    {
        let mode = state.app_state.lock().unwrap().current_mode;
        let is_sensitive_field = matches!(
            state.content_purpose,
            ContentPurpose::Password
                | ContentPurpose::Digits
                | ContentPurpose::Pin
                | ContentPurpose::Number
        );

        let candidate_suggestions_enabled = mode != InputMode::English && !is_sensitive_field;
        let is_tab_key =
            keysym.raw() == xkb::keysyms::KEY_Tab || keysym.raw() == ISO_LEFT_TAB_KEYSYM;
        if is_tab_key && candidate_suggestions_enabled && state.candidate_state.len() > 1 {
            if is_pressed {
                let shift_active =
                    xkb_keystate.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
                if shift_active || keysym.raw() == ISO_LEFT_TAB_KEYSYM {
                    state.candidate_state.previous();
                } else {
                    state.candidate_state.next();
                }
                state.update_popup_surface();
                debug!(
                    "Candidate selection changed: index={:?} text={:?}",
                    state.candidate_state.selected_index(),
                    state
                        .candidate_state
                        .selected()
                        .map(|candidate| candidate.text.as_str()),
                );
            }
            // Consume both press and release so the application does not receive
            // an unmatched Tab release after IME candidate navigation.
            return;
        }
    }

    let forward_keys = [
        xkb::keysyms::KEY_Left,
        xkb::keysyms::KEY_Right,
        xkb::keysyms::KEY_Up,
        xkb::keysyms::KEY_Down,
        xkb::keysyms::KEY_Home,
        xkb::keysyms::KEY_End,
        xkb::keysyms::KEY_Delete,
        xkb::keysyms::KEY_Return,
        xkb::keysyms::KEY_Tab,
        xkb::keysyms::KEY_Escape,
    ];

    let is_forward_key = forward_keys.iter().any(|&k| keysym.raw() == k);

    if is_forward_key {
        if keysym.raw() == xkb::keysyms::KEY_Return {
            info!(
                "ENTER route decision: pressed={} pending_chars={} queued_keys={} own_commits={} serial={}",
                is_pressed,
                state.pending_chars.len(),
                state.pending_forward_keys.len(),
                state.pending_own_commits,
                state.serial,
            );
        }

        if !state.pending_forward_keys.is_empty() {
            if keysym.raw() == xkb::keysyms::KEY_Return {
                info!("ENTER route=defer_existing_queue");
            }
            defer_forward_key(state, time, key, key_state);
            return;
        }

        if is_pressed && !state.pending_chars.is_empty() {
            let text = state.get_commit_text();
            debug!("Navigation key, committing text: {:?}", text);
            log_pending(state, PendingOp::Commit(&text));
            state.commit_text(text);
            state.im_commit();
            state.clear_pending("nav_key");
            if keysym.raw() == xkb::keysyms::KEY_Return {
                info!("ENTER route=commit_then_defer");
            }
            defer_forward_key(state, time, key, key_state);
            return;
        }

        if keysym.raw() == xkb::keysyms::KEY_Return {
            info!("ENTER route=direct_forward");
        }
        forward_key(state, time, key, key_state);
        return;
    }

    if !is_pressed || ch.is_empty() {
        forward_key(state, time, key, key_state);
        return;
    }

    let mode = state.app_state.lock().unwrap().current_mode;
    let is_sensitive_field = matches!(
        state.content_purpose,
        ContentPurpose::Password
            | ContentPurpose::Digits
            | ContentPurpose::Pin
            | ContentPurpose::Number
    );

    if mode == InputMode::English || is_sensitive_field {
        trace!("English mode or sensitive field, forwarding key: {}", key);
        forward_key(state, time, key, key_state);
        return;
    }

    trace!(
        "Handling char: {:?}, mode: {:?}, pending: {:?}",
        ch, mode, state.pending_chars
    );
    handle_char(state, time, ch, key, key_state);
}

pub fn forward_key(state: &mut InputMethodState, time: u32, key: u32, key_state: WEnum<KeyState>) {
    let is_return = state.xkb_state.as_ref().is_some_and(|xkb_state| {
        xkb_state.key_get_one_sym(xkb::Keycode::new(key + 8)).raw() == xkb::keysyms::KEY_Return
    });

    if let Some(vk) = &state.virtual_keyboard {
        let state_val = match key_state {
            WEnum::Value(KeyState::Pressed) => 1,
            _ => 0,
        };

        if is_return {
            info!(
                "ENTER virtual_keyboard.key: key={} state={} time={} serial={} pending_chars={} queued_keys={}",
                key,
                state_val,
                time,
                state.serial,
                state.pending_chars.len(),
                state.pending_forward_keys.len(),
            );
        }
        vk.key(time, key, state_val);
    } else if is_return {
        warn!(
            "ENTER not forwarded: virtual_keyboard is None (key={})",
            key
        );
    }
}

// Keep synthetic repeat events in the same timestamp clock as compositor key events.
fn virtual_key_time(state: &InputMethodState) -> u32 {
    state
        .last_input_time
        .map(|(base_time, received_at)| {
            base_time.wrapping_add(received_at.elapsed().as_millis() as u32)
        })
        .unwrap_or(0)
}

fn pop_pending_char(pending_chars: &mut Vec<char>) -> Option<char> {
    pending_chars.pop()
}

fn handle_backspace(state: &mut InputMethodState) {
    let Some(removed) = pop_pending_char(&mut state.pending_chars) else {
        return;
    };
    log_pending(state, PendingOp::Pop(removed));
    let preedit = state.get_preedit();

    #[cfg(feature = "text-suggestion")]
    state.refresh_candidates();

    trace!("After backspace preedit: {:?}", preedit);
    state.show_preedit(preedit);
    state.im_commit();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharAction {
    CommitSpace,
    CommitWithChar,
    Forward,
    Append,
}

/// Decide how a printable character affects the current composition.
///
/// This is deliberately independent from Wayland so the routing rules can be
/// regression-tested without constructing an input-method proxy.
fn classify_char(mode: InputMode, has_pending: bool, ch: char) -> CharAction {
    if ch == ' ' {
        CharAction::CommitSpace
    } else if mode.is_valid_continuation(ch) {
        CharAction::Append
    } else if has_pending {
        CharAction::CommitWithChar
    } else {
        CharAction::Forward
    }
}

fn handle_char(
    state: &mut InputMethodState,
    time: u32,
    ch: String,
    key: u32,
    key_state: WEnum<KeyState>,
) {
    if state.input_method.is_none() {
        warn!("handle_char called but input_method is None");
        return;
    }
    let first_char = ch.chars().next().unwrap();

    let mode = state.app_state.lock().unwrap().current_mode;
    let action = classify_char(mode, !state.pending_chars.is_empty(), first_char);

    match action {
        CharAction::CommitSpace => {
            let mut text = state.get_commit_text();
            text.push(' ');

            log_pending(state, PendingOp::Commit(&text));
            state.commit_text(text);
            state.im_commit();
            state.clear_pending("space");
        }
        CharAction::CommitWithChar => {
            let mut text = state.get_commit_text();
            text.push_str(&ch);
            log_pending(state, PendingOp::Commit(&text));
            state.commit_text(text);
            state.im_commit();
            state.clear_pending("non_continuation");
        }
        CharAction::Forward => {
            forward_key(state, time, key, key_state);
        }
        CharAction::Append => {
            state.pending_chars.extend(ch.chars());
            log_pending(state, PendingOp::Push(&ch));
            let preedit = state.get_preedit();

            #[cfg(feature = "text-suggestion")]
            state.refresh_candidates();

            trace!("Preedit updated: {:?}", preedit);
            state.show_preedit(preedit);
            state.im_commit();
        }
    }
}

fn check_hotkey(
    state: &InputMethodState,
    keysym: xkb::Keysym,
    ctrl_active: bool,
    alt_active: bool,
) -> bool {
    let hotkey = state.app_state.lock().unwrap().hotkey.to_lowercase();
    let parts: Vec<&str> = hotkey.split('+').collect();

    let needs_ctrl = parts.contains(&"ctrl");
    let needs_alt = parts.contains(&"alt");
    let key_part = parts.iter().find(|&&p| p != "ctrl" && p != "alt");

    if needs_ctrl != ctrl_active || needs_alt != alt_active {
        return false;
    }

    let expected_sym = match key_part {
        Some(&"space") => xkb::keysyms::KEY_space,
        Some(&"tab") => xkb::keysyms::KEY_Tab,
        Some(s) if s.len() == 1 => s.chars().next().unwrap() as u32,
        _ => return false,
    };

    keysym.raw() == expected_sym
}

fn toggle_mode(state: &mut InputMethodState) {
    if !state.pending_chars.is_empty() {
        let text = state.get_commit_text();
        log_pending(state, PendingOp::Commit(&text));
        state.commit_text(text);
        state.im_commit();
        state.clear_pending("toggle_mode");
    }

    state.app_state.lock().unwrap().toggle_mode();
    let new_mode = state.app_state.lock().unwrap().current_mode;
    info!("Hotkey: mode toggled to {:?}", new_mode);
    state
        .notifier
        .send(crate::systray::tray::TrayCommand::ModeChanged(new_mode))
        .ok();
}


#[cfg(test)]
mod composition_routing_tests {
    use super::{CharAction, classify_char, pop_pending_char};
    use crate::config::InputMode;

    #[test]
    fn telex_keeps_letters_in_the_active_composition() {
        assert_eq!(
            classify_char(InputMode::Telex, true, 's'),
            CharAction::Append
        );
        assert_eq!(
            classify_char(InputMode::Telex, true, 'a'),
            CharAction::Append
        );
    }

    #[test]
    fn vni_keeps_letters_and_vni_digits_in_the_active_composition() {
        assert_eq!(
            classify_char(InputMode::Vni, true, '1'),
            CharAction::Append
        );
        assert_eq!(
            classify_char(InputMode::Vni, true, 'a'),
            CharAction::Append
        );
        // VNI mode accepts ordinary letters as part of words; this does not
        // mean Telex tone keys are interpreted as VNI commands.
        assert_eq!(
            classify_char(InputMode::Vni, true, 's'),
            CharAction::Append
        );
    }

    #[test]
    fn non_continuation_commits_current_composition_with_new_character() {
        assert_eq!(
            classify_char(InputMode::Telex, true, '.'),
            CharAction::CommitWithChar
        );
    }

    #[test]
    fn non_continuation_without_composition_is_forwarded() {
        assert_eq!(
            classify_char(InputMode::Telex, false, '.'),
            CharAction::Forward
        );
    }


    #[test]
    fn backspace_removes_one_unicode_scalar_from_raw_input() {
        let mut pending = vec!['a', 'ấ'];
        assert_eq!(pop_pending_char(&mut pending), Some('ấ'));
        assert_eq!(pending, vec!['a']);
    }

    #[test]
    fn backspace_on_empty_composition_is_a_noop() {
        let mut pending = Vec::new();
        assert_eq!(pop_pending_char(&mut pending), None);
        assert!(pending.is_empty());
    }

    #[test]
    fn space_commits_composition_with_a_trailing_space() {
        assert_eq!(
            classify_char(InputMode::Telex, true, ' '),
            CharAction::CommitSpace
        );
        assert_eq!(
            classify_char(InputMode::Telex, false, ' '),
            CharAction::CommitSpace
        );
    }
}

