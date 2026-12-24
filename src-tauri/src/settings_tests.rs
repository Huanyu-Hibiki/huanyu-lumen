use super::*;

#[test]
fn debug_output_never_prints_cloud_credentials() {
    let s = AppSettings {
        volc_access_token: "volc-token-secret".into(),
        aliyun_api_key: "aliyun-key-secret".into(),
        ..AppSettings::default()
    };
    let dbg = format!("{s:?}");
    assert!(!dbg.contains("volc-token-secret"), "{dbg}");
    assert!(!dbg.contains("aliyun-key-secret"), "{dbg}");
}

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
    #[cfg(windows)]
    {
        assert!(
            lumen_asr::is_owner_only_dacl(&path).unwrap(),
            "saved settings.json must have protected owner-only DACL on Windows"
        );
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

#[cfg(unix)]
#[test]
fn load_tightens_loose_permissions_to_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"aliyun_api_key":"sk-loose"}"#).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let loaded = load_settings_from(&path);
    assert_eq!(loaded.aliyun_api_key, "sk-loose");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o600,
        "load must tighten 0o644 settings.json to 0o600"
    );
}

#[cfg(windows)]
#[test]
fn load_tightens_loose_dacl_to_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"aliyun_api_key":"sk-loose"}"#).unwrap();
    assert!(
        !lumen_asr::is_owner_only_dacl(&path).unwrap(),
        "plain std::fs::write file starts with inherited parent DACL"
    );
    let loaded = load_settings_from(&path);
    assert_eq!(loaded.aliyun_api_key, "sk-loose");
    assert!(
        lumen_asr::is_owner_only_dacl(&path).unwrap(),
        "load must tighten settings.json DACL to protected owner-only"
    );
}

#[cfg(windows)]
#[test]
fn overwrite_existing_loose_dacl_settings_keeps_owner_only_dacl() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, r#"{"theme":"dark"}"#).unwrap();
    assert!(!lumen_asr::is_owner_only_dacl(&path).unwrap());

    let updated = AppSettings {
        theme: "light".into(),
        aliyun_api_key: "sk-overwritten".into(),
        ..AppSettings::default()
    };
    save_settings_to(&path, &updated).expect("overwrite save succeeds");
    assert!(
        lumen_asr::is_owner_only_dacl(&path).unwrap(),
        "overwriting a loose-DACL settings.json must preserve protected owner-only DACL"
    );
    assert_eq!(load_settings_from(&path).aliyun_api_key, "sk-overwritten");
}
