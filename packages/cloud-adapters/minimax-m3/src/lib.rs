#![cfg_attr(target_arch = "wasm32", no_std)]
//! MiniMax HTTP semantics live only in this independent author package.
extern crate alloc;
use alloc::{format, string::{String, ToString}, vec, vec::Vec};
use bgx_adapter_v2_sdk::{text_stream, text_tools::Wire, guest, host, Adapter, Host, Invocation, Response};
#[path = "../../text-tools-v1/adapter.rs"]
mod agent;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PLUGIN: &str = "local.bgx.minimax-m3";
const OP_M3: &str = "local.bgx.minimax-m3/complete";
const OP_M4: &str = "local.bgx.minimax-m3/m4";
const OP_FLASH: &str = "local.bgx.minimax-m3/m31-flash";
const MODEL_M3: &str = "MiniMax-M3";
const MODEL_M4: &str = "MiniMax-M4";
const MODEL_FLASH: &str = "MiniMax-M3.1-Flash";
const INPUT_M3: &str = include_str!("../schemas/input.schema.json");
const INPUT_EFFORT: &str = include_str!("../schemas/input-effort.schema.json");
const CONFIG: &str = include_str!("../schemas/config.schema.json");
const OUTPUT: &str = include_str!("../schemas/output.schema.json");
const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const MAX_IMAGES: usize = 200;
const MAX_VIDEOS: usize = 20;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_VIDEO_BYTES: usize = 50 * 1024 * 1024;
const READ_CHUNK: u32 = 65536;

#[derive(Debug)]
struct Failure { code: &'static str, message: String, vendor: Option<String>, request: Option<String> }
impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), vendor: None, request: None }
    }
}
fn invalid(message: &str) -> Failure { Failure::new("INVALID_INPUT", message) }
fn malformed() -> Failure { Failure::new("UPSTREAM_ERROR", "MiniMax returned an invalid structured response; no retry attempted") }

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
    let mut parts = vec![format!("MiniMax HTTP {status}")];
    let kind = body["error"]["type"]
        .as_str()
        .or_else(|| body["error"]["code"].as_str())
        .map(str::to_string)
        .or_else(|| body["base_resp"]["status_code"].as_i64().map(|v| v.to_string()))
        .or_else(|| body["base_resp"]["status_code"].as_str().map(str::to_string));
    if let Some(kind) = kind.filter(|s| !s.is_empty()) {
        parts.push(format!("type={kind}"));
    }
    if let Some(message) = body["error"]["message"]
        .as_str()
        .or_else(|| body["base_resp"]["status_msg"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("message={}", clip_ascii_field(message, 240)));
    }
    if let Some(request_id) = body["request_id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("request_id={request_id}"));
    }
    if parts.len() == 1 {
        format!("MiniMax HTTP {status}; empty error body")
    } else {
        parts.join("; ")
    }
}
fn text_field<'a>(value: &'a Value, field: &str) -> Result<&'a str, Failure> {
    value[field].as_str().ok_or_else(malformed)
}
fn schema(id: &str, source: &str) -> Value {
    let digest: String = Sha256::digest(source.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    json!({"id":id,"digest":digest,"schemaJson":source})
}

struct ModelSpec { id: &'static str, local_id: &'static str, operation: &'static str, label: &'static str, effort: bool, max_output_tokens: u64 }

const MODELS: [ModelSpec; 3] = [
    ModelSpec { id: MODEL_M3, local_id: "chat", operation: OP_M3, label: "M3", effort: false, max_output_tokens: 524_288 },
    ModelSpec { id: MODEL_M4, local_id: "m4", operation: OP_M4, label: "M4", effort: true, max_output_tokens: 262_144 },
    ModelSpec { id: MODEL_FLASH, local_id: "m31-flash", operation: OP_FLASH, label: "M3.1-Flash", effort: true, max_output_tokens: 524_288 },
];

fn spec_for(model: &str, operation: &str) -> Result<&'static ModelSpec, Failure> {
    MODELS.iter().find(|item| item.id == model && item.operation == operation).ok_or_else(|| invalid("Unknown selected model or operation"))
}

fn operation_contract(spec: &ModelSpec, input: &Value, output: &Value) -> Value {
    let mut controls = vec![
        json!({"fieldPointer":"/messages","widget":"repeat","label":"对话消息","description":"按原顺序保留完整多轮文本、图片和视频","group":"输入"}),
        json!({"fieldPointer":"/imageMedia","widget":"media","label":"图片","description":"本地图片附件","group":"输入"}),
        json!({"fieldPointer":"/videoMedia","widget":"media","label":"视频","description":"本地视频附件","group":"输入"}),
        json!({"fieldPointer":"/parameters/maxTokens","widget":"integer","label":"输出上限","description":"max_tokens，思考 token 计入此上限","group":"参数"}),
    ];
    if spec.effort {
        controls.push(json!({"fieldPointer":"/parameters/effort","widget":"select","label":"思考深度","description":"low / medium / high / xhigh / max，省略时官方默认为 max；思考无法关闭","group":"参数"}));
    } else {
        controls.push(json!({"fieldPointer":"/parameters/thinking","widget":"toggle","label":"思考","description":"","group":"参数"}));
    }
    json!({
        "id":spec.operation,"version":1,"label":spec.label,
        "inputSchema":{"id":input["id"],"digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},"resumeSchema":null,
        "uiSchema":{"controls":controls},
        "mediaSlots":[
            {"role":"image","inputPointer":"/imageMedia","mediaKind":"image","minCount":0,"maxCount":MAX_IMAGES},
            {"role":"video","inputPointer":"/videoMedia","mediaKind":"video","minCount":0,"maxCount":MAX_VIDEOS}
        ],
        "outputSlots":[{"role":"answer","kind":"text","minCount":1,"maxCount":1}],
        "execution":{"mode":"synchronous","streaming":true,"cancellation":"unsupported","resumable":false,"remoteIdempotency":false}
    })
}

fn capability_contract(spec: &ModelSpec, input: &Value, config: &Value, output: &Value) -> Value {
    json!({
        "schemaVersion":2,"localId":spec.local_id,"capabilityKey":"text.generate","transportSlot":"text",
        "modelIds":[spec.id],
        "configurationSchema":{"id":"config","digest":config["digest"]},
        "operations":[operation_contract(spec, input, output)],
        "schemas":[input, config, output]
    })
}

pub fn capabilities() -> Value {
    let config = schema("config", CONFIG);
    let output = schema("output", &agent::output_schema(OUTPUT));
    let contracts: Vec<_> = MODELS.iter().map(|spec| {
        let (id, authored) = if spec.effort { ("input-effort", INPUT_EFFORT) } else { ("input", INPUT_M3) };
        let mut declaration = agent::input_schema(authored, spec.max_output_tokens, MAX_IMAGES, MAX_IMAGE_BYTES);
        if spec.effort {
            let mut document: Value = serde_json::from_str(&declaration).expect("text input schema");
            document["properties"]["agentTurn"]["properties"]["effort"] =
                document["properties"]["parameters"]["properties"]["effort"].clone();
            declaration = document.to_string();
        }
        let input = schema(id, &declaration);
        capability_contract(spec, &input, &config, &output)
    }).collect();
    json!({"schemaVersion":2,"pluginId":PLUGIN,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":contracts})
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < data.len() {
        let remain = data.len() - i;
        let b0 = data[i];
        let b1 = if remain > 1 { data[i + 1] } else { 0 };
        let b2 = if remain > 2 { data[i + 2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if remain > 1 { out.push(TABLE[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char); } else { out.push('='); }
        if remain > 2 { out.push(TABLE[(b2 & 63) as usize] as char); } else { out.push('='); }
        i += 3;
    }
    out
}

fn image_mime(value: &str) -> Result<&str, Failure> {
    match value {
        "image/jpeg" | "image/jpg" => Ok("image/jpeg"),
        "image/png" | "image/gif" | "image/webp" => Ok(value),
        _ => Err(invalid("Unsupported image format; JPEG, PNG, GIF, and WEBP are allowed")),
    }
}
fn video_mime(value: &str) -> Result<&str, Failure> {
    match value {
        "video/mp4" | "video/quicktime" | "video/x-msvideo" | "video/x-matroska" | "video/avi" | "video/mkv" => Ok(value),
        _ => Err(invalid("Unsupported video format; MP4, AVI, MOV, and MKV are allowed")),
    }
}

fn listed_ids(input: &Value, field: &str) -> Result<Vec<String>, Failure> {
    match input.get(field) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(|| invalid("Media ID list must contain strings"))).collect(),
        Some(_) => Err(invalid("Media ID list must be an array")),
    }
}

fn read_lease(host: &mut dyn Host, media: &Value, media_id: &str, kind: &str, limit: usize) -> Result<(String, Vec<u8>), Failure> {
    let items = media.as_array().ok_or_else(|| invalid("Submit media leases are required for local attachments"))?;
    let mut matches = items.iter().filter(|item| item["id"] == media_id);
    let lease = matches.next().ok_or_else(|| invalid("Local attachment is missing a media lease"))?;
    if matches.next().is_some() { return Err(invalid("Duplicate media lease for the same attachment")); }
    if lease["kind"] != kind { return Err(invalid("Media lease kind does not match the content block")); }
    let handle = text_field(lease, "handle").map_err(|_| invalid("Media lease handle is required"))?;
    let info: Value = host::call(host, "host-media.info", &json!({"handle":handle})).map_err(|error| Failure::new("ACCEPTANCE_UNKNOWN", format!("Managed media info failed: {}", host::diagnostic(&error))))?;
    if info["kind"] != kind || info["id"] != media_id { return Err(invalid("Media lease does not match the declared attachment")); }
    let length: usize = info["byteLength"].as_str().or_else(|| lease["byteLength"].as_str()).ok_or_else(|| invalid("Media byte length is required"))?.parse().map_err(|_| invalid("Media byte length is invalid"))?;
    if length == 0 || length > limit { return Err(Failure::new("RESOURCE_UNAVAILABLE", format!("Attachment exceeds the {kind} size limit"))); }
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        let count = READ_CHUNK.min((length - bytes.len()) as u32);
        let part = host.read_media(handle, bytes.len() as u64, count).map_err(|error| Failure::new("ACCEPTANCE_UNKNOWN", format!("Managed media read failed: {}", host::diagnostic(&error))))?;
        if part.is_empty() || part.len() > count as usize { return Err(malformed()); }
        bytes.extend_from_slice(&part);
    }
    let raw = text_field(lease, "mime").map_err(|_| invalid("Media lease mime is required"))?;
    let mime = if kind == "image" { image_mime(raw)? } else { video_mime(raw)? };
    Ok((mime.to_string(), bytes))
}

fn media_source(host: &mut dyn Host, media: &Value, block: &Value, kind: &str, used_images: &mut Vec<String>, used_videos: &mut Vec<String>) -> Result<Value, Failure> {
    let has_id = block.get("mediaId").is_some();
    let has_url = block.get("url").is_some();
    if has_id == has_url { return Err(invalid("Each image or video block must use either mediaId or url")); }
    let mut source = if has_url {
        json!({"type":"url","url":text_field(block,"url").map_err(|_| invalid("url must be a string"))?})
    } else {
        let id = text_field(block, "mediaId").map_err(|_| invalid("mediaId must be a string"))?;
        let limit = if kind == "image" { MAX_IMAGE_BYTES } else { MAX_VIDEO_BYTES };
        let (mime, bytes) = read_lease(host, media, id, kind, limit)?;
        if kind == "image" { used_images.push(id.to_string()); } else { used_videos.push(id.to_string()); }
        json!({"type":"base64","media_type":mime,"data":base64_encode(&bytes)})
    };
    if let Some(detail) = block.get("detail") {
        let value = detail.as_str().ok_or_else(|| invalid("detail must be low, default, or high"))?;
        if !["low","default","high"].contains(&value) { return Err(invalid("detail must be low, default, or high")); }
        source["detail"] = json!(value);
    }
    if kind == "video" {
        if let Some(fps) = block.get("fps") {
            let value = fps.as_f64().ok_or_else(|| invalid("fps must be a number between 0.2 and 5"))?;
            if !(0.2..=5.0).contains(&value) { return Err(invalid("fps must be between 0.2 and 5")); }
            source["fps"] = json!(value);
        }
    }
    Ok(source)
}

fn project_content(host: &mut dyn Host, media: &Value, content: &Value, role: &str, reasoning: Option<&Value>, used_images: &mut Vec<String>, used_videos: &mut Vec<String>) -> Result<Value, Failure> {
    let mut blocks = Vec::new();
    if let Some(reasoning) = reasoning {
        if role != "assistant" || !reasoning.is_string() { return Err(invalid("Reasoning history belongs to assistant messages")); }
        blocks.push(json!({"type":"thinking","thinking":reasoning}));
    }
    match content {
        Value::String(text) => blocks.push(json!({"type":"text","text":text})),
        Value::Array(items) if !items.is_empty() => {
            for item in items {
                let kind = text_field(item, "type").map_err(|_| invalid("Content block type is required"))?;
                match kind {
                    "text" => blocks.push(json!({"type":"text","text":text_field(item,"text").map_err(|_| invalid("text block requires text"))?})),
                    "image" => {
                        if used_images.len() >= MAX_IMAGES { return Err(invalid("A request may include at most 200 images")); }
                        let source = media_source(host, media, item, "image", used_images, used_videos)?;
                        blocks.push(json!({"type":"image","source":source}));
                    }
                    "video" => {
                        if used_videos.len() >= MAX_VIDEOS { return Err(invalid("A request may include at most 20 videos")); }
                        let source = media_source(host, media, item, "video", used_images, used_videos)?;
                        blocks.push(json!({"type":"video","source":source}));
                    }
                    _ => return Err(invalid("Unsupported content block type")),
                }
            }
        }
        _ => return Err(invalid("content must be a string or a non-empty array of content blocks")),
    }
    Ok(Value::Array(blocks))
}

fn request_body(host: &mut dyn Host, payload: &Value) -> Result<Value, Failure> {
    let model = payload["modelId"].as_str().ok_or_else(|| invalid("modelId is required"))?;
    let operation = payload["operationId"].as_str().ok_or_else(|| invalid("operationId is required"))?;
    let spec = spec_for(model, operation)?;
    let input = payload["input"].as_object().ok_or_else(|| invalid("input must be an object"))?;
    if input.keys().any(|key| !["messages","parameters","imageMedia","videoMedia"].contains(&key.as_str())) { return Err(invalid("Unsupported text input field")); }
    let messages = input.get("messages").and_then(Value::as_array).filter(|items| !items.is_empty()).ok_or_else(|| invalid("messages must not be empty"))?;
    let image_ids = listed_ids(&payload["input"], "imageMedia")?;
    let video_ids = listed_ids(&payload["input"], "videoMedia")?;
    if image_ids.len() > MAX_IMAGES || video_ids.len() > MAX_VIDEOS { return Err(invalid("Attachment count exceeds the documented limit")); }
    let media = payload.get("media").cloned().unwrap_or(Value::Array(Vec::new()));
    let mut used_images = Vec::new();
    let mut used_videos = Vec::new();
    let mut system_parts = Vec::new();
    let mut projected = Vec::new();
    for message in messages {
        let fields = message.as_object().ok_or_else(|| invalid("message must be an object"))?;
        if fields.keys().any(|key| !["role","content","reasoningContent"].contains(&key.as_str())) { return Err(invalid("Unsupported message field")); }
        let role = text_field(message, "role")?;
        if !["system","user","assistant"].contains(&role) { return Err(invalid("Unsupported message role")); }
        let content = project_content(host, &media, &message["content"], role, message.get("reasoningContent"), &mut used_images, &mut used_videos)?;
        if role == "system" {
            if message.get("reasoningContent").is_some() { return Err(invalid("Reasoning history belongs to assistant messages")); }
            for block in content.as_array().unwrap() {
                if block["type"] != "text" { return Err(invalid("System messages may only contain text")); }
                system_parts.push(block["text"].as_str().unwrap().to_string());
            }
        } else {
            projected.push(json!({"role":role,"content":content}));
        }
    }
    if projected.is_empty() { return Err(invalid("At least one user or assistant message is required")); }
    for id in &image_ids {
        if !used_images.iter().any(|used| used == id) { return Err(invalid("imageMedia must list only attachments used in the messages")); }
    }
    for id in &used_images {
        if !image_ids.iter().any(|listed| listed == id) { return Err(invalid("Local image attachments must be listed in imageMedia")); }
    }
    for id in &video_ids {
        if !used_videos.iter().any(|used| used == id) { return Err(invalid("videoMedia must list only attachments used in the messages")); }
    }
    for id in &used_videos {
        if !video_ids.iter().any(|listed| listed == id) { return Err(invalid("Local video attachments must be listed in videoMedia")); }
    }
    let parameters = input.get("parameters").and_then(Value::as_object).ok_or_else(|| invalid("parameters must be an object"))?;
    let allowed = if spec.effort { ["maxTokens","effort","temperature"] } else { ["maxTokens","thinking","temperature"] };
    if parameters.keys().any(|key| !allowed.contains(&key.as_str())) {
        if spec.effort && parameters.contains_key("thinking") { return Err(invalid("This model requires adaptive thinking")); }
        if !spec.effort && parameters.contains_key("effort") { return Err(invalid("This model does not support adjusting thinking depth")); }
        return Err(invalid("Unsupported parameter; nothing was discarded"));
    }
    let thinking = match parameters.get("thinking") {
        Some(value) => value.as_bool().ok_or_else(|| invalid("thinking must be boolean"))?,
        None => true,
    };
    let mut body = json!({"model":spec.id,"messages":projected,"stream":false,"thinking":{"type":if thinking {"adaptive"} else {"disabled"}}});
    let max_tokens = match parameters.get("maxTokens") {
        Some(max) => max.as_u64().filter(|value| (1..=spec.max_output_tokens).contains(value)).ok_or_else(|| invalid("maxTokens is outside the documented range"))?,
        None => spec.max_output_tokens,
    };
    body["max_tokens"] = json!(max_tokens);
    if !system_parts.is_empty() { body["system"] = json!(system_parts.join("\n")); }
    apply_effort(spec, parameters.get("effort"), &mut body)?;
    if let Some(temperature) = parameters.get("temperature") {
        if temperature.as_f64() != Some(1.0) { return Err(invalid("This MiniMax model fixes temperature at 1; other values do not take effect")); }
        body["temperature"] = temperature.clone();
    }
    Ok(body)
}

fn usage(response: &Value) -> Result<Value, Failure> {
    let Some(usage) = response.get("usage").filter(|value| !value.is_null()) else { return Ok(Value::Null); };
    if !usage.is_object() { return Err(malformed()); }
    let mut measurements = Vec::new();
    for (pointer, metric, unit) in [
        ("/input_tokens","input_tokens","tokens"),
        ("/output_tokens","output_tokens","tokens"),
        ("/cache_read_input_tokens","cached_input_tokens","tokens"),
        ("/cache_creation_input_tokens","cache_creation_input_tokens","tokens"),
    ] {
        if let Some(value) = usage.pointer(pointer) {
            let amount = value.as_u64().ok_or_else(malformed)?;
            let metric = match metric { "cached_input_tokens"|"cache_creation_input_tokens" => format!("{PLUGIN}/{metric}"), _ => metric.to_string() };
            measurements.push(json!({"metric":metric,"unit":unit,"amount":amount.to_string(),"source":"reported"}));
        }
    }
    if let (Some(input), Some(output)) = (usage.get("input_tokens").and_then(Value::as_u64), usage.get("output_tokens").and_then(Value::as_u64)) {
        measurements.push(json!({"metric":"total_tokens","unit":"tokens","amount":(input + output).to_string(),"source":"reported"}));
    }
    if measurements.is_empty() { Ok(Value::Null) } else { Ok(json!({"measurements":measurements})) }
}

fn complete(response: &Value, model: &str) -> Result<Value, Failure> {
    if response["model"] != model { return Err(Failure::new("UPSTREAM_ERROR", "Returned model differs from the explicit selection")); }
    if response.get("role").is_some() && response["role"] != "assistant" { return Err(malformed()); }
    let reason = response.get("stop_reason").and_then(Value::as_str).ok_or_else(malformed)?;
    let mapped = match reason {
        "end_turn" | "stop_sequence" => "stop",
        "max_tokens" => "length",
        "content_filter" | "refusal" => "content_filter",
        "tool_use" => return Err(Failure::new("UNSUPPORTED_FEATURE", "This operation does not execute tool-call responses")),
        _ => return Err(Failure::new("UPSTREAM_ERROR", "MiniMax returned an unsupported stop reason")),
    };
    let content = response["content"].as_array().ok_or_else(malformed)?;
    let mut text_parts = Vec::new();
    let mut thinking_parts = Vec::new();
    for block in content {
        match block["type"].as_str() {
            Some("text") => text_parts.push(text_field(block, "text")?.to_string()),
            Some("thinking") => thinking_parts.push(text_field(block, "thinking")?.to_string()),
            Some("tool_use") => return Err(Failure::new("UNSUPPORTED_FEATURE", "This operation does not execute tool-call responses")),
            _ => return Err(malformed()),
        }
    }
    if text_parts.is_empty() && mapped != "length" { return Err(malformed()); }
    let reasoning = if thinking_parts.is_empty() { Value::Null } else { json!(thinking_parts.join("")) };
    let id = response.get("id").cloned().unwrap_or(Value::Null);
    if !id.is_null() && !id.is_string() { return Err(malformed()); }
    Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
        "outputs":[{"kind":"text","role":"answer","text":text_parts.join("")}],
        "data":{"model":model,"providerRequestId":id,"finishReason":mapped,"reasoningContent":reasoning,"assistantMessageJson":serde_json::to_string(&response["content"]).map_err(|_|malformed())?},"usage":usage(response)?}))
}

const STREAM_WIRE: Wire = Wire::Anthropic;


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

fn apply_effort(spec: &ModelSpec, effort: Option<&Value>, body: &mut Value) -> Result<(), Failure> {
    if let Some(effort) = effort {
        if !spec.effort { return Err(invalid("This model does not support adjusting thinking depth")); }
        let value = effort.as_str().ok_or_else(|| invalid("effort must be a documented thinking-depth grade"))?;
        if value == "none" { return Err(invalid("effort cannot be none; this model requires adaptive thinking")); }
        if !EFFORTS.contains(&value) { return Err(invalid("effort must be low, medium, high, xhigh, or max")); }
        body["output_config"] = json!({"effort":value});
    }
    Ok(())
}

fn submit(h: &mut dyn Host, request: &Invocation, payload: &Value) -> Result<Value, Failure> {
    let turn = payload["input"].get("agentTurn");
    let mut body = if let Some(turn) = turn {
        let model = payload["modelId"].as_str().ok_or_else(|| invalid("Missing model"))?;
        let operation = payload["operationId"].as_str().ok_or_else(|| invalid("Missing operation"))?;
        let spec = spec_for(model, operation)?;
        let mut record = turn.clone();
        let effort = record.as_object_mut().ok_or_else(|| invalid("Invalid agentTurn"))?.remove("effort");
        let mut turn = agent::decode_turn(&record).map_err(|message| invalid(&message))?;
        agent::check_media(&turn,(MAX_IMAGES,MAX_IMAGE_BYTES),(MAX_VIDEOS,MAX_VIDEO_BYTES)).map_err(|msg| invalid(&msg))?;
        agent::resolve_media(&mut turn, |kind,id| {
            let (mime, bytes) = read_lease(h, &payload["media"], id, kind, if kind == "image" { MAX_IMAGE_BYTES } else { MAX_VIDEO_BYTES }).map_err(|e| e.message)?;
            Ok(json!({"type":"base64","media_type":mime,"data":base64_encode(&bytes)}))
        }).map_err(|message| invalid(&message))?;
        let mut body = agent::request(agent::Wire::Anthropic, model, &turn, spec.max_output_tokens)
            .map_err(|message| invalid(&message))?;
        apply_effort(spec, effort.as_ref(), &mut body)?;
        if model == MODEL_M3 { body["thinking"] = json!({"type":"disabled"}); }
        text_stream::configure(STREAM_WIRE, &mut body);
        if turn["action"] == "measure" { return Ok(agent::measured(&body)); }
        if turn["action"] == "prepare" { return Ok(agent::prepared(&body)); }
        body
    } else { request_body(h, payload)? };
    let model = payload["modelId"].as_str().ok_or_else(|| invalid("modelId is required"))?;
    let config = &payload["configuration"];
    let base = text_field(config, "endpointBaseUrl").map_err(|_| invalid("Explicit endpointBaseUrl is required"))?;
    let credential = text_field(config, "credentialRef").map_err(|_| invalid("Explicit credentialRef is required"))?;
    if credential.is_empty() { return Err(invalid("credentialRef must not be empty")); }
    let policy: Value = serde_json::from_str(include_str!("../protocol/schema-policy.json")).expect("published SDK policy");
    text_stream::configure(STREAM_WIRE, &mut body);
    let bytes = serde_json::to_vec(&body).map_err(|_| invalid("Request is not serializable"))?;
    let request_body = if bytes.len() <= 1_048_576 {
        json!({"kind":"bytes","bytes":bytes})
    } else {
        let handle: String = host::call(h, "host-media.create", &json!({"kind":"file","mimeHint":"application/octet-stream"}))
            .map_err(|_| invalid("Could not stage request body"))?;
        for chunk in bytes.chunks(65536) {
            h.write_media(&handle, chunk)
                .map_err(|_| invalid("Could not write request body"))?;
        }
        let _: Value = host::call(h, "host-media.finish", &json!({"handle":handle})).map_err(|_| invalid("Could not finish request body"))?;
        json!({"kind":"media","handle":handle})
    };
    let args = json!({"plan":{"method":"POST","url":format!("{}/v1/messages",base.trim_end_matches('/')),
        "headers":[{"name":"Content-Type","value":"application/json"}],
        "generatedHeaders":[{"kind":"bearer","name":"Authorization","targetField":"Authorization"}],
        "body":request_body,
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
        failure.vendor = value["error"]["type"].as_str().or_else(|| value["error"]["code"].as_str()).map(str::to_string)
            .or_else(|| value["base_resp"]["status_code"].as_i64().map(|v| v.to_string()));
        failure.request = value["request_id"].as_str().or_else(|| value["id"].as_str()).map(str::to_string);
        return Err(failure);
    }
    let value = reply.body;
    if turn.is_some() { return agent_reply(value, model, status); }
    complete(&value, model)
}

fn agent_reply(mut value: Value, model: &str, status: u64) -> Result<Value, Failure> {
    if value["model"] != model { return Err(invalid("Returned MiniMax model differs from the selected model")); }
    if value["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str()).any(|t| t.lines().any(|line| line.trim_start().starts_with("]<]minimax[>[<tool_call>"))) {
        value["stop_reason"] = json!("invalid_tool_markup");
    }
    agent::completed_turn(agent::Wire::Anthropic, &value, status).map_err(|_| malformed())
}

pub struct MinimaxM3;
impl Adapter for MinimaxM3 {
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
bgx_adapter_v2_sdk::export_adapter!(MinimaxM3);

#[cfg(test)]
mod tests {
    use super::*;
    use bgx_adapter_v2_sdk::HostPortCallV2;

    struct NoMediaHost;
    impl Host for NoMediaHost {
        fn call(&mut self, _call: HostPortCallV2) -> Result<Value, host::HostError> {
            panic!("text-only tests must not read media");
        }
    }

    fn payload(model: &str, operation: &str, parameters: Value) -> Value {
        json!({"modelId":model,"operationId":operation,"input":{"messages":[{"role":"system","content":"原样保留"},{"role":"user","content":"中文 API 测试"}],"parameters":parameters},"media":[]})
    }


    #[test]
    fn agent_wire_and_capabilities_share_the_model_output_limit() {
        let caps = capabilities();
        for (index, spec) in MODELS.iter().enumerate() {
            let turn = json!({"profile":"text-tools-v1","action":"prepare","system":"","tools":[],"messages":[{"role":"user","content":[{"type":"text","text":"test"}]}]});
            let body = agent::request(agent::Wire::Anthropic, spec.id, &turn, spec.max_output_tokens).unwrap();
            let input: Value = serde_json::from_str(caps["capabilityContracts"][index]["schemas"][0]["schemaJson"].as_str().unwrap()).unwrap();
            let limits = &input["$defs"]["agentLimits"]["properties"];
            assert_eq!(body["max_tokens"], limits["maxOutputTokens"]["const"]);
            assert!(limits.get("defaultOutputTokens").is_none());
        }
    }

    #[test]
    fn tool_markup_in_plain_text_is_preserved_and_rejected() {
        let reply = json!({"model":MODEL_M3,"role":"assistant","content":[{"type":"text","text":"]<]minimax[>[<tool_call>"}],"stop_reason":"end_turn","usage":{"output_tokens":11}});
        let result = agent_reply(reply, MODEL_M3, 200).unwrap();
        let turn: Value = serde_json::from_str(result["data"]["agentTurnJson"].as_str().unwrap()).unwrap();
        assert_eq!(turn["stop_reason"], "invalid_tool_markup");
        assert_eq!(turn["usage"]["output_tokens"], 11);
    }
    #[test]
    fn lists_one_text_generate_contract_per_model() {
        let caps = capabilities();
        let contracts = caps["capabilityContracts"].as_array().expect("contracts");
        assert_eq!(contracts.len(), 3);
        let expected = [
            ("chat", MODEL_M3, OP_M3),
            ("m4", MODEL_M4, OP_M4),
            ("m31-flash", MODEL_FLASH, OP_FLASH),
        ];
        for (contract, (local_id, model, operation)) in contracts.iter().zip(expected) {
            assert_eq!(contract["localId"], local_id);
            assert_eq!(contract["capabilityKey"], "text.generate");
            assert_eq!(contract["modelIds"], json!([model]));
            let operations = contract["operations"].as_array().expect("operations");
            assert_eq!(operations.len(), 1);
            assert_eq!(operations[0]["id"], operation);
            assert_eq!(operations[0]["label"], MODELS.iter().find(|item| item.operation == operation).unwrap().label);
            let input: Value = serde_json::from_str(contract["schemas"][0]["schemaJson"].as_str().unwrap()).unwrap();
            let declared = input.pointer("/properties/parameters/properties/thinking/type");
            assert_eq!(declared.and_then(Value::as_str), (model == MODEL_M3).then_some("boolean"));
            let controls = operations[0]["uiSchema"]["controls"].as_array().unwrap();
            assert_eq!(controls.iter().any(|control| control["fieldPointer"] == "/parameters/thinking" && control["widget"] == "toggle"), model == MODEL_M3);
        }
    }

    #[test]
    fn projects_anthropic_text_requests_with_model_specific_thinking() {
        let mut host = NoMediaHost;
        let body = request_body(&mut host, &payload(MODEL_M3, OP_M3, json!({"maxTokens":32}))).unwrap();
        assert_eq!(body["model"], MODEL_M3);
        assert_eq!(body["system"], "原样保留");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"][0]["text"], "中文 API 测试");
        assert_eq!(body["max_tokens"], 32);
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert!(body.get("output_config").is_none());
        let missing = request_body(&mut host, &payload(MODEL_M4, OP_M4, json!({}))).unwrap();
        assert_eq!(missing["max_tokens"], MODELS[1].max_output_tokens);
        assert_eq!(request_body(&mut host, &payload(MODEL_M4, OP_M4, json!({"effort":"low"}))).unwrap()["output_config"]["effort"], "low");
        assert!(request_body(&mut host, &payload(MODEL_M4, OP_M4, json!({"effort":"none"}))).is_err());
        for (enabled, kind) in [(true, "adaptive"), (false, "disabled")] {
            let body = request_body(&mut host, &payload(MODEL_M3, OP_M3, json!({"thinking":enabled}))).unwrap();
            assert_eq!(body["thinking"]["type"], kind);
        }
        assert!(request_body(&mut host, &payload(MODEL_M3, OP_M3, json!({"thinking":"disabled"}))).is_err());
        assert!(request_body(&mut host, &payload(MODEL_M4, OP_M4, json!({"thinking":false}))).is_err());
        assert!(request_body(&mut host, &payload(MODEL_FLASH, OP_FLASH, json!({"thinking":false}))).is_err());
        assert!(request_body(&mut host, &payload(MODEL_M3, OP_M3, json!({"effort":"low"}))).is_err());
        assert!(request_body(&mut host, &payload(MODEL_FLASH, OP_FLASH, json!({"temperature":0.7}))).is_err());
        let url = json!({"modelId":MODEL_M4,"operationId":OP_M4,"input":{"messages":[{"role":"user","content":[{"type":"text","text":"看这张图"},{"type":"image","url":"https://example.com/a.png","detail":"low"}]}],"parameters":{"maxTokens":16}},"media":[]});
        let projected = request_body(&mut host, &url).unwrap();
        assert_eq!(projected["messages"][0]["content"][1]["type"], "image");
        assert_eq!(projected["messages"][0]["content"][1]["source"]["url"], "https://example.com/a.png");
        assert_eq!(projected["messages"][0]["content"][1]["source"]["detail"], "low");
    }

    #[test]
    fn reports_anthropic_usage_and_thinking_without_estimation() {
        let response = json!({"id":"request-1","model":MODEL_M4,"role":"assistant","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"思考"},{"type":"text","text":"你好"}],"usage":{"input_tokens":4,"output_tokens":3,"cache_read_input_tokens":1}});
        let result = complete(&response, MODEL_M4).unwrap();
        assert_eq!(result["outputs"][0]["text"], "你好");
        assert_eq!(result["data"]["reasoningContent"], "思考");
        assert_eq!(result["data"]["finishReason"], "stop");
        assert_eq!(result["usage"]["measurements"][0]["amount"], "4");
        let mut no_usage = response.clone();
        no_usage.as_object_mut().unwrap().remove("usage");
        assert!(complete(&no_usage, MODEL_M4).unwrap()["usage"].is_null());
        let mut length = response.clone();
        length["stop_reason"] = json!("max_tokens");
        length["content"] = json!([{"type":"thinking","thinking":"未写完"}]);
        assert_eq!(complete(&length, MODEL_M4).unwrap()["data"]["finishReason"], "length");
        let mut wrong = response;
        wrong["model"] = json!("different");
        assert!(complete(&wrong, MODEL_M4).is_err());
    }

    #[test]
    fn base64_roundtrip_padding() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
    }

    #[test]
    fn agent_http_error_keeps_vendor_body_fields() {
        let body = json!({
            "type": "error",
            "error": {"type": "overloaded_error", "message": "The server is overloaded"},
            "request_id": "req-abc-123"
        });
        let message = http_error_summary(500, &body);
        assert!(message.contains("overloaded_error"), "{message}");
        assert!(message.contains("The server is overloaded"), "{message}");
        assert!(message.contains("req-abc-123"), "{message}");
        assert_ne!(message, "MiniMax HTTP request failed");
        let envelope = agent::http_error(500, &json!([]), &message);
        assert_eq!(envelope["data"]["httpStatus"], 500);
        assert_eq!(envelope["data"]["errorMessage"], message);
        let base_resp = json!({"base_resp": {"status_code": 1008, "status_msg": "rate limited"}});
        let base_message = http_error_summary(429, &base_resp);
        assert!(base_message.contains("1008"), "{base_message}");
        assert!(base_message.contains("rate limited"), "{base_message}");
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
