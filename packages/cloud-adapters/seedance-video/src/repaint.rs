//! The hosted asset identifier is delivered by a separate host lease, never via editable parameters.
use super::*;
use crate::provider::port;

const OP: &str = "local.bgx.seedance-video/repaint";

pub(crate) fn selected(payload: &Value) -> bool {
    payload["capabilityKey"] == "video.edit"
        && payload["modelId"] == MODEL
        && payload["operationId"] == OP
        && payload["operationVersion"] == 1
}

pub(crate) fn capability() -> Value {
    let config = schema("config", CONFIGURATION);
    let input = schema("input", include_str!("../schemas/repaint.json"));
    let output = schema("output", include_str!("../schemas/output.json"));
    let resume = schema("resume", include_str!("../schemas/resume.json"));
    let controls:Vec<_> = [
        ("/source","media","待编辑视频"), ("/sourceRange","time_span","视频范围"),
        ("/backgroundImage","media","背景参考图"), ("/outfitImage","media","服装参考图"),
        ("/prompt","multiline","提示词"), ("/width","integer","宽度"),
        ("/height","integer","高度"), ("/fps","integer","帧率"), ("/audio","select","音频"),
        ("/advanced/resolution","select","分辨率")
    ].into_iter().map(|(pointer,widget,label)|json!({"fieldPointer":pointer,"widget":widget,"label":label,"group":"","description":""})).collect();
    json!({
        "schemaVersion":2,"localId":"repaint","capabilityKey":"video.edit","transportSlot":"video","modelIds":[MODEL],
        "configurationSchema":{"id":"config","digest":config["digest"]},"schemas":[config,input,output,resume],
        "operations":[{"id":OP,"version":1,"label":"视频重绘",
            "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
            "resumeSchema":{"id":"resume","digest":resume["digest"]},"uiSchema":{"controls":controls},
            "mediaSlots":[
                {"role":"source","inputPointer":"/source","mediaKind":"video","minCount":1,"maxCount":1},
                {"role":"background","inputPointer":"/backgroundImage","mediaKind":"image","minCount":0,"maxCount":1},
                {"role":"outfit","inputPointer":"/outfitImage","mediaKind":"image","minCount":0,"maxCount":1}
            ],
            "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"best_effort","resumable":true,"remoteIdempotency":false}}]
    })
}

fn lease<'a>(payload: &'a Value, id: &str, kind: &str) -> Result<&'a Value> {
    let mut matches = payload["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["id"] == id);
    let entry = matches
        .next()
        .filter(|item| item["kind"] == kind)
        .ok_or(Failure::invalid("重绘素材未绑定或类型不符"))?;
    if matches.next().is_some() {
        return Err(Failure::invalid("重绘素材重复绑定"));
    }
    Ok(entry)
}

fn binding(host: &mut dyn Host, payload: &Value) -> Result<String> {
    let entry = lease(payload, "repaintBinding", "file")?;
    let handle = entry["handle"]
        .as_str()
        .ok_or(Failure::invalid("缺少授权记录"))?;
    let info = port(host, "host-media.info", json!({"handle":handle}))?;
    let size = info["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|size| {
            (1..=4096).contains(size)
                && info["mime"] == "application/octet-stream"
                && info["kind"] == "file"
        })
        .ok_or(Failure::invalid("授权记录类型或大小无效"))?;
    let bytes = host
        .read_media(handle, 0, size)
        .map_err(|_| Failure::invalid("无法读取授权记录"))?;
    if bytes.len() != size as usize {
        return Err(Failure::invalid("授权记录不完整"));
    }
    let record: Value =
        serde_json::from_slice(&bytes).map_err(|_| Failure::invalid("授权记录无效"))?;
    let url = record["url"]
        .as_str()
        .filter(|url| {
            url.strip_prefix("asset://").is_some_and(|id| {
                (1..=128).contains(&id.len())
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
        })
        .ok_or(Failure::invalid("请先绑定当前选区对应的方舟授权视频素材"))?;
    Ok(String::from(url))
}

pub(crate) fn body(host: &mut dyn Host, payload: &Value) -> Result<Value> {
    let input = &payload["input"];
    let range = &input["sourceRange"];
    if input["source"]["mediaId"] != "source"
        || range["mediaId"] != "source"
        || range["startMs"] != 0
        || !matches!(range["endMs"].as_u64(), Some(4000..=30000))
    {
        return Err(Failure::invalid(
            "方舟视频重绘仅支持 4 至 30 秒的已裁剪视频",
        ));
    }
    lease(payload, "source", "video")?;
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .ok_or(Failure::invalid("请填写重绘要求"))?;
    let resolution = match input["advanced"].get("resolution") {
        None => "720p",
        Some(value) => value
            .as_str()
            .filter(|s| matches!(*s, "720p" | "1080p"))
            .ok_or(Failure::invalid("不支持的重绘分辨率"))?,
    };
    let asset = binding(host, payload)?;
    let mut content = alloc::vec![Value::Null];
    let mut references = String::new();
    for (slot, label) in [("backgroundImage", "背景"), ("outfitImage", "服装")] {
        if let Some(image) = input.get(slot) {
            if image["mediaId"] != slot {
                return Err(Failure::invalid("参考图与槽位不匹配"));
            }
            let url = media::data_url(host, lease(payload, slot, "image")?, "image")?;
            references.push_str(&format!("{label}参考 @image{}，", content.len()));
            content
                .push(json!({"type":"image_url","role":"reference_image","image_url":{"url":url}}));
        }
    }
    let text = include_str!("repaint-prompt.txt")
        .trim()
        .replace("{references}", &references)
        .replace("{prompt}", prompt);
    content[0] = json!({"type":"text","text":text});
    content.push(json!({"type":"video_url","role":"reference_video","video_url":{"url":asset}}));
    // AudioPolicy::Source is reattached on the host. Never synthesize replacement speech.
    Ok(
        json!({"model":MODEL,"omni_reference_task_type":"edit","duration":-1,"ratio":"adaptive",
        "resolution":resolution,"generate_audio":false,"content":content}),
    )
}
