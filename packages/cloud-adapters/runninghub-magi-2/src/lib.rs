#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

mod error;
mod parameters;
mod provider;
mod rh;

use alloc::{format, string::String, vec::Vec};
use alloc::string::ToString;
use bgx_adapter_v2_sdk::{guest, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use error::{Failure, Result};
use parameters::{operation, Operation, OPERATIONS, PLUGIN, MODEL};

const CONFIGURATION: &str = r#"{"type":"object","properties":{"endpointBaseUrl":{"type":"string","minLength":1},"credentialRef":{"type":"string","minLength":1}},"required":["endpointBaseUrl","credentialRef"],"additionalProperties":false}"#;
const OUTPUT: &str = r#"{"type":"object","additionalProperties":true}"#;
const RESUME: &str = r#"{"type":"object","additionalProperties":false,"required":["taskId"],"properties":{"taskId":{"type":"string","minLength":1},"modelId":{"type":"string"},"operationId":{"type":"string"}}}"#;

fn schema(id: &str, text: &str) -> Value {
    let value = text.replace("\r\n", "\n");
    let digest: String = Sha256::digest(value.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    json!({"id":id,"digest":digest,"schemaJson":value})
}

fn capability(operation: &Operation) -> Value {
    let configuration = schema("config", CONFIGURATION);
    let input = schema("input", &operation.input_schema().to_string());
    let output = schema("output", OUTPUT);
    let resume = schema("resume", RESUME);
    let slots: Vec<_> = operation
        .slots
        .iter()
        .map(|slot| {
            json!({"inputPointer":format!("/{}",slot.field),"role":slot.role,"mediaKind":slot.kind,
            "minCount":slot.minimum,"maxCount":slot.maximum})
        })
        .collect();
    json!({
        "schemaVersion":2,"localId":operation.id,"capabilityKey":"video.generate","transportSlot":"video","modelIds":[MODEL],
        "configurationSchema":{"id":"config","digest":configuration["digest"]},"schemas":[configuration,input,output,resume],
        "operations":[{"id":operation.id(),"version":operation.version(),"label":operation.label,"inputProfile":"operation-input-v1",
            "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
            "resumeSchema":{"id":"resume","digest":resume["digest"]},"uiSchema":{"controls":operation.controls()},"mediaSlots":slots,
            "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"best_effort","resumable":true,"remoteIdempotency":false}}]
    })
}

pub fn capabilities() -> Value {
    let contracts: Vec<_> = OPERATIONS.iter().map(capability).collect();
    json!({"schemaVersion":2,"pluginId":PLUGIN,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":contracts})
}

fn preflight(payload: &Value) -> Value {
    let rejected = |pointer: &str, message: &str| {
        json!({
            "kind":"operation_input_preflight","status":"rejected","requestDigest":payload["requestDigest"],
            "diagnostics":[{"code":format!("{PLUGIN}/invalid_input"),"fieldPointer":pointer,"message":message}]
        })
    };
    let Some(op) = operation(&payload["selection"]) else {
        return rejected("/inputMode", "MAGI-2 操作身份无效");
    };
    if payload["environment"]["ready"] != true {
        return rejected("", "当前运行配置未就绪。请绑定企业级-共享 RunningHub API Key。");
    }
    if let Err(error) = crate::rh::configuration(payload) {
        return rejected("/configuration", &error.message);
    }
    if let Err(error) = provider::validate_input(op, &payload["input"]) {
        return rejected("", &error.message);
    }
    json!({
        "kind":"operation_input_preflight",
        "status":"ready",
        "requestDigest":payload["requestDigest"],
        "material":{"operationId":op.id(),"durationSeconds":payload["input"]["durationSeconds"]}
    })
}

fn respond(request: &Invocation, invocation: &Value, host: &mut dyn Host) -> Result<Value> {
    let payload: Value = serde_json::from_str(&request.r#payload_json)
        .map_err(|_| Failure::invalid("调用参数不是 JSON"))?;
    match invocation["operation"].as_str() {
        Some("capabilities") => Ok(capabilities()),
        Some("probe") if payload["kind"] == "package_validation" => Ok(json!({
            "packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]
        })),
        Some("probe") if payload["kind"] == "operation_input_preflight" => Ok(preflight(&payload)),
        Some("probe") if payload["kind"] == "connectivity" => Err(Failure::new(
            "UNSUPPORTED_FEATURE",
            "不以计费生成冒充连通探测，请由用户手动测试",
        )),
        Some("submit") => {
            let op = operation(&payload).ok_or(Failure::invalid("MAGI-2 操作身份无效"))?;
            provider::submit(host, request.r#budget_ms, op, &payload)
        }
        Some("query") => provider::query(host, request.r#budget_ms, &payload),
        Some("cancel") => Ok(json!({"outcome":"not_supported"})),
        _ => Err(Failure::new("UNSUPPORTED_FEATURE", "此 MAGI-2 操作不可用")),
    }
}

pub struct RunningHubMagi2;

impl Adapter for RunningHubMagi2 {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let invocation = serde_json::to_value(&request).expect("typed invocation");
        match respond(&request, &invocation, host) {
            Ok(result) => {
                guest::completed_response(&request, &result).expect("MAGI-2 result response")
            }
            Err(error) => serde_json::from_value(json!({
                "protocolVersion":2,
                "operation":request.r#operation,
                "error":{
                    "code":error.code,
                    "message":error.message,
                    "retryable":false,
                    "vendorCode":error.vendor_code,
                    "vendorRequestId":null
                }
            }))
            .expect("MAGI-2 error response"),
        }
    }
}

bgx_adapter_v2_sdk::export_adapter!(RunningHubMagi2);

#[cfg(test)]
mod tests;
