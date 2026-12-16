use ksni::TrayMethods;
use mimi_ime::app::handle_tray_command;
use mimi_ime::config::{get_app_config, init_dir, init_logging, reload_app_config};
use mimi_ime::input_method::start_input_method;
use mimi_ime::systray::tray::{MimiTray, TrayCommand};
use rustix::fs::{FlockOperation, flock};
use std::fs::OpenOptions;
use std::sync::{Arc, Mutex};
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
    let current_mode = app_state.lock().unwrap().current_mode;
    info!("Loaded config, current mode: {:?}", current_mode);

    let mut sigterm = signal(SignalKind::terminate())
        .expect("install SIGTERM handler");
    let mut sigint = signal(SignalKind::interrupt())
        .expect("install SIGINT handler");

    // Shared shutdown signal for all asynchronous background tasks.
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let (notifier, mut tray_msgs) = tokio::sync::mpsc::unbounded_channel();
    let notifier_im = notifier.clone();

    let app_state_wayland = app_state.clone();
    let input_method_handle = std::thread::spawn(move || {
        if let Err(error) = start_input_method(app_state_wayland, notifier_im) {
            error!("Input method error: {}", error);
        }
    });

    let tray_handle: Arc<Mutex<Option<ksni::Handle<MimiTray>>>> =
        Arc::new(Mutex::new(None));

    let (config_changed_tx, mut config_changed_rx) =
        tokio::sync::mpsc::unbounded_channel();

    let config_path = mimi_ime::config::paths::config_path();

    let config_watcher =
        match mimi_ime::config::watch_config_file(&config_path, config_changed_tx) {
            Ok(watcher) => {
                info!("Config watcher started: {}", config_path.display());
                Some(watcher)
            }
            Err(error) => {
                error!("Failed to start config watcher: {}", error);
                None
            }
        };

    // Reload configuration when filesystem events arrive.
    let app_state_reload = app_state.clone();
    let tray_handle_reload = tray_handle.clone();
    let mut shutdown_config = shutdown_rx.clone();

    let config_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;

                changed = shutdown_config.changed() => {
                    if changed.is_err() || *shutdown_config.borrow() {
                        break;
                    }
                }

                event = config_changed_rx.recv() => {
                    if event.is_none() {
                        break;
                    }

                    // Debounce filesystem events, but remain cancellable.
                    tokio::select! {
                        biased;

                        changed = shutdown_config.changed() => {
                            if changed.is_err() || *shutdown_config.borrow() {
                                break;
                            }
                        }
                        _ = tokio::time::sleep(
                            tokio::time::Duration::from_millis(400)
                        ) => {}
                    }

                    if *shutdown_config.borrow() {
                        break;
                    }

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
            }
        }

        info!("Config watcher task stopped");
    });

    // Process commands sent by the tray.
    let app_state_tray = app_state.clone();
    let tray_handle_msg = tray_handle.clone();
    let mut shutdown_tray_messages = shutdown_rx.clone();

    let tray_message_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;

                changed = shutdown_tray_messages.changed() => {
                    if changed.is_err() || *shutdown_tray_messages.borrow() {
                        break;
                    }
                }

                command = tray_msgs.recv() => {
                    let Some(command) = command else {
                        break;
                    };

                    match command {
                        TrayCommand::ModeChanged(mode) => {
                            let result = {
                                let mut state = app_state_tray.lock().unwrap();
                                handle_tray_command(
                                    TrayCommand::ModeChanged(mode),
                                    &mut state,
                                )
                            };

                            if let Err(error) = result {
                                error!("Failed to save input mode: {}", error);
                                continue;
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
                                        notification::desktop::notify(
                                            "Input mode changed",
                                            mode_name,
                                        )
                                        .await
                                {
                                    warn!(
                                        "Failed to send desktop notification: {}",
                                        error
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        info!("Tray message task stopped");
    });

    // Start the tray, retrying while D-Bus is unavailable.
    // Read the current config on every attempt so a delayed tray startup
    // cannot use the stale values captured during application startup.
    let tray_handle_spawn = tray_handle.clone();
    let app_state_spawn = app_state.clone();
    let mut shutdown_tray_spawn = shutdown_rx.clone();
    let notifier_tray = notifier.clone();

    let tray_spawn_task = tokio::spawn(async move {
        loop {
            if *shutdown_tray_spawn.borrow() {
                break;
            }

            let (current_mode, enable_telex, enable_vni) = {
                let state = app_state_spawn.lock().unwrap();
                (state.current_mode, state.enable_telex, state.enable_vni)
            };

            let tray = MimiTray {
                current_mode,
                enable_telex,
                enable_vni,
                notifier: notifier_tray.clone(),
            };

            // ksni::TrayMethods::spawn() is allowed to finish rather than
            // being cancelled by select!. This avoids dropping an in-flight
            // D-Bus registration future whose cancellation safety is unknown.
            // Consequently, shutdown may wait for this D-Bus operation to return.
            let spawn_result = tray.spawn().await;

            if *shutdown_tray_spawn.borrow() {
                // If startup completed during shutdown, immediately release it.
                if let Ok(handle) = spawn_result {
                    drop(handle);
                }
                break;
            }

            match spawn_result {
                Ok(handle) => {
                    info!("Tray started");
                    *tray_handle_spawn.lock().unwrap() = Some(handle);
                    break;
                }
                Err(error) => {
                    warn!("Tray unavailable, retrying in 3s: {}", error);

                    tokio::select! {
                        biased;

                        changed = shutdown_tray_spawn.changed() => {
                            if changed.is_err() || *shutdown_tray_spawn.borrow() {
                                break;
                            }
                        }
                        _ = tokio::time::sleep(
                            tokio::time::Duration::from_secs(3)
                        ) => {}
                    }
                }
            }
        }

        info!("Tray spawn task stopped");
    });

    info!("mimi-ime ready");

    tokio::select! {
        biased;

        _ = sigterm.recv() => info!("received SIGTERM"),
        _ = sigint.recv() => info!("received SIGINT"),
    }

    info!("mimi-ime shutting down");

    // Tell asynchronous background tasks to stop.
    let _ = shutdown_tx.send(true);

    {
        let mut state = app_state.lock().unwrap();
        state.is_running = false;
    }

    // Stop receiving filesystem events before waiting for its consumer task.
    drop(config_watcher);

    // Wait for asynchronous background tasks to finish.
    if let Err(error) = config_task.await {
        error!("Config task join error: {}", error);
    }

    if let Err(error) = tray_message_task.await {
        error!("Tray message task join error: {}", error);
    }

    if let Err(error) = tray_spawn_task.await {
        error!("Tray spawn task join error: {}", error);
    }

    // Join the input method thread without blocking the Tokio runtime thread.
    // IMPORTANT: this still depends on start_input_method() observing
    // app_state.is_running and being able to wake from any blocking Wayland
    // dispatch. If its event loop can block indefinitely, this join can too.
    match tokio::task::spawn_blocking(move || input_method_handle.join()).await {
        Ok(Ok(())) => info!("Input method thread stopped"),
        Ok(Err(_)) => error!("Input method thread panicked"),
        Err(error) => error!("Input method join task failed: {}", error),
    }

    // Release the tray handle after its message and spawn tasks have stopped.
    tray_handle.lock().unwrap().take();

    info!("mimi-ime shutdown complete");
}
