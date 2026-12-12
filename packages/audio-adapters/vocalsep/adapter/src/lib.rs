#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;
use alloc::{format, vec::Vec};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, OperationSubmitV2, Response};
use serde_json::{json, Value};

fn caps() -> Value {
    serde_json::from_str(include_str!("capabilities.json")).expect("capability contract")
}

type Result<T> = core::result::Result<T, &'static str>;
fn call(host: &mut dyn Host, method: &str, args: Value) -> Result<Value> {
    host::call(host, method, &args).map_err(|_| "Managed host rejected the operation")
}

fn http(host: &mut dyn Host, method: &str, url: &str, body: Value, sink: Value) -> Result<Value> {
    let reply = call(
        host,
        "host-http.execute",
        json!({"plan":{"method":method,"url":url,
        "headers":[],"generatedHeaders":[],"body":body,"sink":sink,"timeoutMs":480000},"credential":null}),
    )?;
    if reply["status"] != 200 {
        return Err("Local separation failed");
    }
    Ok(reply["payload"].clone())
}

fn submit(host: &mut dyn Host, request: &OperationSubmitV2) -> Result<Value> {
    let req = serde_json::to_value(request).map_err(|_| "Invalid request")?;
    let cap = caps();
    let contract = &cap["capabilityContracts"][0];
    let op = &contract["operations"][0];
    let input = &req["input"];
    let model = req["modelId"].as_str().ok_or("Missing model")?;
    let quality = input["quality"].as_str().ok_or("Missing quality")?;
    let backing = input["outputInstrumental"]
        .as_bool()
        .ok_or("Missing output choice")?;
    let origin = req["configuration"]["origin"]
        .as_str()
        .ok_or("Missing local runtime")?
        .trim_end_matches('/');
    let media = &req["media"][0];
    if req["operationId"] != op["id"]
        || req["operationVersion"] != op["version"]
        || req["capabilityKey"] != contract["capabilityKey"]
        || req["inputSchemaDigest"] != op["inputSchema"]["digest"]
        || !contract["modelIds"]
            .as_array()
            .unwrap()
            .contains(&req["modelId"])
        || !matches!(quality, "standard" | "fine")
        || !origin
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.parse::<u16>().ok())
            .is_some_and(|p| p > 0)
        || req["media"].as_array().map(Vec::len) != Some(1)
        || media["kind"] != "audio"
        || input["source"]["mediaId"] != media["id"]
    {
        return Err("Expected a managed separation operation with one authorized audio source");
    }
    let source = call(host, "host-media.info", json!({"handle":media["handle"]}))?;
    if source["kind"] != "audio" || source["id"] != media["id"] {
        return Err("Audio handle mismatch");
    }
    let body = json!({"kind":"multipart","parts":[{"kind":"file","name":"file","fileName":media["fileName"],
        "handle":media["handle"],"mime":media["mime"]}]});
    let reply = http(
        host,
        "POST",
        &format!("{origin}/split/{model}/{quality}/{backing}"),
        body,
        json!({"kind":"buffer","maxBytes":4096}),
    )?;
    let bytes: Vec<u8> =
        serde_json::from_value(reply["bytes"].clone()).map_err(|_| "Invalid response body")?;
    let result: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid response")?;
    let token = result["token"]
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid result token")?;
    let mut outputs = Vec::new();
    for role in ["vocals", "instrumental"] {
        if role == "instrumental" && !backing {
            continue;
        }
        let item = http(
            host,
            "GET",
            &format!("{origin}/results/{token}/{role}"),
            json!({"kind":"none"}),
            json!({"kind":"media"}),
        )?;
        let handle = item["handle"].as_str().ok_or("Missing stem")?;
        let stat = call(host, "host-media.info", json!({"handle":handle}))?;
        if stat["kind"] != "audio"
            || !matches!(stat["mime"].as_str(), Some("audio/wav" | "audio/x-wav"))
            || stat["sha256"] != result[role]["sha256"]
            || stat["byteLength"] != result[role]["bytes"]
            || !stat["sha256"].is_string()
        {
            return Err("Result audio verification failed");
        }
        outputs.push(json!({"kind":"media","role":role,"media":{"id":stat["id"],"kind":"audio",
            "handle":handle,"mime":stat["mime"],"fileName":stat["fileName"],"byteLength":stat["byteLength"]}}));
    }
    let mut data = json!({"schemaVersion":1,"vocalsRole":"vocals"});
    if backing {
        data["instrumentalRole"] = json!("instrumental");
    }
    Ok(
        json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"outputs":outputs,"data":data,"usage":null}),
    )
}

pub struct Separator;
impl Adapter for Separator {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let action = serde_json::to_value(&request.r#operation).unwrap();
        let reply = match action.as_str() {
            Some("capabilities") => Ok(caps()),
            Some("probe") => Ok(
                json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
            ),
            Some("submit") => serde_json::from_str(&request.r#payload_json)
                .map_err(|_| "Invalid request")
                .and_then(|input| submit(host, &input)),
            _ => Err("Unsupported operation"),
        };
        match reply{
            Ok(data)=>guest::completed_response(&request,&data).expect("serializable result"),
            Err(msg)=>serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,
                "error":{"code":"UPSTREAM_ERROR","message":msg,"retryable":false,"vendorCode":null,"vendorRequestId":null}})).unwrap()
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(Separator);
#[cfg(test)]
mod tests;
