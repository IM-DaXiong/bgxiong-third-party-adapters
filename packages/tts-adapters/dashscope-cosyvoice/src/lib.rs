#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{guest, Adapter, Host, Invocation, OperationSubmitV2, Response};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;
mod transport;
mod voices;

const CAPS: &str = include_str!("capabilities.json");
const SYNTH: &str = "/api/v1/services/audio/tts/SpeechSynthesizer";
const CUSTOMIZE: &str = "/api/v1/services/audio/tts/customization";
const CREDENTIAL: &str = "dashscope-cosyvoice-key";
type Outcome<T> = Result<T, (&'static str, &'static str)>;
const INVALID: (&str, &str) = ("INVALID_INPUT", "请检查所选模型、音色编号及语音参数");
const REPLY: (&str, &str) = ("UPSTREAM_ERROR", "语音服务返回的结果不完整或格式有误");
const UNSUPPORTED: (&str, &str) = ("UNSUPPORTED_FEATURE", "当前语音包未提供此操作");

pub struct Speech;

fn only(input: &Value, keys: &[&str]) -> Outcome<()> {
    if input["schemaVersion"] != 1
        || !input.as_object().is_some_and(|v| {
            v.keys()
                .all(|k| k == "schemaVersion" || keys.contains(&k.as_str()))
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

fn synthesize_body(model: &str, input: &Value) -> Outcome<Value> {
    only(input, &["mode", "voiceId", "text", "instruction"])?;
    if input.get("mode").is_some_and(|v| v != "plain") {
        return Err(UNSUPPORTED);
    }
    let text = input["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(INVALID)?;
    let id = voices::compatible_id(model, input)?;
    let mut body = json!({"model":model, "input":{
        "text":text,"voice":id,"format":"mp3","sample_rate":24000
    }});
    if let Some(instruction) = input.get("instruction") {
        let value = instruction.as_str().ok_or(INVALID)?.trim();
        if !value.is_empty() {
            body["input"]["instruction"] = json!(value);
        }
    }
    Ok(body)
}

fn completed(data: Value) -> Value {
    json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":null,"outputs":[],"data":data})
}

fn synthesize(
    host: &mut dyn Host,
    req: &Invocation,
    origin: &str,
    model: &str,
    input: &Value,
) -> Outcome<Value> {
    let body = synthesize_body(model, input)?;
    let reply = transport::post(host, req, origin, SYNTH, &body)?;
    let audio = &reply["output"]["audio"];
    let inline = audio["data"]
        .as_str()
        .and_then(|s| STANDARD.decode(s.trim()).ok())
        .filter(|v| !v.is_empty());
    let bytes = match inline {
        Some(data) => data,
        None => {
            let url = audio["url"]
                .as_str()
                .or_else(|| audio.as_str())
                .ok_or(REPLY)?;
            transport::result_audio(host, req, url.trim())?
        }
    };
    let result = transport::mp3(host, &bytes)?;
    let id = reply["request_id"].as_str();
    let mut response = completed(json!({"schemaVersion":1,"attachments":[{
        "kind":"diagnostic","payload":{"code":"speech_request","message":"DashScope",
            "details":{"requestId":req.r#request_id,"vendorRequestId":id}}
    }]}));
    response["outputs"] = json!([result]);
    if let Some(n) = reply["usage"]["characters"].as_u64() {
        response["usage"] = json!({"measurements":[
            {"metric":"characters","unit":"characters","source":"reported","amount":format!("{n}")}
        ]});
    }
    Ok(response)
}

fn submit(host: &mut dyn Host, req: &Invocation, caps: &Value) -> Outcome<Value> {
    let s: OperationSubmitV2 = serde_json::from_str(&req.r#payload_json).map_err(|_| INVALID)?;
    let spec = &caps["capabilityContracts"][0];
    let model = s.r#model_id.as_str();
    let op = s.r#operation_id.as_str();
    if s.r#capability_key != "audio.synthesize"
        || !s.r#media.is_empty()
        || !s.r#uploads.is_empty()
        || !spec["modelIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == model))
        || !spec["operations"].as_array().is_some_and(|ops| {
            ops.iter().any(|v| {
                v["id"] == op
                    && v["version"] == s.r#operation_version
                    && v["inputSchema"]["digest"] == s.r#input_schema_digest
            })
        })
    {
        return Err(INVALID);
    }
    let input = json!(s.r#input);
    if op == "std/speech.voices.list" {
        return voices::list(model, &input).map(completed);
    }
    let origin = transport::origin(
        s.r#configuration
            .get("endpointBaseUrl")
            .and_then(Value::as_str)
            .ok_or(INVALID)?,
    )?;
    match op {
        "std/speech.synthesize" => synthesize(host, req, origin, model, &input),
        "std/speech.voice.get" | "std/speech.voice.delete" => voices::manage(
            host,
            req,
            origin,
            model,
            &input,
            op == "std/speech.voice.delete",
        )
        .map(completed),
        _ => Err(UNSUPPORTED),
    }
}

impl Adapter for Speech {
    fn invoke(req: Invocation, host: &mut dyn Host) -> Response {
        let caps: Value = serde_json::from_str(CAPS).expect("compiled SDK contract");
        let result = match serde_json::to_value(&req.r#operation)
            .expect("operation")
            .as_str()
        {
            Some("capabilities") => Ok(caps),
            Some("probe") => Ok(json!({"packageValid":true,"connection":"not_checked",
                "authentication":"not_checked","resources":"not_checked","issues":[]})),
            Some("submit") => submit(host, &req, &caps),
            _ => Err(UNSUPPORTED),
        };
        match result {
            Ok(v) => guest::completed_response(&req, &v).expect("completed"),
            Err((code, message)) => serde_json::from_value(json!({"protocolVersion":2,
                "operation":req.r#operation, "error":{"code":code,"message":message,
                "retryable":false,"vendorCode":null,"vendorRequestId":null}}))
            .expect("speech failure"),
        }
    }
}

#[cfg(feature = "guest")]
bgx_adapter_v2_sdk::export_adapter!(Speech);
