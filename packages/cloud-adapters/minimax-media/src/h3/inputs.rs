use super::{provider, Failure, Host, INPUT_SCHEMA, MODEL, TASK_SCHEMA};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

const MB: usize = 1024 * 1024;
pub(super) const BODY_LIMIT: usize = 64 * MB;
type Diagnostic = (&'static str, &'static str);

#[derive(Clone, Copy)]
struct Slot {
    field: &'static str,
    role: &'static str,
    kind: &'static str,
    label: &'static str,
    max: usize,
}
const FIRST: Slot = Slot {
    field: "firstFrame",
    role: "first_frame",
    kind: "image",
    label: "首帧",
    max: 1,
};
const LAST: Slot = Slot {
    field: "lastFrame",
    role: "last_frame",
    kind: "image",
    label: "尾帧",
    max: 1,
};
const IMAGES: Slot = Slot {
    field: "referenceImages",
    role: "reference_image",
    kind: "image",
    label: "参考图",
    max: 9,
};
const VIDEOS: Slot = Slot {
    field: "referenceVideos",
    role: "reference_video",
    kind: "video",
    label: "参考视频",
    max: 3,
};
const AUDIO: Slot = Slot {
    field: "referenceAudios",
    role: "reference_audio",
    kind: "audio",
    label: "音色参考",
    max: 3,
};
const BASE: Slot = Slot {
    field: "baseVideo",
    role: "base_video",
    kind: "video",
    label: "原始 768P 视频",
    max: 1,
};
const SLOTS: &[Slot] = &[FIRST, LAST, IMAGES, VIDEOS, AUDIO, BASE];

pub(super) struct Operation {
    key: &'static str,
    mode: &'static str,
    label: &'static str,
    slots: &'static [Slot],
}
const OPS: &[Operation] = &[
    Operation {
        key: "h3-text",
        mode: "text_to_video",
        label: "文生视频",
        slots: &[],
    },
    Operation {
        key: "h3-first",
        mode: "image_to_video",
        label: "首帧生视频",
        slots: &[FIRST],
    },
    Operation {
        key: "h3-last",
        mode: "last_frame_only",
        label: "尾帧生视频",
        slots: &[LAST],
    },
    Operation {
        key: "h3-frames",
        mode: "first_last_frame",
        label: "首尾帧生视频",
        slots: &[FIRST, LAST],
    },
    Operation {
        key: "h3-reference",
        mode: "reference_to_video",
        label: "多模态参考生视频",
        slots: &[IMAGES, VIDEOS, AUDIO],
    },
    Operation {
        key: "h3-regenerate",
        mode: "video_edit",
        label: "768P 再生成 2K",
        slots: &[BASE, FIRST, LAST, IMAGES, VIDEOS, AUDIO],
    },
];
impl Operation {
    fn id(&self) -> String {
        format!("{}/{}", crate::parameters::PLUGIN, self.key)
    }
    fn regen(&self) -> bool {
        self.key == "h3-regenerate"
    }
    pub(super) fn path(&self) -> &'static str {
        if self.regen() {
            "/v2/video_regeneration"
        } else {
            "/v2/video_generation"
        }
    }
    fn min(&self, slot: Slot) -> usize {
        usize::from(
            slot.role == "base_video"
                || (!self.regen() && matches!(slot.role, "first_frame" | "last_frame")),
        )
    }
    fn schema(&self) -> Value {
        let mut s: Value = serde_json::from_str(INPUT_SCHEMA).expect("H3 schema");
        s["properties"]["inputMode"] =
            json!({"type":"string","const":self.mode,"enum":[self.mode],"default":self.mode});
        if self.regen() {
            s["required"] = json!(["inputMode", "prompt", "resolution"]);
            s["properties"]
                .as_object_mut()
                .unwrap()
                .remove("durationSeconds");
            s["properties"]
                .as_object_mut()
                .unwrap()
                .remove("aspectRatio");
            s["properties"]["resolution"] =
                json!({"type":"string","enum":["2K"],"const":"2K","default":"2K"});
        } else if self.mode != "text_to_video" {
            let field = &mut s["properties"]["aspectRatio"];
            if self.mode == "reference_to_video" {
                field["enum"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("adaptive"));
            } else {
                field["enum"] = json!(["adaptive"]);
                field["const"] = json!("adaptive");
            }
            field["default"] = json!("adaptive");
        }
        for &slot in self.slots {
            s["properties"][slot.field] = json!({"type":"array","minItems":self.min(slot),"maxItems":slot.max,"items":{"type":"string","minLength":1}});
            if self.min(slot) > 0 {
                s["required"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(slot.field));
            }
        }
        s
    }
    fn capability(&self) -> Value {
        let configuration = crate::schema("configuration", crate::CONFIG);
        let schema = self.schema();
        let input = crate::schema("input", &schema.to_string());
        let output = crate::schema("output", TASK_SCHEMA);
        let resume = crate::schema("resume", TASK_SCHEMA);
        let mut controls = Vec::new();
        for (field, widget, label, role) in [
            ("inputMode", "select", "生成方式", "inputMode"),
            ("prompt", "multiline", "提示词", "prompt"),
            ("durationSeconds", "number", "时长", "duration"),
            ("resolution", "select", "清晰度", "resolution"),
            ("aspectRatio", "select", "画幅", "aspectRatio"),
            ("aigcWatermark", "toggle", "水印", ""),
        ] {
            if schema["properties"].get(field).is_none() {
                continue;
            }
            let mut control = json!({"fieldPointer":format!("/{field}"),"widget":widget,"label":label,"group":"","description":""});
            if !role.is_empty() {
                control["displayRole"] = json!(role);
            }
            controls.push(control);
        }
        let slots:Vec<_>=self.slots.iter().map(|&slot|{
            let pointer=format!("/{}",slot.field);
            controls.push(json!({"fieldPointer":pointer,"widget":"media","label":slot.label,"group":"","description":""}));
            let role=if slot.role=="reference_audio" {"voice_timbre"} else {slot.role};
            json!({"inputPointer":pointer,"role":role,"mediaKind":slot.kind,"minCount":self.min(slot),"maxCount":slot.max})
        }).collect();
        json!({"schemaVersion":2,"localId":self.key,"capabilityKey":"video.generate","transportSlot":"video","modelIds":[MODEL],
          "configurationSchema":{"id":"configuration","digest":configuration["digest"]},"schemas":[configuration,input,output,resume],
          "operations":[{"id":self.id(),"version":1,"inputProfile":"operation-input-v1","label":self.label,
            "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
            "resumeSchema":{"id":"resume","digest":resume["digest"]},"uiSchema":{"controls":controls},"mediaSlots":slots,
            "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1},
                {"role":"provider-response","kind":"file","minCount":1,"maxCount":1}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false}}]})
    }
}
pub(crate) fn capabilities() -> impl Iterator<Item = Value> {
    OPS.iter().map(Operation::capability)
}
pub(super) fn operation(selection: &Value) -> Option<&'static Operation> {
    OPS.iter().find(|op| {
        selection["modelId"] == MODEL
            && selection["capabilityKey"] == "video.generate"
            && selection["operationId"] == op.id()
            && selection["operationVersion"] == 1
    })
}

pub(crate) fn material(selection: &Value, input: &Value) -> Result<Value, Diagnostic> {
    let op = operation(selection).ok_or(("", "MiniMax H3 操作身份无效"))?;
    if input["inputMode"] != op.mode {
        return Err(("/inputMode", "所选操作与输入模式不一致"));
    }
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .ok_or(("/prompt", "请输入提示词"))?;
    let mut content = vec![json!({"type":"text","text":prompt})];
    let mut frames = false;
    let mut visual = false;
    let mut audio = false;
    for &slot in SLOTS {
        let ids = match input.get(slot.field) {
            None => &[][..],
            Some(Value::Array(ids)) => ids.as_slice(),
            _ => return Err(("", "请重新选择参考素材")),
        };
        if !op.slots.iter().any(|s| s.field == slot.field) {
            if !ids.is_empty() {
                return Err(("", "当前生成方式不接受这类素材"));
            }
            continue;
        }
        if ids.len() < op.min(slot) || ids.len() > slot.max {
            return Err(("", "参考素材数量与当前操作不符"));
        }
        for id in ids {
            if !id.as_str().is_some_and(|s| !s.is_empty()) {
                return Err(("", "参考素材标识缺失"));
            }
            match slot.role {
                "first_frame" | "last_frame" => frames = true,
                "reference_image" | "reference_video" => visual = true,
                "reference_audio" => audio = true,
                _ => (),
            }
            content.push(json!({"type":format!("{}_url",slot.kind),"role":slot.role,"mediaId":id}));
        }
    }
    if frames && (visual || audio) {
        return Err(("", "首尾帧不能与多模态参考混用"));
    }
    if (op.mode == "reference_to_video" || audio) && !visual {
        return Err((
            "/referenceImages",
            "请至少选择一张参考图或一段参考视频，参考音频不能单独使用",
        ));
    }
    let mut body = json!({"model":MODEL,"content":content,"resolution":input["resolution"],"aigc_watermark":input["aigcWatermark"].as_bool().unwrap_or(false)});
    if op.regen() {
        if input["resolution"] != "2K" {
            return Err(("/resolution", "再生成仅支持 2K"));
        }
    } else {
        body["duration"] = input["durationSeconds"].clone();
        body["ratio"] = input["aspectRatio"].clone();
    }
    Ok(body)
}

fn mime(kind: &str, b: &[u8]) -> Option<&'static str> {
    let is = |offset: usize, s: &[u8]| b.get(offset..offset + s.len()) == Some(s);
    match kind {
        "image" if is(0, b"RIFF") && is(8, b"WEBP") => Some("image/webp"),
        "image" if is(4, b"ftypheic") => Some("image/heic"),
        "image" if is(4, b"ftypmif1") || is(4, b"ftypheif") => Some("image/heif"),
        "image" => provider::image_mime(b),
        "video" if is(4, b"ftyp") => Some("video/mp4"),
        "audio" if is(0, b"RIFF") && is(8, b"WAVE") => Some("audio/wav"),
        "audio" if is(0, b"ID3") || (b.len() > 1 && b[0] == 255 && b[1] & 0xe0 == 0xe0) => {
            Some("audio/mp3")
        }
        _ => None,
    }
}

// The preflight receipt freezes media IDs. Only submit can dereference leases.
pub(super) fn hydrate(
    host: &mut dyn Host,
    payload: &Value,
    body: &mut Value,
) -> Result<(), Failure> {
    let mut budget = BODY_LIMIT;
    for part in body["content"].as_array_mut().unwrap().iter_mut().skip(1) {
        let id = part.as_object_mut().unwrap().remove("mediaId").unwrap();
        let handle = payload["media"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["id"] == id)
            .and_then(|m| m["handle"].as_str())
            .ok_or_else(|| Failure::new("INVALID_INPUT", "参考素材租约缺失，请重新选择素材"))?;
        let (kind, limit) = match part["type"].as_str() {
            Some("image_url") => ("image", 30 * MB),
            Some("audio_url") => ("audio", 15 * MB),
            Some("video_url") => ("video", 50 * MB),
            _ => return Err(Failure::new("INVALID_INPUT", "不支持的素材类型")),
        };
        let bytes = provider::media_bytes(host, handle, limit.min(budget / 4 * 3))?;
        let mime = mime(kind, &bytes).ok_or_else(|| {
            Failure::new(
                "INVALID_INPUT",
                "请使用 JPG、PNG、WebP、HEIC、HEIF 图片，MP4、MOV 视频或 WAV、MP3 音频",
            )
        })?;
        let mut url = String::with_capacity(48 + bytes.len().div_ceil(3) * 4);
        use core::fmt::Write;
        write!(url, "data:{mime};base64,").unwrap();
        STANDARD.encode_string(&bytes, &mut url);
        budget = budget.saturating_sub(url.len());
        part[format!("{kind}_url")]["url"] = Value::String(url);
    }
    Ok(())
}
