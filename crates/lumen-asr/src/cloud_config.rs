//! Cloud ASR credential containers. `Debug` is hand-written so a log line or
//! panic message can never print an API key or access token.

use std::fmt;

pub const ALIYUN_DEFAULT_BASE_URL: &str = "https://dashscope.aliyuncs.com";
pub const ALIYUN_DEFAULT_MODEL: &str = "paraformer-v2";
pub const VOLC_DEFAULT_ENDPOINT: &str =
    "https://openspeech.bytedance.com/api/v3/auc/bigmodel/recognize/flash";
pub const VOLC_DEFAULT_RESOURCE_ID: &str = "volc.bigasr.auc_turbo";

#[derive(Clone)]
pub struct AliyunConfig {
    pub api_key: String,
    pub model: String,
    pub base_url: String,
}

impl AliyunConfig {
    pub fn is_configured(&self) -> bool {
        !self.api_key.trim().is_empty()
    }
}

impl fmt::Debug for AliyunConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AliyunConfig")
            .field("api_key", &redacted(&self.api_key))
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Clone)]
pub struct VolcengineConfig {
    pub app_id: String,
    pub access_token: String,
    pub resource_id: String,
    pub endpoint: String,
}

impl VolcengineConfig {
    pub fn is_configured(&self) -> bool {
        !self.app_id.trim().is_empty() && !self.access_token.trim().is_empty()
    }
}

impl fmt::Debug for VolcengineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VolcengineConfig")
            .field("app_id", &self.app_id)
            .field("access_token", &redacted(&self.access_token))
            .field("resource_id", &self.resource_id)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// `<REDACTED>` for non-empty secrets, `""` kept as-is so empty stays visible.
pub(crate) fn redacted(secret: &str) -> &'static str {
    if secret.is_empty() { "" } else { "<REDACTED>" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_credentials() {
        let aliyun = AliyunConfig {
            api_key: "sk-secret".into(),
            model: "m".into(),
            base_url: ALIYUN_DEFAULT_BASE_URL.into(),
        };
        assert!(!format!("{aliyun:?}").contains("sk-secret"));
        let volc = VolcengineConfig {
            app_id: "a".into(),
            access_token: "tok-secret-xyz".into(),
            resource_id: "r".into(),
            endpoint: "e".into(),
        };
        assert!(!format!("{volc:?}").contains("tok-secret-xyz"));
    }
}
