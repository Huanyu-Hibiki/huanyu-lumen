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

fn default_volc_resource_id() -> String {
    "volc.bigasr.auc_turbo".into()
}

fn default_aliyun_model() -> String {
    "paraformer-v2".into()
}

fn default_aliyun_base_url() -> String {
    "https://dashscope.aliyuncs.com".into()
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
    #[serde(default)]
    pub volc_app_id: String,
    #[serde(default)]
    pub volc_access_token: String,
    #[serde(default = "default_volc_resource_id")]
    pub volc_resource_id: String,
    #[serde(default)]
    pub aliyun_api_key: String,
    #[serde(default = "default_aliyun_model")]
    pub aliyun_model: String,
    #[serde(default = "default_aliyun_base_url")]
    pub aliyun_base_url: String,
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
            volc_app_id: String::new(),
            volc_access_token: String::new(),
            volc_resource_id: default_volc_resource_id(),
            aliyun_api_key: String::new(),
            aliyun_model: default_aliyun_model(),
            aliyun_base_url: default_aliyun_base_url(),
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
        if self.volc_resource_id.trim().is_empty() {
            self.volc_resource_id = default_volc_resource_id();
        }
        if self.aliyun_model.trim().is_empty() {
            self.aliyun_model = default_aliyun_model();
        }
        if self.aliyun_base_url.trim().is_empty() {
            self.aliyun_base_url = default_aliyun_base_url();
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
    if let Some(v) = obj.get("volc_app_id").and_then(|v| v.as_str()) {
        s.volc_app_id = v.to_owned();
    }
    if let Some(v) = obj.get("volc_access_token").and_then(|v| v.as_str()) {
        s.volc_access_token = v.to_owned();
    }
    if let Some(v) = obj.get("volc_resource_id").and_then(|v| v.as_str()) {
        s.volc_resource_id = v.to_owned();
    }
    if let Some(v) = obj.get("aliyun_api_key").and_then(|v| v.as_str()) {
        s.aliyun_api_key = v.to_owned();
    }
    if let Some(v) = obj.get("aliyun_model").and_then(|v| v.as_str()) {
        s.aliyun_model = v.to_owned();
    }
    if let Some(v) = obj.get("aliyun_base_url").and_then(|v| v.as_str()) {
        s.aliyun_base_url = v.to_owned();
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
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(&body).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    }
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
            asr_provider: "volcengine".into(),
            asr_default_model: "ggml-large-v3-turbo".into(),
            volc_app_id: "app-01".into(),
            volc_access_token: "secret-tok".into(),
            volc_resource_id: "volc.bigasr.auc_turbo".into(),
            aliyun_api_key: "sk-test".into(),
            aliyun_model: "paraformer-v2".into(),
            aliyun_base_url: "https://dashscope.aliyuncs.com".into(),
        };
        let saved = save_settings_to(&path, &input).expect("save succeeds");
        assert_eq!(load_settings_from(&path), saved);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Corrupt a single field; other fields must survive.
        std::fs::write(
            &path,
            r#"{"language":"en","theme":"neon","countdown_secs":"bad","default_camera":true,"asr_provider":"aliyun","aliyun_api_key":"sk-survive"}"#,
        )
        .unwrap();
        let loaded = load_settings_from(&path);
        assert_eq!(loaded.language, "en");
        assert_eq!(loaded.theme, "system");
        assert_eq!(loaded.countdown_secs, 3);
        assert!(loaded.default_camera);
        assert_eq!(loaded.asr_provider, "aliyun");
        assert_eq!(loaded.aliyun_api_key, "sk-survive");
        assert_eq!(loaded.aliyun_model, "paraformer-v2");
    }
}
