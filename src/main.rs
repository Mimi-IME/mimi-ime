use ksni::TrayMethods;
use mimi_ime::app::handle_tray_command;
use mimi_ime::config::{get_app_config, init_dir, init_logging, reload_app_config};
use mimi_ime::input_method::start_input_method;
use mimi_ime::systray::tray::{MimiTray, TrayCommand};
use rustix::fs::{FlockOperation, flock};
use std::fs::OpenOptions;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::signal::unix::{SignalKind, signal};
use tracing::{error, info, warn};

#[cfg(feature = "notifications")]
use mimi_ime::config::InputMode;
#[cfg(feature = "notifications")]
use mimi_ime::notification;

fn acquire_instance_lock() -> std::fs::File {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .expect("XDG_RUNTIME_DIR not set — không có chỗ cho runtime files");
    let lock_path = format!("{}/mimi-ime.lock", runtime_dir);

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .expect("failed to open lock file");

    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => file,
        Err(_) => {
            eprintln!(
                "mimi-ime is already running (lock held at {}), exiting",
                lock_path
            );
            std::process::exit(0);
        }
    }
}

#[tokio::main]
async fn main() {
    let _lock = acquire_instance_lock();

    let debug = std::env::args().any(|arg| arg == "--debug");

    init_dir();
    let _log_guard = init_logging(debug);

    if std::env::var("DBUS_SESSION_BUS_ADDRESS").is_err() {
        warn!("DBUS_SESSION_BUS_ADDRESS not set — systray will not work");
    }

    info!("mimi-ime starting");

    let initial_state = match get_app_config() {
        Ok(state) => state,
        Err(error) => {
            error!("Failed to load application config: {}", error);
            return;
        }
    };

    let app_state = Arc::new(Mutex::new(initial_state));
    let app_state_wayland = app_state.clone();
    let app_state_tray = app_state.clone();
    let current_mode = app_state.lock().unwrap().current_mode;
    let current_enable_telex = app_state.lock().unwrap().enable_telex;
    let current_enable_vni = app_state.lock().unwrap().enable_vni;
    info!("Loaded config, current mode: {:?}", current_mode);

    let (notifier, mut tray_msgs) = tokio::sync::mpsc::unbounded_channel();
    let notifier_im = notifier.clone();

    std::thread::spawn(|| {
        if let Err(e) = start_input_method(app_state_wayland, notifier_im) {
            error!("Input method error: {}", e);
        }
    });

    let tray_handle: Arc<Mutex<Option<ksni::Handle<MimiTray>>>> = Arc::new(Mutex::new(None));
    let tray_handle_msg = tray_handle.clone();

    let (config_changed_tx, mut config_changed_rx) = tokio::sync::mpsc::unbounded_channel();

    let config_path = mimi_ime::config::paths::config_path();

    let _config_watcher = match mimi_ime::config::watch_config_file(&config_path, config_changed_tx)
    {
        Ok(watcher) => {
            info!("Config watcher started: {}", config_path.display());
            Some(watcher)
        }
        Err(error) => {
            error!("Failed to start config watcher: {}", error);
            None
        }
    };

    let app_state_reload = app_state.clone();
    let tray_handle_reload = tray_handle.clone();

    tokio::spawn(async move {
        while config_changed_rx.recv().await.is_some() {
            // Debounce filesystem events.
            tokio::time::sleep(tokio::time::Duration::from_millis(400)).await;

            // Drain events received during debounce.
            while config_changed_rx.try_recv().is_ok() {}

            let reload_result = {
                let mut state = app_state_reload.lock().unwrap();

                reload_app_config(&mut state).map(|()| state.clone())
            };

            match reload_result {
                Ok(new_state) => {
                    info!(
                        "Configuration reloaded successfully: mode={:?}",
                        new_state.current_mode
                    );

                    let handle = tray_handle_reload.lock().unwrap().clone();

                    if let Some(handle) = handle {
                        handle
                            .update(|tray| {
                                tray.current_mode = new_state.current_mode;
                                tray.enable_telex = new_state.enable_telex;
                                tray.enable_vni = new_state.enable_vni;
                            })
                            .await;
                    }
                }
                Err(error) => {
                    warn!(
                        "Config reload rejected; keeping previous configuration: {}",
                        error
                    );
                }
            }
        }
    });

    tokio::spawn(async move {
        while let Some(command) = tray_msgs.recv().await {
            match command {
                TrayCommand::ModeChanged(mode) => {
                    {
                        let result = {
                            let mut state = app_state_tray.lock().unwrap();

                            handle_tray_command(TrayCommand::ModeChanged(mode), &mut state)
                        };

                        if let Err(error) = result {
                            error!("Failed to save input mode: {}", error);
                            continue;
                        }
                    }

                    info!("Mode changed to: {:?}", mode);

                    let handle = tray_handle_msg.lock().unwrap().clone();

                    if let Some(handle) = handle {
                        handle
                            .update(|tray| {
                                tray.current_mode = mode;
                            })
                            .await;
                    }

                    #[cfg(feature = "notifications")]
                    {
                        let mode_name = match mode {
                            InputMode::Vni => "Vietnamese Vni",
                            InputMode::Telex => "Vietnamese Telex",
                            InputMode::English => "English",
                        };

                        let enable_notification = {
                            app_state_tray
                                .lock()
                                .unwrap()
                                .enable_mode_changed_notification
                        };

                        if enable_notification
                            && let Err(error) =
                                notification::desktop::notify("Input mode changed", mode_name).await
                        {
                            warn!("Failed to send desktop notification: {}", error);
                        }
                    }
                }
            }
        }
    });

    tokio::spawn(async move {
        loop {
            let tray = MimiTray {
                current_mode,
                enable_telex: current_enable_telex,
                enable_vni: current_enable_vni,
                notifier: notifier.clone(),
            };
            match tray.spawn().await {
                Ok(handle) => {
                    info!("Tray started");
                    *tray_handle.lock().unwrap() = Some(handle);
                    break;
                }
                Err(e) => {
                    warn!("Tray unavailable, retrying in 3s: {}", e);
                    tokio::time::sleep(tokio::time::Duration::from_secs(3)).await;
                }
            }
        }
    });

    info!("mimi-ime ready");

    let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    let mut sigint = signal(SignalKind::interrupt()).expect("install SIGINT handler");

    tokio::select! {
        _ = sigterm.recv() => info!("received SIGTERM"),
        _ = sigint.recv()  => info!("received SIGINT"),
    }

    info!("mimi-ime shutting down");

    app_state.lock().unwrap().is_running = false;
    tokio::time::sleep(tokio::time::Duration::from_millis(300)).await;
}
