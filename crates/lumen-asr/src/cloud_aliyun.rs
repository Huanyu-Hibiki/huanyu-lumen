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

pub const ALIYUN_DEFAULT_BASE_URL: &str = "https://dashscope.aliyuncs.com";
pub const ALIYUN_DEFAULT_MODEL: &str = "paraformer-v2";

#[derive(Debug, Clone)]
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

fn check_http(provider: &'static str, status: u16, body: &[u8]) -> Result<(), AsrError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let detail = format!("HTTP {status}: {}", String::from_utf8_lossy(body).trim());
    Err(AsrError::Cloud { provider, detail })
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
        let model = if self.cfg.model.trim().is_empty() {
            ALIYUN_DEFAULT_MODEL
        } else {
            self.cfg.model.trim()
        };
        let auth = format!("Bearer {}", self.cfg.api_key.trim());
        let wav = write_wav_16k_pcm16(&request.audio);

        let policy_url = format!("{base_url}/api/v1/uploads?action=getPolicy&model={model}");
        let policy_resp = self.transport.get(
            &policy_url,
            &[("Authorization", auth.as_str())],
            &request.cancel,
        )?;
        check_http("aliyun", policy_resp.status, &policy_resp.body)?;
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
        let upload_resp = self.transport.post_multipart(
            &policy.data.upload_host,
            &fields,
            "file",
            "lumen-audio.wav",
            &wav,
            &request.cancel,
        )?;
        check_http("aliyun", upload_resp.status, &upload_resp.body)?;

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
        check_http("aliyun", submit_resp.status, &submit_resp.body)?;
        let submit: SubmitEnvelope = serde_json::from_slice(&submit_resp.body)?;
        let task_url = format!("{base_url}/api/v1/tasks/{}", submit.output.task_id);

        let started = Instant::now();
        let transcription_url = loop {
            if request.cancel.is_cancelled() {
                return Err(AsrError::Cancelled);
            }
            if started.elapsed() > Duration::from_secs(180) {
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
            check_http("aliyun", poll_resp.status, &poll_resp.body)?;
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

        let res_resp = self
            .transport
            .get(&transcription_url, &[], &request.cancel)?;
        check_http("aliyun", res_resp.status, &res_resp.body)?;
        let lang = match &request.language {
            LanguageHint::Auto => "zh+en",
            LanguageHint::Code(c) => c.as_str(),
        };
        parse_dashscope_result(&res_resp.body, model, lang, max_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Pcm16k;
    use crate::cloud_http::HttpResponse;
    use crate::models::CancelToken;
    use lumen_ir::TimeUs;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct ScriptedTransport {
        gets: Mutex<VecDeque<HttpResponse>>,
        posts: Mutex<VecDeque<HttpResponse>>,
        uploads: Mutex<VecDeque<HttpResponse>>,
    }

    impl CloudHttpTransport for ScriptedTransport {
        fn get(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &CancelToken,
        ) -> Result<HttpResponse, AsrError> {
            Ok(self.gets.lock().unwrap().pop_front().expect("get response"))
        }
        fn post_json(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &[u8],
            _: &CancelToken,
        ) -> Result<HttpResponse, AsrError> {
            Ok(self
                .posts
                .lock()
                .unwrap()
                .pop_front()
                .expect("post response"))
        }
        fn post_multipart(
            &self,
            _: &str,
            _: &[MultipartField],
            _: &str,
            _: &str,
            _: &[u8],
            _: &CancelToken,
        ) -> Result<HttpResponse, AsrError> {
            Ok(self
                .uploads
                .lock()
                .unwrap()
                .pop_front()
                .expect("upload response"))
        }
    }

    fn req(cancel: CancelToken) -> AsrRequest {
        AsrRequest {
            audio: Pcm16k {
                samples: vec![0.05; 48_000],
            },
            model_id: ALIYUN_DEFAULT_MODEL.into(),
            model_path: None,
            language: LanguageHint::Auto,
            prompt: None,
            cancel,
        }
    }

    #[test]
    fn executes_policy_upload_submit_poll_and_parses_words() {
        let policy = serde_json::json!({
            "data": {
                "upload_host": "https://oss.example.com",
                "upload_dir": "prod/paraformer-v2/abc",
                "oss_access_key_id": "id",
                "policy": "pol",
                "signature": "sig",
                "x_oss_object_acl": "private",
                "x_oss_forbid_overwrite": "true"
            }
        });
        let result_json = serde_json::json!({
            "transcripts": [{
                "text": "你好世界。",
                "sentences": [{
                    "begin_time": 100,
                    "end_time": 1800,
                    "text": "你好世界。",
                    "words": [
                        { "text": "你好", "punctuation": "", "begin_time": 100, "end_time": 800 },
                        { "text": "世界", "punctuation": "。", "begin_time": 820, "end_time": 1800 }
                    ]
                }]
            }]
        });
        let transport = Arc::new(ScriptedTransport {
            gets: Mutex::new(VecDeque::from([
                HttpResponse { status: 200, body: serde_json::to_vec(&policy).unwrap() },
                HttpResponse { status: 200, body: br#"{"output":{"task_status":"PENDING"}}"#.to_vec() },
                HttpResponse { status: 200, body: br#"{"output":{"task_status":"SUCCEEDED","results":[{"transcription_url":"https://signed.example.com/res.json"}]}}"#.to_vec() },
                HttpResponse { status: 200, body: serde_json::to_vec(&result_json).unwrap() },
            ])),
            posts: Mutex::new(VecDeque::from([HttpResponse { status: 200, body: br#"{"output":{"task_id":"task-1"}}"#.to_vec() }])),
            uploads: Mutex::new(VecDeque::from([HttpResponse { status: 200, body: Vec::new() }])),
        });
        let engine = AliyunAsrEngine::with_transport(
            AliyunConfig {
                api_key: "sk-test".into(),
                model: ALIYUN_DEFAULT_MODEL.into(),
                base_url: ALIYUN_DEFAULT_BASE_URL.into(),
            },
            transport,
            Duration::ZERO,
        );
        let doc = engine.transcribe(&req(CancelToken::new())).unwrap();
        assert_eq!(doc.engine, "aliyun");
        assert_eq!(doc.segments.len(), 1);
        assert_eq!(doc.segments[0].words[1].word, "世界。");
        assert_eq!(
            doc.segments[0].words[1].source,
            [TimeUs(820_000), TimeUs(1_800_000)]
        );
    }

    #[test]
    fn reports_missing_key() {
        let missing = AliyunAsrEngine::new(AliyunConfig {
            api_key: "".into(),
            model: ALIYUN_DEFAULT_MODEL.into(),
            base_url: ALIYUN_DEFAULT_BASE_URL.into(),
        });
        assert!(!missing.is_available());
        assert!(missing.transcribe(&req(CancelToken::new())).is_err());
    }
}
