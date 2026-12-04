#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::string::String;
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

use crate::map::ark_body;

const ENDPOINT: &str = "https://ark.cn-beijing.volces.com/api/v3/contents/generations";
const CREDENTIAL: &str = "seed-audio-15-key";

fn fail(request: &Invocation, code: &str, message: &str) -> Response {
    serde_json::from_value(json!({
        "protocolVersion": 2,
        "operation": request.r#operation,
        "error": {"code": code, "message": message, "retryable": false, "vendorCode": null, "vendorRequestId": null}
    }))
    .expect("closed public error")
}

pub struct SeedAudio15;

impl Adapter for SeedAudio15 {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("closed operation");
        if operation.as_str() == Some("capabilities") {
            let caps = serde_json::from_str::<Value>(include_str!("capabilities.json")).expect("capabilities");
            return guest::completed_response(&request, &caps).expect("capabilities");
        }
        if operation.as_str() != Some("submit") {
            return fail(&request, "UNSUPPORTED_FEATURE", "这个包只提交 Seed Audio 1.5 任务");
        }
        let payload: Value = match serde_json::from_str(&request.r#payload_json) {
            Ok(value) => value,
            Err(_) => return fail(&request, "INVALID_INPUT", "提交内容不符合公开语音合同"),
        };
        let body = match ark_body(payload["operationId"].as_str().unwrap_or(""), &payload["input"]) {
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
                    "headers": [{"name": "Content-Type", "value": "application/json"}],
                    "generatedHeaders": [{"name": "Authorization", "kind": "bearer", "targetField": "Authorization"}],
                    "body": body,
                    "sink": {"kind": "buffer", "maxBytes": 8388608},
                    "timeoutMs": 900000
                },
                "credential": CREDENTIAL
            }),
        ) {
            Ok(value) => value,
            Err(_) => return fail(&request, "UPSTREAM_ERROR", "方舟请求失败"),
        };
        if response["status"].as_u64() != Some(200) {
            return fail(&request, "UPSTREAM_ERROR", "方舟没有返回成功结果");
        }
        guest::completed_response(&request, &json!({
            "kind": "completed",
            "status": "succeeded",
            "outputs": [],
            "data": {"schemaVersion": 1, "upstream": response}
        }))
        .expect("completed")
    }
}

bgx_adapter_v2_sdk::export_adapter!(SeedAudio15);
