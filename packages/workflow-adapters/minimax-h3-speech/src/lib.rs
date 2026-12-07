#![cfg_attr(target_arch = "wasm32", no_std)]
//! MiniMax-H3 single-portrait speech with the original driving track.
extern crate alloc;
#[path = "../../wan22-s2v/src/comfy.rs"]
mod comfy;

use alloc::{
    format,
    string::{String, ToString},
    vec,
};
use bgx_adapter_v2_sdk::{guest, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PLUGIN: &str = "local.bgx.minimax-h3-speech";
const OPERATION: &str = "local.bgx.minimax-h3-speech/speak-standard";
const INPUT: &str = include_str!("../schemas/input.schema.json");
const OUTPUT: &str = include_str!("../schemas/output.schema.json");
const CONFIG: &str = include_str!("../schemas/config.schema.json");
const RESUME: &str = include_str!("../schemas/resume.schema.json");
#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub vendor: Option<String>,
}
impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            vendor: None,
        }
    }
}
fn invalid(message: &str) -> Failure {
    Failure::new("INVALID_INPUT", message)
}
fn schema(id: &str, text: &str) -> Value {
    let digest: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    json!({"id":id,"digest":digest,"schemaJson":text})
}
pub fn capabilities() -> Value {
    let i = schema("input", INPUT);
    let o = schema("output", OUTPUT);
    let c = schema("config", CONFIG);
    let r = schema("resume", RESUME);
    json!({"schemaVersion":2,"pluginId":PLUGIN,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":[{
        "schemaVersion":2,"localId":"driving-audio","capabilityKey":"video.speech","transportSlot":"video",
        "modelIds":["minimax-h3-speech"],"configurationSchema":{"id":"config","digest":c["digest"]},
        "operations":[{"id":OPERATION,"version":1,"label":"语音驱动",
            "inputSchema":{"id":"input","digest":i["digest"]},"outputSchema":{"id":"output","digest":o["digest"]},
            "resumeSchema":{"id":"resume","digest":r["digest"]},
            "mediaSlots":[{"role":"portrait","inputPointer":"/portrait","mediaKind":"image","minCount":1,"maxCount":1},
                {"role":"driving_audio","inputPointer":"/drivingAudio","mediaKind":"audio","minCount":1,"maxCount":1}],
            "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false},
            "uiSchema":{"controls":[
                {"fieldPointer":"/instruction","widget":"multiline","label":"动作要求","description":"","group":"输入"},
                {"fieldPointer":"/parameters/aspectRatio","widget":"select","label":"画幅","description":"","group":"规格"},
                {"fieldPointer":"/parameters/megapixels","widget":"number","label":"分辨率（百万像素）","description":"","group":"规格"},
                {"fieldPointer":"/parameters/fps","widget":"select","label":"帧率","description":"","group":"规格"},
                {"fieldPointer":"/parameters/seed","widget":"integer","label":"种子","description":"","group":"参数"}]}}],
        "schemas":[i,o,c,r]}]})
}

const FPS: u64 = 24;
const MAX_AUDIO_MS: u64 = 150_000;

fn timing(duration_ms: u64) -> Result<(u64, u64), Failure> {
    if !(1..=MAX_AUDIO_MS).contains(&duration_ms) {
        return Err(invalid("请选择 150 秒以内的有效驱动音频"));
    }
    let output_frames = (duration_ms * FPS).div_ceil(1000);
    // Native H3 frame grid is 5 + 17n. Trim decoded frames to the full recording.
    let model_frames = 5 + output_frames.saturating_sub(5).div_ceil(17) * 17;
    Ok((output_frames, model_frames.min(3600)))
}
fn receipt(input: &Value) -> Value {
    json!({"portraitMediaId":input["portrait"][0]["mediaId"],"drivingAudioMediaId":input["drivingAudio"][0]["mediaId"],
        "drivingAudioSha256":input["audio"]["sha256"],"drivingAudioDurationMs":input["audio"]["durationMs"],"audioPolicy":"preserve_driving_audio"})
}
fn aspect_combo(ratio: &str) -> Result<&'static str, Failure> {
    match ratio {
        "1:1" => Ok("1:1 (Square)"),
        "2:3" => Ok("2:3 (Portrait Photo)"),
        "3:2" => Ok("3:2 (Photo)"),
        "3:4" => Ok("3:4 (Portrait Standard)"),
        "4:3" => Ok("4:3 (Standard)"),
        "9:16" => Ok("9:16 (Portrait Widescreen)"),
        "16:9" => Ok("16:9 (Widescreen)"),
        "21:9" => Ok("21:9 (Ultrawide)"),
        _ => Err(invalid("请选择支持的画幅")),
    }
}
fn megapixels(parameters: &Value) -> Result<f64, Failure> {
    parameters["megapixels"]
        .as_f64()
        .filter(|v| (0.1..=16.0).contains(v))
        .ok_or_else(|| invalid("分辨率范围为 0.1 至 16 百万像素"))
}
/// Same arithmetic as ComfyUI `ResolutionSelector.execute`.
/// Source: `projects/runninghub-h3-author-20261027/materials/official-20261028/nodes_resolution.py`.
/// `total_pixels = megapixels * 1024 * 1024`, then each axis is the nearest `multiple`.
fn selector_size(combo: &str, megapixels: f64) -> Result<(u64, u64), Failure> {
    let (width_ratio, height_ratio) = match combo {
        "1:1 (Square)" => (1.0, 1.0),
        "2:3 (Portrait Photo)" => (2.0, 3.0),
        "3:2 (Photo)" => (3.0, 2.0),
        "3:4 (Portrait Standard)" => (3.0, 4.0),
        "4:3 (Standard)" => (4.0, 3.0),
        "9:16 (Portrait Widescreen)" => (9.0, 16.0),
        "16:9 (Widescreen)" => (16.0, 9.0),
        "21:9 (Ultrawide)" => (21.0, 9.0),
        _ => return Err(invalid("请选择支持的画幅")),
    };
    let scale = sqrt_positive(megapixels * 1024.0 * 1024.0 / (width_ratio * height_ratio));
    // Python round is half-to-even. The node uses that, not half-away-from-zero.
    let nearest = |ratio: f64| {
        let steps = ratio * scale / 32.0;
        let floor = floor_positive(steps);
        let fraction = steps - floor;
        let chosen = if fraction > 0.5 {
            floor + 1.0
        } else if fraction < 0.5 {
            floor
        } else if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        };
        (chosen * 32.0) as u64
    };
    Ok((nearest(width_ratio), nearest(height_ratio)))
}
fn sqrt_positive(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let mut guess = value;
    for _ in 0..24 {
        guess = (guess + value / guess) * 0.5;
    }
    guess
}
fn floor_positive(value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let whole = value as u64 as f64;
    if whole > value { whole - 1.0 } else { whole }
}
fn output_dimensions(parameters: &Value) -> Result<(u64, u64), Failure> {
    if parameters["fps"] != FPS {
        return Err(invalid("MiniMax-H3 语音驱动使用 24 fps"));
    }
    let combo = aspect_combo(parameters["aspectRatio"].as_str().unwrap_or(""))?;
    selector_size(combo, megapixels(parameters)?)
}
fn graph(input: &Value, image: &str, audio: &str) -> Result<Value, Failure> {
    let duration = input["audio"]["durationMs"]
        .as_u64()
        .ok_or_else(|| invalid("缺少音频时长"))?;
    let (frames, model_frames) = timing(duration)?;
    let params = &input["parameters"];
    let combo = aspect_combo(params["aspectRatio"].as_str().unwrap_or(""))?;
    let megapixels = megapixels(params)?;
    let seed = params["seed"]
        .as_u64()
        .filter(|v| *v <= 4294967045)
        .ok_or_else(|| invalid("无效种子"))?;
    let instruction = input["instruction"]
        .as_str()
        .ok_or_else(|| invalid("动作要求应为文本"))?;
    let motion = instruction.trim();
    let soundtrack = "Use <Picture 1> as a reference frame and <Audio 1> exactly as it is.";
    let framing = "Keep the framing, crop, camera height, and background of <Picture 1>. Do not zoom in or raise the camera.";
    let prompt = if motion.is_empty() {
        format!("{soundtrack} {framing}")
    } else {
        format!("{soundtrack} {motion} {framing}")
    };
    let mut g: Value =
        serde_json::from_str(include_str!("../workflows/api.json")).expect("frozen graph");
    let selector = &mut g["115"]["inputs"];
    selector["aspect_ratio"] = json!(combo);
    selector["megapixels"] = json!(megapixels);
    selector["multiple"] = json!(32);
    let condition = &mut g["136"]["inputs"];
    condition["length"] = json!(model_frames);
    condition["prompt"] = json!(prompt);
    g["129"]["inputs"]["noise_seed"] = json!(seed);
    g["142"]["inputs"]["length"] = json!(frames);
    g["137"]["inputs"]["image"] = json!(image);
    g["141"]["inputs"]["audio"] = json!(audio);
    Ok(g)
}
fn preflight(p: &Value) -> Result<Value, Failure> {
    let digest = &p["requestDigest"];
    if p["environmentReady"] != true {
        return Ok(
            json!({"kind":"operation_preflight","status":"blocked","requestDigest":digest,
            "reasons":[{"code":"RESOURCE_UNAVAILABLE","message":"Validate the selected service and model resources first"}]}),
        );
    }
    let input = &p["input"];
    graph(input, "preflight-image", "preflight-audio")?;
    let duration = input["audio"]["durationMs"]
        .as_u64()
        .ok_or_else(|| invalid("Audio duration is required"))?;
    let (frames, _) = timing(duration)?;
    let video_ms = (frames * 1000).div_ceil(FPS);
    let (width, height) = output_dimensions(&input["parameters"])?;
    Ok(
        json!({"kind":"operation_preflight","status":"ready","requestDigest":digest,"specification":{
        "width":width,"height":height,"fps":FPS,"frameCount":frames,
        "audioDurationMs":duration,"videoDurationMs":video_ms,"maxTailDifferenceMs":750,"audioPolicy":"preserve_driving_audio"}}),
    )
}

fn context<'a>(request: &Invocation, p: &'a Value) -> comfy::Ctx<'a> {
    comfy::Ctx {
        config: &p["configuration"],
        budget_ms: request.r#budget_ms,
    }
}
fn persist(host: &mut dyn Host, request: &Invocation, accepted: &Value) -> Result<(), Failure> {
    let unknown = || {
        Failure::new(
            "ACCEPTANCE_UNKNOWN",
            "Remote accepted; checkpoint failed. Do not resubmit.",
        )
    };
    let saved = comfy::port(
        host,
        "host-checkpoint.read",
        json!({"requestId":request.r#request_id}),
    )
    .map_err(|_| unknown())?;
    let old = comfy::text(&saved, "revision").map_err(|_| unknown())?;
    let revision = old
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_add(1))
        .ok_or_else(unknown)?;
    let mut row: Value =
        serde_json::from_str(comfy::text(&saved, "valueJson").map_err(|_| unknown())?)
            .map_err(|_| unknown())?;
    row["revision"] = json!(revision.to_string());
    row["state"] = json!("accepted");
    row["vendorTaskId"] = accepted["vendorTaskId"].clone();
    row["resumeToken"] = accepted["resumeToken"].clone();
    row["result"] = accepted.clone();
    comfy::port(host,"host-checkpoint.write",json!({"requestId":request.r#request_id,"expectedRevision":old,"valueJson":row.to_string()})).map_err(|_|unknown())?;
    Ok(())
}
fn submit(host: &mut dyn Host, request: &Invocation, p: &Value) -> Result<Value, Failure> {
    let input = &p["input"];
    graph(input, "pending-image", "pending-audio")?;
    let media = p["media"]
        .as_array()
        .filter(|v| v.len() == 2)
        .ok_or_else(|| invalid("One portrait and one prepared audio lease are required"))?;
    let image_id = &input["portrait"][0]["mediaId"];
    let audio_id = &input["drivingAudio"][0]["mediaId"];
    let image = media
        .iter()
        .find(|m| m["id"] == *image_id && m["kind"] == "image")
        .ok_or_else(|| invalid("Portrait lease missing"))?;
    let audio = media
        .iter()
        .find(|m| m["id"] == *audio_id && m["kind"] == "audio")
        .ok_or_else(|| invalid("Audio lease missing"))?;
    let facts = comfy::port(host, "host-media.info", json!({"handle":audio["handle"]}))?;
    if facts["sha256"] != input["audio"]["sha256"]
        || facts["durationMs"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            != input["audio"]["durationMs"].as_u64()
    {
        return Err(invalid(
            "Prepared audio does not match frozen content or duration",
        ));
    }
    let ctx = context(request, p);
    let image_path = comfy::upload(host, &ctx, image)?;
    let audio_path = comfy::upload(host, &ctx, audio)?;
    let graph = graph(input, &image_path, &audio_path)?;
    let remote = comfy::submit(host, &ctx, &graph, &request.r#request_id)?;
    let accepted = json!({"kind":"accepted","vendorTaskId":remote,"appliedParams":null,"usage":null,
        "resumeToken":{"promptId":remote,"receipt":receipt(input)}});
    persist(host, request, &accepted)?;
    Ok(accepted)
}
fn query(host: &mut dyn Host, request: &Invocation, p: &Value) -> Result<Value, Failure> {
    let id = comfy::text(p, "vendorTaskId")?;
    if p["resumeToken"]["promptId"] != id {
        return Err(invalid("Resume token must name the original prompt"));
    }
    let ctx = context(request, p);
    let (status, outputs, data, failure) = match comfy::status(host, &ctx, id, "92")? {
        comfy::Remote::Queued => ("queued", json!([]), Value::Null, Value::Null),
        comfy::Remote::Running => ("running", json!([]), Value::Null, Value::Null),
        comfy::Remote::Succeeded(files) => {
            let output = comfy::download(host, &ctx, &files[0])?;
            let data = json!({"schemaVersion":1,"video":{"mediaId":output["media"]["id"]},"receipt":p["resumeToken"]["receipt"]});
            ("succeeded", json!([output]), data, Value::Null)
        }
        comfy::Remote::Failed(reason) => (
            "failed",
            json!([]),
            Value::Null,
            json!({"category":"vendorTaskFailed","message":"MiniMax-H3 execution failed","vendorCode":reason,"details":{"promptId":id}}),
        ),
        comfy::Remote::Lost => (
            "failed",
            json!([]),
            Value::Null,
            json!({"category":"vendorTaskFailed","message":"Original prompt is absent from queue and history; no resubmission was attempted","vendorCode":"PROMPT_NOT_FOUND","details":{"promptId":id}}),
        ),
    };
    Ok(
        json!({"status":status,"outputs":outputs,"data":data,"usage":null,"progress":null,"terminalFailure":failure,"resumeToken":p["resumeToken"]}),
    )
}

fn connectivity(host: &mut dyn Host, ctx: &comfy::Ctx) -> Result<(), Failure> {
    comfy::status_probe(host, ctx)?;
    let frozen: Value =
        serde_json::from_str(include_str!("../workflows/api.json")).expect("frozen graph");
    for node in frozen.as_object().unwrap().values() {
        let class = comfy::text(node, "class_type")?;
        let info = comfy::exchange(
            host,
            ctx,
            "GET",
            &format!("/object_info/{class}"),
            json!({"kind":"none"}),
            vec![],
            false,
        )?;
        if info.get(class).is_none() {
            return Err(Failure::new(
                "RESOURCE_UNAVAILABLE",
                format!("Required node {class} is unavailable"),
            ));
        }
        for field in [
            "unet_name",
            "clip_name",
            "vae_name",
            "audio_encoder_name",
            "lora_name",
        ] {
            if let Some(expected) = node["inputs"].get(field) {
                let spec = &info[class]["input"]["required"][field];
                let options = if spec[0].is_array() {
                    &spec[0]
                } else {
                    &spec[1]["options"]
                };
                if !options.as_array().is_some_and(|a| a.contains(expected)) {
                    return Err(Failure::new(
                        "RESOURCE_UNAVAILABLE",
                        format!("Required model for {field} is unavailable"),
                    ));
                }
            }
        }
    }
    Ok(())
}
pub struct MiniMaxH3Speech;
impl Adapter for MiniMaxH3Speech {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let wire = serde_json::to_value(&request).expect("typed invocation");
        let result = (|| {
            let p: Value = serde_json::from_str(&request.r#payload_json)
                .map_err(|_| invalid("Payload must contain JSON"))?;

            if matches!(
                wire["operation"].as_str(),
                Some("submit" | "query" | "upload")
            ) && p["operationId"] != OPERATION
            {
                return Err(invalid("Unknown MiniMax-H3 operation"));
            }
            match wire["operation"].as_str() {
                Some("capabilities") => Ok(capabilities()),
                Some("submit") => submit(host, &request, &p),
                Some("query") => query(host, &request, &p),
                Some("upload") => {
                    let value = comfy::upload(host, &context(&request, &p), &p["media"])?;
                    Ok(json!({"mediaId":p["media"]["id"],"uploadRef":value}))
                }
                Some("probe") => match p["kind"].as_str() {
                    Some("operation_preflight") => {
                        if p["operationId"] != OPERATION {
                            return Err(invalid("Unknown operation"));
                        }
                        preflight(&p)
                    }
                    Some("package_validation") => Ok(
                        json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
                    ),
                    Some("connectivity") => {
                        connectivity(host, &context(&request, &p))?;
                        Ok(
                            json!({"packageValid":true,"connection":"ready","authentication":"ready","resources":"ready","issues":[]}),
                        )
                    }
                    _ => Err(invalid("Unknown probe kind")),
                },
                _ => Err(Failure::new(
                    "UNSUPPORTED_FEATURE",
                    "Transport operation is unsupported",
                )),
            }
        })();
        match result {
            Ok(value)=>guest::completed_response(&request,&value).expect("public response"),
            Err(error)=>serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,"error":{
                "code":error.code,"message":error.message,"retryable":false,"vendorCode":error.vendor,"vendorRequestId":null}})).expect("public error"),
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(MiniMaxH3Speech);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn h3_uses_one_original_audio_for_conditioning_and_mux() {
        let input = json!({"instruction":"Look into the camera","audio":{"durationMs":2000},
            "parameters":{"fps":24,"seed":20,"aspectRatio":"9:16","megapixels":0.4}});
        let blank = json!({"instruction":"  ","audio":{"durationMs":2000},
            "parameters":{"fps":24,"seed":20,"aspectRatio":"9:16","megapixels":0.4}});
        let blank_prompt = graph(&blank, "s6_face.png", "s6_speech.wav").unwrap()["136"]["inputs"]["prompt"]
            .as_str()
            .unwrap()
            .to_string();
        let graph = graph(&input, "s6_face.png", "s6_speech.wav").unwrap();
        assert_eq!(
            graph["136"]["inputs"]["ref_audios.ref_audio_0"],
            graph["130"]["inputs"]["audio"]
        );
        assert_eq!(graph["141"]["inputs"]["audio"], "s6_speech.wav");
        assert_eq!(graph["136"]["inputs"]["length"], 56);
        assert_eq!(graph["142"]["inputs"]["length"], 48);
        assert_eq!(graph["115"]["inputs"]["aspect_ratio"], "9:16 (Portrait Widescreen)");
        assert_eq!(graph["115"]["inputs"]["megapixels"], 0.4);
        assert_eq!(graph["115"]["inputs"]["multiple"], 32);
        assert_eq!(graph["136"]["inputs"]["width"], json!(["115", 0]));
        assert_eq!(graph["136"]["inputs"]["height"], json!(["115", 1]));
        assert_eq!(selector_size("9:16 (Portrait Widescreen)", 0.4).unwrap(), (480, 864));
        assert_eq!(selector_size("3:4 (Portrait Standard)", 0.92).unwrap(), (864, 1120));
        assert_eq!(selector_size("16:9 (Widescreen)", 0.4).unwrap(), (864, 480));
        let prompt = graph["136"]["inputs"]["prompt"].as_str().unwrap();
        let soundtrack = "Use <Picture 1> as a reference frame and <Audio 1> exactly as it is.";
        let framing = "Keep the framing, crop, camera height, and background of <Picture 1>. Do not zoom in or raise the camera.";
        let motion_at = prompt.find("Look into the camera").unwrap();
        assert!(prompt.starts_with(soundtrack));
        assert!(prompt.ends_with(framing));
        assert!(soundtrack.len() < motion_at);
        assert!(motion_at + "Look into the camera".len() < prompt.len() - framing.len());
        assert!(!prompt.contains("speaks the words of"));
        assert_eq!(blank_prompt, format!("{soundtrack} {framing}"));
        assert!(!blank_prompt.contains("  "));
        if let Ok(path) = std::env::var("BGX_H3_GRAPH_FIXTURE") {
            std::fs::write(path, serde_json::to_vec(&graph).unwrap()).unwrap();
        }
    }
    #[test]
    fn bounded_h3_request_covers_each_output_frame() {
        for ms in 1..=MAX_AUDIO_MS {
            let (frames, request) = timing(ms).unwrap();
            let aligned = 5 + request.saturating_sub(5).div_ceil(17) * 17;
            assert!(request <= 3600 && aligned >= frames);
            assert!((frames * 1000).div_ceil(FPS) - ms <= 42);
        }
        assert!(timing(0).is_err() && timing(150001).is_err());
    }
}
