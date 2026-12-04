#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{string::String, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

use crate::map::openspeech_body;

const ENDPOINT: &str = "https://openspeech.bytedance.com/api/v3/tts/create";
const CREDENTIAL: &str = "seed-audio-10-key";

fn fail(request: &Invocation, code: &str, message: &str) -> Response {
    serde_json::from_value(json!({
        "protocolVersion": 2,
        "operation": request.r#operation,
        "error": {"code": code, "message": message, "retryable": false, "vendorCode": null, "vendorRequestId": null}
    }))
    .expect("closed public error")
}

fn capabilities() -> Value {
    serde_json::from_str(include_str!("capabilities.json")).expect("speech capabilities")
}

pub struct SeedAudio10;

impl Adapter for SeedAudio10 {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("closed operation");
        let name = operation.as_str().unwrap_or("");
        if name == "capabilities" {
            return guest::completed_response(&request, &capabilities()).expect("capabilities");
        }
        if name == "probe" {
            let probe = json!({"packageValid": true, "connection": "not_checked", "authentication": "not_checked", "resources": "not_checked", "issues": []});
            return guest::completed_response(&request, &probe).expect("probe");
        }
        if name != "submit" {
            return fail(&request, "UNSUPPORTED_FEATURE", "这个包只提供语音合成和音色管理");
        }
        let payload: Value = match serde_json::from_str(&request.r#payload_json) {
            Ok(value) => value,
            Err(_) => return fail(&request, "INVALID_INPUT", "提交内容不符合公开语音合同"),
        };
        let op = payload["operationId"].as_str().unwrap_or("");
        if op != "std/speech.synthesize" {
            return fail(&request, "UNSUPPORTED_FEATURE", "1.0 包当前提交入口是语音合成");
        }
        let body = match openspeech_body(&payload["input"]) {
            Ok(value) => value,
            Err(message) => return fail(&request, "INVALID_INPUT", message),
        };
        let response = match host::call::<_, Value>(
            host,
            "host-http.execute",
            &json!({
                "plan": {
                    "method": "POST",
                    "url": ENDPOINT,
                    "headers": [
                        {"name": "Content-Type", "value": "application/json"},
                        {"name": "X-Api-Request-Id", "value": request.r#request_id}
                    ],
                    "generatedHeaders": [{"name": "X-Api-Key", "kind": "custom-header", "targetField": "X-Api-Key"}],
                    "body": body,
                    "sink": {"kind": "buffer", "maxBytes": 33554432},
                    "timeoutMs": 180000
                },
                "credential": CREDENTIAL
            }),
        ) {
            Ok(value) => value,
            Err(_) => return fail(&request, "UPSTREAM_ERROR", "语音服务请求失败"),
        };
        if response["status"].as_u64() != Some(200) {
            return fail(&request, "UPSTREAM_ERROR", "语音服务没有返回成功结果");
        }
        let bytes = match buffered_bytes(&response["payload"]) {
            Some(bytes) => bytes,
            None => return fail(&request, "UPSTREAM_ERROR", "语音服务响应无法读取"),
        };
        let parsed: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => return fail(&request, "UPSTREAM_ERROR", "语音服务响应不是 JSON"),
        };
        if parsed["code"].as_i64().unwrap_or(0) != 0 {
            return fail(&request, "UPSTREAM_ERROR", "语音服务拒绝了这次合成");
        }
        let audio = match parsed["audio"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(encoded) => match STANDARD.decode(encoded) {
                Ok(audio) => audio,
                Err(_) => return fail(&request, "UPSTREAM_ERROR", "语音结果无法解码"),
            },
            None => return fail(&request, "UPSTREAM_ERROR", "语音结果没有音频内容"),
        };
        let handle = match host::call::<_, String>(host, "host-media.create", &json!({"kind": "audio", "mimeHint": "audio/wav"})) {
            Ok(handle) => handle,
            Err(_) => return fail(&request, "RESOURCE_UNAVAILABLE", "无法保存语音结果"),
        };
        if host.write_media(&handle, &audio).is_err() || host::call::<_, Value>(host, "host-media.finish", &json!({"handle": handle})).is_err() {
            return fail(&request, "RESOURCE_UNAVAILABLE", "无法保存语音结果");
        }
        let info = match host::call::<_, Value>(host, "host-media.info", &json!({"handle": handle})) {
            Ok(info) => info,
            Err(_) => return fail(&request, "RESOURCE_UNAVAILABLE", "无法读取已保存的语音结果"),
        };
        let done = json!({
            "kind": "completed",
            "status": "succeeded",
            "outputs": [{"kind": "media", "role": "audio", "media": {
                "id": info["id"], "kind": "audio", "handle": handle, "mime": info["mime"],
                "fileName": info["fileName"], "byteLength": info["byteLength"]
            }}],
            "data": {"schemaVersion": 1},
            "usage": usage_from_duration(parsed.get("original_duration"))
        });
        guest::completed_response(&request, &done).expect("completed")
    }
}

fn buffered_bytes(payload: &Value) -> Option<Vec<u8>> {
    payload["bytes"].as_array()?.iter().map(|item| item.as_u64().map(|n| n as u8)).collect()
}

fn usage_from_duration(value: Option<&Value>) -> Value {
    let Some(seconds) = value.and_then(|item| item.as_f64()).filter(|n| *n >= 0.0) else {
        return Value::Null;
    };
    json!({"measurements": [{"metric": "duration", "unit": "seconds", "amount": format!("{seconds}"), "source": "reported"}]})
}

bgx_adapter_v2_sdk::export_adapter!(SeedAudio10);
