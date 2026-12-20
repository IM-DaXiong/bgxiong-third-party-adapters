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

pub(super) const STANDARD: &str = "kling-4.0";
pub(super) const FLASH: &str = "kling-4.0-flash";
pub(super) const ASPECT_RATIOS: [&str; 7] = ["adaptive", "21:9", "16:9", "9:16", "1:1", "4:3", "3:4"];

pub(super) fn output_specs(flash: bool) -> (i64, &'static [&'static str], &'static str) {
    if flash { (20, &["720p"], "720p") } else { (30, &["720p", "1080p", "4k"], "1080p") }
}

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

const MIDDLE: ImageSlot = ImageSlot {
    field: "middleFrames",
    pointer: "/middleFrames",
    role: "middle_frame",
    content_type: "middle_frame",
    label: "中间帧",
    min: 1,
    max: 10,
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
    LastFrame,
    Keyframes,
    MultiImage,
    Omni,
    Edit,
}

pub(super) const VIDEO_MODES: [VideoMode; 8] = [
    VideoMode::Text,
    VideoMode::FirstFrame,
    VideoMode::FirstLastFrame,
    VideoMode::LastFrame,
    VideoMode::Keyframes,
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
            Self::LastFrame => "kling4-video-last-frame",
            Self::Keyframes => "kling4-video-keyframes",
            Self::MultiImage => "kling4-video-multi-image",
            Self::Omni => "kling4-video-omni",
            Self::Edit => "kling4-video-edit",
        }
    }

    fn capability_id(self, flash: bool) -> String {
        let suffix = if flash { "-flash" } else { "" };
        format!("{}{suffix}", self.local_id())
    }

    fn operation(self, flash: bool) -> String {
        format!("{PLUGIN}/{}", self.capability_id(flash))
    }

    pub(super) fn input_mode(self) -> &'static str {
        match self {
            Self::Text => "text_to_video",
            Self::FirstFrame => "image_to_video",
            Self::FirstLastFrame => "first_last_frame",
            Self::LastFrame => "last_frame_only",
            Self::Keyframes => "reference_to_video",
            Self::MultiImage => "multi_image_to_video",
            Self::Omni => "reference_to_video",
            Self::Edit => "video_edit",
        }
    }

    fn label(self, flash: bool) -> String {
        let model = if flash { "可灵 4.0 Flash" } else { "可灵 4.0" };
        let action =
        match self {
            Self::Text => "文生视频",
            Self::FirstFrame => "首帧生视频",
            Self::FirstLastFrame => "首尾帧生视频",
            Self::LastFrame => "尾帧生视频",
            Self::Keyframes => "多关键帧生视频",
            Self::MultiImage => "多图参考生视频",
            Self::Omni => "全能参考生视频",
            Self::Edit => "视频编辑",
        };
        format!("{model} {action}")
    }

    fn supports_flash(self) -> bool {
        !matches!(self, Self::FirstLastFrame | Self::LastFrame | Self::Keyframes)
    }

    pub(super) fn image_slots(self, flash: bool) -> &'static [ImageSlot] {
        match self {
            Self::Text => &[],
            Self::FirstFrame => &[FIRST_REQUIRED],
            Self::FirstLastFrame => &[FIRST_REQUIRED, LAST_REQUIRED],
            Self::LastFrame => &[LAST_REQUIRED],
            Self::Keyframes => &[FIRST_OPTIONAL, MIDDLE, LAST_OPTIONAL],
            Self::MultiImage => &[REF_IMAGES_REQUIRED],
            // Ordered per official K05 rule: first_frame first, refer_image middle, last_frame last.
            Self::Omni if flash => &[FIRST_OPTIONAL, REF_IMAGES_OPTIONAL],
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

    fn input_schema(self, flash: bool) -> Value {
        let (max_seconds, resolutions, default_resolution) = output_specs(flash);
        let dynamic_ranges: &[&str] = if flash { &["sdr"] } else { &["sdr", "hdr"] };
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
                    {"minimum": 3, "maximum": max_seconds}
                ],
                "default": 5
            },
            "resolution": {
                "type": "string",
                "enum": resolutions,
                "default": default_resolution
            },
            "dynamicRange": {
                "type": "string",
                "enum": dynamic_ranges,
                "default": "sdr"
            },
            "aspectRatio": {
                "type": "string",
                "enum": ASPECT_RATIOS,
                "default": "adaptive"
            },
            "watermarkEnabled": {
                "type": "boolean",
                "default": false
            }
        });
        let map = properties.as_object_mut().expect("video properties");
        for slot in self.image_slots(flash) {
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
            if !flash {
                super::voices::declare(map);
                map.insert("voiceIds".into(), json!({"type": "string", "maxLength": 2048}));
            }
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

    fn controls(self, flash: bool) -> Vec<Value> {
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
        for slot in self.image_slots(flash) {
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
            if !flash { controls.push(control(
                "/voiceIds",
                "multiline",
                "已有音色 ID（每行一条 ID 或 别名=ID）",
                None,
            )); }
        }
        controls
    }

}

pub(super) fn resume_token(selection: &Value, task_id: &str) -> Value {
    json!({"taskId": task_id, "modelId": selection["modelId"], "operationId": selection["operationId"]})
}

pub(super) fn endpoint_path(model: &str) -> Option<&'static str> {
    match model {
        STANDARD => Some("/omni-video/kling-4.0"),
        FLASH => Some("/omni-video/kling-4.0-flash"),
        _ => None,
    }
}

pub(super) fn selected_mode(selection: &Value, include_input: bool) -> Option<(VideoMode, &'static str)> {
    if selection["capabilityKey"] == "video.edit" {
        return (selection["operationId"] == super::repaint::ID
            && selection["modelId"] == STANDARD
            && selection["operationVersion"] == 1
            && (!include_input || selection["inputSchemaDigest"] == super::repaint::input_schema()["digest"]))
            .then_some((VideoMode::Edit, endpoint_path(STANDARD)?));
    }
    if selection["capabilityKey"] != "video.generate" || selection["operationVersion"] != 1 {
        return None;
    }
    let model = selection["modelId"].as_str()?;
    if model == super::preview::MODEL { return super::preview::selected(selection, include_input); }
    let path = endpoint_path(model)?;
    let flash = model == FLASH;
    let mode = VIDEO_MODES.into_iter().find(|mode| {
        if include_input {
            (!flash || mode.supports_flash())
                && selection["operationId"] == mode.operation(flash)
                && selection["inputSchemaDigest"] == mode.input_schema(flash)["digest"]
        } else {
            // Queries for already accepted 1.0.0 Flash tasks still carry the original operation id.
            (!flash || mode.supports_flash() || *mode == VideoMode::FirstLastFrame)
                && (selection["operationId"] == mode.operation(flash)
                    || (flash && selection["operationId"] == mode.operation(false)))
        }
    })?;
    Some((mode, path))
}

pub(crate) fn capabilities() -> Vec<Value> {
    let standard = VIDEO_MODES.into_iter().flat_map(|mode| {
        [Some(contract(mode, false)), mode.supports_flash().then(|| contract(mode, true))]
            .into_iter().flatten()
    });
    super::preview::capabilities()
        .chain(standard)
        .chain(core::iter::once(super::repaint::contract()))
        .collect()
}

fn contract(mode: VideoMode, flash: bool) -> Value {
    let input = mode.input_schema(flash);
    let output = schema("output", include_str!("../../schemas/output.json"));
    let config = schema(
        "configuration",
        include_str!("../../schemas/configuration.json"),
    );
    let resume = schema("resume", include_str!("../../schemas/resume.json"));
    let slots: Vec<Value> = mode
        .image_slots(flash)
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
    let mut ui = json!({"controls":mode.controls(flash)});
    if !flash && mode.supports_multimodal_extras() {super::voices::controls(&mut ui);}
    json!({
        "schemaVersion": 2,
        "localId": mode.capability_id(flash),
        "capabilityKey": "video.generate",
        "transportSlot": "video",
        "modelIds": [if flash { FLASH } else { STANDARD }],
        "configurationSchema": {"id": "configuration", "digest": config["digest"]},
        "schemas": [input, output, config, resume],
        "operations": [{
            "id": mode.operation(flash),
            "version": 1,
            "label": mode.label(flash),
            "inputProfile": "operation-input-v1",
            "inputSchema": {"id": "input", "digest": input["digest"]},
            "outputSchema": {"id": "output", "digest": output["digest"]},
            "resumeSchema": {"id": "resume", "digest": resume["digest"]},
            "uiSchema": ui,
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
