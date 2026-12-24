#![cfg_attr(target_arch = "wasm32", no_std)]
//! ComfyUI Qwen Image 2.1 text generation and ordered multi-reference editing.
//! Uses the native Export (API) result; provenance and the single-image derivative are in SOURCE.json.
//! Platform/node/HTTP semantics stay inside this package. No application source is required.
extern crate alloc;
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PLUGIN_ID: &str = "local.bgx.comfy-qwen-image-21-i2i-bf16";
const MAX_REFERENCES: usize = 16;
const INT8_OPERATION: &str = "local.bgx.comfy-qwen-image-21-i2i-bf16/qwen-i2i-int8";
const INT8_MODEL: &str = "qwen-image-2.1-edit-int8";
// Preserve the original BF16 selection identity across upgrades.
const MODEL_ID: &str = "qwen-image-2.1-single-edit";
const OPERATION: &str = "local.bgx.comfy-qwen-image-21-i2i-bf16/qwen-i2i";
const TEXT_OPERATION: &str = "local.bgx.comfy-qwen-image-21-i2i-bf16/qwen-t2i";
const INT8_TEXT_OPERATION: &str = "local.bgx.comfy-qwen-image-21-i2i-bf16/qwen-t2i-int8";
const TEXT_MODEL: &str = "qwen-image-2.1-t2i-bf16";
const INT8_TEXT_MODEL: &str = "qwen-image-2.1-t2i-int8";
/// Direct-prompt graph derived from ComfyUI Export (API); exact file digest is recorded in SOURCE.json.
const GRAPH: &str = include_str!("workflow-api.json");
const PROMPT_NODE: &str = "459:474";
const PROMPT_KEY: &str = "prompt";
const SEED_NODE: &str = "459:458"; // KSampler
const OUTPUT_NODE: &str = "461"; // SaveImageAdvanced
const MAX_PROMPT: usize = 8000;
const MAX_SEED: u64 = 9007199254740991;
const INPUT_SCHEMA: &str = include_str!("../schemas/input.json");
const OUTPUT_SCHEMA: &str = r#"{"type":"object","properties":{"description":{"type":"string"}},"required":["description"],"additionalProperties":false}"#;
const CONFIG_SCHEMA: &str = r#"{"type":"object","properties":{"endpointBaseUrl":{"type":"string","minLength":1}},"required":["endpointBaseUrl"],"additionalProperties":false}"#;
const RESUME_SCHEMA: &str = include_str!("../schemas/resume.json");

type Outcome<T> = Result<T, Failure>;
struct Failure {
    code: &'static str,
    message: &'static str,
    vendor: Option<String>,
    request: Option<String>,
}
fn fail(code: &'static str, message: &'static str) -> Failure {
    Failure {
        code,
        message,
        vendor: None,
        request: None,
    }
}
fn malformed() -> Failure {
    fail(
        "UPSTREAM_ERROR",
        "ComfyUI returned an unexpected structured response",
    )
}
fn text<'a>(v: &'a Value, key: &str) -> Outcome<&'a str> {
    v.get(key).and_then(Value::as_str).ok_or_else(malformed)
}
fn number(v: &Value, key: &str) -> Outcome<u64> {
    v.get(key).and_then(Value::as_u64).ok_or_else(malformed)
}
fn policy(_name: &str) -> u64 {
    1_048_576
} // protocol/schema-policy.json limits.maxBufferedHttpBytes
fn port(h: &mut dyn Host, method: &str, args: Value) -> Outcome<Value> {
    host::call(h, method, &args).map_err(|e| {
        let v = serde_json::to_value(&e).expect("public host error");
        let code = match v["code"].as_str() {
            Some("TIMEOUT") => "TIMEOUT",
            Some("INVALID_INPUT") => "INVALID_INPUT",
            Some("PERMISSION_DENIED") => "PERMISSION_DENIED",
            _ => "RESOURCE_UNAVAILABLE",
        };
        fail(
            code,
            "A managed host operation failed; no retry was attempted",
        )
    })
}
fn schema(id: &str, source: &str) -> Value {
    let digest: String = Sha256::digest(source.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    json!({"id":id,"digest":digest,"schemaJson":source})
}
fn capabilities() -> Value {
    let input = schema("input", INPUT_SCHEMA);
    let mut text_fields: Value = serde_json::from_str(INPUT_SCHEMA).expect("input schema");
    text_fields["properties"].as_object_mut().unwrap().remove("referenceImages");
    text_fields["required"].as_array_mut().unwrap().retain(|v| v != "referenceImages");
    let text_input = schema("input", &text_fields.to_string());
    let bf16_schema = |original: &Value| {
        let mut fields: Value = serde_json::from_str(original["schemaJson"].as_str().unwrap()).unwrap();
        let props = &mut fields["properties"]["advanced"]["properties"];
        props["cacheDevice"] = json!({"type":"string","enum":["cpu","auto","gpu","off"],"default":"cpu","title":"KV 缓存位置"});
        props["cacheDtype"] = json!({"type":"string","enum":["default","int8","int4"],"default":"default","title":"KV 缓存精度"});
        schema("input", &fields.to_string())
    };
    let output = schema("output", OUTPUT_SCHEMA);
    let config = schema("config", CONFIG_SCHEMA);
    let resume = schema("resume", RESUME_SCHEMA);
    let contract = |local: &str, model: &str, operation: &str, label: &str| {
        let text_only = matches!(operation, TEXT_OPERATION | INT8_TEXT_OPERATION);
        let input = if text_only { &text_input } else { &input };
        let bf16 = matches!(operation, OPERATION | TEXT_OPERATION);
        let input = if bf16 { bf16_schema(input) } else { input.clone() };
        let mut result = json!({
            "schemaVersion":2,"localId":local,"capabilityKey":"image.generate","transportSlot":"image","modelIds":[model],
            "configurationSchema":{"id":"config","digest":config["digest"]},
            "operations":[{"id":operation,"version":1,"label":label,
                "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
                "resumeSchema":{"id":"resume","digest":resume["digest"]},
                "uiSchema":{"controls":[
                    {"fieldPointer":"/referenceImages","widget":"repeat","label":"参考图","description":"按顺序提供 1–16 张图片","group":"Input"},
                    {"fieldPointer":"/prompt","widget":"multiline","label":"Prompt","description":"","group":"Input"},
                    {"fieldPointer":"/seed","widget":"number","label":"Seed","description":"","group":"Input"},
                    {"fieldPointer":"/width","widget":"number","label":"Width","description":"","group":"Input"},
                    {"fieldPointer":"/height","widget":"number","label":"Height","description":"","group":"Input"},
                    {"fieldPointer":"/negativePrompt","widget":"multiline","label":"Negative prompt","description":"","group":"Input"},
                    {"fieldPointer":"/advanced/steps","widget":"number","label":"Steps","description":"","group":"Advanced"}]},
                "mediaSlots":[{"role":"referenceImages","inputPointer":"/referenceImages","mediaKind":"image","minCount":1,"maxCount":MAX_REFERENCES}],
                "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false},
                "outputSlots":[{"role":"artifact","kind":"image","minCount":1,"maxCount":1}]}],
            "schemas":[input,output,config,resume]
        });
        if bf16 {
            let controls = result["operations"][0]["uiSchema"]["controls"].as_array_mut().unwrap();
            for (key, label) in [("cacheDevice","KV 缓存位置"), ("cacheDtype","KV 缓存精度")] {
                controls.push(json!({"fieldPointer":format!("/advanced/{key}"),"widget":"select","label":label,"description":"","group":"Advanced"}));
            }
        }
        if text_only {
            let op = &mut result["operations"][0];
            op["mediaSlots"] = json!([]);
            op["uiSchema"]["controls"].as_array_mut().unwrap()
                .retain(|control| control["fieldPointer"] != "/referenceImages");
        }
        result
    };
    json!({"schemaVersion":2,"pluginId":PLUGIN_ID,"pluginVersion":env!("CARGO_PKG_VERSION"),
    "capabilityContracts":[
        contract("qwen-i2i", MODEL_ID, OPERATION, "千问 Image 2.1 BF16 · 图生图"),
        contract("qwen-i2i-int8", INT8_MODEL, INT8_OPERATION, "千问 Image 2.1 INT8 · 图生图"),
        contract("qwen-t2i", TEXT_MODEL, TEXT_OPERATION, "千问 Image 2.1 BF16 · 文生图"),
        contract("qwen-t2i-int8", INT8_TEXT_MODEL, INT8_TEXT_OPERATION, "千问 Image 2.1 INT8 · 文生图")
    ]})
}
fn base(config: &Value) -> Outcome<String> {
    let b = text(config, "endpointBaseUrl")
        .map_err(|_| fail("INVALID_INPUT", "configuration.endpointBaseUrl is required"))?;
    if !(b.starts_with("http://") || b.starts_with("https://")) || b.ends_with('/') {
        return Err(fail(
            "INVALID_INPUT",
            "endpointBaseUrl must be an absolute http(s) origin without trailing slash",
        ));
    }
    Ok(b.to_string())
}
fn http(
    h: &mut dyn Host,
    method: &str,
    url: String,
    body: Option<&Value>,
    sink: Value,
    budget: u64,
) -> Outcome<Value> {
    let (body, headers) = match body {
        Some(v) => (
            json!({"kind":"bytes","bytes":serde_json::to_vec(v).map_err(|_| malformed())?}),
            vec![json!({"name":"Content-Type","value":"application/json"})],
        ),
        None => (json!({"kind":"none"}), vec![]),
    };
    port(
        h,
        "host-http.execute",
        json!({"plan":{"method":method,"url":url,"headers":headers,"generatedHeaders":[],"body":body,"sink":sink,"timeoutMs":budget},"credential":null}),
    )
}
fn buffered_json(response: &Value) -> Option<Value> {
    let bytes: Vec<u8> = serde_json::from_value(response["payload"]["bytes"].clone()).ok()?;
    serde_json::from_slice(&bytes).ok()
}
fn get_json(h: &mut dyn Host, url: String, budget: u64) -> Outcome<Value> {
    let r = http(
        h,
        "GET",
        url,
        None,
        json!({"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")}),
        budget,
    )?;
    let status = number(&r, "status")?;
    let v = buffered_json(&r).ok_or_else(malformed)?;
    if status != 200 {
        return Err(Failure {
            code: "UPSTREAM_ERROR",
            message: "ComfyUI rejected the read request",
            vendor: Some(format!("HTTP_{status}")),
            request: None,
        });
    }
    Ok(v)
}
fn probe(h: &mut dyn Host, p: &Value, budget: u64) -> Outcome<Value> {
    match text(p, "kind")? {
        "package_validation" => Ok(
            json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
        ),
        "connectivity" => {
            let stats = get_json(
                h,
                format!("{}/system_stats", base(&p["configuration"])?),
                budget,
            )?;
            if !stats["system"]["comfyui_version"].is_string() {
                return Err(malformed());
            }
            Ok(
                json!({"packageValid":true,"connection":"ready","authentication":"not_checked","resources":"not_checked","issues":[]}),
            )
        }
        _ => Err(fail("INVALID_INPUT", "Unknown probe kind")),
    }
}
/// Validates all mapped inputs before any network effect.
#[derive(Clone, Copy)]
enum Mode { Edit, Text }

fn build_graph(input: &Value, int8: bool, mode: Mode) -> Outcome<Value> {
    let count = match mode {
        Mode::Edit => reference_ids(input)?.len(),
        Mode::Text if input.get("referenceImages").is_some() =>
            return Err(fail("INVALID_INPUT", "Text generation takes no reference images")),
        Mode::Text => 0,
    };
    let obj = input
        .as_object()
        .ok_or_else(|| fail("INVALID_INPUT", "input must be an object"))?;
    if obj.keys().any(|k| {
        ![
            "prompt",
            "seed",
            "width",
            "height",
            "negativePrompt",
            "advanced",
            "referenceImages",
        ]
        .contains(&k.as_str())
    }) {
        return Err(fail("INVALID_INPUT", "unknown image input"));
    }
    let prompt = obj
        .get("prompt")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("INVALID_INPUT", "prompt must be a string"))?;
    if prompt.trim().is_empty() || prompt.chars().count() > MAX_PROMPT {
        return Err(fail("INVALID_INPUT", "prompt must be 1..8000 characters"));
    }
    let seed = obj
        .get("seed")
        .and_then(Value::as_u64)
        .ok_or_else(|| fail("INVALID_INPUT", "seed must be a non-negative integer"))?;
    if seed > MAX_SEED {
        return Err(fail("INVALID_INPUT", "seed exceeds 2^53-1"));
    }
    let width = number(input, "width").map_err(|_| fail("INVALID_INPUT", "width is required"))?;
    let height =
        number(input, "height").map_err(|_| fail("INVALID_INPUT", "height is required"))?;
    if [width, height]
        .iter()
        .any(|v| *v < 256 || *v > 4096 || *v % 8 != 0)
    {
        return Err(fail(
            "INVALID_INPUT",
            "dimensions must be 256..4096, multiple of 8",
        ));
    }
    let advanced = input["advanced"]
        .as_object()
        .ok_or_else(|| fail("INVALID_INPUT", "advanced.steps is required"))?;
    let steps = advanced
        .get("steps")
        .and_then(Value::as_u64)
        .ok_or_else(|| fail("INVALID_INPUT", "steps must be an integer"))?;
    if advanced.keys().any(|k| k != "steps" && (int8 || !matches!(k.as_str(), "cacheDevice" | "cacheDtype")))
        || !(1..=50).contains(&steps) {
        return Err(fail(
            "INVALID_INPUT",
            "advanced must contain steps in 1..50",
        ));
    }
    let negative = match input.get("negativePrompt") {
        None => "",
        Some(v) => v
            .as_str()
            .ok_or_else(|| fail("INVALID_INPUT", "negativePrompt must be a string"))?,
    };
    if negative.chars().count() > MAX_PROMPT {
        return Err(fail(
            "INVALID_INPUT",
            "negativePrompt exceeds 8000 characters",
        ));
    }
    let mut g: Value = serde_json::from_str(GRAPH).expect("frozen graph");
    for (node, key) in [(PROMPT_NODE, PROMPT_KEY), (SEED_NODE, "seed")] {
        if g[node]["inputs"].get(key).is_none() {
            return Err(fail(
                "INTERNAL_ERROR",
                "frozen graph is missing a mapped input",
            ));
        }
    }
    g[PROMPT_NODE]["inputs"][PROMPT_KEY] = json!(prompt);
    g[SEED_NODE]["inputs"]["seed"] = json!(seed);
    g["459:456"]["inputs"]["width"] = json!(width);
    g["459:456"]["inputs"]["height"] = json!(height);
    g[SEED_NODE]["inputs"]["steps"] = json!(steps);
    g["459:474"]["inputs"]["negative_prompt"] = json!(negative);
    if int8 {
        g["459:451"]["inputs"]["unet_name"] = json!("qwen_image_2.1_int8_convrot.safetensors");
        g["459:453"]["inputs"]["clip_name"] = json!("qwen3vl_8b_int8_convrot.safetensors");
    } else {
        for (field, key, options) in [
            ("cacheDevice", "device", &["cpu", "auto", "gpu", "off"][..]),
            ("cacheDtype", "dtype", &["default", "int8", "int4"][..]),
        ] {
            let value = match advanced.get(field) {
                None => options[0],
                Some(v) => v.as_str().filter(|s| options.contains(s))
                    .ok_or_else(|| fail("INVALID_INPUT", "Invalid Qwen KV cache option"))?,
            };
            g["459:469"]["inputs"][key] = json!(value);
        }
        g["459:451"]["inputs"]["unet_name"] = json!("qwen_image_2.1_bf16.safetensors");
        g["459:453"]["inputs"]["clip_name"] = json!("qwen3vl_8b_bf16.safetensors");
    }
    if matches!(mode, Mode::Text) {
        // T2I has no image conditioning. VAE is only used by the decoder.
        let nodes = g.as_object_mut().unwrap();
        for id in ["470", "472", "459:468"] { nodes.remove(id); }
        let encoder = g[PROMPT_NODE]["inputs"].as_object_mut().unwrap();
        encoder.remove("images.image_1");
        encoder.remove("vae");
        g[PROMPT_NODE]["inputs"]["resolution"] = json!(1024);
        g[SEED_NODE]["inputs"]["latent_image"] = json!(["459:456", 0]);
        return Ok(g);
    }
    // TextEncodeQwenImage21 consumes image_1, image_2, ... in numeric order.
    for index in 0..count {
        let node = image_node(index);
        g[&node] = json!({"class_type":"LoadImage","inputs":{}});
        g["459:474"]["inputs"][format!("images.image_{}", index + 1)] = json!([node, 0]);
    }
    g["459:468"]["inputs"]["switch"] = json!(true);
    Ok(g)
}
fn image_node(index: usize) -> String {
    if index == 0 {
        "470".into()
    } else {
        (500 + index).to_string()
    }
}
fn reference_ids(input: &Value) -> Outcome<Vec<&str>> {
    let refs = input["referenceImages"]
        .as_array()
        .filter(|r| (1..=MAX_REFERENCES).contains(&r.len()))
        .ok_or_else(|| fail("INVALID_INPUT", "Provide 1 to 16 ordered original images"))?;
    let mut ids = Vec::new();
    for reference in refs {
        let object = reference
            .as_object()
            .filter(|r| r.len() == 1)
            .ok_or_else(|| fail("INVALID_INPUT", "Reference must contain only mediaId"))?;
        let id = object
            .get("mediaId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| fail("INVALID_INPUT", "Reference mediaId is required"))?;
        if ids.contains(&id) {
            return Err(fail(
                "INVALID_INPUT",
                "Each reference needs its own media identity",
            ));
        }
        ids.push(id);
    }
    Ok(ids)
}
/// Verify the complete lease set before the first upload. Input order alone determines roles.
fn reference_media<'a>(p: &'a Value, ids: &[&str]) -> Outcome<Vec<&'a Value>> {
    let media = p["media"]
        .as_array()
        .filter(|m| m.len() == ids.len())
        .ok_or_else(|| fail("INVALID_INPUT", "Every reference requires a media lease"))?;
    ids.iter()
        .map(|id| {
            let matching: Vec<_> = media
                .iter()
                .filter(|m| m["id"] == *id && m["kind"] == "image")
                .collect();
            if matching.len() != 1 {
                return Err(fail(
                    "INVALID_INPUT",
                    "An original image has no unique matching lease",
                ));
            }
            let item = matching[0];
            for key in ["fileName", "handle", "mime"] {
                if text(item, key)?.is_empty() {
                    return Err(fail(
                        "INVALID_INPUT",
                        "Original lease metadata is incomplete",
                    ));
                }
            }
            Ok(item)
        })
        .collect()
}
fn upload_reference(
    h: &mut dyn Host,
    configuration: &Value,
    media: &Value,
    budget: u64,
) -> Outcome<String> {
    let body = json!({"kind":"multipart","parts":[
        {"kind":"file","name":"image","fileName":text(media,"fileName")?,"handle":text(media,"handle")?,"mime":text(media,"mime")?},
        {"kind":"field","name":"type","value":"input"}]});
    let args = json!({"plan":{"method":"POST","url":format!("{}/upload/image",base(configuration)?),
        "headers":[],"generatedHeaders":[],"body":body,"sink":{"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")},"timeoutMs":budget},"credential":null});
    let response = port(h, "host-http.execute", args).map_err(|_| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Upload response was lost; no retry was attempted",
        )
    })?;
    let value = buffered_json(&response).ok_or_else(malformed)?;
    if number(&response, "status")? != 200 {
        return Err(fail(
            "UPSTREAM_ERROR",
            "ComfyUI rejected the original image upload",
        ));
    }
    let name = text(&value, "name")?;
    if name.is_empty() {
        return Err(malformed());
    }
    Ok(match value.get("subfolder").and_then(Value::as_str) {
        Some(sub) if !sub.is_empty() => format!("{sub}/{name}"),
        _ => name.to_string(),
    })
}
fn persist_accepted(h: &mut dyn Host, request: &Invocation, accepted: &Value) -> Outcome<()> {
    let read = port(
        h,
        "host-checkpoint.read",
        json!({"requestId":request.r#request_id}),
    )?;
    let mut checkpoint: Value =
        serde_json::from_str(text(&read, "valueJson")?).map_err(|_| malformed())?;
    let old = text(&read, "revision")?.to_string();
    let revision = old
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(malformed)?;
    checkpoint["revision"] = json!(revision.to_string());
    checkpoint["state"] = json!("accepted");
    checkpoint["vendorTaskId"] = accepted["vendorTaskId"].clone();
    checkpoint["resumeToken"] = accepted["resumeToken"].clone();
    checkpoint["result"] = accepted.clone();
    port(h, "host-checkpoint.write", json!({"requestId":request.r#request_id,"expectedRevision":old,"valueJson":checkpoint.to_string()})).map_err(|_| Failure {
        code: "ACCEPTANCE_UNKNOWN", message: "ComfyUI accepted the prompt but checkpoint storage failed; do not resubmit",
        vendor: Some("CHECKPOINT_COMMIT_FAILED".into()), request: accepted["vendorTaskId"].as_str().map(str::to_string),
    })?;
    Ok(())
}
fn submit(h: &mut dyn Host, request: &Invocation, p: &Value) -> Outcome<Value> {
    let (int8, mode) = match (text(p, "operationId")?, text(p, "modelId")?) {
        (OPERATION, MODEL_ID) => (false, Mode::Edit),
        (INT8_OPERATION, INT8_MODEL) => (true, Mode::Edit),
        (TEXT_OPERATION, TEXT_MODEL) => (false, Mode::Text),
        (INT8_TEXT_OPERATION, INT8_TEXT_MODEL) => (true, Mode::Text),
        _ => return Err(fail("INVALID_INPUT", "Unknown operation or model")),
    };
    let mut graph = build_graph(&p["input"], int8, mode)?;
    let media = match mode {
        Mode::Edit => reference_media(p, &reference_ids(&p["input"])?)?,
        Mode::Text if p.get("media").is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)) => vec![],
        Mode::Text => return Err(fail("INVALID_INPUT", "Unexpected media in text generation")),
    };
    let url = format!("{}/prompt", base(&p["configuration"])?);
    for (index, item) in media.into_iter().enumerate() {
        let name = upload_reference(h, &p["configuration"], item, request.r#budget_ms)?;
        graph[image_node(index)]["inputs"]["image"] = json!(name);
    }
    let body = json!({"prompt":graph,"client_id":request.r#request_id});
    // Exactly one POST; any transport loss or unreadable reply is ACCEPTANCE_UNKNOWN (never resubmitted).
    let r = http(
        h,
        "POST",
        url,
        Some(&body),
        json!({"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")}),
        request.r#budget_ms,
    )
    .map_err(|_| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response was lost or interrupted; do not resubmit",
        )
    })?;
    let status = number(&r, "status").map_err(|_| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response is incomplete; do not resubmit",
        )
    })?;
    let v = buffered_json(&r).ok_or_else(|| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response is not JSON; do not resubmit",
        )
    })?;
    if status != 200 {
        let vendor = v["error"]["type"].as_str().map(str::to_string);
        return Err(Failure {
            code: if (400..500).contains(&status) {
                "INVALID_INPUT"
            } else {
                "UPSTREAM_ERROR"
            },
            message: "ComfyUI rejected the prompt",
            vendor,
            request: None,
        });
    }
    let id = v
        .get("prompt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            fail(
                "ACCEPTANCE_UNKNOWN",
                "Submit reply lacks prompt_id; do not resubmit",
            )
        })?;
    if v.get("node_errors")
        .and_then(Value::as_object)
        .is_some_and(|o| !o.is_empty())
    {
        return Err(malformed());
    }
    let accepted = json!({"kind":"accepted","vendorTaskId":id,"appliedParams":null,"resumeToken":{"requestId":request.r#request_id,"width":p["input"]["width"],"height":p["input"]["height"]},"usage":null});
    persist_accepted(h, request, &accepted)?;
    Ok(accepted)
}
fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char)
        } else {
            o.push_str(&format!("%{b:02X}"))
        }
    }
    o
}
fn query_result(
    status: &str,
    outputs: Vec<Value>,
    description: String,
    token: Value,
    vendor: Option<String>,
    details: Value,
) -> Value {
    let failure = match status {
        "failed" => {
            json!({"category":"vendorTaskFailed","message":"The ComfyUI prompt failed","vendorCode":vendor,"details":details})
        }
        _ => Value::Null,
    };
    json!({"status":status,"outputs":outputs,"data":{"description":description},"usage":null,
        "progress":if matches!(status,"queued"|"running"){json!({"fraction":null,"message":status})}else{Value::Null},
        "terminalFailure":failure,"resumeToken":token})
}
fn in_queue(list: &Value, id: &str) -> bool {
    list.as_array().is_some_and(|a| {
        a.iter()
            .any(|e| e.get(1).and_then(Value::as_str) == Some(id))
    })
}
/// PNG signature + IHDR width/height from the real downloaded bytes (not from the file name).
fn png_dims(bytes: &[u8]) -> Option<(u64, u64)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 24 || bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as u64;
    let hgt = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as u64;
    Some((w, hgt))
}
fn download(
    h: &mut dyn Host,
    base: &str,
    image: &Value,
    budget: u64,
) -> Outcome<Value> {
    if image["type"] != "output" {
        return Err(fail(
            "UPSTREAM_ERROR",
            "Selected output is not a saved output image",
        ));
    }
    let name = text(image, "filename")?;
    let sub = image.get("subfolder").and_then(Value::as_str).unwrap_or("");
    let url = format!(
        "{base}/view?filename={}&subfolder={}&type=output",
        pct(name),
        pct(sub)
    );
    let r = http(h, "GET", url, None, json!({"kind":"media"}), budget)?;
    let status = number(&r, "status")?;
    if status != 200 {
        return Err(Failure {
            code: "UPSTREAM_ERROR",
            message: "ComfyUI did not return the output image",
            vendor: Some(format!("HTTP_{status}")),
            request: None,
        });
    }
    let handle = text(&r["payload"], "handle")?.to_string();
    let stat = port(h, "host-media.info", json!({"handle":handle}))?;
    let head = h.read_media(&handle, 0, 32).map_err(|e| {
        let v = serde_json::to_value(&e).expect("public host error");
        let code = match v["code"].as_str() {
            Some("TIMEOUT") => "TIMEOUT",
            Some("INVALID_INPUT") => "INVALID_INPUT",
            Some("PERMISSION_DENIED") => "PERMISSION_DENIED",
            _ => "RESOURCE_UNAVAILABLE",
        };
        fail(
            code,
            "A managed host operation failed; no retry was attempted",
        )
    })?;
    if png_dims(&head).is_none() {
        return Err(fail(
            "UPSTREAM_ERROR",
            "Downloaded output is not a PNG image",
        ));
    }
    if stat["kind"] != "image" || stat["byteLength"] == "0" {
        return Err(fail(
            "UPSTREAM_ERROR",
            "Downloaded media is not a non-empty image",
        ));
    }
    Ok(
        json!({"kind":"media","role":"artifact","media":{"id":stat["id"],"kind":stat["kind"],"handle":handle,"mime":stat["mime"],"fileName":stat["fileName"],"byteLength":stat["byteLength"]}}),
    )
}
// /free applies to the whole instance. Never interrupt work or call it on a remote origin.
// ComfyUI consumes the flags between prompts. An accepted request is not proof of reclamation.
fn release_idle(h: &mut dyn Host, origin: &str, budget: u64) -> &'static str {
    let Some(authority) = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) else {
        return "skipped";
    };
    let (host, port) = authority.split_once(':').unwrap_or((authority, "80"));
    if !matches!(host, "127.0.0.1" | "localhost") || port.parse::<u16>().is_err() || budget < 5000 {
        return "skipped";
    }
    let Ok(info) = get_json(h, format!("{origin}/prompt"), 1500) else { return "unknown" };
    match info["exec_info"]["queue_remaining"].as_u64() {
        Some(0) => (),
        Some(_) => return "busy",
        None => return "unknown",
    }
    let result = http(h, "POST", format!("{origin}/free"),
        Some(&json!({"unload_models":true,"free_memory":true})),
        json!({"kind":"buffer","maxBytes":4096}), 1500);
    match result {
        Ok(r) if number(&r, "status").ok() == Some(200) => "requested",
        _ => "unavailable",
    }
}

fn query(h: &mut dyn Host, request: &Invocation, p: &Value) -> Outcome<Value> {
    if !matches!(text(p, "operationId")?, OPERATION | INT8_OPERATION | TEXT_OPERATION | INT8_TEXT_OPERATION) {
        return Err(fail("INVALID_INPUT", "Unknown operation"));
    }
    let base = base(&p["configuration"])?;
    let id = text(p, "vendorTaskId")?.to_string();
    let budget = request.r#budget_ms;
    let history = get_json(h, format!("{base}/history/{}", pct(&id)), budget)?;
    let token = p["resumeToken"].clone();
    let Some(entry) = history.get(&id) else {
        let q = get_json(h, format!("{base}/queue"), budget)?;
        let status = if in_queue(&q["queue_running"], &id) {
            "running"
        } else if in_queue(&q["queue_pending"], &id) {
            "queued"
        } else {
            return Err(Failure {
                code: "UPSTREAM_ERROR",
                message: "Prompt is neither in history nor in the queue",
                vendor: Some("PROMPT_NOT_FOUND".into()),
                request: Some(id),
            });
        };
        return Ok(query_result(
            status,
            vec![],
            format!("ComfyUI prompt {id}: {status}"),
            token,
            None,
            json!({"promptId":id}),
        ));
    };
    let st = text(&entry["status"], "status_str")?;
    match st {
        "success" => {
            if entry["status"]["completed"] != true {
                return Err(malformed());
            }
            let images = entry["outputs"][OUTPUT_NODE]["images"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if images.len() != 1 {
                return Err(Failure {
                    code: "UPSTREAM_ERROR",
                    message: "Prompt completed without exactly one image on the frozen output node",
                    vendor: Some("OUTPUT_MISSING".into()),
                    request: Some(id),
                });
            }
            let media = download(h, &base, &images[0], budget)?;
            let mut details = json!({"promptId":id,"outputNode":OUTPUT_NODE});
            if matches!(p["operationId"].as_str(), Some(OPERATION | TEXT_OPERATION)) {
                details["memoryRelease"] = json!(release_idle(h, &base, budget));
            }
            Ok(query_result(
                "succeeded",
                vec![media],
                format!("ComfyUI prompt {id}: success"),
                token,
                None,
                details,
            ))
        }
        "error" => {
            let vendor = entry["status"]["messages"]
                .as_array()
                .and_then(|m| {
                    m.iter()
                        .find(|e| e.get(0) == Some(&json!("execution_error")))
                })
                .and_then(|e| e[1]["exception_type"].as_str())
                .map(str::to_string)
                .or(Some("execution_error".to_string()));
            Ok(query_result(
                "failed",
                vec![],
                format!("ComfyUI prompt {id}: error"),
                token,
                vendor,
                json!({"promptId":id}),
            ))
        }
        _ => Err(malformed()),
    }
}
fn finish(request: &Invocation, result: Outcome<Value>) -> Response {
    match result {
        Ok(value) => guest::completed_response(request, &value).expect("standard serializable result"),
        Err(e) => serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,"error":{"code":e.code,"message":e.message,"retryable":false,"vendorCode":e.vendor,"vendorRequestId":e.request}})).expect("public error"),
    }
}
pub struct ComfyImageEdit;
impl Adapter for ComfyImageEdit {
    fn invoke(request: Invocation, h: &mut dyn Host) -> Response {
        let value = serde_json::to_value(&request).expect("typed invocation");
        let result = (|| {
            let p: Value = serde_json::from_str(&request.r#payload_json)
                .map_err(|_| fail("INVALID_INPUT", "Payload is not JSON"))?;
            match text(&value, "operation")? {
                "capabilities" => Ok(capabilities()),
                "probe" => probe(h, &p, request.r#budget_ms),
                "submit" => submit(h, &request, &p),
                "query" => query(h, &request, &p),
                _ => Err(fail("UNSUPPORTED_FEATURE", "Only capabilities, probe, submit and query are implemented; remote cancel is unsupported")),
            }
        })();
        finish(&request, result)
    }
}
bgx_adapter_v2_sdk::export_adapter!(ComfyImageEdit);

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> Value {
        json!({"prompt":"make the book red","seed":7,"width":768,"height":512,"negativePrompt":"blurry","advanced":{"steps":12},"referenceImages":[{"mediaId":"original-1"}]})
    }
    #[test]
    fn graph_maps_confirmed_image_inputs() {
        let original: Value = serde_json::from_str(GRAPH).unwrap();
        let g = build_graph(&input(), false, Mode::Edit).ok().unwrap();
        assert_eq!(g[PROMPT_NODE]["inputs"][PROMPT_KEY], "make the book red");
        assert_eq!(g[SEED_NODE]["inputs"]["seed"], 7);
        assert_eq!(g[SEED_NODE]["inputs"]["steps"], 12);
        assert_eq!(g["459:456"]["inputs"]["width"], 768);
        assert_eq!(g["459:456"]["inputs"]["height"], 512);
        assert_eq!(g["459:474"]["inputs"]["negative_prompt"], "blurry");
        assert!(g["470"]["inputs"].get("image").is_none());
        assert_eq!(g["459:474"]["inputs"]["images.image_1"], json!(["470", 0]));
        assert!(g["459:474"]["inputs"].get("images.image_2").is_none());
        for node in ["459:451", "459:453", "459:454", OUTPUT_NODE] {
            assert_eq!(g[node], original[node]);
        }
        assert_eq!(
            g["459:451"]["inputs"]["unet_name"],
            "qwen_image_2.1_bf16.safetensors"
        );
        let int8 = build_graph(&input(), true, Mode::Edit).ok().unwrap();
        assert_eq!(
            int8["459:451"]["inputs"]["unet_name"],
            "qwen_image_2.1_int8_convrot.safetensors"
        );
        assert_eq!(
            int8["459:453"]["inputs"]["clip_name"],
            "qwen3vl_8b_int8_convrot.safetensors"
        );
    }
    #[test]
    fn invalid_inputs_rejected_before_network() {
        for (key, value) in [
            ("referenceImages", json!([])),
            ("referenceImages", json!([{"mediaId":"a"},{"mediaId":"a"}])),
            ("prompt", json!("")),
            ("seed", json!(-1)),
            ("width", json!(513)),
            ("height", json!(0)),
            ("advanced", json!({"steps":51})),
            ("advanced", json!({"steps":12,"hidden":1})),
        ] {
            let mut bad = input();
            bad[key] = value;
            assert!(build_graph(&bad, false, Mode::Edit).is_err(), "{key}");
        }
        let mut bad = input();
        bad["unknown"] = json!(1);
        assert!(build_graph(&bad, false, Mode::Edit).is_err());
    }
    #[test]
    fn missing_original_never_becomes_text_to_image() {
        let mut value = input();
        value.as_object_mut().unwrap().remove("referenceImages");
        assert!(build_graph(&value, false, Mode::Edit).is_err());
    }
    #[derive(Default)]
    struct MockHost {
        uploads: Vec<String>,
        prompts: Vec<Value>,
    }
    impl Host for MockHost {
        fn call(
            &mut self,
            call: bgx_adapter_v2_sdk::HostPortCallV2,
        ) -> Result<Value, host::HostError> {
            let v = serde_json::to_value(call).unwrap();
            let data = match v["method"].as_str().unwrap() {
                "host-checkpoint.read" => return Ok(json!({"revision":"1","valueJson":"{}"})),
                "host-checkpoint.write" => return Ok(json!({})),
                "host-http.execute" => {
                    let plan = &v["args"]["plan"];
                    match plan["url"].as_str().unwrap() {
                        "http://127.0.0.1:8188/upload/image" => {
                            let file = &plan["body"]["parts"][0];
                            self.uploads.push(file["handle"].as_str().unwrap().into());
                            json!({"name":file["fileName"], "subfolder":"input"})
                        }
                        "http://127.0.0.1:8188/prompt" => {
                            let bytes: Vec<u8> =
                                serde_json::from_value(plan["body"]["bytes"].clone()).unwrap();
                            self.prompts.push(
                                serde_json::from_slice::<Value>(&bytes).unwrap()["prompt"].clone(),
                            );
                            json!({"prompt_id":"task-1","node_errors":{}})
                        }
                        url => panic!("unexpected url {url}"),
                    }
                }
                method => panic!("unexpected host call {method}"),
            };
            Ok(json!({"status":200,"payload":{"bytes":serde_json::to_vec(&data).unwrap()}}))
        }
    }

    fn request() -> Invocation {
        serde_json::from_value(
            json!({"protocolVersion":2,"operation":"submit","profileId":"test",
            "capabilitySlot":"image","requestId":"test","budgetMs":60000,"payloadJson":"{}",
            "bindingId":"test","negotiatedVersion":2,"enabledFeatures":[]}),
        )
        .unwrap()
    }
    fn payload(n: usize, int8: bool) -> Value {
        let mut fields = input();
        fields["referenceImages"] = json!((1..=n)
            .map(|i| json!({"mediaId":format!("id-{i}")}))
            .collect::<Vec<_>>());
        fields["prompt"] = json!("  图1作为底图，图10作为参考。\n保留标牌「ABC」。  ");
        let media = (1..=n)
            .rev()
            .map(|i| {
                json!({"id":format!("id-{i}"),"kind":"image","handle":format!("handle-{i}"),
            "mime":"image/png","fileName":format!("{i}.png")})
            })
            .collect::<Vec<_>>();
        json!({"input":fields,"operationId":if int8 { INT8_OPERATION } else { OPERATION },
            "modelId":if int8 { INT8_MODEL } else { MODEL_ID },"media":media,
            "configuration":{"endpointBaseUrl":"http://127.0.0.1:8188"}})
    }

    #[test]
    fn text_operations_submit_one_unconditioned_graph_and_never_upload() {
        let catalog = capabilities();
        let contracts = catalog["capabilityContracts"].as_array().unwrap();
        assert_eq!(contracts.len(), 4);
        for (int8, id, model) in [(false, TEXT_OPERATION, TEXT_MODEL), (true, INT8_TEXT_OPERATION, INT8_TEXT_MODEL)] {
            let contract = contracts.iter().find(|c| c["operations"][0]["id"] == id).unwrap();
            assert_eq!(contract["modelIds"], json!([model]));
            assert_eq!(contract["operations"][0]["mediaSlots"], json!([]));
            assert!(!contract.to_string().contains("referenceImages"));
            let mut p = payload(0, int8);
            p["operationId"] = json!(id);
            p["modelId"] = json!(model);
            p["input"]["seed"] = json!(0);
            let mut h = MockHost::default();
            assert!(submit(&mut h, &request(), &p).is_err());
            p["input"].as_object_mut().unwrap().remove("referenceImages");
            p["media"] = payload(1, int8)["media"].clone();
            assert!(submit(&mut h, &request(), &p).is_err());
            p["media"] = json!([]);
            assert!(submit(&mut h, &request(), &p).is_ok());
            assert!(h.uploads.is_empty());
            assert_eq!(h.prompts.len(), 1);
            let graph = &h.prompts[0];
            let edit = build_graph(&input(), int8, Mode::Edit).ok().unwrap();
            for node in ["459:451","459:453","459:454","459:456",OUTPUT_NODE] {
                assert_eq!(graph[node], edit[node]);
            }
            assert_eq!(graph[SEED_NODE]["inputs"]["seed"], 0);
            assert_eq!(graph[SEED_NODE]["inputs"]["steps"], 12);
            assert_eq!(graph[SEED_NODE]["inputs"]["latent_image"], json!(["459:456",0]));
            assert_eq!(graph[PROMPT_NODE]["inputs"]["prompt"], p["input"]["prompt"]);
            assert_eq!(graph[PROMPT_NODE]["inputs"]["negative_prompt"], "blurry");
            assert!(graph[PROMPT_NODE]["inputs"].get("vae").is_none());
            for name in ["LoadImage","ImageCompare","images.image_","ComfySwitchNode"] {
                assert!(!graph.to_string().contains(name));
            }
        }
    }

    #[test]
    fn both_encoders_upload_in_request_order_and_send_the_exact_prompt_once() {
        for int8 in [false, true] {
            for n in [1, 2, 9, 10, 16] {
                let mut h = MockHost::default();
                let p = payload(n, int8);
                assert!(submit(&mut h, &request(), &p).is_ok(), "{n}");
                assert_eq!(h.prompts.len(), 1);
                let g = &h.prompts[0];
                assert_eq!(g[PROMPT_NODE]["inputs"]["prompt"], p["input"]["prompt"]);
                assert!(!g.to_string().contains("TextGenerate"));
                assert!(!g.to_string().contains("pe_i2i"));
                assert_eq!(
                    g["459:453"]["inputs"]["clip_name"],
                    if int8 {
                        "qwen3vl_8b_int8_convrot.safetensors"
                    } else {
                        "qwen3vl_8b_bf16.safetensors"
                    }
                );
                assert_eq!(
                    g["459:451"]["inputs"]["unet_name"],
                    if int8 {
                        "qwen_image_2.1_int8_convrot.safetensors"
                    } else {
                        "qwen_image_2.1_bf16.safetensors"
                    }
                );
                assert_eq!(h.uploads.len(), n);
                assert_eq!(
                    g.as_object()
                        .unwrap()
                        .values()
                        .filter(|node| node["class_type"] == "LoadImage")
                        .count(),
                    n
                );
                for i in 1..=n {
                    assert_eq!(h.uploads[i - 1], format!("handle-{i}"));
                    let node = &g[PROMPT_NODE]["inputs"][format!("images.image_{i}")][0];
                    assert_eq!(
                        g[node.as_str().unwrap()]["inputs"]["image"],
                        format!("input/{i}.png")
                    );
                }
            }
        }
    }

    #[test]
    fn reject_before_uploading_if_selection_or_last_lease_is_invalid() {
        let mut missing = payload(10, true);
        missing["media"][0]["handle"] = json!("");
        let mut wrong = payload(1, true);
        wrong["operationId"] = json!(OPERATION);
        let mut duplicate = payload(2, false);
        duplicate["input"]["referenceImages"][1]["mediaId"] = json!("id-1");
        for p in [
            payload(0, false),
            payload(17, true),
            wrong,
            missing,
            duplicate,
        ] {
            let mut h = MockHost::default();
            assert!(submit(&mut h, &request(), &p).is_err());
            assert!(h.uploads.is_empty() && h.prompts.is_empty());
        }
    }

    struct QueryHost {
        png: Vec<u8>,
        pending: Value,
        frees: usize,
        status: u16,
    }
    impl Host for QueryHost {
        fn call(
            &mut self,
            call: bgx_adapter_v2_sdk::HostPortCallV2,
        ) -> Result<Value, host::HostError> {
            let v = serde_json::to_value(call).unwrap();
            let data = match v["method"].as_str().unwrap() {
                "host-http.execute" => {
                    let url = v["args"]["plan"]["url"].as_str().unwrap();
                    if url.ends_with("/prompt") {
                        assert_eq!(v["args"]["plan"]["method"], "GET");
                        json!({"exec_info":{"queue_remaining":self.pending}})
                    } else if url.ends_with("/free") {
                        let plan = &v["args"]["plan"];
                        assert_eq!(plan["method"], "POST");
                        let body: Vec<u8> = serde_json::from_value(plan["body"]["bytes"].clone()).unwrap();
                        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({"unload_models":true,"free_memory":true}));
                        self.frees += 1;
                        return Ok(json!({"status":self.status,"payload":{"bytes":[]}}));
                    } else if url.ends_with("/history/task-1") {
                        json!({"task-1":{"status":{"status_str":"success","completed":true},"outputs":{"461":{"images":[{"filename":"out.png","subfolder":"","type":"output"}]}}}})
                    } else if url.contains("/view?") {
                        return Ok(json!({"status":200,"payload":{"handle":"media-1"}}));
                    } else {
                        panic!("unexpected url {url}");
                    }
                }
                "host-media.info" => {
                    return Ok(json!({"id":"media-1","kind":"image","mime":"image/png","fileName":"out.png","byteLength":"64"}));
                }
                method => panic!("unexpected host call {method}"),
            };
            Ok(json!({"status":200,"payload":{"bytes":serde_json::to_vec(&data).unwrap()}}))
        }
        fn read_media(&mut self, _handle: &str, _offset: u64, _max: u32) -> Result<Vec<u8>, host::HostError> {
            Ok(self.png.clone())
        }
    }

    #[test]
    fn query_accepts_png_whose_size_differs_from_submitted_dimensions() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1920u32.to_be_bytes());
        png.extend_from_slice(&1088u32.to_be_bytes());
        let mut h = QueryHost { png, pending: json!(0), frees: 0, status: 503 };
        let request: Invocation = serde_json::from_value(
            json!({"protocolVersion":2,"operation":"query","profileId":"test",
            "capabilitySlot":"image","requestId":"test","budgetMs":60000,"payloadJson":"{}",
            "bindingId":"test","negotiatedVersion":2,"enabledFeatures":[]}),
        )
        .unwrap();
        let payload = json!({
            "operationId": OPERATION,
            "vendorTaskId": "task-1",
            "resumeToken": {"requestId":"test","width":1920,"height":1080},
            "configuration": {"endpointBaseUrl":"http://127.0.0.1:8188"}
        });
        let result = query(&mut h, &request, &payload).unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        assert_eq!(h.frees, 1); // Failed cleanup must not discard the image.
        assert_eq!(result["status"], "succeeded");
        assert_eq!(result["outputs"][0]["media"]["fileName"], "out.png");
    }

    #[test]
    fn only_idle_local_instances_receive_free() {
        let mut h = QueryHost { png: vec![], pending: json!(0), frees: 0, status: 200 };
        for remote in ["http://localhost.example:8188", "http://192.168.1.1", "http://localhost:8188@remote"] {
            assert_eq!(release_idle(&mut h, remote, 60000), "skipped");
        }
        for (remaining, status) in [(json!(1),"busy"), (Value::Null,"unknown"), (json!("0"),"unknown"), (json!(0),"requested")] {
            h.pending = remaining;
            assert_eq!(release_idle(&mut h, "http://localhost:8188", 60000), status);
        }
        assert_eq!(h.frees, 1);
    }

    #[test]
    fn cache_choices_preserve_weights_and_int8_defaults() {
        for mode in [Mode::Text, Mode::Edit] {
            let mut v = input();
            if matches!(mode, Mode::Text) { v.as_object_mut().unwrap().remove("referenceImages"); }
            for int8 in [true, false] {
                let g = build_graph(&v, int8, mode).ok().unwrap();
                assert_eq!(g["459:469"]["inputs"]["device"], if int8 { "auto" } else { "cpu" });
                assert_eq!(g["459:469"]["inputs"]["dtype"], "default");
                assert_eq!(g[SEED_NODE]["inputs"]["model"], json!(["459:469",0]));
            }
            for device in ["cpu","auto","gpu","off"] {
                for dtype in ["default","int8","int4"] {
                    v["advanced"] = json!({"steps":25,"cacheDevice":device,"cacheDtype":dtype});
                    let g = build_graph(&v, false, mode).ok().unwrap();
                    assert_eq!(g["459:469"]["inputs"]["device"], device);
                    assert_eq!(g["459:469"]["inputs"]["dtype"], dtype);
                    assert!(g["459:451"]["inputs"]["unet_name"].as_str().unwrap().contains("bf16"));
                    assert!(build_graph(&v, true, mode).is_err());
                }
            }
            v["advanced"]["cacheDevice"] = json!("bad");
            assert!(build_graph(&v, false, mode).is_err());
        }
    }

    #[test]
    fn png_header_matches_real_dimensions() {
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&768u32.to_be_bytes());
        b.extend_from_slice(&512u32.to_be_bytes());
        assert_eq!(png_dims(&b), Some((768, 512)));
        assert_eq!(png_dims(&[0xFF, 0xD8, 0xFF]), None);
    }
}
