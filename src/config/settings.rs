use serde::Deserialize;

use super::input_mode::InputMode;
use super::paths::config_path;
use super::state::{GlobalAppState, ThemeMode};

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

pub fn get_app_config() -> GlobalAppState {
    let content = std::fs::read_to_string(config_path()).expect("Failed to read config file");
    let config: AppConfig = toml::from_str(&content).expect("Failed to parse config file");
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
        .and_then(|n| n.enable_mode_changed)
        .unwrap_or(true);

    #[cfg(not(feature = "notifications"))]
    let enable_mode_changed_notification = false;

    let enable_text_suggestion = config.input.enable_text_suggestion.unwrap_or(true);

    let theme = match config.ui.as_ref().and_then(|u| u.theme.as_deref()) {
        Some("Light") => ThemeMode::Light,
        Some("Dark") => ThemeMode::Dark,
        _ => ThemeMode::System,
    };
    let hotkey = config
        .ui
        .and_then(|u| u.hotkey)
        .unwrap_or_else(|| "ctrl+space".to_string());
    let enable_vni = config.input.enable_vni.unwrap_or(true);
    let enable_telex = config.input.enable_telex.unwrap_or(true);

    let mode =
        if (mode == InputMode::Vni && !enable_vni) || (mode == InputMode::Telex && !enable_telex) {
            InputMode::English
        } else {
            mode
        };

    GlobalAppState {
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
    }
}

pub fn set_app_config(settings: AppSettings<'_>) {
    let path = config_path();

    let content = std::fs::read_to_string(&path).expect("Failed to read config file");

    let mut config: toml::Value = toml::from_str(&content).expect("Failed to parse config file");

    let root = config
        .as_table_mut()
        .expect("Config root must be a TOML table");

    // Update [input]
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
                .expect("auto_commit_delay_ms exceeds TOML integer range"),
        ),
    );
    input.insert(
        "enable_text_suggestion".into(),
        toml::Value::Boolean(settings.enable_text_suggestion),
    );

    // Update [ui]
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

    // Preserve other sections, including [notification].
    let content = toml::to_string_pretty(&config).expect("Failed to serialize config");

    std::fs::write(path, content).expect("Failed to write config file");
}
