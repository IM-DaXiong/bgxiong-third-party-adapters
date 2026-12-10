#![cfg_attr(target_arch = "wasm32", no_std)]
//! DeepSeek HTTP semantics live only in this independent author package.
extern crate alloc;
use alloc::{format, string::{String, ToString}, vec, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{text_stream, text_tools::Wire, guest, host, Adapter, Host, Invocation, Response};
#[path = "../../text-tools-v1/adapter.rs"]
mod agent;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PLUGIN: &str = "local.bgx.deepseek-text";
const OPERATION: &str = "local.bgx.deepseek-text/complete";
const FLASH_OPERATION: &str = "local.bgx.deepseek-text/flash";
const FLASH: &str = "deepseek-flash";
const PRO: &str = "deepseek-v4-pro";
const INPUT: &str = include_str!("../schemas/input.schema.json");
const FLASH_INPUT: &str = include_str!("../schemas/input-flash.schema.json");
const CONFIG: &str = include_str!("../schemas/config.schema.json");
const OUTPUT: &str = include_str!("../schemas/output.schema.json");
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 48 * 1024 * 1024;
const MAX_IMAGES: usize = 9;
const MEDIA_CHUNK_BYTES: usize = 64 * 1024;
const EFFORT_LEVELS: [&str; 3] = ["low", "high", "max"];

#[derive(Debug)]
struct Failure { code: &'static str, message: String, vendor: Option<String>, request: Option<String> }
impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), vendor: None, request: None }
    }
}
fn invalid(message: &str) -> Failure { Failure::new("INVALID_INPUT", message) }
fn malformed() -> Failure { Failure::new("UPSTREAM_ERROR", "DeepSeek returned an invalid structured response; no retry attempted") }

fn clip_ascii_field(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &value[..end])
}

/// Short vendor body summary for agent/tool HTTP failures (logs / evidence; not UI toast).
fn http_error_summary(status: u64, body: &Value) -> String {
    let mut parts = vec![format!("DeepSeek HTTP {status}")];
    let kind = body["error"]["type"]
        .as_str()
        .or_else(|| body["error"]["code"].as_str())
        .map(str::to_string)
        .or_else(|| body["error"]["code"].as_i64().map(|v| v.to_string()));
    if let Some(kind) = kind.filter(|s| !s.is_empty()) {
        parts.push(format!("type={kind}"));
    }
    if let Some(message) = body["error"]["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("message={}", clip_ascii_field(message, 240)));
    }
    if let Some(request_id) = body["id"]
        .as_str()
        .or_else(|| body["request_id"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("request_id={request_id}"));
    }
    if parts.len() == 1 {
        format!("DeepSeek HTTP {status}; empty error body")
    } else {
        parts.join("; ")
    }
}
fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str, Failure> {
    value[field].as_str().ok_or_else(malformed)
}
fn schema(id: &str, source: &str) -> Value {
    let digest: String = Sha256::digest(source.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    json!({"id":id,"digest":digest,"schemaJson":source})
}
fn contract(model: &str, local_id: &str, operation: &str, label: &str, input_schema: &str, media_slots: Value) -> Value {
    let mut authored: Value = serde_json::from_str(input_schema).expect("authored input schema");
    authored["properties"]["parameters"]["properties"]["effort"] =
        json!({"type":"string","enum":EFFORT_LEVELS,"default":EFFORT_LEVELS[1]});
    let input = schema("input", &agent::input_schema(&authored.to_string(), 393216, if model == FLASH { 9 } else { 0 }, if model == FLASH { MAX_IMAGE_BYTES } else { 0 }));
    let config = schema("config", CONFIG);
    let output = schema("output", &agent::output_schema(OUTPUT));
    json!({"schemaVersion":2,"localId":local_id,"capabilityKey":"text.generate","transportSlot":"text","modelIds":[model],
        "configurationSchema":{"id":"config","digest":config["digest"]},
        "operations":[{"id":operation,"version":1,"label":label,
            "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},"resumeSchema":null,
            "uiSchema":{"controls":[{"fieldPointer":"/messages","widget":"repeat","label":"对话消息","description":"按原顺序保留完整多轮文本","group":"输入"},
                {"fieldPointer":"/parameters/maxTokens","widget":"integer","label":"输出上限","description":"max_tokens","group":"参数"},
                {"fieldPointer":"/parameters/thinking","widget":"toggle","label":"思考","description":"enabled / disabled","group":"参数"},
                {"fieldPointer":"/parameters/effort","widget":"select","label":"思考深度","description":"","group":"参数"}]},
            "mediaSlots":media_slots,"outputSlots":[{"role":"answer","kind":"text","minCount":1,"maxCount":1}],
            "execution":{"mode":"synchronous","streaming":true,"cancellation":"unsupported","resumable":false,"remoteIdempotency":false}}],
        "schemas":[input,config,output]
    })
}

pub fn capabilities() -> Value {
    json!({"schemaVersion":2,"pluginId":PLUGIN,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":[
        contract(FLASH, "flash", FLASH_OPERATION, "DeepSeek Flash", FLASH_INPUT, json!([
            {"role":"image","inputPointer":"/imageMedia","mediaKind":"image","minCount":0,"maxCount":MAX_IMAGES}
        ])),
        contract(PRO, "chat", OPERATION, "DeepSeek V4 Pro", INPUT, json!([])),
    ]})
}

fn image_data_url(h: &mut dyn Host, payload: &Value, media_id: &str) -> Result<String, Failure> {
    let media = payload["media"].as_array().into_iter().flatten()
        .find(|media| media["id"] == media_id && media["kind"] == "image")
        .ok_or_else(|| invalid("Image is missing from the request media leases"))?;
    let mime = text(media, "mime")?;
    if !matches!(mime, "image/jpeg" | "image/png" | "image/gif" | "image/webp") {
        return Err(invalid("DeepSeek Flash supports JPEG, PNG, GIF and WebP images"));
    }
    let size = text(media, "byteLength")?.parse::<usize>().ok()
        .filter(|size| (1..=MAX_IMAGE_BYTES).contains(size)).ok_or_else(|| invalid("Image exceeds DeepSeek's 32 MiB limit"))?;
    let handle = text(media, "handle")?;
    let mut bytes = Vec::with_capacity(size);
    while bytes.len() < size {
        let count = MEDIA_CHUNK_BYTES.min(size - bytes.len());
        let chunk: Vec<u8> = host::call(h, "host-media.read", &json!({
            "handle":handle,"offset":bytes.len().to_string(),"maxBytes":count
        }))
            .map_err(|_| invalid("The selected image could not be read"))?;
        if chunk.is_empty() || chunk.len() > count { return Err(invalid("The selected image is incomplete")); }
        bytes.extend(chunk);
    }
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// The SDK validates the public schema; these checks also make direct native use explicit.
fn request_body(payload: &Value, mut read_image: impl FnMut(&str) -> Result<String, Failure>) -> Result<Value, Failure> {
    let flash = match (payload["modelId"].as_str(), payload["operationId"].as_str()) {
        (Some(FLASH), Some(FLASH_OPERATION)) => true,
        (Some(PRO), Some(OPERATION)) => false,
        _ => return Err(invalid("Unknown selected model or operation")),
    };
    let input = payload["input"].as_object().ok_or_else(|| invalid("input must be an object"))?;
    if input.keys().any(|k| k != "messages" && k != "parameters" && !(flash && k == "imageMedia")) { return Err(invalid("Unsupported text input field")); }
    let messages = input.get("messages").and_then(Value::as_array).filter(|a| !a.is_empty()).ok_or_else(|| invalid("messages must not be empty"))?;
    let mut projected = Vec::new();
    let mut projected_images = 0;
    let mut url_bytes = 0;
    for message in messages {
        let fields = message.as_object().ok_or_else(|| invalid("message must be an object"))?;
        if fields.keys().any(|k| !["role","content","reasoningContent"].contains(&k.as_str())) { return Err(invalid("Unsupported message field")); }
        let role = text(message, "role")?;
        if !["system","user","assistant"].contains(&role) { return Err(invalid("Unsupported message role")); }
        let content = if message["content"].is_string() {
            message["content"].clone()
        } else {
            let blocks = message["content"].as_array().filter(|blocks| flash && !blocks.is_empty())
                .ok_or_else(|| invalid("Only DeepSeek Flash accepts image messages"))?;
            let mut content = Vec::with_capacity(blocks.len());
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => content.push(json!({"type":"text","text":text(block,"text")?})),
                    Some("image") if role != "assistant" => {
                        projected_images += 1;
                        if projected_images > MAX_IMAGES { return Err(invalid("DeepSeek Flash accepts at most 9 images per request")); }
                        let url = match (block["mediaId"].as_str(), block["url"].as_str()) {
                            (Some(id), None) if payload["input"]["imageMedia"].as_array().is_some_and(|ids| ids.iter().any(|value| value == id)) => read_image(id)?,
                            (None, Some(url)) if (url.starts_with("https://") || url.starts_with("http://")) && url.len() <= 8192 => url.to_string(),
                            _ => return Err(invalid("Image needs one SDK lease or HTTP(S) URL")),
                        };
                        url_bytes += url.len();
                        if url_bytes > MAX_REQUEST_BYTES { return Err(invalid("DeepSeek request exceeds 48 MiB")); }
                        let mut resource = json!({"url":url});
                        if let Some(detail) = block.get("detail") { resource["detail"] = detail.clone(); }
                        content.push(json!({"type":"image_url","image_url":resource}));
                    }
                    _ => return Err(invalid("Unsupported content block for this message")),
                }
            }
            json!(content)
        };
        let mut value = json!({"role":role,"content":content});
        if let Some(reasoning) = message.get("reasoningContent") {
            if role != "assistant" || !reasoning.is_string() { return Err(invalid("Reasoning history belongs to assistant messages")); }
            value["reasoning_content"] = reasoning.clone();
        }
        projected.push(value);
    }
    let parameters = input.get("parameters").and_then(Value::as_object).ok_or_else(|| invalid("parameters must be an object"))?;
    if parameters.keys().any(|k| !["maxTokens","thinking","temperature","effort"].contains(&k.as_str())) { return Err(invalid("Unsupported parameter; nothing was discarded")); }
    let mut body = json!({"model":payload["modelId"],"messages":projected,"stream":false});
    if let Some(max) = parameters.get("maxTokens") {
        if !max.as_u64().is_some_and(|v| (1..=393216).contains(&v)) { return Err(invalid("maxTokens is outside the documented range")); }
        body["max_tokens"] = max.clone();
    }
    if let Some(thinking) = parameters.get("thinking") {
        let enabled = thinking.as_bool().ok_or_else(|| invalid("thinking must be boolean"))?;
        body["thinking"] = json!({"type":if enabled {"enabled"} else {"disabled"}});
    }
    if let Some(effort) = parameters.get("effort") {
        if parameters.get("thinking") == Some(&Value::Bool(false)) {
            return Err(invalid("Thinking effort requires thinking to be enabled"));
        }
        let effort = effort.as_str().filter(|level| EFFORT_LEVELS.contains(level))
            .ok_or_else(|| invalid("Unsupported thinking effort for the selected model"))?;
        body["reasoning_effort"] = json!(effort);
    }
    if let Some(temperature) = parameters.get("temperature") {
        if !temperature.as_f64().is_some_and(|v| (0.0..=2.0).contains(&v)) { return Err(invalid("DeepSeek temperature must be between 0 and 2")); }
        if parameters.get("thinking") != Some(&Value::Bool(false)) { return Err(invalid("DeepSeek temperature has no effect in thinking mode; explicitly disable thinking before setting temperature")); }
        body["temperature"] = temperature.clone();
    }
    Ok(body)
}

fn usage(response: &Value) -> Result<Value, Failure> {
    let Some(usage) = response.get("usage").filter(|v| !v.is_null()) else { return Ok(Value::Null); };
    if !usage.is_object() { return Err(malformed()); }
    let mut measurements = Vec::new();
    for (pointer, metric, unit) in [("/prompt_tokens","input_tokens","tokens"),("/completion_tokens","output_tokens","tokens"),("/total_tokens","total_tokens","tokens"),
        ("/prompt_cache_hit_tokens","cache_hit_input_tokens","tokens"),("/prompt_cache_miss_tokens","cache_miss_input_tokens","tokens"),
        ("/prompt_tokens_details/cached_tokens","cached_input_tokens","tokens"),("/completion_tokens_details/reasoning_tokens","reasoning_tokens","tokens")] {
        if let Some(value) = usage.pointer(pointer) {
            let amount = value.as_u64().ok_or_else(malformed)?;
            let metric = match metric {"input_tokens"|"output_tokens"|"total_tokens" => metric.to_string(), _ => format!("{PLUGIN}/{metric}")};
            measurements.push(json!({"metric":metric,"unit":unit,"amount":amount.to_string(),"source":"reported"}));
        }
    }
    if measurements.is_empty() { Ok(Value::Null) } else { Ok(json!({"measurements":measurements})) }
}

fn complete(response: &Value, model: &str) -> Result<Value, Failure> {
    if response["model"] != model { return Err(Failure::new("UPSTREAM_ERROR", "Returned model differs from the explicit selection")); }
    let choices = response["choices"].as_array().filter(|a| a.len()==1).ok_or_else(malformed)?;
    let choice = &choices[0];
    let reason = text(choice,"finish_reason")?;
    if !["stop","length","content_filter"].contains(&reason) { return Err(Failure::new("UNSUPPORTED_FEATURE", "This operation does not execute tool-call responses")); }
    let message = &choice["message"];
    if message["role"] != "assistant" || message.get("tool_calls").is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty())) { return Err(malformed()); }
    let content = text(message,"content")?;
    let reasoning = message.get("reasoning_content").cloned().unwrap_or(Value::Null);
    if !reasoning.is_null() && !reasoning.is_string() { return Err(malformed()); }
    let id = response.get("id").cloned().unwrap_or(Value::Null);
    if !id.is_null() && !id.is_string() { return Err(malformed()); }
    Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
        "outputs":[{"kind":"text","role":"answer","text":content}],
        "data":{"model":model,"providerRequestId":id,"finishReason":reason,"reasoningContent":reasoning,"assistantMessageJson":serde_json::to_string(message).map_err(|_|malformed())?},"usage":usage(response)?}))
}

const STREAM_WIRE: Wire = Wire::OpenAi;


fn managed_http_stream_failure(error: &host::HostError) -> Failure {
    let value = serde_json::to_value(error).expect("host error");
    let code = value["code"].as_str().unwrap_or("");
    let diagnostic = host::diagnostic(error);
    match code {
        "PERMISSION_DENIED" => Failure::new(
            "PERMISSION_DENIED",
            format!("Managed HTTP denied: {diagnostic}; no retry attempted"),
        ),
        "TIMEOUT" => Failure::new(
            "TIMEOUT",
            format!("Managed HTTP deadline exhausted: {diagnostic}; no retry attempted"),
        ),
        "CANCELLED" => Failure::new(
            "CANCELLED",
            format!("Managed HTTP cancelled: {diagnostic}; no retry attempted"),
        ),
        "INVALID_INPUT" => Failure::new(
            "UPSTREAM_ERROR",
            format!("Managed HTTP stream incomplete: {diagnostic}; no retry attempted"),
        ),
        other => Failure::new(
            "ACCEPTANCE_UNKNOWN",
            format!(
                "Managed HTTP did not return a complete response ({other}): {diagnostic}; no retry attempted"
            ),
        ),
    }
}

fn submit(h: &mut dyn Host, request: &Invocation, payload: &Value) -> Result<Value, Failure> {
    let turn = payload["input"].get("agentTurn");
    let mut body = if let Some(turn) = turn {
        let model = payload["modelId"].as_str().ok_or_else(|| invalid("Missing model"))?;
        let operation = payload["operationId"].as_str().ok_or_else(|| invalid("Missing operation"))?;
        if !matches!((model, operation), (FLASH, FLASH_OPERATION) | (PRO, OPERATION)) { return Err(invalid("Unknown selected model or operation")); }
        let mut turn = agent::decode_turn(turn).map_err(|message| invalid(&message))?;
        agent::check_media(&turn,(if model == FLASH { MAX_IMAGES } else { 0 },MAX_IMAGE_BYTES),(0,0)).map_err(|msg| invalid(&msg))?;
        agent::resolve_media(&mut turn, |kind,id| {
            if model != FLASH || kind != "image" { return Err("The selected model has no image input".into()); }
            let data = image_data_url(h, payload, id).map_err(|e| e.message)?;
            agent::data_url_source(&data)
        }).map_err(|message| invalid(&message))?;
        let mut body = agent::request(agent::Wire::OpenAi, model, &turn, 393216)
            .map_err(|message| invalid(&message))?;
        text_stream::configure(STREAM_WIRE, &mut body);
        if turn["action"] == "measure" { return Ok(agent::measured(&body)); }
        if turn["action"] == "prepare" { return Ok(agent::prepared(&body)); }
        body
    } else { request_body(payload, |id| image_data_url(h, payload, id))? };
    text_stream::configure(STREAM_WIRE, &mut body);
    let bytes = serde_json::to_vec(&body).map_err(|_| invalid("Request is not serializable"))?;
    if bytes.len() > MAX_REQUEST_BYTES { return Err(invalid("DeepSeek request exceeds 48 MiB")); }
    let http_body = if bytes.len() > 1_048_576 || payload["media"].as_array().is_some_and(|media| !media.is_empty()) {
        let handle: String = host::call(h, "host-media.create", &json!({"kind":"file","mimeHint":"application/octet-stream"}))
            .map_err(|_| invalid("Could not stage the image request"))?;
        for chunk in bytes.chunks(MEDIA_CHUNK_BYTES) {
            let _: Value = host::call(h, "host-media.write", &json!({"handle":handle,"bytes":chunk}))
                .map_err(|_| invalid("Could not write the image request"))?;
        }
        let _: Value = host::call(h, "host-media.finish", &json!({"handle":handle}))
            .map_err(|_| invalid("Could not finish the image request"))?;
        json!({"kind":"media","handle":handle})
    } else {
        json!({"kind":"bytes","bytes":bytes})
    };
    let config = &payload["configuration"];
    let base = text(config,"endpointBaseUrl").map_err(|_| invalid("Explicit endpointBaseUrl is required"))?;
    let credential = text(config,"credentialRef").map_err(|_| invalid("Explicit credentialRef is required"))?;
    if credential.is_empty() { return Err(invalid("credentialRef must not be empty")); }
    let policy: Value = serde_json::from_str(include_str!("../protocol/schema-policy.json")).expect("published SDK policy");
    let args = json!({"plan":{"method":"POST","url":format!("{}/chat/completions",base.trim_end_matches('/')),
        "headers":[{"name":"Content-Type","value":"application/json"}],
        "generatedHeaders":[{"kind":"bearer","name":"Authorization","targetField":"Authorization"}],
        "body":http_body,
        "sink":{"kind":"buffer","maxBytes":policy["limits"]["maxBufferedHttpBytes"]},"timeoutMs":request.r#budget_ms},"credential":credential});
    let reply = text_stream::receive(STREAM_WIRE, h, request,&args)
        .map_err(|error| managed_http_stream_failure(&error))?;
    let status = reply.status;
    if !(200..300).contains(&status) {
        let summary = http_error_summary(status, &reply.body);
        if turn.is_some() {
            return Ok(agent::http_error(status, &reply.headers, &summary));
        }
        let value = &reply.body;
        let mut failure = Failure::new(
            match status {
                401 | 403 => "UNAUTHORIZED",
                429 => "RATE_LIMITED",
                _ => "UPSTREAM_ERROR",
            },
            format!("{summary}; no retry attempted"),
        );
        failure.vendor = value["error"]["code"].as_str().map(str::to_string)
            .or_else(|| value["error"]["type"].as_str().map(str::to_string))
            .or_else(|| value["error"]["code"].as_i64().map(|v| v.to_string()));
        failure.request = value["id"].as_str().or_else(|| value["request_id"].as_str()).map(str::to_string);
        return Err(failure);
    }
    let value = reply.body;
    if let Some(error) = value.get("error").filter(|e|!e.is_null()) {
        let mut failure=Failure::new("UPSTREAM_ERROR","DeepSeek reported a business failure; no retry attempted");
        failure.vendor=error["code"].as_str().map(str::to_string).or_else(||error["code"].as_i64().map(|v|v.to_string()));
        failure.request=value["id"].as_str().map(str::to_string);return Err(failure);
    }
    if turn.is_some() {
        if value["model"] != payload["modelId"] { return Err(malformed()); }
        return agent::completed_turn(agent::Wire::OpenAi, &value, status).map_err(|_| malformed()); }
    complete(&value, payload["modelId"].as_str().ok_or_else(||invalid("modelId is required"))?)
}

pub struct DeepseekText;
impl Adapter for DeepseekText {
    fn invoke(request: Invocation, h: &mut dyn Host) -> Response {
        let result = (|| {
            let payload: Value=serde_json::from_str(&request.r#payload_json).map_err(|_|invalid("Payload is not JSON"))?;
            let operation = serde_json::to_value(&request.r#operation).expect("typed operation");
            match operation.as_str() {
                Some("capabilities") => Ok(capabilities()),
                Some("probe") if payload["kind"]=="package_validation" => Ok(json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]})),
                Some("submit") => submit(h,&request,&payload),
                _ => Err(Failure::new("UNSUPPORTED_FEATURE","This text operation has no asynchronous, upload or tool execution lifecycle")),
            }
        })();
        match result {
            Ok(value)=>guest::completed_response(&request,&value).expect("serializable public response"),
            Err(error)=>serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,"error":{"code":error.code,"message":error.message,"retryable":false,"vendorCode":error.vendor,"vendorRequestId":error.request}})).expect("public error"),
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(DeepseekText);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_models_and_effective_parameters_are_explicit() {
        for (model, operation) in [(FLASH, FLASH_OPERATION), (PRO, OPERATION)] {
            let mut payload=json!({"modelId":model,"operationId":operation,"input":{"messages":[{"role":"user","content":"原文\n\n🐻"}],"parameters":{"thinking":false,"temperature":0.7,"maxTokens":128}}});
            let wire=request_body(&payload, |_| unreachable!()).unwrap();assert_eq!(wire["model"],model);assert_eq!(wire["messages"],payload["input"]["messages"]);
            assert_eq!(wire["thinking"]["type"],"disabled");assert_eq!(wire["max_tokens"],128);
            payload["input"]["parameters"]["thinking"]=json!(true);assert!(request_body(&payload, |_| unreachable!()).is_err());
            payload["input"]["parameters"].as_object_mut().unwrap().remove("temperature");
            assert_eq!(request_body(&payload, |_| unreachable!()).unwrap()["thinking"]["type"],"enabled");
            payload["input"]["parameters"]["effort"] = json!("medium");
            assert!(request_body(&payload, |_| unreachable!()).is_err());
            payload["input"]["parameters"]["effort"] = json!("high");
            payload["input"]["parameters"]["thinking"] = json!(false);
            assert!(request_body(&payload, |_| unreachable!()).is_err());
            payload["input"]["parameters"].as_object_mut().unwrap().remove("effort");
            payload["input"]["parameters"]["topP"]=json!(0.8);assert!(request_body(&payload, |_| unreachable!()).is_err());
        }
    }
    #[test]
    fn only_flash_projects_images_in_original_message_order() {
        let mut payload = json!({"modelId":FLASH,"operationId":FLASH_OPERATION,"input":{
            "messages":[{"role":"user","content":[{"type":"text","text":"看图"},{"type":"image","mediaId":"image-1","detail":"low"}]}],
            "imageMedia":["image-1"],"parameters":{}
        }});
        let body = request_body(&payload, |id| { assert_eq!(id, "image-1"); Ok("data:image/png;base64,YWJj".into()) }).unwrap();
        assert_eq!(body["messages"][0]["content"], json!([
            {"type":"text","text":"看图"},{"type":"image_url","image_url":{"url":"data:image/png;base64,YWJj","detail":"low"}}
        ]));
        payload["modelId"] = json!(PRO);
        payload["operationId"] = json!(OPERATION);
        assert!(request_body(&payload, |_| unreachable!()).is_err());
    }
    #[test]
    fn reported_zero_cache_usage_and_optional_reasoning_follow_the_public_result() {
        let response=json!({"id":"deepseek-fixture","model":"deepseek-flash","choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"独立包测试"}}],
            "usage":{"prompt_tokens":5,"completion_tokens":3,"total_tokens":8,"prompt_cache_hit_tokens":0,"prompt_cache_miss_tokens":5,"prompt_tokens_details":{"cached_tokens":0}}});
        let result=complete(&response,"deepseek-flash").unwrap();assert_eq!(result["outputs"][0]["text"],"独立包测试");assert!(result["data"]["reasoningContent"].is_null());
        assert_eq!(result["usage"]["measurements"][3],json!({"metric":"local.bgx.deepseek-text/cache_hit_input_tokens","unit":"tokens","amount":"0","source":"reported"}));
        assert!(complete(&response,"deepseek-v4-pro").is_err());
        let mut absent=response;absent.as_object_mut().unwrap().remove("usage");assert!(complete(&absent,"deepseek-flash").unwrap()["usage"].is_null());
    }

    #[test]
    fn agent_http_error_keeps_vendor_body_fields() {
        let body = json!({
            "error": {"message": "Insufficient Balance", "type": "insufficient_balance", "code": "invalid_request_error"},
            "id": "ds-req-9"
        });
        let message = http_error_summary(402, &body);
        assert!(message.contains("insufficient_balance") || message.contains("invalid_request_error"), "{message}");
        assert!(message.contains("Insufficient Balance"), "{message}");
        assert!(message.contains("ds-req-9"), "{message}");
        assert_ne!(message, "DeepSeek HTTP request failed");
        let envelope = agent::http_error(402, &json!([]), &message);
        assert_eq!(envelope["data"]["httpStatus"], 402);
        assert_eq!(envelope["data"]["errorMessage"], message);
    }
    #[test]
    fn managed_http_stream_failure_keeps_host_diagnostic_and_classifies_timeout() {
        let err: host::HostError = serde_json::from_value(serde_json::json!({
            "code": "TIMEOUT",
            "message": "HTTP request deadline exhausted"
        })).expect("host error shape");
        let failure = managed_http_stream_failure(&err);
        assert_eq!(failure.code, "TIMEOUT");
        assert!(failure.message.contains("HTTP request deadline exhausted"));
        assert!(failure.message.contains("no retry attempted"));

        let incomplete: host::HostError = serde_json::from_value(serde_json::json!({
            "code": "INVALID_INPUT",
            "message": "Incomplete or malformed upstream text stream"
        })).expect("host error shape");
        let failure = managed_http_stream_failure(&incomplete);
        assert_eq!(failure.code, "UPSTREAM_ERROR");
        assert!(failure.message.contains("Incomplete or malformed upstream text stream"));
    }

}

