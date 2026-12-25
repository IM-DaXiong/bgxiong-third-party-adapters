#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{format, vec::Vec};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

const BASE: &str = "/client/ai-service/v1/media";
const ORIGIN_PROD: &str = "https://www.bgxiong.com";
const CREDENTIAL_REF: &str = "bgx-media-relay-grant";
const OP_IMAGE: &str = "local.bgx.media-relay/image.generate";
const OP_VIDEO: &str = "local.bgx.media-relay/video.generate";

fn valid_task_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn http(
    host: &mut dyn Host,
    config: &Value,
    method: &str,
    suffix: &str,
    input: Option<&Value>,
    max_bytes: u64,
) -> Result<(u64, Value), &'static str> {
    let origin = config["endpointBaseUrl"]
        .as_str()
        .ok_or("INVALID_CONFIGURATION")?;
    if origin != ORIGIN_PROD {
        return Err("PERMISSION_DENIED");
    }
    if config["credentialRef"] != CREDENTIAL_REF {
        return Err("INVALID_CONFIGURATION");
    }
    let (body, mut headers) = if let Some(input) = input {
        let request_id = config["submission"]["clientRequestId"]
            .as_str()
            .filter(|id| {
                !id.is_empty() && id.len() <= 256 && id.bytes().all(|b| b.is_ascii_graphic())
            })
            .ok_or("INVALID_INPUT")?;
        let bytes = serde_json::to_vec(input).map_err(|_| "INVALID_INPUT")?;
        (
            json!({"kind":"bytes","bytes":bytes}),
            json!([
                {"name":"Content-Type","value":"application/json"},
                {"name":"Idempotency-Key","value":request_id}
            ]),
        )
    } else {
        (json!({"kind":"none"}), json!([]))
    };
    if config["contractVersion"] == 2 {
        headers
            .as_array_mut()
            .ok_or("INVALID_INPUT")?
            .push(json!({"name":"X-Relay-Contract","value":"2"}));
    } else if config.get("contractVersion").is_some() {
        return Err("INVALID_CONFIGURATION");
    }
    let response: Value = host::call(
        host,
        "host-http.execute",
        &json!({
            "plan":{
                "method":method,
                "url":format!("{origin}{BASE}{suffix}"),
                "headers":headers,
                "generatedHeaders":[{"name":"Authorization","kind":"bearer","targetField":"Authorization"}],
                "body":body,
                "sink":{"kind":"buffer","maxBytes":max_bytes},
                "timeoutMs":120000
            },
            "credential":CREDENTIAL_REF
        }),
    )
    .map_err(|_| "ACCEPTANCE_UNKNOWN")?;
    let status = response["status"].as_u64().ok_or("INVALID_RESPONSE")?;
    let bytes: Vec<u8> = serde_json::from_value(response["payload"]["bytes"].clone())
        .map_err(|_| "INVALID_RESPONSE")?;
    if bytes.is_empty() {
        return Ok((status, Value::Null));
    }
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| "INVALID_RESPONSE")?;
    Ok((status, body))
}

// Only a trusted 402 carrying the credit code may open the recharge flow.
// Queue rejections confirm non-acceptance and are never replayed in the guest.
fn submit_error(status: u64, body: &Value) -> &'static str {
    if status == 429 && matches!(body["code"].as_str(), Some("BUDGET_EXCEEDED" | "QUOTA_EXCEEDED")) {
        match body["reasonCode"].as_str() {
            Some("RELAY_USER_BUDGET") => return "RELAY_USER_BUDGET",
            Some("RELAY_POOL_BUDGET") => return "RELAY_POOL_BUDGET",
            Some("RELAY_MODEL_BUDGET") => return "RELAY_MODEL_BUDGET",
            Some("RELAY_PLATFORM_BUDGET") => return "RELAY_PLATFORM_BUDGET",
            _ => {}
        }
    }
    match (status, body["code"].as_str()) {
        (402, Some("INSUFFICIENT_CREDIT")) => "INSUFFICIENT_CREDIT",
        (402, _) => "INVALID_RESPONSE",
        (429, Some("QUEUE_FULL")) => "QUEUE_FULL",
        (429, Some("USER_QUEUE_FULL")) => "USER_QUEUE_FULL",
        (429, Some("QUOTA_EXCEEDED")) => "QUOTA_EXCEEDED",
        (503, Some("RELAY_MAINTENANCE")) => "RELAY_MAINTENANCE",
        (429, Some("BUDGET_EXCEEDED")) => "BUDGET_EXCEEDED",
        (429, Some("SINGLE_LIMIT_EXCEEDED")) => "SINGLE_LIMIT_EXCEEDED",
        (503, Some("QUEUE_PAUSED")) => "QUEUE_PAUSED",
        (503, Some("QUEUE_NOT_CONFIGURED")) => "QUEUE_NOT_CONFIGURED",
        (409, Some("POLICY_CHANGED")) => "POLICY_CHANGED",
        _ => map_http_err(status),
    }
}

fn map_http_err(status: u64) -> &'static str {
    match status {
        401 | 403 => "AUTH_REQUIRED",
        402 => "INVALID_RESPONSE",
        404 => "NOT_FOUND",
        409 => "REQUEST_CONFLICT",
        410 => "EXPIRED",
        422 => "INVALID_INPUT",
        429 => "RATE_LIMITED",
        _ => "SERVICE_UNAVAILABLE",
    }
}

fn probe_model_catalog(
    host: &mut dyn Host,
    config: &Value,
    payload: &Value,
) -> Result<Value, &'static str> {
    let path = match payload["operationId"].as_str() {
        Some(OP_IMAGE) => "/models?modality=image",
        Some(OP_VIDEO) => "/models?modality=video",
        _ => return Err("INVALID_INPUT"),
    };
    let (status, body) = http(host, config, "GET", path, None, 262144)?;
    if !(200..300).contains(&status) {
        return Err(map_http_err(status));
    }
    let catalog_revision = body["catalogRevision"].as_str().ok_or("INVALID_RESPONSE")?;
    let expires_at = body["expiresAt"].as_str().ok_or("INVALID_RESPONSE")?;
    let models = body["models"].as_array().ok_or("INVALID_RESPONSE")?;
    let mut out = Vec::new();
    for m in models {
        let expected = if payload["operationId"] == OP_IMAGE {
            "image"
        } else {
            "video"
        };
        if m["modality"] != expected {
            continue;
        }
        let id = m["id"].as_str().ok_or("INVALID_RESPONSE")?;
        out.push(json!({
            "id": id,
            "revision": m["entryRevision"].as_str().filter(|s| !s.is_empty()).ok_or("INVALID_RESPONSE")?,
            "order": m["order"].as_i64().ok_or("INVALID_RESPONSE")?,
            "displayName": m.get("displayName").cloned().unwrap_or(json!(id)),
            "parameters": {"/parameters":m.get("parameters").cloned().unwrap_or(json!({}))}
        }));
    }
    Ok(json!({
        "kind": "model_catalog",
        "sourceRevision": catalog_revision,
        "sourceExpiresAt": expires_at,
        "models": out
    }))
}

fn submit_media(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
) -> Result<Value, &'static str> {
    let op_id = payload["operationId"].as_str().ok_or("INVALID_INPUT")?;
    let (modality, operation) = if op_id == OP_IMAGE {
        ("image", "image.generate")
    } else if op_id == OP_VIDEO {
        ("video", "video.generate")
    } else {
        return Err("INVALID_INPUT");
    };
    if payload["operationVersion"] != 1 {
        return Err("INVALID_INPUT");
    }
    let model_id = payload["modelId"].as_str().ok_or("INVALID_INPUT")?;
    let config = &payload["configuration"];
    let submitted = &config["submission"];
    if submitted["modelId"] != model_id || submitted["clientRequestId"] != request.r#request_id {
        return Err("INVALID_INPUT");
    }
    let quote_id = submitted["quoteId"].as_str().ok_or("INVALID_INPUT")?;
    let input = payload.get("input").cloned().unwrap_or(json!({}));
    let refs = submitted
        .get("referenceAssetIds")
        .cloned()
        .unwrap_or(json!([]));
    let v2 = config["contractVersion"] == 2;
    let body = if v2 {
        let digest = submitted["requestDigest"]
            .as_str()
            .filter(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .ok_or("INVALID_INPUT")?;
        let variant = match (modality, refs.as_array().ok_or("INVALID_INPUT")?.len()) {
            ("image", 0) => "text-to-image",
            ("image", 1..=10) => "image-to-image",
            ("video", 0..=50) => "standard",
            _ => return Err("INVALID_INPUT"),
        };
        if !quote_id.starts_with("q2_")
            || !input["parameters"].is_object()
            || !input["prompt"].is_string()
        {
            return Err("INVALID_INPUT");
        }
        json!({"contractVersion":2,"operation":operation,"variantId":variant,
            "clientRequestId":request.r#request_id,"quoteId":quote_id,"requestDigest":digest,
            "input":{"prompt":input["prompt"],"parameters":input["parameters"],"referenceAssetIds":refs}})
    } else {
        if quote_id.starts_with("q2_") || submitted.get("requestDigest").is_some() {
            return Err("INVALID_INPUT");
        }
        json!({
        "modality": modality,
        "modelId": model_id,
        "operation": operation,
        "quoteId": quote_id,
        "input": input,
        "referenceAssetIds": refs
        })
    };
    let (status, resp) = http(host, config, "POST", "/jobs", Some(&body), 262144)?;
    if !(200..300).contains(&status) {
        return Err(submit_error(status, &resp));
    }
    if v2
        && (resp["contractVersion"] != 2
            || resp["operation"] != operation
            || resp["variantId"] != body["variantId"])
    {
        return Err("INVALID_RESPONSE");
    }
    let job_id = resp[if v2 { "taskId" } else { "jobId" }]
        .as_str()
        .filter(|id| valid_task_id(id))
        .ok_or("INVALID_RESPONSE")?;
    Ok(json!({
        "kind":"accepted",
        "vendorTaskId": job_id,
        "appliedParams": null,
        "resumeToken": {"schemaVersion":1,"jobId": job_id, "clientRequestId": request.r#request_id},
        "usage": null
    }))
}

fn query_job(host: &mut dyn Host, payload: &Value) -> Result<Value, &'static str> {
    let config = &payload["configuration"];
    let id = payload["vendorTaskId"]
        .as_str()
        .or_else(|| payload["resumeToken"]["jobId"].as_str())
        .filter(|id| valid_task_id(id))
        .ok_or("INVALID_INPUT")?;
    let (status, resp) = http(host, config, "GET", &format!("/jobs/{id}"), None, 1048576)?;
    if !(200..300).contains(&status) {
        return Err(map_http_err(status));
    }
    let state = resp["status"].as_str().ok_or("INVALID_RESPONSE")?;
    let mapped = match state {
        "queued" | "running" | "reserved" | "dispatching" | "uploading" | "review" => "running",
        "completed" | "succeeded" | "ready" => "succeeded",
        "failed" => "failed",
        "cancelled" => "cancelled",
        _ => return Err("INVALID_RESPONSE"),
    };
    Ok(json!({
        "status": mapped,
        "progress": resp.get("progress").cloned().unwrap_or(Value::Null),
        "outputs": resp.get("assets").cloned().unwrap_or(json!([])),
        "data": {"status":state},
        "terminalFailure": if mapped == "failed" {
            json!({"category":"vendorTaskFailed","message":"媒体任务未完成","vendorCode":null,"details":null})
        } else { Value::Null },
        "resumeToken": {"schemaVersion":1,"jobId": id},
        "usage": null
    }))
}

fn invoke(request_value: &Invocation, host: &mut dyn Host) -> Result<Value, &'static str> {
    let op = serde_json::to_value(&request_value.r#operation).map_err(|_| "INVALID_INPUT")?;
    if op == "capabilities" {
        return serde_json::from_str(include_str!("capabilities.json"))
            .map_err(|_| "INVALID_PACKAGE");
    }
    let payload: Value =
        serde_json::from_str(&request_value.r#payload_json).map_err(|_| "INVALID_INPUT")?;
    if op == "probe" {
        return match payload["kind"].as_str() {
            Some("package_validation") => Ok(json!({
                "packageValid": true,
                "connection": "not_checked",
                "authentication": "not_checked",
                "resources": "not_checked",
                "issues": []
            })),
            Some("model_catalog") => {
                let config = payload.get("configuration").cloned().unwrap_or(json!({}));
                probe_model_catalog(host, &config, &payload)
            }
            _ => Err("INVALID_INPUT"),
        };
    }
    if op == "submit" {
        return submit_media(host, request_value, &payload);
    }
    if op == "query" {
        return query_job(host, &payload);
    }
    if op == "cancel" {
        let config = &payload["configuration"];
        let id = payload["vendorTaskId"]
            .as_str()
            .filter(|id| valid_task_id(id))
            .ok_or("INVALID_INPUT")?;
        let (status, _) = http(
            host,
            config,
            "POST",
            &format!("/jobs/{id}/cancel"),
            None,
            65536,
        )?;
        if !(200..300).contains(&status) {
            return Ok(json!({"outcome":"unsupported"}));
        }
        return Ok(json!({"outcome":"remote_confirmed"}));
    }
    Err("INVALID_INPUT")
}

struct BgXiongMediaRelay;

impl Adapter for BgXiongMediaRelay {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        match invoke(&request, host) {
            Ok(data) => guest::completed_response(&request, &data)
                .expect("bounded media generation response"),
            Err(code) => error_response(json!(request.r#operation), code),
        }
    }
}

// Business codes are not SDK enum variants. Keep them in the vendor field.
fn error_response(operation: Value, code: &str) -> Response {
    let category = match code {
        "INVALID_INPUT" | "ACCEPTANCE_UNKNOWN" | "RATE_LIMITED" | "INVALID_PACKAGE"
            | "TIMEOUT" | "PERMISSION_DENIED" | "RESOURCE_UNAVAILABLE" => code,
        "AUTH_REQUIRED" => "UNAUTHORIZED",
        "QUEUE_FULL" | "USER_QUEUE_FULL" => "RATE_LIMITED",
        _ => "UPSTREAM_ERROR",
    };
    serde_json::from_value(json!({
        "protocolVersion":2, "operation":operation,
        "error":{"code":category,"message":"比格熊请求未完成","retryable":false,
                 "vendorCode":code,"vendorRequestId":null}
    })).expect("valid SDK category and invocation operation")
}

#[test]
fn rejection_survives_the_sdk_envelope() {
    let pool=json!({"code":"BUDGET_EXCEEDED","reasonCode":"RELAY_POOL_BUDGET"});
    assert_eq!(submit_error(429,&pool),"RELAY_POOL_BUDGET");
    assert_ne!(submit_error(503,&pool),"RELAY_POOL_BUDGET");
    for (status, code) in [(429,"BUDGET_EXCEEDED"),(429,"QUEUE_FULL"),(429,"USER_QUEUE_FULL"),
        (402,"INSUFFICIENT_CREDIT"),(503,"QUEUE_PAUSED"),(409,"POLICY_CHANGED"),(429,"SINGLE_LIMIT_EXCEEDED")] {
        let cause=submit_error(status,&json!({"code":code}));
        let response=error_response(json!("submit"),cause);
        let data=serde_json::to_value(response).unwrap();
        assert_eq!(data["error"]["vendorCode"],code);
        assert_ne!(data["error"]["code"], "INVALID_PACKAGE");
        serde_json::from_value::<Response>(data).unwrap();
    }
}

bgx_adapter_v2_sdk::export_adapter!(BgXiongMediaRelay);

#[cfg(test)]
mod tests;
