#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Map, Value};

mod analysis;
#[allow(dead_code)]
mod quality;

type Failure = (&'static str, &'static str);
type Result<T> = core::result::Result<T, Failure>;
const INVALID: Failure = ("INVALID_INPUT", "Invalid ACE-Step music input");
const RESPONSE: Failure = ("UPSTREAM_ERROR", "Invalid ACE-Step response");
const TRANSPORT: Failure = ("UPSTREAM_ERROR", "ACE-Step request failed");

fn text<'a>(value: &'a Value, key: &str, error: Failure) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or(error)
}

fn http(
    host: &mut dyn Host,
    origin: &str,
    method: &str,
    path: &str,
    headers: Value,
    body: Value,
    sink: Value,
) -> Result<Value> {
    let response: Value = host::call(
        host,
        "host-http.execute",
        &json!({
            "plan": {
                "method": method, "url": format!("{origin}{path}"), "headers": headers,
                "generatedHeaders": [], "body": body, "sink": sink, "timeoutMs": 60000
            },
            "credential": null
        }),
    )
    .map_err(|_| TRANSPORT)?;
    if !matches!(response["status"].as_u64(), Some(200..=299)) {
        return Err(TRANSPORT);
    }
    Ok(response["payload"].clone())
}

fn request_data(
    host: &mut dyn Host,
    origin: &str,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Value> {
    let headers = if body["kind"] == "bytes" {
        json!([{"name":"Content-Type","value":"application/json"}])
    } else {
        json!([])
    };
    let payload = http(
        host,
        origin,
        method,
        path,
        headers,
        body,
        json!({"kind":"buffer","maxBytes":262144}),
    )?;
    let bytes: Vec<u8> = serde_json::from_value(payload["bytes"].clone()).map_err(|_| RESPONSE)?;
    let wrapper: Value = serde_json::from_slice(&bytes).map_err(|_| RESPONSE)?;
    if wrapper["code"] != 200 {
        return Err(RESPONSE);
    }
    wrapper.get("data").cloned().ok_or(RESPONSE)
}

fn json_body(value: &Value) -> Value {
    json!({"kind":"bytes","bytes":serde_json::to_vec(value).expect("serializable JSON")})
}

fn tracks_instruction(operation: &str, input: &Value) -> Result<String> {
    let tracks = input["tracks"].as_array().ok_or(INVALID)?;
    let allowed = [
        "vocals",
        "backing_vocals",
        "drums",
        "bass",
        "guitar",
        "keyboard",
        "percussion",
        "strings",
        "synth",
        "fx",
        "brass",
        "woodwinds",
    ];
    let names = tracks
        .iter()
        .map(|track| {
            track
                .as_str()
                .filter(|name| allowed.contains(name))
                .ok_or(INVALID)
        })
        .collect::<Result<Vec<_>>>()?;
    match (operation, names.as_slice()) {
        ("extract", [track]) => Ok(format!("Extract the {track} track from the audio:")),
        ("lego", [track]) => Ok(format!(
            "Generate the {track} track based on the audio context:"
        )),
        ("complete", [_, ..]) => Ok(format!(
            "Complete the input track with {}:",
            names.join(", ")
        )),
        _ => Err(INVALID),
    }
}

fn ace_time_signature(value: &Value) -> Result<Value> {
    let code = match value.as_str() {
        Some("2/4") => 2,
        Some("3/4") => 3,
        Some("4/4") => 4,
        Some("6/8") => 6,
        _ => return Err(INVALID),
    };
    Ok(json!(code))
}

fn request_fields(payload: &Value) -> Result<Map<String, Value>> {
    let input = &payload["input"];
    let model = text(payload, "modelId", INVALID)?;
    let profile = quality::generation_model(model).ok_or(INVALID)?;
    let id = text(payload, "operationId", INVALID)?;
    let operation = id.strip_prefix("std/music.")
        .or_else(|| {
            let (operation, variant) = id.strip_prefix("local.music.acestep/music.")?.rsplit_once('.')?;
            (model.strip_prefix("acestep-v15-") == Some(variant)).then_some(operation)
        })
        .ok_or(INVALID)?;
    if matches!(operation, analysis::ANALYZE | analysis::EXTRACT_CODES | analysis::FORMAT) {
        let mut fields = Map::new();
        fields.insert("task_type".into(), json!("text2music"));
        fields.insert("model".into(), json!(model));
        analysis::configure(operation, input, &mut fields);
        return Ok(fields);
    }
    let task_type = match operation {
        "generate" => "text2music",
        "cover" | "repaint" | "extract" | "lego" | "complete" => operation,
        _ => return Err(INVALID),
    };
    let stem_operation = matches!(operation, "extract" | "lego" | "complete");
    if stem_operation && profile["trackOperations"] != true {
        return Err((
            "INVALID_INPUT",
            "This operation requires the ACE-Step Base checkpoint",
        ));
    }
    if operation == "repaint"
        && !matches!((input["startSec"].as_f64(), input["endSec"].as_f64()),
        (Some(start), Some(end)) if 0.0 <= start && start < end)
    {
        return Err(INVALID);
    }
    let mut fields = Map::new();
    fields.insert("task_type".into(), json!(task_type));
    fields.insert("model".into(), json!(model));
    fields.insert(
        "audio_format".into(),
        json!(input["outputFormat"].as_str().unwrap_or("mp3")),
    );
    for (field, vendor) in [
        ("prompt", "prompt"),
        ("lyrics", "lyrics"),
        ("durationSec", "audio_duration"),
        ("bpm", "bpm"),
        ("key", "key_scale"),
        ("language", "vocal_language"),
        ("startSec", "repainting_start"),
        ("endSec", "repainting_end"),
    ] {
        if let Some(value) = input.get(field) {
            if field == "lyrics" && stem_operation {
                return Err(("INVALID_INPUT", "This track operation does not take lyrics"));
            }
            fields.insert(vendor.into(), value.clone());
        }
    }
    if let Some(value) = input.get("timeSignature") {
        fields.insert("time_signature".into(), ace_time_signature(value)?);
    }
    let quality = &input["quality"];
    if profile.get("stepsMaximum").is_none() {
        fields.insert("inference_steps".into(), profile["stepsDefault"].clone());
    }
    if let Some(shift) = profile["shift"].get("const") {
        fields.insert("shift".into(), shift.clone());
    }
    for field in quality::fields(model, operation) {
        if let Some(value) = quality.get(field["key"].as_str().unwrap()).or_else(|| field["schema"].get("default")) {
            fields.insert(field["wire"].as_str().unwrap().into(), value.clone());
        }
    }
    if let Some(schedule) = fields.get("timesteps").and_then(Value::as_str) {
        let mut previous = 2.0;
        for entry in schedule.split(',').filter(|_| !schedule.trim().is_empty()) {
            let time: f64 = entry.trim().parse().map_err(|_| ("INVALID_INPUT", "时间步须为从大到小排列的 0 至 1 数值"))?;
            if !(0.0..=1.0).contains(&time) || time >= previous || (previous == 2.0 && time == 0.0) {
                return Err(("INVALID_INPUT", "时间步须为从大到小排列的 0 至 1 数值"));
            }
            previous = time;
        }
    }
    if matches!((fields.get("flow_edit_n_min").and_then(Value::as_f64), fields.get("flow_edit_n_max").and_then(Value::as_f64)),
        (Some(start), Some(end)) if start > end) {
        return Err(("INVALID_INPUT", "渐变起点不得晚于终点"));
    }
    if quality.get("seed").is_some() {
        fields.insert("use_random_seed".into(), json!(false));
    }
    if matches!((fields.get("cfg_interval_start").and_then(Value::as_f64), fields.get("cfg_interval_end").and_then(Value::as_f64)),
        (Some(start), Some(end)) if start > end)
    {
        return Err(("INVALID_INPUT", "Guidance start must be at or before guidance end"));
    }
    if input["instrumental"] == true {
        if stem_operation || input.get("lyrics").is_some() {
            return Err(INVALID);
        }
        fields.insert("lyrics".into(), json!("[Instrumental]"));
    }
    if stem_operation {
        fields.insert(
            "instruction".into(),
            json!(tracks_instruction(operation, input)?),
        );
    }
    if input.get("title").is_some()
        || input["extensions"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    {
        return Err((
            "INVALID_INPUT",
            "This ACE-Step operation does not apply titles or extensions",
        ));
    }
    Ok(fields)
}

fn request_body(payload: &Value) -> Result<Value> {
    let fields = request_fields(payload)?;
    let mut files = Vec::new();
    for (key, name) in [
        ("sourceAudio", "src_audio"),
        ("referenceAudio", "reference_audio"),
    ] {
        let Some(id) = payload["input"][key].as_str() else {
            continue;
        };
        let file = payload["media"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|file| file["id"] == id && file["kind"] == "audio")
            .ok_or(INVALID)?;
        files.push(json!({"kind":"file","name":name,
            "fileName":text(file,"fileName",INVALID)?,"handle":text(file,"handle",INVALID)?,
            "mime":text(file,"mime",INVALID)?}));
    }
    if files.is_empty() {
        return Ok(json_body(&Value::Object(fields)));
    }
    let mut parts = fields
        .iter()
        .map(|(name, value)| {
            let value = value
                .as_str()
                .map(ToString::to_string)
                .unwrap_or_else(|| value.to_string());
            json!({"kind":"field","name":name,"value":value})
        })
        .collect::<Vec<_>>();
    parts.extend(files);
    Ok(json!({"kind":"multipart","parts":parts}))
}

fn submit(host: &mut dyn Host, payload: &Value) -> Result<Value> {
    let origin = text(&payload["configuration"], "origin", INVALID)?;
    if payload["operationId"].as_str()
        .and_then(|identity| identity.strip_prefix("local.music.acestep/music."))
        .and_then(|identity| identity.rsplit_once('.').map(|(operation, _)| operation))
        == Some(analysis::EXAMPLE)
    {
        let sample_type = if payload["input"]["sampleMode"] == "自定义" { "custom_mode" } else { "simple_mode" };
        let sample = request_data(host, origin, "POST", "/create_random_sample",
            json_body(&json!({"sample_type":sample_type})))?;
        return Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
            "outputs":[],"data":analysis::example(&sample)?,"usage":null}));
    }
    let instance = text(&payload["configuration"], "instanceId", INVALID)?;
    let body = request_body(payload)?;
    let data = request_data(host, origin, "POST", "/release_task", body).map_err(|_| {
        (
            "ACCEPTANCE_UNKNOWN",
            "ACE-Step submission could not be confirmed",
        )
    })?;
    let id = text(
        &data,
        "task_id",
        ("ACCEPTANCE_UNKNOWN", "Missing ACE-Step task identity"),
    )?;
    Ok(
        json!({"kind":"accepted","vendorTaskId":id,"appliedParams":null,"usage":null,
        "resumeToken":{"schemaVersion":1,"token":{"instanceId":instance}}}),
    )
}

fn audio_output(host: &mut dyn Host, origin: &str, path: &str) -> Result<Value> {
    if !path.starts_with("/v1/audio?path=") || path.contains('#') {
        return Err(RESPONSE);
    }
    let payload = http(
        host,
        origin,
        "GET",
        path,
        json!([]),
        json!({"kind":"none"}),
        json!({"kind":"media"}),
    )?;
    let handle = text(&payload, "handle", RESPONSE)?;
    let stat: Value =
        host::call(host, "host-media.info", &json!({"handle":handle})).map_err(|_| RESPONSE)?;
    if stat["kind"] != "audio" {
        return Err(RESPONSE);
    }
    Ok(json!({"kind":"media","role":"audio","media":{
        "id":text(&stat,"id",RESPONSE)?,"kind":"audio","handle":handle,
        "mime":text(&stat,"mime",RESPONSE)?,"fileName":text(&stat,"fileName",RESPONSE)?,
        "byteLength":text(&stat,"byteLength",RESPONSE)?
    }}))
}

fn query_result(
    status: &str,
    token: &Value,
    outputs: Vec<Value>,
    data: Value,
    failure: Value,
) -> Value {
    json!({"status":status,"outputs":outputs,"data":data,"terminalFailure":failure,
        "usage":null,"progress":null,"resumeToken":token})
}

fn query(host: &mut dyn Host, payload: &Value) -> Result<Value> {
    let token = &payload["resumeToken"];
    let origin = text(&payload["configuration"], "origin", INVALID)?;
    if token["token"]["instanceId"] != payload["configuration"]["instanceId"] {
        return Err((
            "RESOURCE_UNAVAILABLE",
            "The ACE-Step process that accepted this task has ended",
        ));
    }
    let id = text(payload, "vendorTaskId", INVALID)?;
    let analysis_operation = payload["operationId"].as_str()
        .and_then(|identity| identity.strip_prefix("local.music.acestep/music."))
        .and_then(|identity| identity.rsplit_once('.').map(|(operation, _)| operation))
        .filter(|operation| matches!(*operation, analysis::ANALYZE | analysis::EXTRACT_CODES | analysis::FORMAT));
    let endpoint = if analysis_operation == Some(analysis::FORMAT) { "/managed_text_result" } else { "/query_result" };
    let data = request_data(
        host,
        origin,
        "POST",
        endpoint,
        json_body(&json!({"task_id_list":[id]})),
    )?;
    let row = data
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["task_id"] == id)
        .ok_or(RESPONSE)?;
    match row["status"].as_u64() {
        Some(0) => Ok(query_result(
            "running",
            token,
            Vec::new(),
            Value::Null,
            Value::Null,
        )),
        Some(2) => Ok(query_result(
            "failed",
            token,
            Vec::new(),
            Value::Null,
            json!({"category":"vendorTaskFailed","message":"ACE-Step generation failed","vendorCode":null,"details":null}),
        )),
        Some(1) => {
            let files: Vec<Value> =
                serde_json::from_str(text(row, "result", RESPONSE)?).map_err(|_| RESPONSE)?;
            if let Some(operation) = analysis_operation {
                return Ok(query_result("succeeded", token, Vec::new(),
                    analysis::result(operation, &files)?, Value::Null));
            }
            let mut outputs = Vec::new();
            let details = payload["operationId"].as_str()
                .filter(|operation| operation.starts_with("local.music.acestep/music."))
                .and_then(|_| request_data(host, origin, "POST", "/managed_candidate_details",
                    json_body(&json!({"task_id_list":[id]}))).ok());
            let mut candidates = Vec::new();
            for result in files.iter().filter(|file| file["status"] == 1) {
                let Ok(path) = text(result, "file", RESPONSE) else { continue };
                if let Ok(output) = audio_output(host, origin, path) {
                    if let Some(mut candidate) = details.as_ref().and_then(|value| value[path].as_object()).cloned() {
                        candidate.insert("outputId".into(), output["media"]["id"].clone());
                        candidates.push(Value::Object(candidate));
                    }
                    outputs.push(output);
                }
            }
            let primary = outputs.first().ok_or(RESPONSE)?["media"]["id"].clone();
            let mut data = json!({"schemaVersion":1,"primaryOutputId":primary});
            if !candidates.is_empty() {
                data["candidates"] = Value::Array(candidates);
            }
            Ok(query_result(
                "succeeded",
                token,
                outputs,
                data,
                Value::Null,
            ))
        }
        _ => Err(RESPONSE),
    }
}

struct AceStep;
impl Adapter for AceStep {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("V2 operation");
        let payload = serde_json::from_str(&request.r#payload_json).map_err(|_| INVALID);
        let result = match operation.as_str() {
            Some("capabilities") => Ok(serde_json::from_str(include_str!(concat!(
                env!("OUT_DIR"),
                "/capabilities.json"
            )))
            .expect("generated music declaration")),
            Some("probe") => Ok(json!({"packageValid":true,"connection":"not_checked",
                "authentication":"not_checked","resources":"not_checked","issues":[]})),
            Some("submit") => payload.and_then(|payload| submit(host, &payload)),
            Some("query") => payload.and_then(|payload| query(host, &payload)),
            Some("cancel") => Ok(json!({"outcome":"unsupported"})),
            _ => Err((
                "UNSUPPORTED_FEATURE",
                "Unsupported ACE-Step transport operation",
            )),
        };
        match result {
            Ok(value) => guest::completed_response(&request, &value).expect("V2 response"),
            Err((code,message)) => serde_json::from_value(json!({
                "protocolVersion":2,"operation":request.r#operation,"error":{
                    "code":code,"message":message,"retryable":false,"vendorCode":null,"vendorRequestId":null
                }
            })).expect("V2 error"),
        }
    }
}
bgx_adapter_v2_sdk::export_adapter!(AceStep);

#[cfg(test)]
mod tests;
