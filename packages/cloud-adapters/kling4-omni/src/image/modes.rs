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

const CLASSIC_INPUT: &str = include_str!("../../schemas/kling-v3-image-text.input.json");
const CLASSIC_RESUME: &str = include_str!("../../schemas/kling-v3-image-text.resume.json");

const KLING4_IMAGE_MODELS: &[&str] = &["kling-image-4.0"];
const KLING4_LONG_IMAGE_MODELS: &[&str] = &["kling-image-4.0-long"];
const CLASSIC_MODELS: &[&str] = &["kling-v3"];
const OMNI_MODELS: &[&str] = &["kling-image-o1", "kling-v3-omni"];

const MODES: [ImageMode; 7] = [
    ImageMode::Kling4Text,
    ImageMode::Kling4Reference,
    ImageMode::Kling4Long,
    ImageMode::ClassicText,
    ImageMode::ClassicReference,
    ImageMode::OmniText,
    ImageMode::OmniReference,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ImageMode {
    Kling4Text,
    Kling4Reference,
    Kling4Long,
    ClassicText,
    ClassicReference,
    OmniText,
    OmniReference,
}

impl ImageMode {
    fn local_id(self) -> &'static str {
        match self {
            Self::Kling4Text => "kling4-image-text",
            Self::Kling4Reference => "kling4-image-reference",
            Self::Kling4Long => "kling4-long-image",
            Self::ClassicText => "kling-v3-image-text",
            Self::ClassicReference => "kling-v3-image-reference",
            Self::OmniText => "kling-omni-image-text",
            Self::OmniReference => "kling-omni-image-reference",
        }
    }

    pub(super) fn operation(self) -> String {
        format!("{PLUGIN}/{}", self.local_id())
    }

    fn label(self) -> &'static str {
        match self {
            Self::Kling4Text => "可灵 4.0 文生图",
            Self::Kling4Reference => "可灵 4.0 多参考图生图",
            Self::Kling4Long => "可灵 4.0 长图生成",
            Self::ClassicText => "可灵 V3 文生图",
            Self::ClassicReference => "可灵 V3 图生图",
            Self::OmniText => "可灵 Omni 文生图",
            Self::OmniReference => "可灵 Omni 参考图生图",
        }
    }

    pub(super) fn is_kling4(self) -> bool {
        matches!(self, Self::Kling4Text | Self::Kling4Reference | Self::Kling4Long)
    }

    pub(super) fn is_omni_v3(self) -> bool {
        matches!(self, Self::OmniText | Self::OmniReference)
    }

    pub(super) fn path(self) -> &'static str {
        match self {
            Self::Kling4Text | Self::Kling4Reference => "/image-generation/kling-4.0",
            Self::Kling4Long => "/long-image-generation/kling-4.0",
            Self::OmniText | Self::OmniReference => "/v1/images/omni-image",
            Self::ClassicText | Self::ClassicReference => "/v1/images/generations",
        }
    }

    fn models(self) -> &'static [&'static str] {
        match self {
            Self::Kling4Text | Self::Kling4Reference => KLING4_IMAGE_MODELS,
            Self::Kling4Long => KLING4_LONG_IMAGE_MODELS,
            Self::OmniText | Self::OmniReference => OMNI_MODELS,
            Self::ClassicText | Self::ClassicReference => CLASSIC_MODELS,
        }
    }

    pub(super) fn reference_bounds(self) -> (usize, usize) {
        match self {
            Self::Kling4Text | Self::ClassicText | Self::OmniText => (0, 0),
            Self::Kling4Reference => (1, 10),
            Self::Kling4Long => (0, 3),
            Self::ClassicReference => (1, 1),
            Self::OmniReference => (1, 9),
        }
    }

    pub(super) fn reference_limit(self) -> usize {
        self.reference_bounds().1
    }

    pub(super) fn input_schema(self) -> Value {
        match self {
            Self::Kling4Text | Self::Kling4Reference => {
                let (min_ref, max_ref) = self.reference_bounds();
                let mut required = vec![json!("prompt")];
                let mut properties = json!({
                    "prompt": {"type": "string", "minLength": 1, "maxLength": 50000},
                    "size": {"type": "string", "enum": ["2k", "4k", "8k"], "default": "2k"},
                    "aspectRatio": {
                        "type": "string",
                        "enum": ["auto", "1:1", "16:9", "9:16", "4:3", "3:4", "3:2", "2:3", "21:9"],
                        "default": "auto"
                    },
                    "resultType": {"type": "string", "enum": ["single", "series"], "default": "single"},
                    "imageCount": {
                        "type": "integer",
                        "anyOf": [
                            {"const": -1},
                            {"minimum": 1, "maximum": 10}
                        ],
                        "default": 1
                    },
                    "watermarkEnabled": {"type": "boolean", "default": false}
                });
                if max_ref > 0 {
                    let map = properties.as_object_mut().expect("kling4 image props");
                    map.insert(
                        "referenceImages".into(),
                        json!({
                            "type": "array",
                            "items": {"type": "string", "minLength": 1},
                            "minItems": min_ref,
                            "maxItems": max_ref
                        }),
                    );
                    map.insert(
                        "elementIds".into(),
                        json!({"type": "string", "maxLength": 4096}),
                    );
                    required.push(json!("referenceImages"));
                }
                schema(
                    "input",
                    &json!({
                        "type": "object",
                        "additionalProperties": false,
                        "required": required,
                        "properties": properties
                    })
                    .to_string(),
                )
            }
            Self::Kling4Long => schema(
                "input",
                &json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["prompt"],
                    "properties": {
                        "prompt": {"type": "string", "minLength": 1, "maxLength": 166000},
                        "length": {"type": "string", "enum": ["short", "medium", "long"], "default": "medium"},
                        "skill": {"type": "string", "enum": ["ecommerce", "webpage"], "default": "ecommerce"},
                        "size": {"type": "string", "enum": ["1k", "2k"], "default": "1k"},
                        "referenceImages": {
                            "type": "array",
                            "items": {"type": "string", "minLength": 1},
                            "minItems": 0,
                            "maxItems": 3
                        },
                        "watermarkEnabled": {"type": "boolean", "default": false}
                    }
                })
                .to_string(),
            ),
            Self::ClassicText => schema("input", CLASSIC_INPUT),
            Self::ClassicReference | Self::OmniText | Self::OmniReference => {
                let mut definition: Value =
                    serde_json::from_str(CLASSIC_INPUT).expect("valid classic image schema");
                let properties = definition["properties"]
                    .as_object_mut()
                    .expect("image schema properties");
                properties.remove("negativePrompt");
                if self.is_omni_v3() {
                    let ratio = properties
                        .get_mut("aspectRatio")
                        .expect("ratio input definition");
                    ratio["enum"]
                        .as_array_mut()
                        .expect("ratio choices")
                        .push(json!("auto"));
                    ratio["default"] = json!("auto");
                }
                if self.reference_limit() > 0 {
                    properties.insert(
                        "referenceImages".into(),
                        json!({
                            "type": "array",
                            "items": {"type": "string", "minLength": 1},
                            "minItems": 1,
                            "maxItems": self.reference_limit()
                        }),
                    );
                    definition["required"] = json!(["prompt", "referenceImages"]);
                }
                schema("input", &definition.to_string())
            }
        }
    }

    fn controls(self) -> Vec<Value> {
        match self {
            Self::Kling4Text | Self::Kling4Reference => {
                let mut items = vec![
                    control("/prompt", "multiline", "提示词", Some("prompt")),
                    control("/size", "select", "清晰度", Some("resolution")),
                    control("/aspectRatio", "select", "画幅", Some("aspectRatio")),
                    control("/resultType", "select", "生成形态（单图/组图）", None),
                    control(
                        "/imageCount",
                        "integer",
                        "生成张数（单图 1–9；组图 2–10 或 -1 自动）",
                        None,
                    ),
                    control("/watermarkEnabled", "toggle", "输出水印", None),
                ];
                if self == Self::Kling4Reference {
                    items.push(control(
                        "/referenceImages",
                        "media",
                        "参考图（1–10 张）",
                        Some("referenceImage"),
                    ));
                    items.push(control(
                        "/elementIds",
                        "multiline",
                        "已有主体 ID（与参考图合计最多 10 个）",
                        None,
                    ));
                }
                items
            }
            Self::Kling4Long => vec![
                control("/prompt", "multiline", "提示词", Some("prompt")),
                control("/length", "select", "电商详情长度", None),
                control("/skill", "select", "长图场景（电商详情/网页）", None),
                control("/size", "select", "清晰度", Some("resolution")),
                control(
                    "/referenceImages",
                    "media",
                    "参考图（电商 1–3 张，网页 0–3 张）",
                    Some("referenceImage"),
                ),
                control("/watermarkEnabled", "toggle", "输出水印", None),
            ],
            Self::ClassicText | Self::ClassicReference | Self::OmniText | Self::OmniReference => {
                let mut items = vec![control("/prompt", "multiline", "提示词", Some("prompt"))];
                if self == Self::ClassicText {
                    items.push(control("/negativePrompt", "multiline", "反向提示词", None));
                }
                items.push(control("/size", "select", "清晰度", Some("resolution")));
                items.push(control("/aspectRatio", "select", "画幅", Some("aspectRatio")));
                if self.reference_limit() > 0 {
                    items.push(control(
                        "/referenceImages",
                        "media",
                        "参考图",
                        Some("referenceImage"),
                    ));
                }
                items
            }
        }
    }

    fn resume_schema(self) -> Value {
        if self == Self::ClassicText {
            return schema("resume", CLASSIC_RESUME);
        }
        schema(
            "resume",
            &json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["taskId", "modelId", "operationId"],
                "properties": {
                    "taskId": {"type": "string", "minLength": 1},
                    "modelId": {"type": "string", "enum": self.models()},
                    "operationId": {"type": "string", "const": self.operation()}
                }
            })
            .to_string(),
        )
    }

    pub(super) fn resume_token(self, model: &Value, id: &str) -> Value {
        let mut token = json!({"taskId": id, "modelId": model});
        if self != Self::ClassicText {
            token["operationId"] = json!(self.operation());
        }
        token
    }
}

pub(crate) fn capabilities() -> Vec<Value> {
    MODES.into_iter().map(contract).collect()
}

pub(super) fn selected_mode(selection: &Value, include_input: bool) -> Option<ImageMode> {
    if selection["capabilityKey"] != "image.generate" || selection["operationVersion"] != 1 {
        return None;
    }
    let model = selection["modelId"].as_str()?;
    MODES.into_iter().find(|mode| {
        selection["operationId"] == mode.operation()
            && mode.models().contains(&model)
            && (!include_input || selection["inputSchemaDigest"] == mode.input_schema()["digest"])
    })
}

fn contract(mode: ImageMode) -> Value {
    let input = mode.input_schema();
    let configuration = schema(
        "configuration",
        include_str!("../../schemas/configuration.json"),
    );
    let output = schema(
        "output",
        include_str!("../../schemas/kling-v3-image-text.output.json"),
    );
    let resume = mode.resume_schema();
    let (min_ref, max_ref) = mode.reference_bounds();
    let slots = if max_ref == 0 {
        json!([])
    } else {
        json!([{
            "inputPointer": "/referenceImages",
            "role": "reference_image",
            "mediaKind": "image",
            "minCount": min_ref,
            "maxCount": max_ref
        }])
    };
    json!({
        "schemaVersion": 2,
        "localId": mode.local_id(),
        "capabilityKey": "image.generate",
        "transportSlot": "image",
        "modelIds": mode.models(),
        "configurationSchema": {"id": "configuration", "digest": configuration["digest"]},
        "schemas": [input, configuration, output, resume],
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
            "outputSlots": [
                {"role": "images", "kind": "image", "minCount": 1, "maxCount": null},
                {"role": "provider-response", "kind": "file", "minCount": 1, "maxCount": 1}
            ],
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
