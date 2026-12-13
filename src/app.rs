use tracing::info;

use crate::{
    config::{GlobalAppState, set_app_config},
    systray::tray::TrayCommand,
};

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
            );

            state.current_mode = mode;

            info!("Application: input mode changed to {:?}", mode);
        }
    }
}
