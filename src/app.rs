use tracing::info;

use crate::{
    config::{GlobalAppState, set_app_config},
    systray::tray::TrayCommand,
};

#[cfg(feature = "text-suggestion")]
use std::{io, path::Path, sync::Arc};

#[cfg(feature = "text-suggestion")]
use crate::candidate::CandidateEngine;

/// Load the Vietnamese candidate dictionary once during startup.
///
/// The caller should pass the path resolved by MimiIME's config/data path
/// helpers, then install the returned engine with
/// `InputMethodState::set_candidate_engine`.
#[cfg(feature = "text-suggestion")]
pub fn load_candidate_engine(path: impl AsRef<Path>) -> io::Result<Arc<CandidateEngine>> {
    CandidateEngine::load(path).map(Arc::new)
}

pub fn handle_tray_command(command: TrayCommand, state: &mut GlobalAppState) {
    match command {
        TrayCommand::ModeChanged(mode) => {
            if !state.enabled_modes().contains(&mode) {
                return;
            }

            set_app_config(
                mode,
                state.theme,
                &state.hotkey,
                state.enable_telex,
                state.enable_vni,
                state.enable_auto_commit,
                state.auto_commit_delay_ms,
            );

            state.current_mode = mode;

            info!("Application: input mode changed to {:?}", mode);
        }
    }
}
