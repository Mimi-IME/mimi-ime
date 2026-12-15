use serde::Deserialize;
use std::{error::Error, fmt, fs, path::PathBuf};

use super::input_mode::InputMode;
use super::paths::config_path;
use super::state::{CompositionMode, GlobalAppState, ThemeMode};

#[derive(Debug)]
pub enum ConfigError {
    Read(std::io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
    Write(std::io::Error),
    Rename(std::io::Error),
    IntegerOutOfRange,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(f, "Failed to read config: {error}"),
            Self::Parse(error) => write!(f, "Failed to parse config: {error}"),
            Self::Serialize(error) => write!(f, "Failed to serialize config: {error}"),
            Self::Write(error) => write!(f, "Failed to write config: {error}"),
            Self::Rename(error) => write!(f, "Failed to replace config file: {error}"),
            Self::IntegerOutOfRange => {
                write!(f, "auto_commit_delay_ms exceeds TOML integer range")
            }
        }
    }
}

impl Error for ConfigError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Read(error) | Self::Write(error) | Self::Rename(error) => Some(error),
            Self::Parse(error) => Some(error),
            Self::Serialize(error) => Some(error),
            Self::IntegerOutOfRange => None,
        }
    }
}

#[derive(Deserialize)]
pub struct AppConfig {
    input: InputConfig,
    ui: Option<UiConfig>,

    #[cfg(feature = "notifications")]
    notification: Option<NotificationConfig>,
}

#[derive(Deserialize)]
pub struct InputConfig {
    mode: String,
    enable_vni: Option<bool>,
    enable_telex: Option<bool>,
    enable_auto_commit: Option<bool>,
    auto_commit_delay_ms: Option<u64>,
    enable_text_suggestion: Option<bool>,
    composition_mode: Option<i64>,
}

#[derive(Deserialize)]
pub struct UiConfig {
    theme: Option<String>,
    hotkey: Option<String>,
}

#[cfg(feature = "notifications")]
#[derive(Deserialize)]
pub struct NotificationConfig {
    enable_mode_changed: Option<bool>,
}

pub struct AppSettings<'a> {
    pub mode: InputMode,
    pub theme: ThemeMode,
    pub hotkey: &'a str,
    pub enable_telex: bool,
    pub enable_vni: bool,
    pub enable_auto_commit: bool,
    pub auto_commit_delay_ms: u64,
    pub enable_text_suggestion: bool,
}

pub fn get_app_config() -> Result<GlobalAppState, ConfigError> {
    let content = fs::read_to_string(config_path()).map_err(ConfigError::Read)?;
    let config: AppConfig = toml::from_str(&content).map_err(ConfigError::Parse)?;

    let mode = match config.input.mode.as_str() {
        "Vni" => InputMode::Vni,
        "Telex" => InputMode::Telex,
        _ => InputMode::English,
    };

    let enable_auto_commit = config.input.enable_auto_commit.unwrap_or(true);

    let auto_commit_delay_ms = config.input.auto_commit_delay_ms.unwrap_or(1000);

    #[cfg(feature = "notifications")]
    let enable_mode_changed_notification = config
        .notification
        .and_then(|notification| notification.enable_mode_changed)
        .unwrap_or(true);

    #[cfg(not(feature = "notifications"))]
    let enable_mode_changed_notification = false;

    let enable_text_suggestion = config.input.enable_text_suggestion.unwrap_or(true);

    // 1 = preedit (default), 2 = delete surrounding text.
    let composition_mode = match config.input.composition_mode {
        None | Some(1) => CompositionMode::Preedit,
        Some(2) => CompositionMode::DeleteSurrounding,
        Some(other) => {
            tracing::warn!("Unknown composition_mode {other}, falling back to 1 (preedit)");
            CompositionMode::Preedit
        }
    };

    let theme = match config.ui.as_ref().and_then(|ui| ui.theme.as_deref()) {
        Some("Light") => ThemeMode::Light,
        Some("Dark") => ThemeMode::Dark,
        _ => ThemeMode::System,
    };

    let hotkey = config
        .ui
        .and_then(|ui| ui.hotkey)
        .unwrap_or_else(|| "ctrl+space".to_string());

    let enable_vni = config.input.enable_vni.unwrap_or(true);
    let enable_telex = config.input.enable_telex.unwrap_or(true);

    let mode =
        if (mode == InputMode::Vni && !enable_vni) || (mode == InputMode::Telex && !enable_telex) {
            InputMode::English
        } else {
            mode
        };

    Ok(GlobalAppState {
        current_mode: mode,
        is_running: true,
        theme,
        hotkey,
        enable_telex,
        enable_vni,
        enable_mode_changed_notification,
        enable_auto_commit,
        auto_commit_delay_ms,
        enable_text_suggestion,
        composition_mode,
    })
}

/// Reload configuration transactionally.
///
/// The current runtime state is only modified after the new config
/// has been successfully read and parsed.
pub fn reload_app_config(state: &mut GlobalAppState) -> Result<(), ConfigError> {
    let mut new_state = get_app_config()?;

    // Runtime lifecycle must not be controlled by the config file.
    new_state.is_running = state.is_running;

    *state = new_state;

    Ok(())
}

/// Save settings while preserving unknown TOML sections and keys.
///
/// Writes to a temporary file and renames it over the original file,
/// preventing readers from observing a partially written config.
pub fn set_app_config(settings: AppSettings<'_>) -> Result<(), ConfigError> {
    let path = config_path();

    let content = fs::read_to_string(&path).map_err(ConfigError::Read)?;

    let mut config: toml::Value = toml::from_str(&content).map_err(ConfigError::Parse)?;

    let root = config
        .as_table_mut()
        .expect("Config root must be a TOML table");

    let input = root
        .entry("input")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .expect("[input] must be a TOML table");

    let mode_str = match settings.mode {
        InputMode::English => "English",
        InputMode::Vni => "Vni",
        InputMode::Telex => "Telex",
    };

    input.insert("mode".into(), toml::Value::String(mode_str.into()));
    input.insert(
        "enable_vni".into(),
        toml::Value::Boolean(settings.enable_vni),
    );
    input.insert(
        "enable_telex".into(),
        toml::Value::Boolean(settings.enable_telex),
    );
    input.insert(
        "enable_auto_commit".into(),
        toml::Value::Boolean(settings.enable_auto_commit),
    );
    input.insert(
        "auto_commit_delay_ms".into(),
        toml::Value::Integer(
            i64::try_from(settings.auto_commit_delay_ms)
                .map_err(|_| ConfigError::IntegerOutOfRange)?,
        ),
    );
    input.insert(
        "enable_text_suggestion".into(),
        toml::Value::Boolean(settings.enable_text_suggestion),
    );

    let ui = root
        .entry("ui")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .expect("[ui] must be a TOML table");

    let theme_str = match settings.theme {
        ThemeMode::Light => "Light",
        ThemeMode::Dark => "Dark",
        ThemeMode::System => "System",
    };

    ui.insert("theme".into(), toml::Value::String(theme_str.into()));
    ui.insert("hotkey".into(), toml::Value::String(settings.hotkey.into()));

    let content = toml::to_string_pretty(&config).map_err(ConfigError::Serialize)?;

    let mut temporary_path = PathBuf::from(path.as_os_str());
    temporary_path.as_mut_os_string().push(".tmp");

    fs::write(&temporary_path, content).map_err(ConfigError::Write)?;

    if let Err(error) = fs::rename(&temporary_path, &path) {
        let _ = fs::remove_file(&temporary_path);
        return Err(ConfigError::Rename(error));
    }

    Ok(())
}
