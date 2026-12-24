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
    captured_headers: Mutex<Vec<(String, String)>>,
}

impl CloudHttpTransport for ScriptedTransport {
    fn get(
        &self,
        _: &str,
        headers: &[(&str, &str)],
        _: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        self.captured_headers.lock().unwrap().extend(
            headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        Ok(self.gets.lock().unwrap().pop_front().expect("get response"))
    }
    fn post_json(
        &self,
        _: &str,
        headers: &[(&str, &str)],
        _: &[u8],
        _: &CancelToken,
    ) -> Result<HttpResponse, AsrError> {
        self.captured_headers.lock().unwrap().extend(
            headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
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
        captured_headers: Mutex::new(Vec::new()),
    });
    let engine = AliyunAsrEngine::with_transport(
        AliyunConfig {
            api_key: "sk-test".into(),
            model: ALIYUN_DEFAULT_MODEL.into(),
            base_url: ALIYUN_DEFAULT_BASE_URL.into(),
        },
        transport.clone(),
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
    let hdrs = transport.captured_headers.lock().unwrap();
    assert!(
        hdrs.iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer sk-test"),
        "missing Bearer auth header: {hdrs:?}"
    );
}

#[test]
fn rejects_malicious_task_id_and_disallowed_base_url() {
    let bad_base = Arc::new(ScriptedTransport {
        gets: Mutex::new(VecDeque::new()),
        posts: Mutex::new(VecDeque::new()),
        uploads: Mutex::new(VecDeque::new()),
        captured_headers: Mutex::new(Vec::new()),
    });
    let e = AliyunAsrEngine::with_transport(
        AliyunConfig {
            api_key: "sk-test".into(),
            model: ALIYUN_DEFAULT_MODEL.into(),
            base_url: "https://evil.example.com".into(),
        },
        bad_base,
        Duration::ZERO,
    );
    assert!(e.transcribe(&req(CancelToken::new())).is_err());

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
    let bad_task = Arc::new(ScriptedTransport {
        gets: Mutex::new(VecDeque::from([HttpResponse {
            status: 200,
            body: serde_json::to_vec(&policy).unwrap(),
        }])),
        posts: Mutex::new(VecDeque::from([HttpResponse {
            status: 200,
            body: br#"{"output":{"task_id":"../admin"}}"#.to_vec(),
        }])),
        uploads: Mutex::new(VecDeque::from([HttpResponse {
            status: 200,
            body: Vec::new(),
        }])),
        captured_headers: Mutex::new(Vec::new()),
    });
    let e2 = AliyunAsrEngine::with_transport(
        AliyunConfig {
            api_key: "sk-test".into(),
            model: ALIYUN_DEFAULT_MODEL.into(),
            base_url: ALIYUN_DEFAULT_BASE_URL.into(),
        },
        bad_task,
        Duration::ZERO,
    );
    assert!(e2.transcribe(&req(CancelToken::new())).is_err());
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
