extern crate alloc;
use alloc::{format, string::String};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, OperationSubmitV2, Response};
use serde_json::{json, Value};

struct Speech;
type Outcome<T> = Result<T, (&'static str, &'static str)>;
const INVALID: (&str, &str) = ("INVALID_INPUT", "Invalid local speech request");
const BAD_REPLY: (&str, &str) = (
    "UPSTREAM_ERROR",
    "Companion did not return valid speech audio",
);
const UNAVAILABLE: (&str, &str) = ("RESOURCE_UNAVAILABLE", "Local speech service unavailable");

fn rpc(h: &mut dyn Host, method: &str, args: Value) -> Outcome<Value> {
    host::call(h, method, &args).map_err(|_| UNAVAILABLE)
}

fn send(
    h: &mut dyn Host,
    url: &str,
    instance: &str,
    model: Option<&str>,
    body: Value,
    mime: &str,
    sink: Value,
) -> Outcome<Value> {
    let mut headers =
        json!([{"name":"Content-Type","value":mime},{"name":"X-Bgx-Instance","value":instance}]);
    if let Some(id) = model {
        headers
            .as_array_mut()
            .ok_or(INVALID)?
            .push(json!({"name":"X-Bgx-Model","value":id}));
    }
    let reply = rpc(
        h,
        "host-http.execute",
        json!({
            "plan": {"method":"POST","url":url,
                "headers":headers,
                "generatedHeaders":[], "body":body, "sink":sink, "timeoutMs":600000u64},
            "credential":null
        }),
    )?;
    match reply["status"].as_u64() {
        Some(200..=299) => Ok(reply),
        Some(400 | 422) => Err(INVALID),
        Some(503) => Err(UNAVAILABLE),
        _ => Err(BAD_REPLY),
    }
}

fn submit(h: &mut dyn Host, req: &Invocation, caps: &Value) -> Outcome<Value> {
    let s: OperationSubmitV2 = serde_json::from_str(&req.r#payload_json).map_err(|_| INVALID)?;
    let contract = &caps["capabilityContracts"][0];
    let models = contract["modelIds"].as_array().ok_or(INVALID)?;
    let model_id = s.r#model_id.as_str();
    if s.r#operation_id != "std/speech.synthesize"
        || s.r#operation_version != 3
        || s.r#capability_key != "audio.synthesize"
        || !models.iter().any(|model| model.as_str() == Some(model_id))
        || contract["operations"][0]["inputSchema"]["digest"] != s.r#input_schema_digest
    {
        return Err(INVALID);
    }
    let model = if models.len() > 1 {
        if s.r#configuration.get("modelId").and_then(Value::as_str) != Some(model_id)
            || model_id.is_empty()
            || !model_id.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(INVALID);
        }
        Some(model_id)
    } else {
        None
    };
    let origin = s
        .r#configuration
        .get("origin")
        .and_then(Value::as_str)
        .ok_or(INVALID)?;
    let instance = s
        .r#configuration
        .get("instanceId")
        .and_then(Value::as_str)
        .ok_or(INVALID)?;
    if origin
        .strip_prefix("http://127.0.0.1:")
        .and_then(|x| x.parse::<u16>().ok())
        .unwrap_or(0)
        == 0
        || instance.is_empty()
        || req.r#request_id.is_empty()
    {
        return Err(INVALID);
    }
    let input = Value::Object(s.r#input.into_iter().collect());
    if input["schemaVersion"] != 1
        || input["text"].as_str().unwrap_or("").trim().is_empty()
        || input
            .pointer("/execution/delivery")
            .is_some_and(|d| d != "complete")
    {
        return Err(INVALID);
    }
    let id: String = req
        .r#request_id
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let endpoint = format!("{origin}/v1/audio/speech/{id}");
    for (field, role) in [
        ("/reference/audio/mediaId", "speaker"),
        ("/emotionControl/audio/mediaId", "emotion"),
    ] {
        let Some(media_id) = input.pointer(field).and_then(Value::as_str) else {
            continue;
        };
        let file = s
            .r#media
            .iter()
            .find(|f| f.r#id == media_id)
            .ok_or(INVALID)?;
        if !file.r#mime.starts_with("audio/") {
            return Err(INVALID);
        }
        send(
            h,
            &format!("{endpoint}/{role}"),
            instance,
            model,
            json!({"kind":"media","handle":file.r#handle}),
            &file.r#mime,
            json!({"kind":"buffer","maxBytes":4096}),
        )?;
    }
    let bytes = serde_json::to_vec(&input).map_err(|_| INVALID)?;
    let result = send(
        h,
        &endpoint,
        instance,
        model,
        json!({"kind":"bytes","bytes":bytes}),
        "application/json",
        json!({"kind":"media"}),
    )?;
    let handle = result["payload"]["handle"].as_str().ok_or(BAD_REPLY)?;
    let info = rpc(h, "host-media.info", json!({"handle":handle}))?;
    let len = &info["byteLength"];
    if !info["mime"]
        .as_str()
        .is_some_and(|mime| mime.starts_with("audio/"))
        || len
            .as_str()
            .and_then(|n| n.parse::<u64>().ok())
            .or_else(|| len.as_u64())
            .unwrap_or(0)
            == 0
    {
        return Err(BAD_REPLY);
    }
    Ok(
        json!({"kind":"completed","vendorTaskId":null,"appliedParams":input,
        "outputs":[{"kind":"media","role":"audio","media":{
            "id":info["id"],"kind":"audio","handle":handle,"mime":info["mime"],
            "fileName":info["fileName"].as_str().unwrap_or("speech.wav"),"byteLength":len
        }}],"data":null,"usage":null}),
    )
}
impl Adapter for Speech {
    fn invoke(req: Invocation, h: &mut dyn Host) -> Response {
        let caps: Value = serde_json::from_str(CAPS).expect("compiled capabilities");
        let op = serde_json::to_value(&req.r#operation).expect("operation");
        let result = match op.as_str() {
            Some("capabilities") => Ok(caps),
            Some("probe") => Ok(json!({"packageValid":true,"connection":"not_checked",
                "authentication":"not_checked","resources":"not_checked","issues":[]})),
            Some("submit") => submit(h, &req, &caps),
            _ => Err(("UNSUPPORTED_FEATURE", "Unsupported local speech operation")),
        };
        match result {
            Ok(value) => guest::completed_response(&req, &value).expect("speech result"),
            Err((code, message)) => serde_json::from_value(json!({"protocolVersion":2,
                "operation":req.r#operation,"error":{"code":code,"message":message,
                "retryable":false,"vendorCode":null,"vendorRequestId":null}}))
            .expect("speech failure"),
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(Speech);
