//! Kling 4.5 Preview uses distinct request bodies for text, frames and draft conversion.
use super::{VideoMode, ASPECT_RATIOS};
use crate::{
    contracts::{control, schema, valid_vendor_id},
    PLUGIN,
};
use alloc::{format, string::ToString, vec, vec::Vec};
use serde_json::{json, Value};

pub(super) const MODEL: &str = "kling-4.5-preview";
const DRAFT_PATH: &str = "/draft-to-video/kling-4.5-preview";
const TEXT_PATH: &str = "/text-to-video/kling-4.5-preview";
const IMAGE_PATH: &str = "/image-to-video/kling-4.5-preview";

#[derive(Clone, Copy)]
struct Operation {
    local: &'static str,
    label: &'static str,
    mode: VideoMode,
    path: &'static str,
}

const OPS: [Operation; 4] = [
    Operation {
        local: "kling45-video-text",
        label: "可灵 4.5 文生视频",
        mode: VideoMode::Text,
        path: TEXT_PATH,
    },
    Operation {
        local: "kling45-video-first-frame",
        label: "可灵 4.5 首帧生视频",
        mode: VideoMode::FirstFrame,
        path: IMAGE_PATH,
    },
    Operation {
        local: "kling45-video-first-last-frame",
        label: "可灵 4.5 首尾帧生视频",
        mode: VideoMode::FirstLastFrame,
        path: IMAGE_PATH,
    },
    Operation {
        local: "kling45-video-draft",
        label: "可灵 4.5 · 样片转正",
        mode: VideoMode::Text,
        path: DRAFT_PATH,
    },
];

impl Operation {
    fn input(self) -> Value {
        let mode = self.mode.input_mode();
        let mut fields = json!({
        "inputMode":{"type":"string","const":mode,"enum":[mode],"default":mode},
        "watermarkEnabled":{"type":"boolean","default":false}
        });
        if self.path == DRAFT_PATH {
            fields["sourceRef"] = json!({"type":"string","readOnly":true,"minLength":1,"maxLength":128,"pattern":"^[A-Za-z0-9_-]+$"});
            fields["resolution"] = json!({"type":"string","readOnly":true,"enum":["1080p"]});
            return json!({"type":"object","additionalProperties":false,
                "x-resultBinding":{"key":"draftId","expiresKey":"draftExpiresAt","label":"样片 ID","resolutions":["1080p"]},
                "required":["inputMode","sourceRef","resolution"],"properties":fields});
        }
        let mut required = vec!["inputMode", "prompt"];
        fields["prompt"] = json!({"type":"string","minLength":1,"maxLength":52000});
        fields["resolution"] =
            json!({"type":"string","enum":["480p","1080p"],"default":"1080p"});
        fields["durationSeconds"] = json!({"type":"integer","anyOf":[{"const":-1},{"minimum":3,"maximum":45}],"default":30});
        fields["promptMode"] =
            json!({"type":"string","enum":["director","precision"],"default":"director"});
        if self.path == TEXT_PATH {
            fields["aspectRatio"] =
                json!({"type":"string","enum":ASPECT_RATIOS,"default":"adaptive"});
        }
        for slot in self.mode.image_slots(false) {
            fields[slot.field] = json!({"type":"array","minItems":1,"maxItems":1,"items":{"type":"string","minLength":1}});
            required.push(slot.field);
        }
        json!({"type":"object","additionalProperties":false,"required":required,"properties":fields})
    }
    fn input_schema(self) -> Value {
        schema("input", &self.input().to_string())
    }

    fn contract(self) -> Value {
        let draft = self.path == DRAFT_PATH;
        let mut controls = vec![control("/inputMode", "select", "生成方式", Some("inputMode"))];
        if !draft {
            controls.extend([
                control("/prompt", "multiline", "提示词", Some("prompt")),
                control(
                    "/durationSeconds",
                    "number",
                    "时长（秒，-1 为智能时长）",
                    Some("duration"),
                ),
                control("/resolution", "select", "清晰度", Some("resolution")),
                control(
                    "/promptMode",
                    "select",
                    "提示词模式（precision 需企业白名单）",
                    None,
                ),
            ]);
            if self.path == TEXT_PATH {
                controls.push(control(
                    "/aspectRatio",
                    "select",
                    "画幅",
                    Some("aspectRatio"),
                ));
            }
            for slot in self.mode.image_slots(false) {
                controls.push(control(slot.pointer, "media", slot.label, None));
            }
        }
        controls.push(control("/watermarkEnabled", "toggle", "输出水印", None));
        let input = self.input_schema();
        let mut out: Value =
            serde_json::from_str(include_str!("../../schemas/output.json")).expect("output schema");
        if !draft {
            out["properties"]["publicFields"] = json!({"type":"array","maxItems":8,"items":{
                "type":"object","additionalProperties":false,"required":["key","label","format"],
                "properties":{"key":{"type":"string","enum":["draftId","draftExpiresAt"]},
                "label":{"type":"string","enum":["样片 ID","样片转正截止时间"]},
                "format":{"type":"string","enum":["text","timestamp_ms"]}}}});
            out["properties"]["draftId"] = json!({"title":"样片 ID","description":"同账号生成 1080p 正片时使用的 480p 样片 ID","type":"string","minLength":1});
            out["properties"]["draftExpiresAt"] = json!({"title":"样片转正截止时间（Unix 毫秒）","description":"以服务端返回的样片有效期为准","type":"integer","minimum":1});
        }
        let output = schema("output", &out.to_string());
        let mut resume: Value =
            serde_json::from_str(include_str!("../../schemas/resume.json")).expect("resume schema");
        resume["properties"]["modelId"]["enum"] = json!([MODEL]);
        let resume = schema("resume", &resume.to_string());
        let config = schema(
            "configuration",
            include_str!("../../schemas/configuration.json"),
        );
        let slots:Vec<_>=self.mode.image_slots(false).iter().map(|s|json!({"role":s.role,"inputPointer":s.pointer,"mediaKind":"image","minCount":1,"maxCount":1})).collect();
        json!({"schemaVersion":2,"localId":self.local,"capabilityKey":"video.generate","transportSlot":"video",
 "modelIds":[MODEL],"configurationSchema":{"id":"configuration","digest":config["digest"]},
 "operations":[{"id":format!("{PLUGIN}/{}",self.local),"version":1,"label":self.label,"inputProfile":"operation-input-v1",
 "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
 "resumeSchema":{"id":"resume","digest":resume["digest"]},"uiSchema":{"controls":controls},"mediaSlots":slots,
 "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
 "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false}}],
 "schemas":[input,output,config,resume]})
    }
}
pub(super) fn capabilities() -> impl Iterator<Item = Value> {
    OPS.into_iter().map(Operation::contract)
}
pub(super) fn selected(
    selection: &Value,
    include_input: bool,
) -> Option<(VideoMode, &'static str)> {
    let op = OPS
        .iter()
        .find(|op| selection["operationId"] == format!("{PLUGIN}/{}", op.local))?;
    (!include_input || selection["inputSchemaDigest"] == op.input_schema()["digest"])
        .then_some((op.mode, op.path))
}
pub(super) fn material(
    path: &str,
    mode: VideoMode,
    input: &Value,
) -> core::result::Result<Value, (&'static str, &'static str)> {
    let op = OPS
        .iter()
        .find(|op| op.path == path && op.mode == mode)
        .ok_or(("/inputMode", "请选择有效的可灵操作"))?;
    let schema = op.input();
    let fields = input
        .as_object()
        .ok_or(("/inputMode", "请检查可灵输入参数"))?;
    if fields
        .keys()
        .any(|key| schema["properties"].get(key).is_none())
    {
        return Err(("/inputMode", "所选操作包含不适用的参数"));
    }
    let watermark = input
        .get("watermarkEnabled")
        .unwrap_or(&Value::Bool(false))
        .as_bool()
        .ok_or(("/watermarkEnabled", "请检查水印选项"))?;
    let mut mat = json!({"modelId":MODEL,"endpoint":path,"watermarkEnabled":watermark,"settings":{"resolution":"1080p"}});
    if path == DRAFT_PATH {
        let reference = input["sourceRef"]
            .as_str()
            .filter(|id| valid_vendor_id(id) && id.len() <= 128
                && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
            .ok_or(("/sourceRef", "请选择有效的原样片"))?;
        if input["resolution"] != "1080p" {
            return Err(("/resolution", "请选择对应的原样片"));
        }
        mat["draft_id"] = json!(reference);
        return Ok(mat);
    }
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .ok_or(("/prompt", "请输入视频提示词"))?;
    let ascii = prompt.chars().filter(|c| c.is_ascii()).count() as u64;
    let other = prompt.chars().count() as u64 - ascii;
    if ascii * 22 + other * 52 > 52000 * 22 {
        return Err((
            "/prompt",
            "可灵 4.5 提示词超过英文 52000 字或非英文 22000 字的混合长度限制",
        ));
    }
    let resolution = input
        .get("resolution")
        .map_or(Some("1080p"), Value::as_str)
        .filter(|v| matches!(*v, "480p" | "1080p"))
        .ok_or(("/resolution", "仅支持 480p 样片或 1080p 正片"))?;
    let duration = input
        .get("durationSeconds")
        .map_or(Some(30), Value::as_i64)
        .filter(|v| *v == -1 || (3..=45).contains(v))
        .ok_or(("/durationSeconds", "时长须为 3–45 的整数秒或 -1 智能时长"))?;
    let prompt_mode = input
        .get("promptMode")
        .map_or(Some("director"), Value::as_str)
        .filter(|v| matches!(*v, "director" | "precision"))
        .ok_or(("/promptMode", "请检查提示词模式"))?;
    mat["settings"] = json!({"resolution":resolution,"prompt_mode":prompt_mode});
    if duration != -1 {
        mat["settings"]["duration"] = json!(duration);
    }
    mat["prompt"] = json!(prompt);
    if path == TEXT_PATH {
        let aspect = input
            .get("aspectRatio")
            .map_or(Some("adaptive"), Value::as_str)
            .filter(|v| ASPECT_RATIOS.contains(v))
            .ok_or(("/aspectRatio", "请检查画幅"))?;
        mat["settings"]["aspect_ratio"] = json!(aspect);
    } else {
        let mut images = Vec::new();
        for slot in mode.image_slots(false) {
            let media_id = input[slot.field]
                .as_array()
                .filter(|a| a.len() == 1)
                .and_then(|a| a[0].as_str())
                .filter(|id| !id.is_empty())
                .ok_or((slot.pointer, "请按所选生成方式提供对应的帧图"))?;
            images.push(json!({"type":slot.content_type,"id":format!("image_{}",images.len()+1),"mediaId":media_id}));
        }
        mat["images"] = json!(images);
        mat["staticItems"] = json!([]);
    }
    Ok(mat)
}
pub(super) fn direct_body(path: &str, mat: &Value, options: &Value) -> Option<Value> {
    let key = match path {
        DRAFT_PATH => "draft_id",
        TEXT_PATH => "prompt",
        _ => return None,
    };
    let mut data = json!({"settings":mat["settings"],"options":options});
    data[key] = mat[key].clone();
    Some(json!({"kind":"bytes","bytes":data.to_string().into_bytes()}))
}
pub(super) fn record_draft(row: &Value, data: &mut Value) {
    let Some(output) = row["outputs"]
        .as_array()
        .and_then(|a| a.iter().find(|item| item["type"] == "video"))
    else {
        return;
    };
    if let (Some(id), Some(expires)) = (
        output["id"].as_str().filter(|s| !s.is_empty()),
        output["expires_at"].as_u64().filter(|t| *t > 0),
    ) {
        data["publicFields"] = json!([
        {"key":"draftId","label":"样片 ID","format":"text"},
        {"key":"draftExpiresAt","label":"样片转正截止时间","format":"timestamp_ms"}
        ]);
        data["draftId"] = json!(id);
        data["draftExpiresAt"] = json!(expires);
    }
}
