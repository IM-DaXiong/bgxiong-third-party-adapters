use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use serde_json::{json, Value};

use crate::{
    contracts::{control, schema},
    PLUGIN,
};

pub(super) const VIDEO_MODELS: &[&str] = &["kling-4.0", "kling-4.0-flash"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ImageSlot {
    pub(super) field: &'static str,
    pub(super) pointer: &'static str,
    pub(super) role: &'static str,
    pub(super) content_type: &'static str,
    pub(super) label: &'static str,
    pub(super) min: usize,
    pub(super) max: usize,
}

const FIRST_REQUIRED: ImageSlot = ImageSlot {
    field: "firstFrame",
    pointer: "/firstFrame",
    role: "first_frame",
    content_type: "first_frame",
    label: "首帧",
    min: 1,
    max: 1,
};

const FIRST_OPTIONAL: ImageSlot = ImageSlot {
    field: "firstFrame",
    pointer: "/firstFrame",
    role: "first_frame",
    content_type: "first_frame",
    label: "首帧",
    min: 0,
    max: 1,
};

const LAST_REQUIRED: ImageSlot = ImageSlot {
    field: "lastFrame",
    pointer: "/lastFrame",
    role: "last_frame",
    content_type: "last_frame",
    label: "尾帧",
    min: 1,
    max: 1,
};

const LAST_OPTIONAL: ImageSlot = ImageSlot {
    field: "lastFrame",
    pointer: "/lastFrame",
    role: "last_frame",
    content_type: "last_frame",
    label: "尾帧",
    min: 0,
    max: 1,
};

const REF_IMAGES_REQUIRED: ImageSlot = ImageSlot {
    field: "referenceImages",
    pointer: "/referenceImages",
    role: "reference_image",
    content_type: "refer_image",
    label: "参考图（1–10 张）",
    min: 1,
    max: 10,
};

const REF_IMAGES_OPTIONAL: ImageSlot = ImageSlot {
    field: "referenceImages",
    pointer: "/referenceImages",
    role: "reference_image",
    content_type: "refer_image",
    label: "参考图（最多 10 张）",
    min: 0,
    max: 10,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VideoMode {
    Text,
    FirstFrame,
    FirstLastFrame,
    MultiImage,
    Omni,
    Edit,
}

pub(super) const VIDEO_MODES: [VideoMode; 6] = [
    VideoMode::Text,
    VideoMode::FirstFrame,
    VideoMode::FirstLastFrame,
    VideoMode::MultiImage,
    VideoMode::Omni,
    VideoMode::Edit,
];

impl VideoMode {
    pub(super) fn local_id(self) -> &'static str {
        match self {
            Self::Text => "kling4-video-text",
            Self::FirstFrame => "kling4-video-first-frame",
            Self::FirstLastFrame => "kling4-video-first-last-frame",
            Self::MultiImage => "kling4-video-multi-image",
            Self::Omni => "kling4-video-omni",
            Self::Edit => "kling4-video-edit",
        }
    }

    pub(super) fn operation(self) -> String {
        format!("{PLUGIN}/{}", self.local_id())
    }

    pub(super) fn input_mode(self) -> &'static str {
        match self {
            Self::Text => "text_to_video",
            Self::FirstFrame => "image_to_video",
            Self::FirstLastFrame => "first_last_frame",
            Self::MultiImage => "multi_image_to_video",
            Self::Omni => "reference_to_video",
            Self::Edit => "video_edit",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Text => "可灵 4.0 文生视频",
            Self::FirstFrame => "可灵 4.0 首帧生视频",
            Self::FirstLastFrame => "可灵 4.0 首尾帧生视频",
            Self::MultiImage => "可灵 4.0 多图参考生视频",
            Self::Omni => "可灵 4.0 全能参考生视频",
            Self::Edit => "可灵 4.0 视频编辑",
        }
    }

    pub(super) fn image_slots(self) -> &'static [ImageSlot] {
        match self {
            Self::Text => &[],
            Self::FirstFrame => &[FIRST_REQUIRED],
            Self::FirstLastFrame => &[FIRST_REQUIRED, LAST_REQUIRED],
            Self::MultiImage => &[REF_IMAGES_REQUIRED],
            // Ordered per official K05 rule: first_frame first, refer_image middle, last_frame last.
            Self::Omni => &[FIRST_OPTIONAL, REF_IMAGES_OPTIONAL, LAST_OPTIONAL],
            Self::Edit => &[REF_IMAGES_OPTIONAL],
        }
    }

    pub(super) fn supports_multimodal_extras(self) -> bool {
        matches!(self, Self::Omni | Self::Edit)
    }

    pub(super) fn requires_base_video(self) -> bool {
        self == Self::Edit
    }

    pub(super) fn input_schema(self) -> Value {
        let mut required = vec![json!("inputMode"), json!("prompt")];
        let mut properties = json!({
            "inputMode": {
                "type": "string",
                "const": self.input_mode(),
                "enum": [self.input_mode()],
                "default": self.input_mode()
            },
            "prompt": {
                "type": "string",
                "minLength": 1,
                "maxLength": 26000
            },
            "durationSeconds": {
                "type": "integer",
                "anyOf": [
                    {"const": -1},
                    {"minimum": 3, "maximum": 30}
                ],
                "default": 5
            },
            "resolution": {
                "type": "string",
                "enum": ["720p", "1080p", "4k"],
                "default": "1080p"
            },
            "dynamicRange": {
                "type": "string",
                "enum": ["sdr", "hdr"],
                "default": "sdr"
            },
            "aspectRatio": {
                "type": "string",
                "enum": ["adaptive", "21:9", "16:9", "9:16", "1:1"],
                "default": "adaptive"
            },
            "watermarkEnabled": {
                "type": "boolean",
                "default": false
            }
        });
        let map = properties.as_object_mut().expect("video properties");
        for slot in self.image_slots() {
            map.insert(
                slot.field.into(),
                json!({
                    "type": "array",
                    "minItems": slot.min,
                    "maxItems": slot.max,
                    "items": {"type": "string", "minLength": 1}
                }),
            );
            if slot.min > 0 {
                required.push(json!(slot.field));
            }
        }
        if self.requires_base_video() {
            map.insert(
                "baseVideoSource".into(),
                json!({"type": "string", "minLength": 1, "maxLength": 2048}),
            );
            required.push(json!("baseVideoSource"));
        }
        if self.supports_multimodal_extras() {
            map.insert(
                "featureVideoSources".into(),
                json!({"type": "string", "maxLength": 12000}),
            );
            map.insert(
                "elementIds".into(),
                json!({"type": "string", "maxLength": 4096}),
            );
            map.insert(
                "voiceIds".into(),
                json!({"type": "string", "maxLength": 2048}),
            );
            map.insert(
                "audioMode".into(),
                json!({"type": "string", "enum": ["native", "original"], "default": "native"}),
            );
        }
        let raw = json!({
            "type": "object",
            "additionalProperties": false,
            "required": required,
            "properties": properties
        });
        schema("input", &raw.to_string())
    }

    pub(super) fn controls(self) -> Vec<Value> {
        let mut controls = vec![
            control("/inputMode", "select", "生成方式", Some("inputMode")),
            control("/prompt", "multiline", "提示词", Some("prompt")),
            control("/durationSeconds", "number", "时长（秒，-1 为智能时长）", Some("duration")),
            control("/resolution", "select", "清晰度", Some("resolution")),
            control("/dynamicRange", "select", "动态范围", None),
            control("/aspectRatio", "select", "画幅", Some("aspectRatio")),
        ];
        if self.supports_multimodal_extras() {
            controls.push(control("/audioMode", "select", "音轨模式", None));
        }
        controls.push(control("/watermarkEnabled", "toggle", "输出水印", None));
        for slot in self.image_slots() {
            controls.push(control(slot.pointer, "media", slot.label, None));
        }
        if self.requires_base_video() {
            controls.push(control("/baseVideoSource", "text", "源视频地址（HTTPS）", None));
        }
        if self.supports_multimodal_extras() {
            controls.push(control(
                "/featureVideoSources",
                "multiline",
                "特征参考视频地址（每行一条 HTTPS 或 别名=地址）",
                None,
            ));
            controls.push(control(
                "/elementIds",
                "multiline",
                "已有主体 ID（每行一条 ID 或 别名=ID）",
                None,
            ));
            controls.push(control(
                "/voiceIds",
                "multiline",
                "已有音色 ID（每行一条 ID 或 别名=ID）",
                None,
            ));
        }
        controls
    }

    pub(super) fn resume_token(self, model: &str, task_id: &str) -> Value {
        json!({
            "taskId": task_id,
            "modelId": model,
            "operationId": self.operation()
        })
    }
}

pub(super) fn endpoint_path(model: &str) -> Option<&'static str> {
    match model {
        "kling-4.0" => Some("/omni-video/kling-4.0"),
        "kling-4.0-flash" => Some("/omni-video/kling-4.0-flash"),
        _ => None,
    }
}

pub(super) fn selected_mode(selection: &Value, include_input: bool) -> Option<(VideoMode, &'static str)> {
    if selection["capabilityKey"] != "video.generate" || selection["operationVersion"] != 1 {
        return None;
    }
    let model = selection["modelId"].as_str()?;
    let path = endpoint_path(model)?;
    let mode = VIDEO_MODES.into_iter().find(|mode| {
        selection["operationId"] == mode.operation()
            && (!include_input || selection["inputSchemaDigest"] == mode.input_schema()["digest"])
    })?;
    Some((mode, path))
}

pub(crate) fn capabilities() -> Vec<Value> {
    VIDEO_MODES.into_iter().map(contract).collect()
}

fn contract(mode: VideoMode) -> Value {
    let input = mode.input_schema();
    let output = schema("output", include_str!("../../schemas/output.json"));
    let config = schema(
        "configuration",
        include_str!("../../schemas/configuration.json"),
    );
    let resume = schema("resume", include_str!("../../schemas/resume.json"));
    let slots: Vec<Value> = mode
        .image_slots()
        .iter()
        .map(|slot| {
            json!({
                "role": slot.role,
                "inputPointer": slot.pointer,
                "mediaKind": "image",
                "minCount": slot.min,
                "maxCount": slot.max
            })
        })
        .collect();
    json!({
        "schemaVersion": 2,
        "localId": mode.local_id(),
        "capabilityKey": "video.generate",
        "transportSlot": "video",
        "modelIds": VIDEO_MODELS,
        "configurationSchema": {"id": "configuration", "digest": config["digest"]},
        "schemas": [input, output, config, resume],
        "operations": [{
            "id": mode.operation(),
            "version": 1,
            "label": mode.label(),
            "inputProfile": "operation-input-v1",
            "inputSchema": {"id": "input", "digest": input["digest"]},
            "outputSchema": {"id": "output", "digest": output["digest"]},
            "resumeSchema": {"id": "resume", "digest": resume["digest"]},
            "uiSchema": {"controls": mode.controls()},
            "mediaSlots": slots,
            "outputSlots": [{"role": "video", "kind": "video", "minCount": 1, "maxCount": 1}],
            "execution": {
                "mode": "asynchronous",
                "streaming": false,
                "cancellation": "unsupported",
                "resumable": true,
                "remoteIdempotency": false
            }
        }]
    })
}
