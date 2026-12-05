extern crate alloc;

use alloc::{format, string::{String, ToString}, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{text_stream, text_tools::Wire, guest, host, Adapter, Host, Invocation, Response};
#[path = "../text-tools-v1/adapter.rs"]
mod agent;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_IMAGES: usize = 9;
const MAX_VIDEOS: usize = 4;
const MAX_IMAGE_BYTES: usize = 20_000_000;
const MAX_VIDEO_BYTES: usize = 7_499_997;
const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;

#[derive(Debug)]
struct Failure(&'static str, String, Option<String>);

fn invalid(message: &str) -> Failure {
    Failure("INVALID_INPUT", message.into(), None)
}

fn upstream(message: &str) -> Failure {
    Failure("UPSTREAM_ERROR", message.into(), None)
}

fn schema(id: &str, body: &str) -> Value {
    let digest: String = Sha256::digest(body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    json!({"id":id,"digest":digest,"schemaJson":body})
}

struct Model {
    id: &'static str,
    local_id: &'static str,
    operation: &'static str,
    label: &'static str,
}

impl Model {
    fn effort_levels(&self) -> Option<[&'static str; 3]> {
        match self.id {
            "qwen4-max" => Some(["low", "high", "xhigh"]),
            "qwen3.8-max" | "qwen3.8-flash" => Some(["low", "medium", "xhigh"]),
            _ => None,
        }
    }
}

fn contract(spec: &Model) -> Value {
    let Model { id: model, local_id, operation, label } = spec;
    let output_schema = include_str!("output.schema.json").replace("qwen3.8-max", model);
    let input = if *model == "auto" {
        schema("input", include_str!("input-auto.schema.json"))
    } else {
        let mut authored: Value = serde_json::from_str(include_str!("input.schema.json")).expect("authored input schema");
        if let Some(levels) = spec.effort_levels() {
            authored["properties"]["parameters"]["properties"]["effort"] =
                json!({"type":"string","enum":levels,"default":levels[1]});
        }
        schema("input", &agent::input_schema(&authored.to_string(), 131072, MAX_IMAGES, MAX_IMAGE_BYTES))
    };
    let mut controls = Vec::new();
    if *model != "auto" {
        controls.push(json!({"fieldPointer":"/parameters/thinking","widget":"toggle","label":"思考","description":"","group":"参数"}));
    }
    if spec.effort_levels().is_some() {
        controls.push(json!({"fieldPointer":"/parameters/effort","widget":"select","label":"思考深度","description":"","group":"参数"}));
    }
    let output = schema("output", &agent::output_schema(&output_schema));
    let config = schema("configuration", include_str!("config.schema.json"));
    json!({
        "schemaVersion":2,"localId":local_id,"capabilityKey":"text.generate","transportSlot":"text","modelIds":[model],
        "configurationSchema":{"id":"configuration","digest":config["digest"]},
        "operations":[{"id":operation,"version":1,"label":label,
            "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},"resumeSchema":null,
            "uiSchema":{"controls":controls},
            "mediaSlots":if *model == "auto" { json!([]) } else { json!([
                {"role":"image","inputPointer":"/imageMedia","mediaKind":"image","minCount":0,"maxCount":MAX_IMAGES},
                {"role":"video","inputPointer":"/videoMedia","mediaKind":"video","minCount":0,"maxCount":MAX_VIDEOS}
            ]) },
            "outputSlots":[{"role":"answer","kind":"text","minCount":1,"maxCount":1}],
            "execution":{"mode":"synchronous","streaming":true,"cancellation":"unsupported","resumable":false,"remoteIdempotency":false}}],
        "schemas":[input,config,output]
    })
}

fn capabilities() -> Value {
    json!({"schemaVersion":2,"pluginId":PLUGIN,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":MODELS.iter().map(contract).collect::<Vec<_>>()})
}

fn attachment(h: &mut dyn Host, payload: &Value, id: &str, kind: &str) -> Result<String, Failure> {
    let media = payload["media"].as_array().into_iter().flatten()
        .find(|media| media["id"] == id && media["kind"] == kind)
        .ok_or_else(|| invalid("Attachment is missing from SDK media leases"))?;
    let mime = media["mime"].as_str().ok_or_else(|| invalid("Attachment has no MIME type"))?;
    let limit = match (kind, mime) {
        ("image", "image/jpeg" | "image/png" | "image/webp" | "image/gif") => MAX_IMAGE_BYTES,
        ("video", "video/mp4" | "video/quicktime" | "video/x-msvideo" | "video/x-matroska") => MAX_VIDEO_BYTES,
        _ => return Err(invalid("Unsupported attachment format")),
    };
    let size = media["byteLength"].as_str().and_then(|value| value.parse::<usize>().ok())
        .filter(|size| (1..=limit).contains(size)).ok_or_else(|| invalid("Attachment exceeds the inline size limit"))?;
    let handle = media["handle"].as_str().ok_or_else(|| invalid("Missing SDK media handle"))?;
    let mut bytes = Vec::with_capacity(size);
    while bytes.len() < size {
        let count = CHUNK.min(size - bytes.len());
        let next: Vec<u8> = host::call(h, "host-media.read", &json!({
            "handle":handle,"offset":bytes.len().to_string(),"maxBytes":count
        })).map_err(|_| invalid("Could not read the selected attachment"))?;
        if next.is_empty() || next.len() > count {
            return Err(invalid("Incomplete attachment"));
        }
        bytes.extend(next);
    }
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

fn request_body(payload: &Value, mut read: impl FnMut(&str, &str) -> Result<String, Failure>) -> Result<Value, Failure> {
    let spec = MODELS.iter().find(|model| payload["modelId"] == model.id && payload["operationId"] == model.operation)
        .ok_or_else(|| invalid("Unknown model or operation"))?;
    let input = &payload["input"];
    let messages = input["messages"].as_array().filter(|messages| !messages.is_empty())
        .ok_or_else(|| invalid("Messages must not be empty"))?;
    let mut output = Vec::with_capacity(messages.len());
    let mut image_count = 0;
    let mut video_count = 0;
    let mut media_bytes = 0;
    for message in messages {
        let role = message["role"].as_str().filter(|role| matches!(*role, "system" | "user" | "assistant"))
            .ok_or_else(|| invalid("Unsupported role"))?;
        let source = &message["content"];
        let content = if source.is_string() {
            source.clone()
        } else {
            let blocks = source.as_array().filter(|blocks| !blocks.is_empty())
                .ok_or_else(|| invalid("Invalid message content"))?;
            let mut projected = Vec::with_capacity(blocks.len());
            for block in blocks {
                let kind = block["type"].as_str().ok_or_else(|| invalid("Missing content type"))?;
                if kind == "text" {
                    let text = block["text"].as_str().ok_or_else(|| invalid("Text block must contain a string"))?;
                    projected.push(json!({"type":"text","text":text}));
                    continue;
                }
                let (count, maximum, slot) = match kind {
                    "image" => (&mut image_count, MAX_IMAGES, "imageMedia"),
                    "video" => (&mut video_count, MAX_VIDEOS, "videoMedia"),
                    _ => return Err(invalid("Unsupported attachment type")),
                };
                if payload["modelId"] == "auto" { return Err(invalid("Auto accepts text messages")); }
                if role != "user" {
                    return Err(invalid("Attachments must be in user messages"));
                }
                *count += 1;
                if *count > maximum {
                    return Err(invalid("Too many attachments"));
                }
                let url = match (block["mediaId"].as_str(), block["url"].as_str()) {
                    (Some(id), None) if input[slot].as_array().is_some_and(|ids| ids.iter().any(|value| value == id)) => read(id, kind)?,
                    (None, Some(url)) if (url.starts_with("https://") || url.starts_with("http://")) && url.len() <= 8192 => url.into(),
                    _ => return Err(invalid("Attachment requires a leased file or a public HTTP(S) URL")),
                };
                media_bytes += url.len();
                if media_bytes > MAX_REQUEST_BYTES {
                    return Err(invalid("Attachment request exceeds the package size limit"));
                }
                if kind == "image" {
                    projected.push(json!({"type":"image_url","image_url":{"url":url}}));
                } else {
                    let mut video = json!({"url":url});
                    if let Some(fps) = block.get("fps") {
                        video["fps"] = fps.clone();
                    }
                    projected.push(json!({"type":"video_url","video_url":video}));
                }
            }
            json!(projected)
        };
        let mut mapped = json!({"role":role,"content":content});
        if role == "assistant" {
            if let Some(reasoning) = message["reasoningContent"].as_str() {
                mapped["reasoning_content"] = json!(reasoning);
            }
        }
        output.push(mapped);
    }
    let mut body = json!({"model":payload["modelId"],"stream":false,"messages":output});
    for (from, to) in [("thinking", "enable_thinking"), ("maxTokens", "max_tokens"), ("temperature", "temperature")] {
        if let Some(value) = input["parameters"].get(from) {
            body[to] = value.clone();
        }
    }
    if let Some(effort) = input["parameters"].get("effort") {
        if input["parameters"]["thinking"] == false {
            return Err(invalid("Thinking effort requires thinking to be enabled"));
        }
        let effort = effort.as_str().filter(|level| spec.effort_levels().is_some_and(|levels| levels.contains(level)))
            .ok_or_else(|| invalid("Unsupported thinking effort for the selected model"))?;
        body["reasoning_effort"] = json!(effort);
    }
    Ok(body)
}

fn request_bytes(h: &mut dyn Host, body: Value, has_media: bool) -> Result<Value, Failure> {
    let bytes = serde_json::to_vec(&body).map_err(|_| invalid("Invalid request body"))?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(invalid("Request exceeds the package size limit"));
    }
    if !has_media && bytes.len() <= 1_048_576 {
        return Ok(json!({"kind":"bytes","bytes":bytes}));
    }
    let handle: String = host::call(h,"host-media.create",&json!({"kind":"file","mimeHint":"application/octet-stream"}))
        .map_err(|_| invalid("Could not stage request body"))?;
    for bytes in bytes.chunks(CHUNK) {
        let _: Value = host::call(h,"host-media.write",&json!({"handle":handle,"bytes":bytes}))
            .map_err(|_| invalid("Could not write request body"))?;
    }
    let _: Value = host::call(h,"host-media.finish",&json!({"handle":handle}))
        .map_err(|_| invalid("Could not finalize request body"))?;
    Ok(json!({"kind":"media","handle":handle}))
}

fn check_response_model(response: &Value, model: &str) -> Result<(), Failure> {
    const RETURNED_MODELS: &[&str] = &["qwen3.8-max", "qwen3.8-max-0902", "qwen3.8-max-2026-09-02"];
    if !response["model"].as_str().is_some_and(|id| id == model || (model == "qwen3.8-max" && RETURNED_MODELS.contains(&id)) || (model == "auto" && !id.is_empty())) {
        return Err(upstream("Returned model differs from the selected Qwen model"));
    }
    Ok(())
}

fn complete(response: &Value, model: &str) -> Result<Value, Failure> {
    check_response_model(response, model)?;
    let choice = response["choices"].as_array().filter(|items| items.len() == 1)
        .and_then(|items| items.first()).ok_or_else(|| upstream("Invalid response choices"))?;
    let reason = choice["finish_reason"].as_str().filter(|reason| matches!(*reason, "stop" | "length" | "content_filter"))
        .ok_or_else(|| upstream("Unexpected response finish reason"))?;
    let message = &choice["message"];
    let content = message["content"].as_str().filter(|_| message["role"] == "assistant")
        .ok_or_else(|| upstream("Missing assistant response"))?;
    let reasoning = message["reasoning_content"].as_str();
    let mut measurements = Vec::new();
    for (pointer, metric) in [("/prompt_tokens","input_tokens"),("/completion_tokens","output_tokens"),("/total_tokens","total_tokens")] {
        if let Some(value) = response["usage"].pointer(pointer) {
            let amount = value.as_u64().ok_or_else(|| upstream("Invalid reported token count"))?;
            measurements.push(json!({"metric":metric,"unit":"tokens","source":"reported","amount":amount.to_string()}));
        }
    }
    let usage = if measurements.is_empty() { Value::Null } else { json!({"measurements":measurements}) };
    Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
        "outputs":[{"kind":"text","role":"answer","text":content}],
        "data":{"model":model,"providerRequestId":response["id"].as_str(),"finishReason":reason,
            "reasoningContent":reasoning,"assistantMessageJson":message.to_string()},"usage":usage}))
}

const STREAM_WIRE: Wire = Wire::OpenAi;

fn submit(h: &mut dyn Host, request: &Invocation, payload: &Value) -> Result<Value, Failure> {
    let config = &payload["configuration"];
    let base = config["endpointBaseUrl"].as_str().filter(|base| valid_origin(base))
        .ok_or_else(|| invalid("Select an existing Alibaba Cloud Model Studio account with an HTTPS endpoint"))?;
    let credential = config["credentialRef"].as_str().filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("Model Studio needs an account credential reference"))?;
    let turn = payload["input"].get("agentTurn");
    let mut mapped = if let Some(turn) = turn {
        let model = payload["modelId"].as_str().ok_or_else(|| invalid("Missing model"))?;
        let operation = payload["operationId"].as_str().ok_or_else(|| invalid("Missing operation"))?;
        if model == "auto" || !MODELS.iter().any(|m| m.id == model && m.operation == operation) { return Err(invalid("Model has no declared tool operation")); }
        let mut turn = agent::decode_turn(turn).map_err(|message| invalid(&message))?;
        agent::check_media(&turn,(MAX_IMAGES,MAX_IMAGE_BYTES),(MAX_VIDEOS,MAX_VIDEO_BYTES)).map_err(|msg| invalid(&msg))?;
        agent::resolve_media(&mut turn, |kind,id| {
            let data = attachment(h, payload, id, kind).map_err(|e| e.1)?;
            agent::data_url_source(&data)
        }).map_err(|message| invalid(&message))?;
        let mut body = agent::request(agent::Wire::OpenAi, model, &turn, 131072)
            .map_err(|message| invalid(&message))?;
        text_stream::configure(STREAM_WIRE, &mut body);
        if turn["action"] == "measure" { return Ok(agent::measured(&body)); }
        if turn["action"] == "prepare" { return Ok(agent::prepared(&body)); }
        body
    } else { request_body(payload, |id, kind| attachment(h, payload, id, kind))? };
    text_stream::configure(STREAM_WIRE, &mut mapped);
    let body = request_bytes(h, mapped, payload["media"].as_array().is_some_and(|media| !media.is_empty()))?;
    let reply = text_stream::receive(STREAM_WIRE, h, request,&json!({
        "plan":{"method":"POST","url":format!("{}/compatible-mode/v1/chat/completions", base.trim_end_matches('/')),
            "headers":[{"name":"Content-Type","value":"application/json"}],
            "generatedHeaders":[{"kind":"bearer","name":"Authorization","targetField":"Authorization"}],
            "body":body,"sink":{"kind":"buffer","maxBytes":1048576},"timeoutMs":request.r#budget_ms},
        "credential":credential
    })).map_err(|error| {
        let code = if serde_json::to_value(&error).ok().is_some_and(|value| value["code"] == "PERMISSION_DENIED") {
            "PERMISSION_DENIED"
        } else {
            "ACCEPTANCE_UNKNOWN"
        };
        Failure(code, "Model Studio did not return a confirmed completion".into(), None)
    })?;
    let status = reply.status;
    if !(200..300).contains(&status) {
        if turn.is_some() { return Ok(agent::http_error(status, &reply.headers, &http_failure(status, Some(&reply.body)).1)); }
        return Err(http_failure(status, Some(&reply.body)));
    }
    let value = reply.body;
    if turn.is_some() {
        check_response_model(&value, payload["modelId"].as_str().ok_or_else(|| invalid("Missing model"))?)?;
        return agent::completed_turn(agent::Wire::OpenAi, &value, status).map_err(|msg| upstream(&msg)); }
    complete(&value,
        payload["modelId"].as_str().ok_or_else(|| invalid("Missing model ID"))?)
}

fn http_failure(status: u64, response: Option<&Value>) -> Failure {
    let vendor_code = response.and_then(|body| body.pointer("/error/code").or_else(|| body.get("code")))
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty() && code.len() <= 80 && code.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
        .map(str::to_string);
    let only_free = vendor_code.as_deref() == Some("AllocationQuota.FreeTierOnly")
        || (vendor_code.as_deref() == Some("insufficient_quota")
            && response.and_then(|body| body.pointer("/error/message"))
                .and_then(Value::as_str).is_some_and(|message| message.to_ascii_lowercase().contains("free tier only")));
    if only_free {
        return Failure("RESOURCE_UNAVAILABLE", "该模型免费额度已用完。如需按量付费，请在百炼免费额度页面关闭该模型的「免费额度用完即停」。".into(), vendor_code);
    }
    if vendor_code.as_deref() == Some("insufficient_quota") {
        return Failure("RESOURCE_UNAVAILABLE", QUOTA_MESSAGE.into(), vendor_code);
    }
    let code = match status { 401 | 403 => "UNAUTHORIZED", 429 => "RATE_LIMITED", _ => "UPSTREAM_ERROR" };
    Failure(code, format!("Model Studio HTTP {status}"), vendor_code)
}

pub struct Qwen;
impl Adapter for Qwen {
    fn invoke(request: Invocation, h: &mut dyn Host) -> Response {
        let mut run = || {
            let payload: Value = serde_json::from_str(&request.r#payload_json).map_err(|_| invalid("Invalid payload"))?;
            match serde_json::to_value(&request.r#operation).ok().as_ref().and_then(Value::as_str) {
                Some("capabilities") => Ok(capabilities()),
                Some("submit") => submit(h, &request, &payload),
                Some("probe") if payload["kind"] == "package_validation" =>
                    Ok(json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]})),
                _ => Err(Failure("UNSUPPORTED_FEATURE", "Unsupported operation".into(), None)),
            }
        };
        match run() {
            Ok(value) => guest::completed_response(&request, &value).expect("serializable result"),
            Err(Failure(code, message, vendor_code)) => serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,
                "error":{"code":code,"message":message,"retryable":false,"vendorCode":vendor_code,"vendorRequestId":null}})).expect("serializable error"),
        }
    }
}

#[cfg(target_arch = "wasm32")]
bgx_adapter_v2_sdk::export_adapter!(Qwen);

#[cfg(test)]
#[path = "stream_tests.rs"]
mod stream_tests;
