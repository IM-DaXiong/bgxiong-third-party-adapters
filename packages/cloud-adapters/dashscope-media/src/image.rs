use alloc::{format, string::ToString, vec, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::Host;
use serde_json::{json, Value};

use super::{
    download, exchange, media_bytes, media_output, put_media, schema, Failure, CONFIG, PLUGIN,
};

mod size;

const GENERATE_PATH: &str = "/api/v1/services/aigc/multimodal-generation/generation";
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const QWEN_MODELS: &[&str] = &["qwen-image-3.0", "qwen-image-3.0-pro"];
const OUTPUT_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["model","providerRequestId","imageCount"],"properties":{"model":{"type":"string","minLength":1},"providerRequestId":{"type":["string","null"]},"imageCount":{"type":"integer","const":1}}}"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Qwen35Text,
    Qwen35Edit,
    QwenText,
    QwenEdit,
    ProText,
    ProEdit,
    TurboText,
    TurboEdit,
    WanText,
    WanEdit,
    ZImageText,
}

const OPERATIONS: [Operation; 11] = [
    Operation::Qwen35Text,
    Operation::Qwen35Edit,
    Operation::QwenText,
    Operation::QwenEdit,
    Operation::ProText,
    Operation::ProEdit,
    Operation::TurboText,
    Operation::TurboEdit,
    Operation::WanText,
    Operation::WanEdit,
    Operation::ZImageText,
];

impl Operation {
    fn key(self) -> &'static str {
        match self {
            Self::Qwen35Text => "qwen-image-3.5-text",
            Self::Qwen35Edit => "qwen-image-3.5-edit",
            Self::QwenText => "image-text",
            Self::QwenEdit => "image-edit",
            Self::ProText => "qwen-image-2.1-pro-text",
            Self::ProEdit => "qwen-image-2.1-pro-edit",
            Self::TurboText => "qwen-image-2.1-turbo-text",
            Self::TurboEdit => "qwen-image-2.1-turbo-edit",
            Self::WanText => "wan2.7-image-pro-text",
            Self::WanEdit => "wan2.7-image-pro-edit",
            Self::ZImageText => "image-z-text",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Qwen35Text => "qwen-image-3.5",
            Self::Qwen35Edit => "qwen-image-3.5",
            Self::QwenText => "千问图像 3.0 文生图",
            Self::QwenEdit => "千问图像 3.0 图像编辑",
            Self::ProText => "qwen-image-2.1-pro",
            Self::ProEdit => "qwen-image-2.1-pro",
            Self::TurboText => "qwen-image-2.1-turbo",
            Self::TurboEdit => "qwen-image-2.1-turbo",
            Self::WanText => "wan2.7-image-pro",
            Self::WanEdit => "wan2.7-image-pro",
            Self::ZImageText => "Z-Image Turbo 文生图",
        }
    }

    fn models(self) -> &'static [&'static str] {
        match self {
            Self::Qwen35Text | Self::Qwen35Edit => &["qwen-image-3.5"],
            Self::QwenText | Self::QwenEdit => QWEN_MODELS,
            Self::ProText => &["qwen-image-2.1-pro"],
            Self::ProEdit => &["qwen-image-2.1-pro"],
            Self::TurboText => &["qwen-image-2.1-turbo"],
            Self::TurboEdit => &["qwen-image-2.1-turbo"],
            Self::WanText => &["wan2.7-image-pro"],
            Self::WanEdit => &["wan2.7-image-pro"],
            Self::ZImageText => &["z-image-turbo"],
        }
    }

    fn accepts_references(self) -> bool {
        self.reference_limit() > 0
    }
    fn reference_limit(self) -> usize {
        match self {
            Self::QwenEdit => 3,
            Self::Qwen35Edit | Self::ProEdit | Self::TurboEdit => 10,
            Self::WanEdit => 9,
            _ => 0,
        }
    }
    fn wan(self) -> bool {
        matches!(self, Self::WanText | Self::WanEdit)
    }
    fn pixel_range(self) -> core::ops::RangeInclusive<u64> {
        match self {
            Self::WanText => 768 * 768..=4096 * 4096,
            Self::WanEdit => 768 * 768..=2048 * 2048,
            _ => 512 * 512..=2048 * 2048,
        }
    }

    fn qwen(self) -> bool {
        !self.wan() && self != Self::ZImageText
    }

    fn qwen35(self) -> bool {
        matches!(self, Self::Qwen35Text | Self::Qwen35Edit)
    }

    fn supports_extend_mode(self) -> bool {
        self.qwen() && (!self.accepts_references() || self.qwen35())
    }

    fn default_extend_mode(self) -> &'static str {
        if self.qwen35() {
            "agent"
        } else {
            "direct"
        }
    }

    fn supports_negative(self) -> bool {
        matches!(self, Self::QwenText | Self::QwenEdit)
    }

    fn extend_by_default(self) -> bool {
        self != Self::ZImageText
    }

    fn input_schema(self) -> Value {
        let mut input = json!({"type": "object", "additionalProperties": false, "required": ["prompt"], "properties": {
            "prompt": {"type": "string", "minLength": 1},
            "size": {"type": "string", "pattern": "^(auto|[1-9][0-9]{0,4}[*xX][1-9][0-9]{0,4})$"},
            "seed": {"type": "integer", "minimum": 0, "maximum": 2147483647},
            "promptExtend": {"type": "boolean", "default": self.extend_by_default()}
        }});
        let properties = &mut input["properties"];
        self.declare_sizes(properties);
        if self == Self::ZImageText {
            properties["prompt"]["maxLength"] = json!(800);
        } else {
            if self.supports_negative() {
                properties["negativePrompt"] = json!({"type": "string", "maxLength": 500});
            }
            properties["watermark"] = json!({"type": "boolean", "default": false});
        }
        if self.wan() {
            properties.as_object_mut().unwrap().remove("promptExtend");
            properties["prompt"]["maxLength"] = json!(5000);
        }
        if self.qwen() {
            properties["responseFormat"] =
                json!({"type":"string","enum":["url","b64_json"],"default":"url"});
            properties["enableThinking"] = json!({"type":"boolean","default":true});
        }
        if self == Self::WanText {
            properties["thinkingMode"] = json!({"type":"boolean","default":true});
        }
        if self.supports_extend_mode() {
            let modes = ["direct", "agent"];
            properties["promptExtendMode"] =
                json!({"type": "string", "enum": modes, "default": self.default_extend_mode()});
        }
        if self.qwen35() {
            properties["forceRgba"] = json!({"type": "boolean", "default": false});
        }
        if self == Self::Qwen35Edit {
            properties["consistentEdit"] = json!({"type": "boolean", "default": false});
        }
        if self.accepts_references() {
            properties["referenceImages"] = json!({"type": "array", "minItems": 1, "maxItems": self.reference_limit(),
                "items": {"type": "string", "minLength": 1}});
            input["required"] = json!(["prompt", "referenceImages"]);
        }
        input
    }

    fn controls(self) -> Vec<Value> {
        let mut controls = vec![
            control("/prompt", "multiline", "提示词", Some("prompt")),
            control("/aspectRatio", "select", "画幅", Some("aspectRatio")),
            control("/resolution", "select", "分辨率", Some("resolution")),
            control("/size", "text", "自定义宽高", Some("size")),
            control("/seed", "number", "随机种子", None),
        ];
        if !self.wan() {
            controls.push(control("/promptExtend", "toggle", "提示词改写", None));
        }
        if self != Self::ZImageText {
            if self.supports_negative() {
                controls.push(control("/negativePrompt", "multiline", "反向提示词", None));
            }
            controls.push(control("/watermark", "toggle", "水印", None));
        }
        if self.qwen() {
            controls.push(control("/responseFormat", "select", "响应格式", None));
            controls.push(control("/enableThinking", "toggle", "思考模式", None));
        }
        if self == Self::WanText {
            controls.push(control("/thinkingMode", "toggle", "思考模式", None));
        }
        if self.supports_extend_mode() {
            controls.push(control("/promptExtendMode", "select", "改写方式", None));
        }
        if self.qwen35() {
            controls.push(control("/forceRgba", "toggle", "透明背景 RGBA", None));
        }
        if self == Self::Qwen35Edit {
            controls.push(control("/consistentEdit", "toggle", "持续编辑", None));
        }
        if self.accepts_references() {
            controls.push(control("/referenceImages", "media", "参考图", None));
        }
        controls
    }

    fn capability(self) -> Value {
        let configuration = schema("configuration", CONFIG);
        let input = schema("input", &self.input_schema().to_string());
        let output = schema("output", OUTPUT_SCHEMA);
        let slots = if self.accepts_references() {
            vec![
                json!({"inputPointer": "/referenceImages", "role": "reference-image",
                "mediaKind": "image", "minCount": 1, "maxCount": self.reference_limit()}),
            ]
        } else {
            Vec::new()
        };
        json!({"schemaVersion": 2, "localId": self.key(), "capabilityKey": "image.generate",
            "transportSlot": "image", "modelIds": self.models(),
            "configurationSchema": {"id": "configuration", "digest": configuration["digest"]},
            "schemas": [configuration, input, output],
            "operations": [{"id": format!("{PLUGIN}/{}", self.key()), "version": 1,
                "inputProfile": "operation-input-v1", "label": self.label(),
                "inputSchema": {"id": "input", "digest": input["digest"]},
                "outputSchema": {"id": "output", "digest": output["digest"]}, "resumeSchema": null,
                "uiSchema": {"controls": self.controls()}, "mediaSlots": slots,
                "outputSlots": [{"role": "images", "kind": "image", "minCount": 1, "maxCount": 1},
                    {"role": "provider-response", "kind": "file", "minCount": 1, "maxCount": 1}],
                "execution": {"mode": "synchronous", "streaming": false, "cancellation": "unsupported",
                    "resumable": false, "remoteIdempotency": false}}]})
    }
}

fn control(pointer: &str, widget: &str, label: &str, role: Option<&str>) -> Value {
    let mut value = json!({"fieldPointer": pointer, "widget": widget, "label": label, "group": "", "description": ""});
    if let Some(role) = role {
        value["displayRole"] = json!(role);
    }
    value
}

pub(crate) fn capabilities() -> Vec<Value> {
    OPERATIONS.into_iter().map(Operation::capability).collect()
}

fn operation(selection: &Value) -> Option<Operation> {
    if selection["capabilityKey"] != "image.generate" || selection["operationVersion"] != 1 {
        return None;
    }
    let id = selection["operationId"]
        .as_str()?
        .strip_prefix(PLUGIN)?
        .strip_prefix('/')?;
    let model = selection["modelId"].as_str()?;
    OPERATIONS
        .into_iter()
        .find(|op| op.key() == id && op.models().contains(&model))
}

pub(crate) fn material(
    selection: &Value,
    input: &Value,
) -> Result<Value, (&'static str, &'static str)> {
    let op = operation(selection).ok_or(("", "百炼图像操作身份无效"))?;
    let prompt = input["prompt"]
        .as_str()
        .filter(|prompt| !prompt.trim().is_empty())
        .ok_or(("/prompt", "请输入提示词"))?;
    let references = input["referenceImages"].as_array().map_or(0, Vec::len);
    if (op.accepts_references() && !(1..=op.reference_limit()).contains(&references))
        || (!op.accepts_references() && references != 0)
    {
        return Err(("/referenceImages", "参考图片数量不符合操作声明"));
    }
    let mut parameters = json!({});
    if !op.wan() {
        parameters["prompt_extend"] = json!(input["promptExtend"]
            .as_bool()
            .unwrap_or_else(|| op.extend_by_default()));
    }
    if let Some(size) = op.output_size(input)? {
        parameters["size"] = json!(size);
    }
    if op.qwen() {
        if let Some(format) = input.get("responseFormat") {
            parameters["response_format"] = format.clone();
        }
        if parameters["prompt_extend"] == true {
            if let Some(thinking) = input.get("enableThinking") {
                parameters["enable_thinking"] = thinking.clone();
            }
        }
    }
    if op == Operation::WanText {
        if let Some(thinking) = input.get("thinkingMode") {
            parameters["thinking_mode"] = thinking.clone();
        }
    }
    if let Some(seed) = input.get("seed") {
        parameters["seed"] = seed.clone();
    }
    if op != Operation::ZImageText {
        parameters["n"] = json!(1);
        parameters["watermark"] = json!(input["watermark"].as_bool().unwrap_or(false));
        if let Some(prompt) = input["negativePrompt"]
            .as_str()
            .filter(|prompt| !prompt.trim().is_empty())
        {
            if !op.supports_negative() {
                return Err(("/negativePrompt", "该模型不支持反向提示词"));
            }
            parameters["negative_prompt"] = json!(prompt);
        }
    }
    let force_rgba = match input.get("forceRgba") {
        None | Some(Value::Null) => None,
        Some(value) => {
            if !op.qwen35() {
                return Err(("/forceRgba", "仅千问图像 3.5 支持透明背景 RGBA 输出"));
            }
            Some(
                value
                    .as_bool()
                    .ok_or(("/forceRgba", "透明背景 RGBA 开关必须为布尔值"))?,
            )
        }
    };
    let consistent_edit = match input.get("consistentEdit") {
        None | Some(Value::Null) => None,
        Some(value) => {
            if op != Operation::Qwen35Edit {
                return Err(("/consistentEdit", "仅千问图像 3.5 图像编辑支持持续编辑"));
            }
            Some(
                value
                    .as_bool()
                    .ok_or(("/consistentEdit", "持续编辑开关必须为布尔值"))?,
            )
        }
    };
    if force_rgba == Some(true) && consistent_edit == Some(true) {
        return Err((
            "/consistentEdit",
            "持续编辑与透明背景 RGBA 输出互斥，不能同时开启",
        ));
    }
    if let Some(value) = force_rgba {
        parameters["force_rgba"] = json!(value);
    }
    if let Some(value) = consistent_edit {
        parameters["consistent_edit"] = json!(value);
    }
    if let Some(mode) = input["promptExtendMode"].as_str() {
        if !op.qwen()
            || (mode != "direct" && (mode != "agent" || (op.accepts_references() && !op.qwen35())))
        {
            return Err(("/promptExtendMode", "所选操作不支持该提示词改写方式"));
        }
        if parameters["prompt_extend"] == true {
            parameters["prompt_extend_mode"] = json!(mode);
        }
    }
    Ok(
        json!({"model": selection["modelId"], "input": {"messages": [{"role": "user", "content": [{"text": prompt}]}]},
        "parameters": parameters}),
    )
}

fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(b"II\x2a\x00") || bytes.starts_with(b"MM\x00\x2a") {
        return Some("image/tiff");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    None
}

fn usage(value: &Value) -> Value {
    let reported = &value["usage"];
    let measurements: Vec<_> = [
        ("input_tokens", "input_tokens", "tokens"),
        ("output_tokens", "output_tokens", "tokens"),
        ("total_tokens", "total_tokens", "tokens"),
        (
            "input_image_count",
            "local.bgx.dashscope-media/input_image_count",
            "local.bgx.dashscope-media/images",
        ),
        (
            if reported.get("output_image_count").is_some() {
                "output_image_count"
            } else {
                "image_count"
            },
            "local.bgx.dashscope-media/output_image_count",
            "local.bgx.dashscope-media/images",
        ),
    ]
    .into_iter()
    .filter_map(|(field, metric, unit)| {
        reported[field].as_u64().map(|value| {
            json!({"metric": metric, "unit": unit,
            "amount": value.to_string(), "source": "reported"})
        })
    })
    .collect();
    if measurements.is_empty() {
        Value::Null
    } else {
        json!({"measurements": measurements})
    }
}

pub(crate) fn submit(host: &mut dyn Host, payload: &Value, budget: u64) -> Result<Value, Failure> {
    let input = &payload["input"];
    let wan = operation(payload).is_some_and(Operation::wan);
    let mut body =
        material(payload, input).map_err(|(_, message)| Failure::new("INVALID_INPUT", message))?;
    if payload["preparation"]["material"] != body {
        return Err(Failure::new(
            "INVALID_INPUT",
            "百炼图像请求与冻结预检不一致",
        ));
    }
    if let Some(references) = input["referenceImages"].as_array() {
        let mut content = Vec::with_capacity(references.len() + 1);
        for reference in references {
            let handle = payload["media"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["id"] == *reference && item["kind"] == "image")
                .and_then(|item| item["handle"].as_str())
                .ok_or_else(|| Failure::new("INVALID_INPUT", "缺少百炼参考图片资源"))?;
            let bytes = media_bytes(
                host,
                handle,
                if wan {
                    20 * 1024 * 1024
                } else {
                    MAX_IMAGE_BYTES
                },
            )?;
            let mime = image_mime(&bytes)
                .filter(|mime| !wan || !matches!(*mime, "image/gif" | "image/tiff"))
                .ok_or_else(|| Failure::new("INVALID_INPUT", "百炼不支持该参考图格式"))?;
            content
                .push(json!({"image": format!("data:{mime};base64,{}", STANDARD.encode(bytes))}));
        }
        let original = &mut body["input"]["messages"][0]["content"];
        content.push(original[0].take());
        *original = json!(content);
    }
    let (response, raw) = exchange(
        host,
        payload,
        GENERATE_PATH,
        "POST",
        Some(&body),
        json!([]),
        budget,
    )?;
    let request_id = response["request_id"].as_str();
    let result = (|| {
        let mut images = response["output"]["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|choice| {
                choice["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .filter(|item| item.get("image").is_some() || item.get("image_base64").is_some());
        let image = images
            .next()
            .filter(|_| images.next().is_none())
            .ok_or_else(|| Failure::new("UPSTREAM_ERROR", "百炼返回的图像数量与请求不符"))?;
        let location = image["image"].as_str();
        let artifact = if let Some(url) = location.filter(|url| !url.starts_with("data:")) {
            download(host, url, "images", budget)?
        } else if let Some(encoded) = location
            .and_then(|s| s.strip_prefix("data:image/"))
            .and_then(|s| s.split_once(";base64,"))
            .map(|(_, data)| data)
            .or_else(|| image["image_base64"].as_str())
        {
            if encoded.len() > 40 * 1024 * 1024 {
                return Err(Failure::new(
                    "RESOURCE_UNAVAILABLE",
                    "百炼返回的内联图片超出大小限制",
                ));
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| Failure::new("UPSTREAM_ERROR", "百炼内联图片编码无效"))?;
            let mime = image_mime(&bytes)
                .filter(|mime| !wan || !matches!(*mime, "image/gif" | "image/tiff"))
                .ok_or_else(|| Failure::new("UPSTREAM_ERROR", "百炼内联图片格式无效"))?;
            let handle = put_media(host, "image", mime, &bytes)?;
            media_output(host, &handle, "images")?
        } else {
            return Err(Failure::new("UPSTREAM_ERROR", "百炼图片响应无可下载内容"));
        };
        Ok(
            json!({"kind": "completed", "vendorTaskId": null, "appliedParams": null,
            "outputs": [artifact, media_output(host, &raw, "provider-response")?],
            "data": {"model": body["model"], "providerRequestId": request_id, "imageCount": 1}, "usage": usage(&response)}),
        )
    })();
    result.map_err(|mut error: Failure| {
        if error.vendor_request.is_none() {
            error.vendor_request = request_id.map(ToString::to_string);
        }
        error
    })
}

#[cfg(test)]
mod provider_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(op: Operation, model: &str) -> Value {
        json!({"capabilityKey": "image.generate", "operationVersion": 1,
            "operationId": format!("{PLUGIN}/{}", op.key()), "modelId": model})
    }

    #[test]
    fn retired_models_are_rejected_and_text_defaults_match_each_family() {
        let input = json!({"prompt": "a small red mug"});
        for retired in [
            "wan2.7-image",
            "qwen-image-edit-plus",
            "qwen-image-2.0",
            "qwen-image-2.0-pro",
        ] {
            for op in OPERATIONS {
                assert!(operation(&selection(op, retired)).is_none());
            }
        }
        let z = material(&selection(Operation::ZImageText, "z-image-turbo"), &input).unwrap();
        assert_eq!(
            z["parameters"],
            json!({"size": "1024*1536", "prompt_extend": false})
        );
        let qwen = material(
            &selection(Operation::QwenText, "qwen-image-3.0-pro"),
            &input,
        )
        .unwrap();
        assert_eq!(
            qwen["parameters"],
            json!({"n": 1, "prompt_extend": true, "watermark": false})
        );
    }

    #[test]
    fn reference_edit_keeps_count_range_and_rejects_agent_or_invalid_resolution() {
        let identity = selection(Operation::QwenEdit, "qwen-image-3.0");
        let mut input = json!({"prompt": "change the mug to blue", "referenceImages": ["mug"],
            "size": "512x512", "promptExtend": false});
        let body = material(&identity, &input).unwrap();
        assert_eq!(body["parameters"]["size"], "512*512");
        assert_eq!(body["parameters"]["prompt_extend"], false);
        input["promptExtendMode"] = json!("agent");
        assert_eq!(
            material(&identity, &input).unwrap_err().0,
            "/promptExtendMode"
        );
        input["size"] = json!("16384*32");
        assert_eq!(material(&identity, &input).unwrap_err().0, "/size");
        input["referenceImages"] = json!([]);
        assert_eq!(
            material(&identity, &input).unwrap_err().0,
            "/referenceImages"
        );
    }

    #[test]
    fn qwen_image_35_supports_agent_edit_rgba_and_consistent_edit_exclusion() {
        let text_schema = Operation::Qwen35Text.input_schema();
        assert_eq!(text_schema["properties"]["promptExtendMode"]["default"], "agent");
        assert!(text_schema["properties"]["negativePrompt"].is_null());
        assert_eq!(text_schema["properties"]["forceRgba"]["default"], false);
        assert!(text_schema["properties"]["consistentEdit"].is_null());

        let edit_schema = Operation::Qwen35Edit.input_schema();
        assert_eq!(edit_schema["properties"]["promptExtendMode"]["default"], "agent");
        assert_eq!(edit_schema["properties"]["referenceImages"]["maxItems"], 10);
        assert_eq!(edit_schema["properties"]["forceRgba"]["default"], false);
        assert_eq!(edit_schema["properties"]["consistentEdit"]["default"], false);

        let text_id = selection(Operation::Qwen35Text, "qwen-image-3.5");
        let text_body = material(
            &text_id,
            &json!({"prompt": "transparent logo", "forceRgba": true, "promptExtend": false}),
        )
        .unwrap();
        assert_eq!(
            text_body["parameters"],
            json!({"n": 1, "prompt_extend": false, "watermark": false, "force_rgba": true})
        );
        assert_eq!(
            material(&text_id, &json!({"prompt": "logo", "consistentEdit": true}))
                .unwrap_err()
                .0,
            "/consistentEdit"
        );
        assert_eq!(
            material(&text_id, &json!({"prompt": "logo", "negativePrompt": "blur"}))
                .unwrap_err()
                .0,
            "/negativePrompt"
        );

        let edit_id = selection(Operation::Qwen35Edit, "qwen-image-3.5");
        let edit_body = material(
            &edit_id,
            &json!({
                "prompt": "change stamp to green",
                "referenceImages": ["poster"],
                "promptExtendMode": "agent",
                "consistentEdit": true
            }),
        )
        .unwrap();
        assert_eq!(
            edit_body["parameters"],
            json!({
                "n": 1,
                "prompt_extend": true,
                "prompt_extend_mode": "agent",
                "watermark": false,
                "consistent_edit": true
            })
        );
        assert_eq!(
            material(
                &edit_id,
                &json!({
                    "prompt": "both",
                    "referenceImages": ["poster"],
                    "forceRgba": true,
                    "consistentEdit": true
                })
            )
            .unwrap_err()
            .0,
            "/consistentEdit"
        );

        let qwen30_id = selection(Operation::QwenText, "qwen-image-3.0");
        assert_eq!(
            material(&qwen30_id, &json!({"prompt": "logo", "forceRgba": true}))
                .unwrap_err()
                .0,
            "/forceRgba"
        );
    }
}
