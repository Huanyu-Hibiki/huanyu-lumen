//! Volcengine Doubao Speech Flash Recognition adapter
//! (`POST /api/v3/auc/bigmodel/recognize/flash`).

use std::sync::Arc;

use lumen_ir::{TimeUs, WordSpan};
use serde::Deserialize;

use crate::audio::write_wav_16k_pcm16;
use crate::cloud_http::{
    CloudHttpTransport, SystemCurlTransport, base64_encode, normalize_cloud_segments,
    pseudo_request_id,
};
use crate::engine::{AsrEngine, AsrRequest, LanguageHint};
use crate::error::AsrError;
use crate::schema::{TranscriptDocument, TranscriptSegment, validate_transcript};

pub const VOLC_DEFAULT_ENDPOINT: &str =
    "https://openspeech.bytedance.com/api/v3/auc/bigmodel/recognize/flash";
pub const VOLC_DEFAULT_RESOURCE_ID: &str = "volc.bigasr.auc_turbo";

#[derive(Debug, Clone)]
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

pub struct VolcengineAsrEngine {
    cfg: VolcengineConfig,
    transport: Arc<dyn CloudHttpTransport>,
}

impl VolcengineAsrEngine {
    pub fn new(cfg: VolcengineConfig) -> Self {
        Self::with_transport(cfg, Arc::new(SystemCurlTransport))
    }

    pub fn with_transport(cfg: VolcengineConfig, transport: Arc<dyn CloudHttpTransport>) -> Self {
        Self { cfg, transport }
    }
}

#[derive(Deserialize)]
struct VolcResponse {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    result: Option<VolcResult>,
}

#[derive(Deserialize)]
struct VolcResult {
    #[serde(default)]
    text: String,
    #[serde(default)]
    utterances: Vec<VolcUtterance>,
}

#[derive(Deserialize)]
struct VolcUtterance {
    #[serde(default)]
    text: String,
    #[serde(default)]
    start_time: i64,
    #[serde(default)]
    end_time: i64,
    #[serde(default)]
    words: Vec<VolcWord>,
}

#[derive(Deserialize)]
struct VolcWord {
    #[serde(default)]
    text: String,
    #[serde(default)]
    start_time: i64,
    #[serde(default)]
    end_time: i64,
}

fn parse_volc_response(
    body: &[u8],
    model_label: &str,
    language: &str,
    max_us: TimeUs,
) -> Result<TranscriptDocument, AsrError> {
    let parsed: VolcResponse = serde_json::from_slice(body)?;
    match parsed.code {
        None | Some(20_000_000) => {}
        Some(20_000_003) => {
            return Ok(TranscriptDocument {
                engine: "volcengine".into(),
                model: model_label.into(),
                language: language.into(),
                segments: Vec::new(),
            });
        }
        Some(code) => {
            return Err(AsrError::Cloud {
                provider: "volcengine",
                detail: format!("code {code}: {}", parsed.message.unwrap_or_default()),
            });
        }
    }
    let Some(res) = parsed.result else {
        return Ok(TranscriptDocument {
            engine: "volcengine".into(),
            model: model_label.into(),
            language: language.into(),
            segments: Vec::new(),
        });
    };
    let raw_segments: Vec<TranscriptSegment> = if !res.utterances.is_empty() {
        res.utterances
            .into_iter()
            .map(|u| {
                let words = u
                    .words
                    .into_iter()
                    .filter(|w| !w.text.is_empty())
                    .map(|w| WordSpan {
                        word: w.text,
                        source: [
                            TimeUs(w.start_time.saturating_mul(1000)),
                            TimeUs(w.end_time.saturating_mul(1000)),
                        ],
                        confidence: 0.95,
                        corrected_from: None,
                    })
                    .collect();
                TranscriptSegment {
                    source: [
                        TimeUs(u.start_time.saturating_mul(1000)),
                        TimeUs(u.end_time.saturating_mul(1000)),
                    ],
                    text: u.text,
                    words,
                }
            })
            .collect()
    } else if !res.text.trim().is_empty() {
        vec![TranscriptSegment {
            source: [TimeUs(0), max_us],
            text: res.text,
            words: Vec::new(),
        }]
    } else {
        Vec::new()
    };

    let doc = TranscriptDocument {
        engine: "volcengine".into(),
        model: model_label.into(),
        language: language.into(),
        segments: normalize_cloud_segments(raw_segments, max_us),
    };
    validate_transcript(&doc, Some(max_us))?;
    Ok(doc)
}

impl AsrEngine for VolcengineAsrEngine {
    fn backend_id(&self) -> &'static str {
        "volcengine"
    }

    fn is_available(&self) -> bool {
        self.cfg.is_configured()
    }

    fn transcribe(&self, request: &AsrRequest) -> Result<TranscriptDocument, AsrError> {
        if !self.cfg.is_configured() {
            return Err(AsrError::Cloud {
                provider: "volcengine",
                detail: "App ID or Access Token is missing".into(),
            });
        }
        if request.cancel.is_cancelled() {
            return Err(AsrError::Cancelled);
        }
        let max_us = request.audio.duration_us();
        let wav = write_wav_16k_pcm16(&request.audio);
        let b64 = base64_encode(&wav);
        let payload = serde_json::json!({
            "user": { "uid": "huanyu-lumen" },
            "audio": { "format": "wav", "data": b64 },
            "request": {
                "model_name": "bigmodel",
                "enable_itn": true,
                "enable_punc": true,
            }
        });
        let req_id = pseudo_request_id();
        let resource_id = if self.cfg.resource_id.trim().is_empty() {
            VOLC_DEFAULT_RESOURCE_ID
        } else {
            self.cfg.resource_id.trim()
        };
        let endpoint = if self.cfg.endpoint.trim().is_empty() {
            VOLC_DEFAULT_ENDPOINT
        } else {
            self.cfg.endpoint.trim()
        };
        let headers = [
            ("Content-Type", "application/json"),
            ("X-Api-App-Key", self.cfg.app_id.trim()),
            ("X-Api-Access-Key", self.cfg.access_token.trim()),
            ("X-Api-Resource-Id", resource_id),
            ("X-Api-Request-Id", req_id.as_str()),
            ("X-Api-Sequence", "-1"),
        ];
        let body = serde_json::to_vec(&payload)?;
        let resp = self
            .transport
            .post_json(endpoint, &headers, &body, &request.cancel)?;
        if !(200..300).contains(&resp.status) {
            let text = String::from_utf8_lossy(&resp.body);
            return Err(AsrError::Cloud {
                provider: "volcengine",
                detail: format!("HTTP {}: {}", resp.status, text.trim()),
            });
        }
        let lang = match &request.language {
            LanguageHint::Auto => "zh+en",
            LanguageHint::Code(c) => c.as_str(),
        };
        parse_volc_response(&resp.body, resource_id, lang, max_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Pcm16k;
    use crate::cloud_http::{HttpResponse, MultipartField};
    use crate::models::CancelToken;
    use std::sync::Mutex;

    struct FakeTransport {
        resp: HttpResponse,
        last_headers: Mutex<Vec<(String, String)>>,
    }

    impl CloudHttpTransport for FakeTransport {
        fn get(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &CancelToken,
        ) -> Result<HttpResponse, AsrError> {
            unreachable!()
        }

        fn post_json(
            &self,
            _: &str,
            headers: &[(&str, &str)],
            _: &[u8],
            _: &CancelToken,
        ) -> Result<HttpResponse, AsrError> {
            *self.last_headers.lock().unwrap() = headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            Ok(self.resp.clone())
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
            unreachable!()
        }
    }

    fn sample_req(cancel: CancelToken) -> AsrRequest {
        AsrRequest {
            audio: Pcm16k {
                samples: vec![0.1; 48_000], // 3s
            },
            model_id: "volc.bigasr.auc_turbo".into(),
            model_path: None,
            language: LanguageHint::Auto,
            prompt: None,
            cancel,
        }
    }

    #[test]
    fn parses_bilingual_words_and_sends_auth_headers() {
        let body = serde_json::json!({
            "code": 20000000,
            "message": "success",
            "result": {
                "text": "你好 Lumen",
                "utterances": [{
                    "text": "你好 Lumen",
                    "start_time": 120,
                    "end_time": 1500,
                    "words": [
                        { "text": "你好", "start_time": 120, "end_time": 600 },
                        { "text": "Lumen", "start_time": 620, "end_time": 1500 }
                    ]
                }]
            }
        });
        let fake = Arc::new(FakeTransport {
            resp: HttpResponse {
                status: 200,
                body: serde_json::to_vec(&body).unwrap(),
            },
            last_headers: Mutex::new(Vec::new()),
        });
        let engine = VolcengineAsrEngine::with_transport(
            VolcengineConfig {
                app_id: "app-123".into(),
                access_token: "tok-456".into(),
                resource_id: VOLC_DEFAULT_RESOURCE_ID.into(),
                endpoint: VOLC_DEFAULT_ENDPOINT.into(),
            },
            fake.clone(),
        );
        let doc = engine.transcribe(&sample_req(CancelToken::new())).unwrap();
        assert_eq!(doc.engine, "volcengine");
        assert_eq!(doc.segments.len(), 1);
        assert_eq!(doc.segments[0].words.len(), 2);
        assert_eq!(
            doc.segments[0].words[0].source,
            [TimeUs(120_000), TimeUs(600_000)]
        );
        let hdrs = fake.last_headers.lock().unwrap();
        assert!(
            hdrs.iter()
                .any(|(k, v)| k == "X-Api-App-Key" && v == "app-123")
        );
        assert!(
            hdrs.iter()
                .any(|(k, v)| k == "X-Api-Access-Key" && v == "tok-456")
        );
    }

    #[test]
    fn handles_silence_http_error_and_cancellation() {
        let silent = VolcengineAsrEngine::with_transport(
            VolcengineConfig {
                app_id: "a".into(),
                access_token: "t".into(),
                resource_id: VOLC_DEFAULT_RESOURCE_ID.into(),
                endpoint: VOLC_DEFAULT_ENDPOINT.into(),
            },
            Arc::new(FakeTransport {
                resp: HttpResponse {
                    status: 200,
                    body: br#"{"code":20000003,"message":"silent"}"#.to_vec(),
                },
                last_headers: Mutex::new(Vec::new()),
            }),
        );
        let doc = silent.transcribe(&sample_req(CancelToken::new())).unwrap();
        assert!(doc.segments.is_empty());

        let unauth = VolcengineAsrEngine::with_transport(
            VolcengineConfig {
                app_id: "a".into(),
                access_token: "bad".into(),
                resource_id: VOLC_DEFAULT_RESOURCE_ID.into(),
                endpoint: VOLC_DEFAULT_ENDPOINT.into(),
            },
            Arc::new(FakeTransport {
                resp: HttpResponse {
                    status: 401,
                    body: b"unauthorized".to_vec(),
                },
                last_headers: Mutex::new(Vec::new()),
            }),
        );
        assert!(unauth.transcribe(&sample_req(CancelToken::new())).is_err());

        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(matches!(
            silent.transcribe(&sample_req(cancel)),
            Err(AsrError::Cancelled)
        ));
    }
}
