#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{format, string::ToString, vec::Vec};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

mod vision;

const BASE: &str = "/client/ai-service/v1/text";
const ORIGIN_PROD: &str = "https://www.bgxiong.com";
const CREDENTIAL_REF: &str = "bgx-text-relay-grant";
const OP_COMPLETE: &str = "local.bgx.text-relay/complete";

fn valid_id(id: &str) -> bool {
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
    let (body, headers) = if let Some(input) = input {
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
                "timeoutMs":60000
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
    let operation_id = payload["operationId"].as_str().unwrap_or(OP_COMPLETE);
    if operation_id != OP_COMPLETE {
        return Err("INVALID_INPUT");
    }
    let (status, body) = http(host, config, "GET", "/models", None, 262144)?;
    if !(200..300).contains(&status) {
        return Err(map_http_err(status));
    }
    let catalog_revision = body["catalogRevision"].as_str().ok_or("INVALID_RESPONSE")?;
    let expires_at = body["expiresAt"].as_str().ok_or("INVALID_RESPONSE")?;
    let models = body["models"].as_array().ok_or("INVALID_RESPONSE")?;
    let mut out = Vec::new();
    for m in models {
        let id = m["id"].as_str().ok_or("INVALID_RESPONSE")?;
        let display = m["displayName"].as_str().unwrap_or(id);
        let params = m.get("parameters").cloned().unwrap_or(json!({}));
        // Absence means unknown, not a denial. Never turn capability metadata into
        // a writable parameter or reconstruct an entry from its model name.
        if !params.is_object()
            || params
                .get("visionInputCaps")
                .is_some_and(|v| !vision::valid_caps(v))
        {
            return Err("INVALID_RESPONSE");
        }
        out.push(json!({
            "id": id,
            "revision": m["entryRevision"].as_str().filter(|s| !s.is_empty()).ok_or("INVALID_RESPONSE")?,
            "order": m["order"].as_i64().ok_or("INVALID_RESPONSE")?,
            "displayName": display,
            "parameters": {"/parameters":params}
        }));
    }
    Ok(json!({
        "kind": "model_catalog",
        "sourceRevision": catalog_revision,
        "sourceExpiresAt": expires_at,
        "models": out
    }))
}

// Never convert an invalid tool request to plain chat, including on legacy quotes.
fn submit_path(input: &Value) -> Result<&'static str, &'static str> {
    let fields = input.as_object().ok_or("INVALID_INPUT")?;
    if !fields
        .keys()
        .all(|key| matches!(key.as_str(), "messages" | "parameters" | "agentTurn"))
        || input.get("parameters").is_some_and(|p| {
            !p.is_object()
                || p.get("visionInputCaps").is_some()
                || (p["thinking"] == false && p.get("effort").is_some())
        })
    {
        return Err("INVALID_INPUT");
    }
    let Some(record) = input.get("agentTurn") else {
        return vision::valid_chat(&input["messages"])
            .then_some("/completions")
            .ok_or("INVALID_INPUT");
    };
    if fields.len() != 2 || !input["parameters"].is_object() || record["action"] != "invoke" {
        return Err("INVALID_INPUT");
    }
    let turn = bgx_adapter_v2_sdk::text_tools::decode_turn(record).map_err(|_| "INVALID_INPUT")?;
    if !turn["system"].is_string()
        || !turn["tools"].is_array()
        || turn.get("maxTokens").is_some_and(|n| {
            !n.as_u64().is_some_and(|v| v > 0 && v <= i32::MAX as u64)
                || input["parameters"]
                    .get("maxTokens")
                    .is_some_and(|limit| limit != n)
        })
    {
        return Err("INVALID_INPUT");
    }
    vision::validate_history(&turn["messages"])?;
    Ok("/tools/submit")
}

fn contract_submission(submitted: &Value, input: &Value) -> Result<Value, &'static str> {
    let digest = submitted["requestDigest"]
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .ok_or("INVALID_INPUT")?;
    if submitted["contractVersion"] != 2
        || !input["parameters"].is_object()
        || input.as_object().map(|v| v.len()) != Some(2)
    {
        return Err("INVALID_INPUT");
    }
    Ok(json!({
        "contractVersion":2,"operation":"text.generate","variantId":"standard",
        "quoteId":submitted["quoteId"],"clientRequestId":submitted["clientRequestId"],
        "requestDigest":digest,"input":input
    }))
}

fn submit_complete(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
) -> Result<Value, &'static str> {
    if payload["operationId"] != OP_COMPLETE || payload["operationVersion"] != 1 {
        return Err("INVALID_INPUT");
    }
    let model_id = payload["modelId"].as_str().ok_or("INVALID_INPUT")?;
    if model_id.is_empty() {
        return Err("INVALID_INPUT");
    }
    let config = &payload["configuration"];
    let input = &payload["input"];
    let path = submit_path(input)?;
    let submitted = &config["submission"];
    if submitted["modelId"] != model_id || submitted["clientRequestId"] != request.r#request_id {
        return Err("INVALID_INPUT");
    }
    let quote_id = submitted["quoteId"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("INVALID_INPUT")?;
    let v2 = submitted["contractVersion"] == 2;
    if (quote_id.starts_with("q2_") || quote_id.starts_with("q2b_")) != v2
        || submitted.get("entryRevision").is_some_and(|r| {
            !r.as_str()
                .is_some_and(|s| !s.is_empty() && s.starts_with("v2_") == v2)
        })
        || (!v2
            && (submitted.get("contractVersion").is_some()
                || submitted.get("requestDigest").is_some()))
    {
        return Err("INVALID_INPUT");
    }
    if v2 {
        let body = contract_submission(submitted, input)?;
        let (status, receipt) = http(host, config, "POST", path, Some(&body), 1048576)?;
        if !(200..300).contains(&status) {
            return Err(submit_error(status, &receipt));
        }
        if receipt["contractVersion"] != 2
            || receipt["operation"] != "text.generate"
            || receipt["variantId"] != "standard"
            || !receipt["taskId"].as_str().is_some_and(|id| !id.is_empty())
            || receipt
                .get("clientRequestId")
                .is_some_and(|id| id != &request.r#request_id)
        {
            return Err("INVALID_RESPONSE");
        }
        // 只有已登录宿主可读取正文。适配器仅返回已受理，宿主按原请求号查单。
        return Ok(json!({
            "kind":"accepted","vendorTaskId":request.r#request_id,"appliedParams":null,
            "resumeToken":{"schemaVersion":1,"clientRequestId":request.r#request_id},"usage":null
        }));
    }
    if let Some(record) = input.get("agentTurn") {
        let body = json!({
            "modelId":model_id, "quoteId":quote_id,
            "agentTurn":record, "parameters":input["parameters"]
        });
        let (status, reply) = http(host, config, "POST", path, Some(&body), 1048576)?;
        if !(200..300).contains(&status) {
            return Err(submit_error(status, &reply));
        }
        if (status == 202 && reply["clientRequestId"] != request.r#request_id)
            || reply
                .get("clientRequestId")
                .is_some_and(|id| id != &request.r#request_id)
            || reply.get("answer").is_some_and(|answer| !answer.is_null())
            || (status != 202
                && (reply["profile"] != "text-tools-v1"
                    || !reply["agentTurnJson"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())))
        {
            return Err("INVALID_RESPONSE");
        }
        // The authenticated host alone recovers structured content by its original ID.
        return Ok(json!({
            "kind":"accepted","vendorTaskId":request.r#request_id,"appliedParams":null,
            "resumeToken":{"schemaVersion":1,"clientRequestId":request.r#request_id},"usage":null
        }));
    }
    let messages = input["messages"].as_array().ok_or("INVALID_INPUT")?;
    let body = json!({
        "modelId": model_id,
        "quoteId": quote_id,
        "messages": messages,
        "parameters": input.get("parameters").cloned().unwrap_or(json!({}))
    });
    let (status, resp) = http(host, config, "POST", path, Some(&body), 1048576)?;
    if (200..300).contains(&status)
        && (resp
            .get("clientRequestId")
            .is_some_and(|id| id != &request.r#request_id)
            || resp
                .get("agentTurnJson")
                .is_some_and(|turn| !turn.is_null()))
    {
        return Err("INVALID_RESPONSE");
    }
    if status == 202 {
        let request_id = resp["clientRequestId"]
            .as_str()
            .filter(|id| *id == request.r#request_id)
            .ok_or("INVALID_RESPONSE")?;
        return Ok(json!({
            "kind":"accepted",
            "vendorTaskId": request_id,
            "appliedParams": null,
            "resumeToken": {"schemaVersion":1,"clientRequestId": request_id},
            "usage": null
        }));
    }
    if !(200..300).contains(&status) {
        return Err(submit_error(status, &resp));
    }
    let answer = resp["answer"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or("INVALID_RESPONSE")?
        .to_string();
    let finish = resp["finishReason"].as_str().unwrap_or("stop");
    let text_relay_receipt = receipt_data(&resp, &request.r#request_id);
    Ok(json!({
        "kind":"completed","vendorTaskId":null,"appliedParams":null,
        "outputs":[{"role":"answer","kind":"text","text": answer}],
        "data":{
            "finishReason": finish,
            "textRelayReceipt": text_relay_receipt
        },
        "usage": null
    }))
}

fn receipt_data(resp: &Value, id: &str) -> Value {
    let receipt = &resp["receipt"];
    let mut data = json!({
        "requestId":receipt["requestId"].as_str().unwrap_or(id),
        "status":receipt["status"].as_str().unwrap_or("pending")
    });
    if receipt["id"].is_string() {
        data["id"] = receipt["id"].clone();
    }
    if receipt["status"] == "settled"
        && receipt["credits"]
            .as_str()
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
    {
        data["credits"] = receipt["credits"].clone();
    }
    data
}

fn query_request(host: &mut dyn Host, payload: &Value) -> Result<Value, &'static str> {
    let config = &payload["configuration"];
    let id = payload["vendorTaskId"]
        .as_str()
        .or_else(|| payload["resumeToken"]["clientRequestId"].as_str())
        .filter(|id| valid_id(id))
        .ok_or("INVALID_INPUT")?;
    if payload["resumeToken"]
        .get("clientRequestId")
        .is_some_and(|v| v != id)
    {
        return Err("INVALID_INPUT");
    }
    let (status, resp) = http(
        host,
        config,
        "GET",
        &format!("/requests/{id}"),
        None,
        1048576,
    )?;
    if !(200..300).contains(&status) {
        return Err(map_http_err(status));
    }
    if resp.get("clientRequestId").is_some_and(|v| v != id)
        || resp
            .get("agentTurnJson")
            .is_some_and(|turn| !turn.is_null())
    {
        return Err("INVALID_RESPONSE");
    }
    let state = resp["status"].as_str().ok_or("INVALID_RESPONSE")?;
    let mapped = match state {
        "queued" | "running" | "reserved" | "dispatching" => "running",
        "settled" | "completed" | "succeeded" => "succeeded",
        "failed" => "failed",
        "cancelled" => "cancelled",
        "review" | "pending_review" | "awaiting_reconciliation" => "running",
        _ => return Err("INVALID_RESPONSE"),
    };
    let data = if mapped == "succeeded" {
        let answer = resp["answer"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("INVALID_RESPONSE")?;
        json!({
            "finishReason": resp.get("finishReason").cloned().unwrap_or(json!("stop")),
            "textRelayReceipt": receipt_data(&resp, id),
            "answer": answer
        })
    } else {
        Value::Null
    };
    let outputs = if mapped == "succeeded" {
        json!([{"role":"answer","kind":"text","text": resp["answer"].as_str().filter(|v| !v.is_empty()).ok_or("INVALID_RESPONSE")?}])
    } else {
        json!([])
    };
    Ok(json!({
        "status": mapped,
        "progress": null,
        "outputs": outputs,
        "data": data,
        "terminalFailure": if mapped == "failed" {
            json!({"category":"vendorTaskFailed","message":"文本生成未完成","vendorCode":null,"details":null})
        } else { Value::Null },
        "resumeToken": {"schemaVersion":1,"clientRequestId": id},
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
        let kind = payload["kind"].as_str().unwrap_or("");
        return match kind {
            "package_validation" => Ok(json!({
                "packageValid": true,
                "connection": "not_checked",
                "authentication": "not_checked",
                "resources": "not_checked",
                "issues": []
            })),
            "model_catalog" => {
                let config = payload.get("configuration").cloned().unwrap_or(json!({}));
                probe_model_catalog(host, &config, &payload)
            }
            _ => Err("INVALID_INPUT"),
        };
    }
    if op == "submit" {
        return submit_complete(host, request_value, &payload);
    }
    if op == "query" {
        return query_request(host, &payload);
    }
    if op == "cancel" {
        return Ok(json!({"outcome":"unsupported"}));
    }
    Err("INVALID_INPUT")
}

struct BgXiongTextRelay;

impl Adapter for BgXiongTextRelay {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        match invoke(&request, host) {
            Ok(data) => {
                guest::completed_response(&request, &data).expect("bounded text-relay response")
            }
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

bgx_adapter_v2_sdk::export_adapter!(BgXiongTextRelay);

#[cfg(test)]
mod tests;
