#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{format, vec::Vec};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

const OP: &str = "local.examples.dynamic-text-catalog/complete";

fn exchange(
    host: &mut dyn Host,
    origin: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Value, &'static str> {
    let (method, headers, payload) = match body {
        Some(v) => (
            "POST",
            json!([{"name":"Content-Type","value":"application/json"}]),
            json!({"kind":"bytes","bytes":serde_json::to_vec(v).map_err(|_| "INVALID_INPUT")?}),
        ),
        None => ("GET", json!([]), json!({"kind":"none"})),
    };
    let response: Value = host::call(
        host,
        "host-http.execute",
        &json!({
            "credential":null,"plan": {
                "method":method,
                "url": format!("{origin}{path}"),
                "headers":headers,
                "generatedHeaders": [],
                "body":payload,
                "sink": {"kind":"buffer","maxBytes": 262144},
                "timeoutMs": 15000
            }
        }),
    )
    .map_err(|_| "RESOURCE_UNAVAILABLE")?;
    let status = response["status"].as_u64().ok_or("INVALID_RESPONSE")?;
    if !(200..300).contains(&status) {
        return Err("SERVICE_UNAVAILABLE");
    }
    let bytes: Vec<u8> = serde_json::from_value(response["payload"]["bytes"].clone())
        .map_err(|_| "INVALID_RESPONSE")?;
    serde_json::from_slice(&bytes).map_err(|_| "INVALID_RESPONSE")
}

fn probe_catalog(host: &mut dyn Host, config: &Value) -> Result<Value, &'static str> {
    let origin = config["endpointBaseUrl"]
        .as_str()
        .ok_or("INVALID_CONFIGURATION")?;
    let raw = exchange(host, origin, "/engines", None)?;
    let engines = raw["engines"].as_array().ok_or("INVALID_RESPONSE")?;
    let mut models = Vec::new();
    for (i, eng) in engines.iter().enumerate() {
        let id = eng["id"].as_str().ok_or("INVALID_RESPONSE")?;
        models.push(json!({
            "id": id,
            "displayName": eng["label"].as_str().unwrap_or(id),
            "order": i as u64,
            "revision": eng["rev"].as_str().unwrap_or("1"),
            "parameters": {}
        }));
    }
    Ok(json!({
        "kind": "model_catalog",
        "sourceRevision": raw["revision"].as_str().unwrap_or("1"),
        "sourceExpiresAt": raw["expiresAt"].as_str().ok_or("INVALID_RESPONSE")?,
        "models": models
    }))
}

fn submit(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
) -> Result<Value, &'static str> {
    if payload["operationId"] != OP {
        return Err("INVALID_INPUT");
    }
    let model = payload["modelId"].as_str().ok_or("INVALID_INPUT")?;
    let origin = payload["configuration"]["endpointBaseUrl"]
        .as_str()
        .ok_or("INVALID_CONFIGURATION")?;
    let messages = payload["input"]["messages"].clone();
    let body = json!({"engine": model, "turns": messages, "clientRequestId": request.r#request_id});
    let resp = exchange(host, origin, "/reply", Some(&body))?;
    let answer = resp["text"].as_str().ok_or("INVALID_RESPONSE")?;
    Ok(json!({
        "kind":"completed","vendorTaskId":null,"appliedParams":null,"outputs":[{"kind":"text","role":"answer","text":answer}],"data":{"finishReason":"stop"},
        "usage": null
    }))
}

fn invoke(request: &Invocation, host: &mut dyn Host) -> Result<Value, &'static str> {
    let op = serde_json::to_value(&request.r#operation).map_err(|_| "INVALID_INPUT")?;
    if op == "capabilities" {
        return serde_json::from_str(include_str!("../capabilities.json"))
            .map_err(|_| "INVALID_PACKAGE");
    }
    let payload: Value =
        serde_json::from_str(&request.r#payload_json).map_err(|_| "INVALID_INPUT")?;
    if op == "probe" {
        return match payload["kind"].as_str() {
            Some("model_catalog") => {
                let config = payload.get("configuration").cloned().unwrap_or(json!({}));
                probe_catalog(host, &config)
            }
            Some("package_validation") => Ok(json!({
                "packageValid": true,
                "connection": "not_checked",
                "authentication": "not_checked",
                "resources": "not_checked",
                "issues": []
            })),
            _ => Err("INVALID_INPUT"),
        };
    }
    if op == "submit" {
        return submit(host, request, &payload);
    }
    Err("INVALID_INPUT")
}

struct Example;
impl Adapter for Example {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        match invoke(&request, host) {
            Ok(data) => guest::completed_response(&request, &data).expect("bounded response"),
            Err(code) => serde_json::from_value(json!({
                "protocolVersion": 2, "operation": request.r#operation,
                "error": {"code":code,"message":"Example request failed","retryable":false,
                    "vendorCode":null,"vendorRequestId":null}
            }))
            .expect("example error"),
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(Example);
