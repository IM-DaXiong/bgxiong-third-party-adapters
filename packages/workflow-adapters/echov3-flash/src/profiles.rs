use super::*;
pub const SPEECH: &str = "local.bgx.echov3-flash/speech";
const FLEX: &str = "local.bgx.echov3-flash/flexible";
const FLEX_SCHEMA: &str = include_str!("../schemas/flexible.json");
fn invalid() -> Failure {
    fail("INVALID_INPUT", "请检查 EchoV3 画幅、分辨率和驱动音频。")
}
pub fn identity(s: &Value) -> Outcome<(&'static str, &'static str)> {
    match s["operationId"].as_str() {
        Some(OPERATION) => Ok((MODEL, "video.generate")),
        Some(FLEX) => Ok(("echov3-flash-flex", "video.generate")),
        Some(SPEECH) => Ok(("echov3-flash-speech", "video.speech")),
        _ => Err(invalid()),
    }
}
pub fn extend(result: &mut Value) {
    let rows = result["capabilityContracts"].as_array_mut().unwrap();
    for (id, local, label, input, output, resume) in [
        (
            FLEX,
            "flexible",
            "EchoV3 Flash · 图和驱动音频",
            FLEX_SCHEMA,
            OUTPUT_SCHEMA,
            include_str!("../schemas/flexible-resume.json"),
        ),
        (
            SPEECH,
            "speech",
            "EchoV3 Flash · 语音驱动",
            include_str!("../schemas/speech-input.json"),
            include_str!("../schemas/speech-output.json"),
            include_str!("../schemas/speech-resume.json"),
        ),
    ] {
        let mut c = rows[0].clone();
        let (model, key) = identity(&json!({"operationId":id})).unwrap();
        c["localId"] = json!(local);
        c["capabilityKey"] = json!(key);
        c["modelIds"] = json!([model]);
        let i = schema("input", input);
        let o = schema("output", output);
        let r = schema("resume", resume);
        c["schemas"] = json!([i, o, schema("config", CONFIG_SCHEMA), r]);
        let op = &mut c["operations"][0];
        op["id"] = json!(id);
        op["label"] = json!(label);
        for (k, v) in [("inputSchema", i), ("outputSchema", o), ("resumeSchema", r)] {
            op[k]["digest"] = v["digest"].clone();
        }
        if id == SPEECH {
            op.as_object_mut().unwrap().remove("inputProfile");
            op["mediaSlots"] = json!([{"role":"portrait","inputPointer":"/portrait","mediaKind":"image","minCount":1,"maxCount":1},{"role":"driving_audio","inputPointer":"/drivingAudio","mediaKind":"audio","minCount":1,"maxCount":1}]);
            let controls:Vec<_>=[("/instruction","动作要求","multiline"),("/parameters/resolution","画幅与清晰度","select"),("/parameters/fps","帧率","select"),("/parameters/seed","种子","integer"),("/parameters/steps","步数","integer"),("/parameters/cfg","提示词引导强度","number"),("/parameters/negativePrompt","负面提示词","multiline")].into_iter().map(|(path,label,widget)|json!({"fieldPointer":path,"label":label,"widget":widget,"description":"","group":"生成"})).collect();
            op["uiSchema"]["controls"] = json!(controls);
        } else {
            let controls = op["uiSchema"]["controls"].as_array_mut().unwrap();
            controls.retain(|v| v["fieldPointer"] != "/width" && v["fieldPointer"] != "/height");
            controls.push(json!({"fieldPointer":"/resolution","widget":"select","displayRole":"resolution","label":"清晰度","group":"生成","description":""}));
        }
        rows.push(c);
    }
}
pub fn valid_dimensions(i: &Value) -> bool {
    let (Some(w), Some(h), Some(d)) = (
        i["width"].as_u64(),
        i["height"].as_u64(),
        i["durationSeconds"].as_u64(),
    ) else {
        return false;
    };
    (1..=200).contains(&d)
        && (128..=1024).contains(&w)
        && (128..=1024).contains(&h)
        && w % 16 == 0
        && h % 16 == 0
        && w * h <= 768 * 768
}
pub fn timing(i: &Value) -> Outcome<(u64, u64)> {
    let ms = i["audio"]["durationMs"]
        .as_u64()
        .filter(|n| (520..=200000).contains(n))
        .ok_or_else(|| {
            fail(
                "INVALID_INPUT",
                "驱动音频需要在 0.52 至 200 秒之间，请调整分段。",
            )
        })?;
    Ok((ms, ((ms / 40 - 1) / 4) * 4 + 1))
}
pub fn normalized(s: &Value, i: &Value) -> Outcome<Value> {
    resolve(s)?;
    if s["operationId"] == OPERATION {
        if i["width"] != 512
            || i["height"] != 768
            || i["aspectRatio"] != "2:3"
            || i["durationSeconds"] != 10
        {
            return Err(invalid());
        }
        return Ok(i.clone());
    }
    let speech = s["operationId"] == SPEECH;
    let mut v = if speech {
        i["parameters"].clone()
    } else {
        i.clone()
    };
    let spec: Value = serde_json::from_str(FLEX_SCHEMA).unwrap();
    let group = spec["allOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| {
            g["then"]["properties"]["resolution"]["enum"]
                .as_array()
                .unwrap()
                .contains(&v["resolution"])
        })
        .ok_or_else(invalid)?;
    let ratio = &group["if"]["properties"]["aspectRatio"]["const"];
    if !speech
        && (v["aspectRatio"] != *ratio || v.get("width").is_some() || v.get("height").is_some())
    {
        return Err(invalid());
    }
    let (w, h) = text(&v, "resolution")?
        .split_once('x')
        .ok_or_else(invalid)?;
    let (w, h) = (
        w.parse::<u64>().map_err(|_| invalid())?,
        h.parse::<u64>().map_err(|_| invalid())?,
    );
    v.as_object_mut().ok_or_else(invalid)?.remove("resolution");
    v["width"] = json!(w);
    v["height"] = json!(h);
    if speech {
        let (ms, _) = timing(i)?;
        v["inputMode"] = json!("image_to_video");
        v["aspectRatio"] = ratio.clone();
        v["durationSeconds"] = json!(ms.div_ceil(1000));
        let instruction = text(i, "instruction")?;
        v["prompt"] = json!(instruction);
        v["referenceImages"] = i["portrait"].clone();
        v["referenceAudios"] = i["drivingAudio"].clone();
    }
    Ok(v)
}
pub fn preflight(p: &Value) -> Outcome<Value> {
    if p["environmentReady"] != true {
        return Ok(
            json!({"kind":"operation_preflight","status":"blocked","requestDigest":p["requestDigest"],"reasons":[{"code":"RESOURCE_UNAVAILABLE","message":"请先检查 ComfyUI 服务和模型。"}]}),
        );
    }
    let v = normalized(p, &p["input"])?;
    Plan::parse_mode(&v, true)?;
    let (ms, frames) = timing(&p["input"])?;
    Ok(
        json!({"kind":"operation_preflight","status":"ready","requestDigest":p["requestDigest"],"specification":{"width":v["width"],"height":v["height"],"fps":25,"frameCount":frames,"audioDurationMs":ms,"videoDurationMs":frames*40,"maxTailDifferenceMs":200,"audioPolicy":"preserve_driving_audio"}}),
    )
}
pub fn receipt(i: &Value) -> Value {
    json!({"portraitMediaId":i["portrait"][0]["mediaId"],"drivingAudioMediaId":i["drivingAudio"][0]["mediaId"],"drivingAudioSha256":i["audio"]["sha256"],"drivingAudioDurationMs":i["audio"]["durationMs"],"audioPolicy":"preserve_driving_audio"})
}
pub fn verify_audio(h: &mut dyn Host, p: &Value) -> Outcome<()> {
    let i = &p["input"];
    let a = p["media"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|m| m["id"] == i["drivingAudio"][0]["mediaId"] && m["kind"] == "audio")
        })
        .ok_or_else(invalid)?;
    let facts = port(h, "host-media.info", json!({"handle":a["handle"]}))?;
    if facts["sha256"] != i["audio"]["sha256"]
        || facts["durationMs"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            != i["audio"]["durationMs"].as_u64()
    {
        return Err(invalid());
    }
    Ok(())
}
