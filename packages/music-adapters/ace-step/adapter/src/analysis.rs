use alloc::string::String;
use serde_json::{json, Map, Value};

use crate::{Result, RESPONSE};

pub const ANALYZE: &str = "audio-analysis";
pub const EXTRACT_CODES: &str = "audio-codes";
pub const FORMAT: &str = "format-text";
pub const EXAMPLE: &str = "random-example";

pub fn configure(operation: &str, input: &Value, fields: &mut Map<String, Value>) {
    if matches!(operation, ANALYZE | FORMAT) {
        let mode = if operation == ANALYZE { "full_analysis_only" } else { "bgx_format_only" };
        fields.insert(mode.into(), json!(true));
        if operation == FORMAT {
            fields.insert("use_format".into(), json!(true));
            fields.insert("bgx_rewrite_lyrics".into(), json!(input["rewriteLyrics"] == true));
            for key in ["prompt", "lyrics"] {
                if let Some(value) = input.get(key) {
                    fields.insert(key.into(), value.clone());
                }
            }
        }
        fields.insert("thinking".into(), json!(true));
        fields.insert("lm_model_path".into(), json!(input["quality"]["plannerModel"]
            .as_str().unwrap_or("acestep-5Hz-lm-1.7B")));
    } else {
        fields.insert("extract_codes_only".into(), json!(true));
        fields.insert("thinking".into(), json!(false));
    }
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
        .filter(|number| number.is_finite() && *number > 0.0)
}

pub fn result(operation: &str, rows: &[Value]) -> Result<Value> {
    let item = rows.first().ok_or(RESPONSE)?;
    if operation == FORMAT && item["kind"] == "format"
        && ["caption", "lyrics"].iter().any(|key| item[key].as_str().is_some_and(|text| !text.is_empty()))
    {
        return Ok(json!({"schemaVersion":1,"kind":"format","caption":item["caption"],"lyrics":item["lyrics"]}));
    }
    let codes = item["audio_codes"].as_str().filter(|text| !text.is_empty()).ok_or(RESPONSE)?;
    match operation {
        ANALYZE if item["status_message"] == "Full Hardware Analysis Success" => {
            let mut optional = json!({"schemaVersion":1,"kind":"analysis","audioCodes":codes,
                "bpm":number(&item["bpm"]),"durationSec":number(&item["duration"])});
            for (wire, key) in [("prompt", "caption"), ("lyrics", "lyrics"),
                                ("keyscale", "key"), ("timesignature", "timeSignature"),
                                ("language", "language")] {
                if let Some(text) = item[wire].as_str() {
                    optional[key] = json!(text);
                }
            }
            Ok(optional)
        }
        EXTRACT_CODES if item["status_message"] == "Audio Codes Extraction Success" => {
            Ok(json!({"schemaVersion":1,"kind":"codes","audioCodes":codes}))
        }
        _ => Err(RESPONSE),
    }
}

pub fn example(item: &Value) -> Result<Value> {
    let caption = item["caption"].as_str().or_else(|| item["description"].as_str())
        .filter(|text| !text.is_empty()).ok_or(RESPONSE)?;
    Ok(json!({"schemaVersion":1,"kind":"example","caption":caption,
        "lyrics":item["lyrics"].as_str().unwrap_or("")}))
}
