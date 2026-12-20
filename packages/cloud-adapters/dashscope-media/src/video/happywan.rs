use alloc::{format, string::ToString, vec, vec::Vec};
use bgx_adapter_v2_sdk::Host;
use serde_json::{json, Value};

use super::media_inputs::{control, convert};
use super::{download, exchange, schema, Failure, CONFIG};

const MODELS: [&str; 2] = ["happywan", "happywan-prime"];
const QUERY: &str = "/api/v1/tasks";
const SUBMIT: &str = "/api/v1/services/aigc/video-generation/video-synthesis";
const TASK_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"properties":{"taskId":{"type":"string","minLength":1}},"required":["taskId"]}"#;
const VIDEO_SOURCES: &str = "/referenceVideoSources";
const AUDIO_SOURCES: &str = "/referenceAudioSources";
const PROMPT_MAX: usize = 25000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    First,
    Last,
    FirstLast,
    Reference,
    Edit,
    Extend,
}

#[derive(Clone, Copy)]
struct Op {
    kind: Kind,
    local_id: &'static str,
    id: &'static str,
    mode: &'static str,
    label: &'static str,
    task_type: &'static str,
}

const OPS: &[Op] = &[
    Op {
        kind: Kind::Text,
        local_id: "happywan-text",
        id: "local.bgx.dashscope-media/happywan-text",
        mode: "text_to_video",
        label: "HappyWan 文生视频",
        task_type: "auto",
    },
    Op {
        kind: Kind::First,
        local_id: "happywan-first-frame",
        id: "local.bgx.dashscope-media/happywan-first-frame",
        mode: "image_to_video",
        label: "HappyWan 首帧",
        task_type: "auto",
    },
    Op {
        kind: Kind::Last,
        local_id: "happywan-last-frame",
        id: "local.bgx.dashscope-media/happywan-last-frame",
        mode: "last_frame",
        label: "HappyWan 尾帧",
        task_type: "auto",
    },
    Op {
        kind: Kind::FirstLast,
        local_id: "happywan-first-last-frame",
        id: "local.bgx.dashscope-media/happywan-first-last-frame",
        mode: "first_last_frame",
        label: "HappyWan 首尾帧",
        task_type: "auto",
    },
    Op {
        kind: Kind::Reference,
        local_id: "happywan-reference",
        id: "local.bgx.dashscope-media/happywan-reference",
        mode: "reference_to_video",
        label: "HappyWan 多模态参考",
        task_type: "reference",
    },
    Op {
        kind: Kind::Edit,
        local_id: "happywan-edit",
        id: "local.bgx.dashscope-media/happywan-edit",
        mode: "video_edit",
        label: "HappyWan 视频编辑",
        task_type: "edit",
    },
    Op {
        kind: Kind::Extend,
        local_id: "happywan-extend",
        id: "local.bgx.dashscope-media/happywan-extend",
        mode: "video_extend",
        label: "HappyWan 视频延长",
        task_type: "extend",
    },
];

fn requires_prompt(kind: Kind) -> bool {
    matches!(kind, Kind::Text | Kind::Edit | Kind::Extend)
}

fn adaptive_only(kind: Kind) -> bool {
    matches!(kind, Kind::Edit | Kind::Extend)
}

pub(crate) fn capabilities() -> Vec<Value> {
    OPS.iter().copied().map(capability).collect()
}

fn capability(op: Op) -> Value {
    let configuration = schema("configuration", CONFIG);
    let required = if requires_prompt(op.kind) {
        json!(["inputMode", "prompt"])
    } else {
        json!(["inputMode"])
    };
    let ratios = if adaptive_only(op.kind) {
        json!(["adaptive"])
    } else {
        json!(["adaptive", "21:9", "16:9", "4:3", "1:1", "3:4", "9:16"])
    };
    let mut input_schema = json!({
        "type":"object","additionalProperties":false,"required":required,
        "properties":{
            "inputMode":{"type":"string","const":op.mode,"enum":[op.mode],"default":op.mode},
            "prompt":{"type":"string","minLength":usize::from(requires_prompt(op.kind)),"maxLength":PROMPT_MAX},
            "durationSeconds":{"type":"integer","anyOf":[{"const":-1},{"minimum":2,"maximum":45}],"default":5},
            "resolution":{"type":"string","enum":["480P","720P","1080P"],"default":"1080P"},
            "aspectRatio":{"type":"string","enum":ratios,"default":"adaptive"},
            "generateAudio":{"type":"boolean","default":true},
            "returnLastFrame":{"type":"boolean","default":false},
            "outputFormat":{"type":"string","enum":["mp4","mov"],"default":"mp4"},
            "watermark":{"type":"boolean","default":false}
        }
    });
    input_schema["properties"]["durationSeconds"]["default"] = json!(-1);
    if op.kind == Kind::Edit {
        input_schema["properties"]["durationSeconds"] = json!({"type":"integer","const":-1,"default":-1});
    }
    let mut controls: Vec<_> = [
        ("/inputMode", "select", "生成方式", Some("inputMode")),
        ("/prompt", "multiline", "提示词", Some("prompt")),
        ("/durationSeconds", "number", "时长（秒）", Some("duration")),
        ("/resolution", "select", "分辨率", Some("resolution")),
        ("/aspectRatio", "select", "画幅", Some("aspectRatio")),
        ("/generateAudio", "toggle", "生成声音", None),
        ("/returnLastFrame", "toggle", "返回尾帧图", None),
        ("/outputFormat", "select", "输出格式", None),
        ("/watermark", "toggle", "水印", None),
    ]
    .into_iter()
    .map(|(pointer, widget, label, role)| control(pointer, widget, label, role))
    .collect();
    let slots = describe(op, &mut input_schema, &mut controls);
    let input = schema("input", &input_schema.to_string());
    let output = schema("output", TASK_SCHEMA);
    let resume = schema("resume", TASK_SCHEMA);
    json!({"schemaVersion":2,"localId":op.local_id,"capabilityKey":"video.generate","transportSlot":"video","modelIds":MODELS,
            "configurationSchema":{"id":"configuration","digest":configuration["digest"]},"schemas":[configuration,input,output,resume],
            "operations":[{"id":op.id,"version":1,"inputProfile":"operation-input-v1","label":op.label,
                "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
                "resumeSchema":{"id":"resume","digest":resume["digest"]},"uiSchema":{"controls":controls},
                "mediaSlots":slots,"outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
                "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false}}]
    })
}

fn require(schema: &mut Value, name: &str) {
    schema["required"]
        .as_array_mut()
        .expect("required")
        .push(json!(name));
}

fn describe(op: Op, schema: &mut Value, controls: &mut Vec<Value>) -> Vec<Value> {
    let mut slots = Vec::new();
    match op.kind {
        Kind::Text => {}
        Kind::First => {
            schema["properties"]["firstFrame"] = json!({"type":"array","minItems":1,"maxItems":1,"items":{"type":"string","minLength":1}});
            require(schema, "firstFrame");
            controls.push(control("/firstFrame", "media", "首帧", None));
            slots.push(json!({"inputPointer":"/firstFrame","role":"first_frame","mediaKind":"image","minCount":1,"maxCount":1}));
        }
        Kind::Last => {
            schema["properties"]["lastFrame"] = json!({"type":"array","minItems":1,"maxItems":1,"items":{"type":"string","minLength":1}});
            require(schema, "lastFrame");
            controls.push(control("/lastFrame", "media", "尾帧", None));
            slots.push(json!({"inputPointer":"/lastFrame","role":"last_frame","mediaKind":"image","minCount":1,"maxCount":1}));
        }
        Kind::FirstLast => {
            schema["properties"]["firstFrame"] = json!({"type":"array","minItems":1,"maxItems":1,"items":{"type":"string","minLength":1}});
            schema["properties"]["lastFrame"] = json!({"type":"array","minItems":1,"maxItems":1,"items":{"type":"string","minLength":1}});
            require(schema, "firstFrame");
            require(schema, "lastFrame");
            controls.push(control("/firstFrame", "media", "首帧", None));
            controls.push(control("/lastFrame", "media", "尾帧", None));
            slots.push(json!({"inputPointer":"/firstFrame","role":"first_frame","mediaKind":"image","minCount":1,"maxCount":1}));
            slots.push(json!({"inputPointer":"/lastFrame","role":"last_frame","mediaKind":"image","minCount":1,"maxCount":1}));
        }
        Kind::Reference | Kind::Edit => {
            schema["properties"]["referenceImages"] = json!({"type":"array","minItems":0,"maxItems":50,"items":{"type":"string","minLength":1}});
            schema["properties"]["referenceVideoSources"] = json!({"type":"string","maxLength":12000});
            schema["properties"]["referenceAudioSources"] = json!({"type":"string","maxLength":12000});
            controls.push(control("/referenceImages", "media", "参考图片", None));
            controls.push(control(VIDEO_SOURCES, "multiline", "参考视频地址", None));
            slots.push(super::audio::declare(schema, controls, 10));
            controls.push(control(AUDIO_SOURCES, "multiline", "参考音频地址", None));
            if op.kind == Kind::Edit {
                schema["properties"]["referenceVideoSources"]["minLength"] = json!(1);
                require(schema, "referenceVideoSources");
            }
            slots.push(json!({"inputPointer":"/referenceImages","role":"reference_image","mediaKind":"image","minCount":0,"maxCount":50}));
        }
        Kind::Extend => {
            schema["properties"]["referenceVideoSources"] = json!({"type":"string","minLength":1,"maxLength":12000});
            require(schema, "referenceVideoSources");
            controls.push(control(VIDEO_SOURCES, "multiline", "参考视频地址", None));
        }
    }
    slots
}

fn selected(selection: &Value) -> Option<(&str, Op)> {
    let model = selection["modelId"].as_str()?;
    if !MODELS.contains(&model)
        || selection["capabilityKey"] != "video.generate"
        || selection["operationVersion"] != 1
    {
        return None;
    }
    let op = OPS
        .iter()
        .copied()
        .find(|op| selection["operationId"] == op.id)?;
    Some((model, op))
}

pub(crate) fn owns(selection: &Value) -> bool {
    selected(selection).is_some()
}

fn image_ids<'a>(input: &'a Value, field: &str) -> Result<Vec<&'a str>, (&'static str, &'static str)> {
    let pointer = match field {
        "firstFrame" => "/firstFrame",
        "lastFrame" => "/lastFrame",
        "referenceImages" => "/referenceImages",
        _ => "/inputMode",
    };
    let values = input
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut ids = Vec::new();
    for value in values {
        let id = value
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or((pointer, "HappyWan 图片素材引用无效"))?;
        ids.push(id);
    }
    Ok(ids)
}

fn push_urls(
    media: &mut Vec<Value>,
    input: &Value,
    pointer: &'static str,
    role: &'static str,
    min: usize,
    max: usize,
) -> Result<(), (&'static str, &'static str)> {
    let urls: Vec<_> = input
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if !(min..=max).contains(&urls.len()) {
        return Err((pointer, "HappyWan 素材地址数量不符"));
    }
    for url in urls {
        if !approved_source(url) {
            return Err((pointer, "请输入 HTTPS 公网地址或厂商临时 OSS 地址"));
        }
        media.push(json!({"type":role,"url":url}));
    }
    Ok(())
}

fn approved_source(url: &str) -> bool {
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '#'))
    {
        return false;
    }
    if let Some(key) = url.strip_prefix("oss://dashscope-instant/") {
        return !key.is_empty()
            && !key.contains('?')
            && key
                .split('/')
                .all(|part| !part.is_empty() && !matches!(part, "." | ".."));
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    !authority.starts_with('.')
        && !authority.ends_with('.')
        && authority.contains('.')
        && authority
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
}

pub(crate) fn material(
    selection: &Value,
    input: &Value,
) -> Result<Value, (&'static str, &'static str)> {
    let (model, op) = selected(selection).ok_or(("/inputMode", "HappyWan 操作身份无效"))?;
    if input["inputMode"] != op.mode {
        return Err(("/inputMode", "所选 HappyWan 操作与生成方式不一致"));
    }
    let prompt = input["prompt"]
        .as_str()
        .filter(|text| !text.trim().is_empty());
    if requires_prompt(op.kind) && prompt.is_none() {
        return Err(("/prompt", "请输入提示词"));
    }
    if prompt.is_some_and(|text| text.chars().count() > PROMPT_MAX) {
        return Err(("/prompt", "HappyWan 提示词最多 25000 字符"));
    }
    let ratio = input["aspectRatio"].as_str().unwrap_or("adaptive");
    if adaptive_only(op.kind) && ratio != "adaptive" {
        return Err(("/aspectRatio", "HappyWan 编辑/延长需要自适应画幅"));
    }
    let duration = input["durationSeconds"].as_i64().unwrap_or(-1);
    if op.kind == Kind::Edit && duration != -1 {
        return Err(("/durationSeconds", "HappyWan 视频编辑须使用智能时长 -1"));
    }
    if duration != -1 && !(2..=45).contains(&duration) {
        return Err((
            "/durationSeconds",
            "HappyWan 时长应在 2–45 秒，或使用智能时长",
        ));
    }
    let mut media = Vec::new();
    match op.kind {
        Kind::Text => {}
        Kind::First => {
            let ids = image_ids(input, "firstFrame")?;
            if ids.len() != 1 {
                return Err(("/firstFrame", "HappyWan 首帧需要 1 张图片"));
            }
            media.push(json!({"type":"first_frame","mediaId":ids[0]}));
        }
        Kind::Last => {
            let ids = image_ids(input, "lastFrame")?;
            if ids.len() != 1 {
                return Err(("/lastFrame", "HappyWan 尾帧需要 1 张图片"));
            }
            media.push(json!({"type":"last_frame","mediaId":ids[0]}));
        }
        Kind::FirstLast => {
            let first = image_ids(input, "firstFrame")?;
            let last = image_ids(input, "lastFrame")?;
            if first.len() != 1 || last.len() != 1 {
                return Err(("/firstFrame", "HappyWan 首尾帧各需要 1 张图片"));
            }
            media.push(json!({"type":"first_frame","mediaId":first[0]}));
            media.push(json!({"type":"last_frame","mediaId":last[0]}));
        }
        Kind::Reference | Kind::Edit => {
            let images = image_ids(input, "referenceImages")?;
            if images.len() > 50 {
                return Err(("/referenceImages", "HappyWan 参考图片最多 50 张"));
            }
            for id in images {
                media.push(json!({"type":"reference_image","mediaId":id}));
            }
            push_urls(&mut media, input, VIDEO_SOURCES, "reference_video", usize::from(op.kind == Kind::Edit), 10)?;
            let count = super::audio::append(&mut media, input, 10)?;
            push_urls(&mut media, input, AUDIO_SOURCES, "reference_audio", 0, 10 - count)?;
            if media.is_empty() && prompt.is_none() {
                return Err(("/referenceImages", "请提供提示词或至少一项参考素材"));
            }
            if media.is_empty() {
                return Err(("/referenceImages", "参考生视频至少提供一项参考素材"));
            }
        }
        Kind::Extend => {
            if ["referenceImages", "referenceAudios", "referenceAudioSources"].iter().any(|key| input.get(*key).is_some()) {
                return Err(("/referenceVideoSources", "HappyWan 视频延长仅支持视频素材"));
            }
            push_urls(&mut media, input, VIDEO_SOURCES, "reference_video", 1, 10)?;
        }
    }
    if matches!(op.kind, Kind::Text) && prompt.is_none() {
        return Err(("/prompt", "请输入提示词"));
    }
    let mut operation_input = json!({});
    if let Some(prompt) = prompt {
        operation_input["prompt"] = json!(prompt);
    }
    if !media.is_empty() {
        operation_input["media"] = json!(media);
    }
    Ok(json!({
        "model": model,
        "input": operation_input,
        "parameters": {
            "reference_task_type": op.task_type,
            "duration": duration,
            "resolution": input["resolution"].as_str().unwrap_or("1080P"),
            "ratio": ratio,
            "audio": input["generateAudio"].as_bool().unwrap_or(true),
            "return_last_frame": input["returnLastFrame"].as_bool().unwrap_or(false),
            "output_format": input["outputFormat"].as_str().unwrap_or("mp4"),
            "watermark": input["watermark"].as_bool().unwrap_or(false)
        }
    }))
}

fn task_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    })
}

pub(crate) fn submit(host: &mut dyn Host, payload: &Value, budget: u64) -> Result<Value, Failure> {
    let mut request = material(payload, &payload["input"])
        .map_err(|(_, message)| Failure::new("INVALID_INPUT", message))?;
    if payload["preparation"]["material"] != request {
        return Err(Failure::new("INVALID_INPUT", "HappyWan 提交与原预检不一致"));
    }
    let needs_oss = convert(host, &mut request, payload, budget)?;
    let mut headers = vec![json!({"name":"X-DashScope-Async","value":"enable"})];
    if needs_oss {
        headers.push(json!({"name":"X-DashScope-OssResourceResolve","value":"enable"}));
    }
    let (response, _) = exchange(
        host,
        payload,
        SUBMIT,
        "POST",
        Some(&request),
        json!(headers),
        budget,
    )?;
    let id = task_id(&response["output"]["task_id"])
        .ok_or_else(|| Failure::new("ACCEPTANCE_UNKNOWN", "HappyWan 未返回可核实的原任务号"))?;
    Ok(
        json!({"kind":"accepted","vendorTaskId":id,"resumeToken":{"taskId":id},"appliedParams":null,"usage":null}),
    )
}

fn usage(response: &Value) -> Value {
    let measurements: Vec<_> = [
        ("duration", "duration", "seconds"),
        (
            "input_video_duration",
            "local.bgx.dashscope-media/input_duration",
            "seconds",
        ),
        (
            "output_video_duration",
            "local.bgx.dashscope-media/output_duration",
            "seconds",
        ),
        (
            "video_count",
            "local.bgx.dashscope-media/video_count",
            "local.bgx.dashscope-media/videos",
        ),
    ]
    .into_iter()
    .filter_map(|(field, metric, unit)| {
        response["usage"][field].as_number().map(|amount| {
            json!({"metric":metric,"unit":unit,"amount":amount.to_string(),"source":"reported"})
        })
    })
    .collect();
    if measurements.is_empty() {
        Value::Null
    } else {
        json!({"measurements":measurements})
    }
}

pub(crate) fn query(host: &mut dyn Host, payload: &Value, budget: u64) -> Result<Value, Failure> {
    if selected(payload).is_none() {
        return Err(Failure::new("INVALID_INPUT", "HappyWan 续办操作身份无效"));
    }
    let id = task_id(&payload["vendorTaskId"])
        .filter(|id| payload["resumeToken"]["taskId"] == *id)
        .ok_or_else(|| Failure::new("INVALID_INPUT", "HappyWan 续办与原任务号不一致"))?;
    let (response, _) = exchange(
        host,
        payload,
        &format!("{QUERY}/{id}"),
        "GET",
        None,
        json!([]),
        budget,
    )?;
    let output = &response["output"];
    if task_id(&output["task_id"]) != Some(id) {
        return Err(Failure::new(
            "UPSTREAM_ERROR",
            "HappyWan 查询返回另一条任务或缺少任务号",
        ));
    }
    let mut outputs = Vec::new();
    let mut data = Value::Null;
    let mut failure = Value::Null;
    let status = match output["task_status"].as_str() {
        Some("PENDING") => "queued",
        Some("RUNNING") => "running",
        Some("SUCCEEDED") => {
            let video = output["video_url"]
                .as_str()
                .filter(|url| url.starts_with("https://"))
                .ok_or_else(|| Failure::new("UPSTREAM_ERROR", "HappyWan 成功回执缺少视频下载地址"))?;
            outputs.push(download(host, video, "video", budget)?);
            if let Some(frame) = output["last_frame_url"]
                .as_str()
                .filter(|url| url.starts_with("https://"))
            {
                outputs.push(download(host, frame, "last_frame", budget)?);
            }
            data = json!({"taskId":id});
            "succeeded"
        }
        Some(state @ ("FAILED" | "CANCELED")) => {
            let (status, category, message) = if state == "FAILED" {
                ("failed", "vendorTaskFailed", "HappyWan 视频任务失败")
            } else {
                ("cancelled", "vendorTaskCancelled", "HappyWan 视频任务已取消")
            };
            failure = json!({"category":category,"message":message,"vendorCode":output["code"].as_str(),"details":null});
            status
        }
        _ => return Err(Failure::new("UPSTREAM_ERROR", "HappyWan 原任务状态未知")),
    };
    Ok(
        json!({"status":status,"progress":null,"outputs":outputs,"data":data,
        "usage":usage(&response),"terminalFailure":failure,"resumeToken":payload["resumeToken"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(op: &str, model: &str) -> Value {
        json!({
            "capabilityKey":"video.generate",
            "operationId":op,
            "operationVersion":1,
            "modelId":model
        })
    }

    #[test]
    fn text_material_uses_auto_and_happywan_models() {
        let material = material(
            &selection("local.bgx.dashscope-media/happywan-text", "happywan-prime"),
            &json!({"inputMode":"text_to_video","prompt":"一只猫在屋顶奔跑","durationSeconds":8,"resolution":"720P","aspectRatio":"16:9"}),
        )
        .unwrap();
        assert_eq!(material["model"], "happywan-prime");
        assert_eq!(material["parameters"]["reference_task_type"], "auto");
        assert_eq!(material["parameters"]["duration"], 8);
        assert!(material["input"].get("media").is_none());
    }

    #[test]
    fn edit_requires_adaptive_and_smart_duration() {
        let err = material(
            &selection("local.bgx.dashscope-media/happywan-edit", "happywan"),
            &json!({"inputMode":"video_edit","prompt":"把天空改成黄昏","durationSeconds":5,"aspectRatio":"16:9","referenceVideoSources":"https://assets.example/a.mp4"}),
        )
        .unwrap_err();
        assert_eq!(err.0, "/aspectRatio");
        let ok = material(
            &selection("local.bgx.dashscope-media/happywan-edit", "happywan"),
            &json!({"inputMode":"video_edit","prompt":"把天空改成黄昏","durationSeconds":-1,"aspectRatio":"adaptive","referenceVideoSources":"https://assets.example/a.mp4"}),
        )
        .unwrap();
        assert_eq!(ok["parameters"]["reference_task_type"], "edit");
        assert_eq!(ok["parameters"]["duration"], -1);
    }

    #[test]
    fn reference_rejects_empty_media() {
        let err = material(
            &selection("local.bgx.dashscope-media/happywan-reference", "happywan"),
            &json!({"inputMode":"reference_to_video","prompt":"参考图1走路"}),
        )
        .unwrap_err();
        assert_eq!(err.0, "/referenceImages");
    }

    #[test]
    fn first_last_keeps_roles() {
        let frozen = material(
            &selection(
                "local.bgx.dashscope-media/happywan-first-last-frame",
                "happywan",
            ),
            &json!({"inputMode":"first_last_frame","firstFrame":["a"],"lastFrame":["b"],"durationSeconds":5}),
        )
        .unwrap();
        assert_eq!(
            frozen["input"]["media"],
            json!([
                {"type":"first_frame","mediaId":"a"},
                {"type":"last_frame","mediaId":"b"}
            ])
        );
        assert_eq!(frozen["parameters"]["reference_task_type"], "auto");
    }
}
