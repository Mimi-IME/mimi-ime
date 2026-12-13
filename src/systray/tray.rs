use crate::config::{APP_NAME, InputMode};
use tokio::sync::mpsc::UnboundedSender;
use tracing::info;

pub enum TrayCommand {
    ModeChanged(InputMode),
}

#[derive(Debug)]
pub struct MimiTray {
    pub current_mode: InputMode,
    pub enable_telex: bool,
    pub enable_vni: bool,
    pub notifier: UnboundedSender<TrayCommand>,
}

impl MimiTray {
    fn enabled_modes(&self) -> Vec<InputMode> {
        let mut modes = vec![InputMode::English];

        if self.enable_vni {
            modes.push(InputMode::Vni);
        }

        if self.enable_telex {
            modes.push(InputMode::Telex);
        }

        modes
    }
}

impl ksni::Tray for MimiTray {
    fn id(&self) -> String {
        APP_NAME.into()
    }
    fn icon_name(&self) -> String {
        "mimi-ime".into()
    }
    fn title(&self) -> String {
        APP_NAME.into()
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;

        let mut modes = vec![InputMode::English];
        if self.enable_vni {
            modes.push(InputMode::Vni);
        }
        if self.enable_telex {
            modes.push(InputMode::Telex);
        }
        let selected = modes
            .iter()
            .position(|m| *m == self.current_mode)
            .unwrap_or(0);

        let options = modes
            .iter()
            .map(|m| RadioItem {
                label: match m {
                    InputMode::English => "English",
                    InputMode::Vni => "VNI",
                    InputMode::Telex => "Telex",
                }
                .into(),
                ..Default::default()
            })
            .collect();

        vec![
            RadioGroup {
                selected,
                select: Box::new(move |this: &mut Self, idx| {
                    let Some(new_mode) = this.enabled_modes().get(idx).copied() else {
                        return;
                    };

                    info!("Tray: mode change requested: {:?}", new_mode);

                    if let Err(err) = this.notifier.send(TrayCommand::ModeChanged(new_mode)) {
                        tracing::error!("Failed to send tray command: {}", err);
                    }
                }),
                options,
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Khởi động lại".into(),
                icon_name: "view-refresh".into(),
                activate: Box::new(|_| {
                    info!("Tray: restart requested");
                    request_restart();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Thoát".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_| {
                    info!("Tray: quit requested");
                    std::process::exit(0);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn request_restart() {
    let under_systemd =
        std::env::var_os("INVOCATION_ID").is_some() || std::env::var_os("JOURNAL_STREAM").is_some();

    if under_systemd {
        info!("Restarting via systemd (exit code 1)");
        std::process::exit(1);
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let exe = std::env::current_exe().expect("current_exe");
            let err = std::process::Command::new(exe).exec();
            tracing::error!("exec failed: {}", err);
        }
    }
}
