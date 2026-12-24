//! Persistent user-level application settings stored outside the repo
//! (macOS `~/Library/Application Support/huanyu-lumen/settings.json`,
//! Windows `%LOCALAPPDATA%\huanyu-lumen\settings.json`, or `LUMEN_CONFIG_DIR`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(any(windows, target_os = "macos"))]
use crate::AppState;

fn default_language() -> String {
    "auto".into()
}

fn default_theme() -> String {
    "system".into()
}

fn default_projects_dir() -> String {
    #[cfg(any(windows, target_os = "macos"))]
    {
        crate::capture_cmds::default_recordings_dir()
            .display()
            .to_string()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::env::temp_dir()
            .join("huanyu-lumen-recordings")
            .display()
            .to_string()
    }
}

fn default_true() -> bool {
    true
}

fn default_countdown() -> u8 {
    3
}

fn default_asr_provider() -> String {
    "local_whisper".into()
}

fn default_asr_model() -> String {
    "ggml-small".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_projects_dir")]
    pub projects_dir: String,
    #[serde(default = "default_true")]
    pub default_mic: bool,
    #[serde(default)]
    pub default_system_audio: bool,
    #[serde(default)]
    pub default_camera: bool,
    #[serde(default = "default_countdown")]
    pub countdown_secs: u8,
    #[serde(default)]
    pub auto_show_teleprompter: bool,
    #[serde(default = "default_asr_provider")]
    pub asr_provider: String,
    #[serde(default = "default_asr_model")]
    pub asr_default_model: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
            theme: default_theme(),
            projects_dir: default_projects_dir(),
            default_mic: true,
            default_system_audio: false,
            default_camera: false,
            countdown_secs: default_countdown(),
            auto_show_teleprompter: false,
            asr_provider: default_asr_provider(),
            asr_default_model: default_asr_model(),
        }
    }
}

impl AppSettings {
    /// Normalizes enum-like fields without discarding unrelated user choices.
    pub fn normalized(mut self) -> Self {
        if !matches!(self.language.as_str(), "auto" | "zh-CN" | "en") {
            self.language = default_language();
        }
        if !matches!(self.theme.as_str(), "system" | "dark" | "light") {
            self.theme = default_theme();
        }
        if self.projects_dir.trim().is_empty() {
            self.projects_dir = default_projects_dir();
        }
        if !matches!(self.countdown_secs, 0 | 3 | 5) {
            self.countdown_secs = default_countdown();
        }
        if !matches!(
            self.asr_provider.as_str(),
            "local_whisper" | "volcengine" | "aliyun"
        ) {
            self.asr_provider = default_asr_provider();
        }
        if self.asr_default_model.trim().is_empty() {
            self.asr_default_model = default_asr_model();
        }
        self
    }
}

pub fn settings_path() -> PathBuf {
    if let Ok(dir) = std::env::var("LUMEN_CONFIG_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir).join("settings.json");
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local)
            .join("huanyu-lumen")
            .join("settings.json");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("huanyu-lumen")
            .join("settings.json");
    }
    std::env::temp_dir()
        .join("huanyu-lumen")
        .join("settings.json")
}

/// Loads settings field-by-field so a single corrupted JSON value never resets
/// the user's remaining preferences.
pub fn load_settings_from(path: &Path) -> AppSettings {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return AppSettings::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return AppSettings::default();
    };
    let Some(obj) = value.as_object() else {
        return AppSettings::default();
    };
    let mut s = AppSettings::default();
    if let Some(v) = obj.get("language").and_then(|v| v.as_str()) {
        s.language = v.to_owned();
    }
    if let Some(v) = obj.get("theme").and_then(|v| v.as_str()) {
        s.theme = v.to_owned();
    }
    if let Some(v) = obj.get("projects_dir").and_then(|v| v.as_str()) {
        s.projects_dir = v.to_owned();
    }
    if let Some(v) = obj.get("default_mic").and_then(|v| v.as_bool()) {
        s.default_mic = v;
    }
    if let Some(v) = obj.get("default_system_audio").and_then(|v| v.as_bool()) {
        s.default_system_audio = v;
    }
    if let Some(v) = obj.get("default_camera").and_then(|v| v.as_bool()) {
        s.default_camera = v;
    }
    if let Some(v) = obj
        .get("countdown_secs")
        .and_then(|v| v.as_u64())
        .and_then(|n| u8::try_from(n).ok())
    {
        s.countdown_secs = v;
    }
    if let Some(v) = obj.get("auto_show_teleprompter").and_then(|v| v.as_bool()) {
        s.auto_show_teleprompter = v;
    }
    if let Some(v) = obj.get("asr_provider").and_then(|v| v.as_str()) {
        s.asr_provider = v.to_owned();
    }
    if let Some(v) = obj.get("asr_default_model").and_then(|v| v.as_str()) {
        s.asr_default_model = v.to_owned();
    }
    s.normalized()
}

pub fn load_settings() -> AppSettings {
    load_settings_from(&settings_path())
}

pub fn save_settings_to(path: &Path, settings: &AppSettings) -> Result<AppSettings, String> {
    let clean = settings.clone().normalized();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(clean)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn settings_get(state: tauri::State<'_, AppState>) -> Result<AppSettings, String> {
    Ok(state.settings.lock().map_err(|e| e.to_string())?.clone())
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) fn settings_save(
    state: tauri::State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let saved = save_settings_to(&settings_path(), &settings)?;
    *state.settings.lock().map_err(|e| e.to_string())? = saved.clone();
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_corrupt_field_resilience() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        let input = AppSettings {
            language: "en".into(),
            theme: "light".into(),
            projects_dir: "/tmp/custom-lumen".into(),
            default_mic: false,
            default_system_audio: true,
            default_camera: true,
            countdown_secs: 5,
            auto_show_teleprompter: true,
            asr_provider: "local_whisper".into(),
            asr_default_model: "ggml-large-v3-turbo".into(),
        };
        let saved = save_settings_to(&path, &input).expect("save succeeds");
        assert_eq!(load_settings_from(&path), saved);

        // Corrupt a single field; other fields must survive.
        std::fs::write(
            &path,
            r#"{"language":"en","theme":"neon","countdown_secs":"bad","default_camera":true}"#,
        )
        .unwrap();
        let loaded = load_settings_from(&path);
        assert_eq!(loaded.language, "en");
        assert_eq!(loaded.theme, "system");
        assert_eq!(loaded.countdown_secs, 3);
        assert!(loaded.default_camera);
    }
}
