extern crate alloc;

use self::alloc::vec::Vec;
use serde_json::Value;

pub const TURBO_STEPS: u64 = 8;

pub fn fields<'a>(model: &'a str, operation: &'a str) -> impl Iterator<Item = Value> + 'a {
    let variant = model.strip_prefix("acestep-v15-").unwrap_or(model);
    let catalog: Vec<Value> = serde_json::from_str(include_str!("../../companion/quality-fields.json"))
        .expect("bundled ACE-Step parameter declarations");
    catalog.into_iter().filter(move |field| {
        includes(&field["models"], variant) && includes(&field["operations"], operation)
    })
}

fn includes(values: &Value, wanted: &str) -> bool {
    values.as_array().map_or(true, |values| values.iter().any(|v| v == wanted))
}
