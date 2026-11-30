use alloc::{format, string::String, vec, vec::Vec};
use serde_json::{json, Value};

pub(crate) const PLUGIN: &str = "local.thirdparty.runninghub-magi-2";
pub(crate) const MODEL: &str = "runninghub-magi-2";
pub(crate) const ENDPOINT: &str = "https://www.runninghub.cn";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct MediaSlot {
    pub field: &'static str,
    pub role: &'static str,
    pub kind: &'static str,
    pub label: &'static str,
    pub minimum: u32,
    pub maximum: u32,
    pub max_bytes: u64,
}

pub(crate) const FIRST: MediaSlot = MediaSlot {
    field: "firstFrame",
    role: "first_frame",
    kind: "image",
    label: "首帧",
    minimum: 1,
    maximum: 1,
    max_bytes: 30 * 1024 * 1024,
};
pub(crate) const LAST: MediaSlot = MediaSlot {
    field: "lastFrame",
    role: "last_frame",
    kind: "image",
    label: "尾帧",
    minimum: 1,
    maximum: 1,
    max_bytes: 30 * 1024 * 1024,
};
pub(crate) const IMAGES: MediaSlot = MediaSlot {
    field: "referenceImages",
    role: "reference_image",
    kind: "image",
    label: "参考图",
    minimum: 0,
    maximum: 10,
    max_bytes: 30 * 1024 * 1024,
};
pub(crate) const VIDEOS: MediaSlot = MediaSlot {
    field: "referenceVideos",
    role: "reference_video",
    kind: "video",
    label: "参考视频",
    minimum: 0,
    maximum: 5,
    max_bytes: 200 * 1024 * 1024,
};
pub(crate) const AUDIOS: MediaSlot = MediaSlot {
    field: "referenceAudios",
    role: "reference_audio",
    kind: "audio",
    label: "参考音频",
    minimum: 0,
    maximum: 5,
    max_bytes: 15 * 1024 * 1024,
};

pub(crate) struct Operation {
    pub id: &'static str,
    pub mode: &'static str,
    pub path: &'static str,
    pub label: &'static str,
    pub slots: &'static [MediaSlot],
    pub require_one_media_class: bool,
}

pub(crate) const OPERATIONS: &[Operation] = &[
    Operation {
        id: "text",
        mode: "text_to_video",
        path: "/openapi/v2/sand-ai/magi-2/text-to-video",
        label: "RH-MAGI-2 文生视频",
        slots: &[],
        require_one_media_class: false,
    },
    Operation {
        id: "image",
        mode: "image_to_video",
        path: "/openapi/v2/sand-ai/magi-2/image-to-video",
        label: "RH-MAGI-2 首帧生视频",
        slots: &[FIRST],
        require_one_media_class: false,
    },
    Operation {
        id: "first-last",
        mode: "first_last_frame",
        path: "/openapi/v2/sand-ai/magi-2/image-to-video",
        label: "RH-MAGI-2 首尾帧生视频",
        slots: &[FIRST, LAST],
        require_one_media_class: false,
    },
    Operation {
        id: "reference",
        mode: "reference_to_video",
        path: "/openapi/v2/sand-ai/magi-2/reference-to-video",
        label: "RH-MAGI-2 参考生视频",
        slots: &[IMAGES, VIDEOS, AUDIOS],
        require_one_media_class: true,
    },
];

impl Operation {
    pub(crate) fn id(&self) -> String {
        format!("{PLUGIN}/{}", self.id)
    }

    pub(crate) fn version(&self) -> u64 {
        1
    }

    pub(crate) fn input_schema(&self) -> Value {
        let mut required = vec![json!("inputMode"), json!("prompt"), json!("durationSeconds")];
        let mut properties = json!({
            "inputMode": {
                "type": "string",
                "const": self.mode,
                "enum": [self.mode],
                "default": self.mode,
                "title": "输入模式"
            },
            "prompt": {
                "type": "string",
                "minLength": 1,
                "maxLength": 15000,
                "title": "提示词原文",
                "description": "1 到 15000 字。按用户确认后的完整文字提交，不截断。"
            },
            "durationSeconds": {
                "type": "integer",
                "minimum": 4,
                "maximum": 30,
                "default": 5,
                "title": "时长（秒）",
                "description": "输出时长 4 到 30 秒，售价按这个秒数计算。默认 5 秒。"
            },
            "aspectRatio": {
                "type": "string",
                "enum": ["21:9", "16:9", "4:3", "1:1", "3:4", "9:16"],
                "default": "16:9",
                "title": "画幅"
            },
            "resolution": {
                "type": "string",
                "enum": ["1080p"],
                "const": "1080p",
                "default": "1080p",
                "title": "分辨率",
                "description": "目前只有 1080p。"
            },
            "generateAudio": {
                "type": "boolean",
                "default": true,
                "title": "生成音效",
                "description": "默认开启。费用是否因关闭而减少，以 RunningHub 控制台为准。"
            },
            "seed": {
                "type": "integer",
                "minimum": -1,
                "maximum": 4294967295_u64,
                "default": -1,
                "title": "随机种子",
                "description": "0 到 4294967295 的整数；-1 或未填则由上游随机。"
            }
        });
        for slot in self.slots {
            properties[slot.field] = json!({
                "type": "array",
                "minItems": slot.minimum,
                "maxItems": slot.maximum,
                "default": [],
                "title": slot.label,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["mediaId"],
                    "properties": { "mediaId": { "type": "string", "minLength": 1 } }
                }
            });
            if slot.minimum > 0 {
                required.push(json!(slot.field));
            }
        }
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": required,
            "properties": properties
        })
    }

    pub(crate) fn controls(&self) -> Vec<Value> {
        let mut controls = vec![
            control("/inputMode", "select", "生成方式", Some("inputMode")),
            control("/prompt", "multiline", "提示词", Some("prompt")),
            control("/durationSeconds", "number", "时长（秒）", Some("duration")),
            control("/aspectRatio", "select", "画幅", Some("aspectRatio")),
            control("/resolution", "select", "分辨率", Some("resolution")),
            control("/generateAudio", "toggle", "生成音效", None),
            control("/seed", "number", "随机种子", Some("seed")),
        ];
        controls.extend(self.slots.iter().map(|slot| {
            control(&format!("/{}", slot.field), "media", slot.label, None)
        }));
        controls
    }
}

fn control(pointer: &str, widget: &str, label: &str, role: Option<&str>) -> Value {
    let mut value =
        json!({"fieldPointer":pointer,"widget":widget,"label":label,"group":"","description":""});
    if let Some(role) = role {
        value["displayRole"] = json!(role);
    }
    value
}

pub(crate) fn operation(selection: &Value) -> Option<&'static Operation> {
    if selection["modelId"] != MODEL || selection["capabilityKey"] != "video.generate" {
        return None;
    }
    OPERATIONS.iter().find(|op| {
        selection["operationId"] == op.id() && selection["operationVersion"] == op.version()
    })
}

pub(crate) fn media_id(value: &Value) -> Option<&str> {
    value["mediaId"]
        .as_str()
        .or_else(|| value.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

pub(crate) fn media_ids(input: &Value, field: &str) -> Result<Vec<String>, &'static str> {
    let Some(items) = input[field].as_array() else {
        if input.get(field).is_none() || input[field].is_null() {
            return Ok(Vec::new());
        }
        return Err("素材列表格式无效");
    };
    let mut ids = Vec::new();
    for item in items {
        let id = media_id(item).ok_or("素材引用缺少 mediaId")?;
        ids.push(String::from(id));
    }
    Ok(ids)
}
