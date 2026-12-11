use serde_json::{json, Value};

pub const TURBO_STEPS: u64 = 8;
pub const BASE_STEPS: u64 = 48;

pub struct QualityField {
    pub key: &'static str,
    pub wire: &'static str,
    pub label: &'static str,
    pub widget: &'static str,
    pub schema: Value,
}

pub fn fields(model: &str, operation: &str) -> impl Iterator<Item = QualityField> {
    let variant = model.strip_prefix("acestep-v15-").unwrap_or(model);
    let guided = matches!(variant, "base" | "xl-sft");
    let steps = match variant {
        "xl-sft" => 50,
        "base" => BASE_STEPS,
        _ => TURBO_STEPS,
    };
    let cover = operation == "cover";
    [
        (true, "inferenceSteps", "inference_steps", "采样步数", "integer", json!({"type":"integer","minimum":1,"maximum":if guided {200} else {20},"default":steps})),
        (true, "inferenceMethod", "infer_method", "采样方式", "select", json!({"enum":["ode","sde"],"default":"ode"})),
        (true, "seed", "seed", "随机种子", "integer", json!({"type":"integer","minimum":0,"maximum":2147483647})),
        (guided, "guidanceScale", "guidance_scale", "提示词引导强度", "number", json!({"type":"number","minimum":1,"maximum":15,"default":7})),
        (guided, "shift", "shift", "时间步偏移", "number", json!({"type":"number","minimum":1,"maximum":5,"default":3})),
        (guided, "adaptiveGuidance", "use_adg", "自适应引导", "toggle", json!({"type":"boolean","default":false})),
        (guided, "guidanceStart", "cfg_interval_start", "引导起点", "number", json!({"type":"number","minimum":0,"maximum":1,"default":0})),
        (guided, "guidanceEnd", "cfg_interval_end", "引导终点", "number", json!({"type":"number","minimum":0,"maximum":1,"default":1})),
        (cover, "coverStrength", "audio_cover_strength", "原曲保留强度", "number", json!({"type":"number","minimum":0,"maximum":1,"default":1})),
        (cover, "coverNoiseStrength", "cover_noise_strength", "翻唱噪声混合", "number", if variant == "xl-sft" { json!({"type":"number","minimum":0,"maximum":1,"default":0.55,"examples":[0,0.35,0.55,0.75,1]}) } else { json!({"type":"number","minimum":0,"maximum":1,"default":0}) }),
    ]
    .into_iter()
    .filter_map(|(supported, key, wire, label, widget, schema)| supported.then_some(QualityField {
        key, wire, label, widget, schema,
    }))
}
