use std::path::Path;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{error, warn};

pub fn watch_config_file(
    path: &Path,
    sender: UnboundedSender<()>,
) -> notify::Result<RecommendedWatcher> {
    let config_name = path
        .file_name()
        .expect("Config path must have a filename")
        .to_os_string();

    let parent = path.parent().unwrap_or(Path::new("."));

    let mut watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                let relevant_event = matches!(
                    event.kind,
                    EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                );

                if !relevant_event {
                    return;
                }

                let config_changed = event
                    .paths
                    .iter()
                    .any(|event_path| event_path.file_name() == Some(config_name.as_os_str()));

                if config_changed && sender.send(()).is_err() {
                    warn!("Config watcher receiver has been dropped");
                }
            }
            Err(error) => {
                error!("Config watcher error: {}", error);
            }
        })?;

    watcher.watch(parent, RecursiveMode::NonRecursive)?;

    Ok(watcher)
}
