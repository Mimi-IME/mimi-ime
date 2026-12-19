use serde::{Deserialize, Serialize};

use super::input_mode::InputMode;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

/// How the composition is shown in the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionMode {
    /// `composition_mode = 1`: send the composition as a preedit string.
    Preedit,
    /// `composition_mode = 2`: insert the composition as real text and replace
    /// it with `delete_surrounding_text` + `commit_string` on every key.
    DeleteSurrounding,
}

#[derive(Debug, Clone)]
pub struct GlobalAppState {
    pub current_mode: InputMode,
    pub is_running: bool,
    pub theme: ThemeMode,
    pub hotkey: String,
    pub enable_telex: bool,
    pub enable_vni: bool,
    pub enable_mode_changed_notification: bool,
    pub enable_auto_commit: bool,
    pub auto_commit_delay_ms: u64,
    pub enable_text_suggestion: bool,
    pub composition_mode: CompositionMode,
}

impl GlobalAppState {
    pub fn use_delete_surrounding(&self) -> bool {
        self.composition_mode == CompositionMode::DeleteSurrounding
    }

    pub fn enabled_modes(&self) -> Vec<InputMode> {
        let mut modes = vec![InputMode::English];
        if self.enable_vni {
            modes.push(InputMode::Vni);
        }
        if self.enable_telex {
            modes.push(InputMode::Telex);
        }
        modes
    }

    pub fn toggle_mode(&mut self) {
        let modes = self.enabled_modes();
        let pos = modes
            .iter()
            .position(|m| *m == self.current_mode)
            .unwrap_or(0);
        self.current_mode = modes[(pos + 1) % modes.len()];
    }
}
