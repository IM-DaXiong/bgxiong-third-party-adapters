extern crate alloc;

use self::alloc::vec::Vec;
use serde_json::{json, Value};

pub const TURBO_STEPS: u64 = 8;

pub fn models() -> Vec<Value> {
    serde_json::from_str(include_str!("../../companion/generation-models.json"))
        .expect("bundled ACE-Step model declarations")
}

pub fn generation_model(model: &str) -> Option<Value> {
    let variant = model.strip_prefix("acestep-v15-").unwrap_or(model);
    models().into_iter().find(|entry| entry["variant"] == variant)
}

pub fn fields<'a>(model: &'a str, operation: &'a str) -> impl Iterator<Item = Value> + 'a {
    let variant = model.strip_prefix("acestep-v15-").unwrap_or(model);
    let profile = generation_model(model).expect("known ACE-Step model");
    let mut catalog: Vec<Value> = serde_json::from_str(include_str!("../../companion/quality-fields.json"))
        .expect("bundled ACE-Step parameter declarations");
    if let Some(maximum) = profile["stepsMaximum"].as_u64() {
        let examples = if maximum <= 20 { [4, 8, 12, 16] } else { [16, 32, 50, 64] };
        catalog.push(json!({"key":"inferenceSteps","wire":"inference_steps","label":"采样步数",
            "group":"扩散采样","target":"api","widget":"integer","schema":{"type":"integer",
            "default":profile["stepsDefault"],"minimum":1,"maximum":maximum,"examples":examples}}));
    }
    let shift = &profile["shift"];
    if shift.get("const").is_none() {
        let widget = if shift.get("enum").is_some() { "select" } else { "number" };
        catalog.push(json!({"key":"shift","wire":"shift","label":"时间步偏移","group":"扩散采样",
            "target":"api","widget":widget,"schema":shift}));
    }
    let guidance = profile["guidance"] == true;
    catalog.into_iter().filter(move |field| {
        (guidance || field["requiresGuidance"] != true)
            && includes(&field["models"], variant)
            && includes(&field["operations"], operation)
    })
}

fn includes(values: &Value, wanted: &str) -> bool {
    values.as_array().map_or(true, |values| values.iter().any(|v| v == wanted))
}
