//! Direct video.edit operation. Signed URLs live only in the submission body.
use super::*;
use crate::contracts::{control, schema};

pub(super) const ID: &str = "local.thirdparty.kling4-omni/repaint";

pub(super) fn input_schema() -> Value {
    schema("input", include_str!("../../schemas/repaint.input.json"))
}

pub(super) fn contract() -> Value {
    let input = input_schema();
    let config = schema(
        "configuration",
        include_str!("../../schemas/configuration.json"),
    );
    let output = schema("output", include_str!("../../schemas/output.json"));
    let resume = schema("resume", include_str!("../../schemas/resume.json"));
    let controls: Vec<Value> = [
        ("/source", "media", "源视频"),
        ("/sourceRange", "time_span", "处理范围"),
        ("/backgroundImage", "media", "背景图"),
        ("/outfitImage", "media", "服装图"),
        ("/prompt", "multiline", "提示词"),
        ("/width", "integer", "输出宽度"),
        ("/height", "integer", "输出高度"),
        ("/fps", "integer", "帧率"),
        ("/audio", "select", "音频"),
        ("/advanced/resolution", "select", "清晰度"),
    ]
    .into_iter()
    .map(|(p, w, l)| control(p, w, l, None))
    .collect();
    json!({
        "schemaVersion":2,"localId":"repaint","capabilityKey":"video.edit","transportSlot":"video",
        "modelIds":[modes::STANDARD],
        "configurationSchema":{"id":"configuration","digest":config["digest"]},
        "schemas":[input,output,config,resume],
        "operations":[{
            "id":ID,"version":1,"label":"视频重绘",
            "inputSchema":{"id":"input","digest":input["digest"]},
            "outputSchema":{"id":"output","digest":output["digest"]},
            "resumeSchema":{"id":"resume","digest":resume["digest"]},
            "uiSchema":{"controls":controls},
            "mediaSlots":[
                {"role":"source","inputPointer":"/source","mediaKind":"video","minCount":1,"maxCount":1},
                {"role":"backgroundImage","inputPointer":"/backgroundImage","mediaKind":"image","minCount":0,"maxCount":1},
                {"role":"outfitImage","inputPointer":"/outfitImage","mediaKind":"image","minCount":0,"maxCount":1}
            ],
            "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false}
        }]
    })
}

pub(super) fn material(input: &Value) -> core::result::Result<Value, (&'static str, &'static str)> {
    let range = &input["sourceRange"];
    if range["mediaId"] != "source"
        || input["source"]["mediaId"] != "source"
        || range["startMs"] != 0
    {
        return Err(("/source", "请重新选择源视频"));
    }
    let ms = range["endMs"]
        .as_u64()
        .filter(|v| (3000..=30000).contains(v))
        .ok_or(("/sourceRange", "可灵重绘支持 3–30 秒视频"))?;
    let text = input["prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(("/prompt", "请输入重绘要求"))?;
    let templates: Value = serde_json::from_str(include_str!("../../schemas/repaint.prompt.json"))
        .expect("repaint templates");
    let mut prompt = String::from(
        templates["instruction"]
            .as_str()
            .expect("repaint instruction"),
    );
    let mut images = Vec::new();
    for slot in ["backgroundImage", "outfitImage"] {
        if let Some(item) = input.get(slot) {
            if item["mediaId"] != slot {
                return Err(("/source", "参考图绑定不一致"));
            }
            let id = format!("image_{}", images.len() + 1);
            prompt.push_str(
                &templates[slot]
                    .as_str()
                    .expect("repaint binding")
                    .replace("{id}", &id),
            );
            images.push(json!({"type":"refer_image","id":id,"mediaId":slot}));
        }
    }
    prompt.push_str(text);
    if !validate_kling4_prompt(&prompt) {
        return Err(("/prompt", "重绘提示词超出可灵长度限制"));
    }
    let resolution = input["advanced"]
        .get("resolution")
        .map_or(Some("720p"), Value::as_str)
        .filter(|r| matches!(*r, "720p" | "1080p"))
        .ok_or(("/advanced/resolution", "请选择重绘清晰度"))?;
    let audio = match input["audio"].as_str() {
        Some("source") => "original",
        Some("none") => "native",
        _ => return Err(("/audio", "音频选择无效")),
    };
    Ok(json!({"images":images,"prompt":prompt,"staticItems":[],
        "settings":{"duration":(ms+500)/1000,"audio":audio,"resolution":resolution,"aspect_ratio":"adaptive"}}))
}

pub(super) fn bind(h: &mut dyn Host, p: &Value, mat: &mut Value) -> Result<()> {
    let bad = || invalid("请重新准备可灵重绘源视频");
    let leases = p["media"].as_array().ok_or_else(bad)?;
    if !leases
        .iter()
        .any(|m| m["id"] == "source" && m["kind"] == "video")
    {
        return Err(bad());
    }
    let mut matches = leases.iter().filter(|m| m["id"] == "repaintBinding");
    let lease = matches.next().ok_or_else(bad)?;
    if matches.next().is_some()
        || lease["kind"] != "file"
        || lease["mime"] != "application/octet-stream"
    {
        return Err(bad());
    }
    let handle = lease["handle"].as_str().ok_or_else(bad)?;
    let stat = port(h, "host-media.info", json!({"handle":handle}))?;
    if ["id", "mime", "kind", "byteLength"]
        .iter()
        .any(|key| stat[*key] != lease[*key])
    {
        return Err(bad());
    }
    let len = stat["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=4096).contains(n))
        .ok_or_else(bad)?;
    let bytes = h.read_media(handle, 0, len).map_err(|_| bad())?;
    if bytes.len() != len as usize {
        return Err(bad());
    }
    let binding: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let url = binding["url"]
        .as_str()
        .filter(|s| valid_https_url(s))
        .ok_or_else(bad)?;
    mat["staticItems"] = json!([{"type":"base_video","id":"video_1","url":url}]);
    Ok(())
}
