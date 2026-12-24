//! Aliyun Bailian DashScope ASR adapter (`paraformer-v2` / temporary OSS upload + async poll).

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::write_wav_16k_pcm16;
use crate::cloud_aliyun_parse::{
    PolicyEnvelope, SubmitEnvelope, TaskEnvelope, parse_dashscope_result,
};
use crate::cloud_http::{CloudHttpTransport, MultipartField, SystemCurlTransport};
use crate::engine::{AsrEngine, AsrRequest, LanguageHint};
use crate::error::AsrError;
use crate::schema::TranscriptDocument;

pub use crate::cloud_config::{ALIYUN_DEFAULT_BASE_URL, ALIYUN_DEFAULT_MODEL, AliyunConfig};
use crate::cloud_url::{cloud_error, validate_aliyun_base_url, validate_cloud_url};

pub struct AliyunAsrEngine {
    cfg: AliyunConfig,
    transport: Arc<dyn CloudHttpTransport>,
    poll_interval: Duration,
}

impl AliyunAsrEngine {
    pub fn new(cfg: AliyunConfig) -> Self {
        Self::with_transport(cfg, Arc::new(SystemCurlTransport), Duration::from_secs(1))
    }

    pub fn with_transport(
        cfg: AliyunConfig,
        transport: Arc<dyn CloudHttpTransport>,
        poll_interval: Duration,
    ) -> Self {
        Self {
            cfg,
            transport,
            poll_interval,
        }
    }
}

fn check_http(status: u16, body: &[u8], secret: &str) -> Result<(), AsrError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    Err(cloud_error("aliyun", status, body, &[secret]))
}

impl AsrEngine for AliyunAsrEngine {
    fn backend_id(&self) -> &'static str {
        "aliyun"
    }

    fn is_available(&self) -> bool {
        self.cfg.is_configured()
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        if !self.cfg.is_configured() {
            return Err(AsrError::Cloud {
                provider: "aliyun",
                detail: "DashScope API Key is missing".into(),
            });
        }
        let max_us = request.audio.duration_us();
        let base_url = if self.cfg.base_url.trim().is_empty() {
            ALIYUN_DEFAULT_BASE_URL
        } else {
            self.cfg.base_url.trim().trim_end_matches('/')
        };
        // The key is only ever sent to an allowlisted DashScope host (or loopback in tests).
        validate_aliyun_base_url(base_url)?;
        let model = if self.cfg.model.trim().is_empty() {
            ALIYUN_DEFAULT_MODEL
        } else {
            self.cfg.model.trim()
        };
        let secret = self.cfg.api_key.trim();
        let auth = format!("Bearer {secret}");
        let wav = write_wav_16k_pcm16(&request.audio);

        let policy_url = format!("{base_url}/api/v1/uploads?action=getPolicy&model={model}");
        let policy_resp = self.transport.get(
            &policy_url,
            &[("Authorization", auth.as_str())],
            &request.cancel,
        )?;
        check_http(policy_resp.status, &policy_resp.body, secret)?;
        let policy: PolicyEnvelope = serde_json::from_slice(&policy_resp.body)?;
        let key = format!(
            "{}/lumen-audio.wav",
            policy.data.upload_dir.trim_end_matches('/')
        );

        let mut fields = vec![
            MultipartField {
                name: "OSSAccessKeyId".into(),
                value: policy.data.oss_access_key_id,
            },
            MultipartField {
                name: "Signature".into(),
                value: policy.data.signature,
            },
            MultipartField {
                name: "policy".into(),
                value: policy.data.policy,
            },
            MultipartField {
                name: "key".into(),
                value: key.clone(),
            },
            MultipartField {
                name: "success_action_status".into(),
                value: "200".into(),
            },
        ];
        if !policy.data.x_oss_object_acl.is_empty() {
            fields.push(MultipartField {
                name: "x-oss-object-acl".into(),
                value: policy.data.x_oss_object_acl,
            });
        }
        if !policy.data.x_oss_forbid_overwrite.is_empty() {
            fields.push(MultipartField {
                name: "x-oss-forbid-overwrite".into(),
                value: policy.data.x_oss_forbid_overwrite,
            });
        }
        validate_cloud_url(&policy.data.upload_host)?;
        let upload_resp = self.transport.post_multipart(
            &policy.data.upload_host,
            &fields,
            "file",
            "lumen-audio.wav",
            &wav,
            &request.cancel,
        )?;
        check_http(upload_resp.status, &upload_resp.body, secret)?;

        let oss_url = format!("oss://{key}");
        let language_hints = match &request.language {
            LanguageHint::Auto => vec!["zh", "en"],
            LanguageHint::Code(c) => vec![c.as_str()],
        };
        let submit_body = serde_json::to_vec(&serde_json::json!({
            "model": model,
            "input": { "file_urls": [oss_url] },
            "parameters": { "language_hints": language_hints },
        }))?;
        let submit_url = format!("{base_url}/api/v1/services/audio/asr/transcription");
        let submit_resp = self.transport.post_json(
            &submit_url,
            &[
                ("Authorization", auth.as_str()),
                ("Content-Type", "application/json"),
                ("X-DashScope-Async", "enable"),
                ("X-DashScope-OssResourceResolve", "enable"),
            ],
            &submit_body,
            &request.cancel,
        )?;
        check_http(submit_resp.status, &submit_resp.body, secret)?;
        let submit: SubmitEnvelope = serde_json::from_slice(&submit_resp.body)?;
        let task_id = submit.output.task_id.trim();
        if task_id.is_empty()
            || !task_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(AsrError::Cloud {
                provider: "aliyun",
                detail: "invalid task_id returned by DashScope".into(),
            });
        }
        let task_url = format!("{base_url}/api/v1/tasks/{task_id}");

        let started = Instant::now();
        let transcription_url = loop {
            if request.cancel.is_cancelled() {
                return Err(AsrError::Cancelled);
            }
            // Long recordings take long to transcribe: allow at least the audio's own duration.
            if started.elapsed()
                > Duration::from_secs(180).max(Duration::from_micros(max_us.0.max(0) as u64))
            {
                return Err(AsrError::Cloud {
                    provider: "aliyun",
                    detail: "async transcription task timed out".into(),
                });
            }
            let poll_resp = self.transport.get(
                &task_url,
                &[("Authorization", auth.as_str())],
                &request.cancel,
            )?;
            check_http(poll_resp.status, &poll_resp.body, secret)?;
            let task: TaskEnvelope = serde_json::from_slice(&poll_resp.body)?;
            match task.output.task_status.as_str() {
                "SUCCEEDED" => {
                    break task
                        .output
                        .results
                        .into_iter()
                        .find_map(|r| r.transcription_url)
                        .ok_or_else(|| AsrError::Cloud {
                            provider: "aliyun",
                            detail: "SUCCEEDED task missing transcription_url".into(),
                        })?;
                }
                "FAILED" | "CANCELED" | "CANCELLED" => {
                    return Err(AsrError::Cloud {
                        provider: "aliyun",
                        detail: task.output.message.unwrap_or(task.output.task_status),
                    });
                }
                _ => {
                    if !self.poll_interval.is_zero() {
                        std::thread::sleep(self.poll_interval);
                    }
                }
            }
        };

        validate_cloud_url(&transcription_url)?;
        let res_resp = self
            .transport
            .get(&transcription_url, &[], &request.cancel)?;
        check_http(res_resp.status, &res_resp.body, secret)?;
        let lang = match &request.language {
            LanguageHint::Auto => "zh+en",
            LanguageHint::Code(c) => c.as_str(),
        };
        parse_dashscope_result(&res_resp.body, model, lang, max_us)
    }
}

#[cfg(test)]
#[path = "cloud_aliyun_tests.rs"]
mod tests;
