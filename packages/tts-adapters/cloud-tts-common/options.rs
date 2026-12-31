use crate::{PLUGIN, PRESETS, SEED};
use alloc::{string::String, vec::Vec};
use serde_json::{json, Value};

use alloc::borrow::Cow;
pub type Failure = (&'static str, Cow<'static, str>);
pub const INVALID: Failure = (
    "INVALID_INPUT",
    Cow::Borrowed("语音参数不符合所选模型的要求"),
);
pub const REPLY: Failure = (
    "UPSTREAM_ERROR",
    Cow::Borrowed("语音服务返回的结果不完整或格式有误"),
);
pub const STORAGE: Failure = (
    "RESOURCE_UNAVAILABLE",
    Cow::Borrowed("无法读取或保存语音媒体"),
);

pub struct Synthesis {
    pub path: String,
    pub body: Value,
    pub mime: &'static str,
    pub rate: u32,
    pub stream: bool,
    pub captions: Vec<String>,
}
pub fn require(ok: bool) -> Result<(), Failure> {
    if ok {
        Ok(())
    } else {
        Err(INVALID)
    }
}
pub fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, Failure> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(INVALID)
}
pub fn flag(v: &Value, k: &str, default: bool) -> Result<bool, Failure> {
    match v.get(k) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or(INVALID),
    }
}
pub fn number(v: &Value, min: f64, max: f64) -> Result<f64, Failure> {
    v.as_f64().filter(|n| *n >= min && *n <= max).ok_or(INVALID)
}
pub fn integer(v: &Value, min: u64, max: u64) -> Result<u64, Failure> {
    v.as_u64().filter(|n| *n >= min && *n <= max).ok_or(INVALID)
}
pub fn speed(v: &Value) -> Result<f64, Failure> {
    let n = number(&v["value"], 0.5, 2.)?;
    match text(v, "unit")? {
        "speed_ratio" => Ok(n),
        "duration_ratio" => Ok(1. / n),
        _ => Err(INVALID),
    }
}
pub fn preset(id: &str) -> bool {
    let list: Value = serde_json::from_str(PRESETS).expect("voice snapshot");
    list.as_array().unwrap().iter().any(|row| row["id"] == id)
}
pub fn extensions(v: &Value, keys: &[&str]) -> Result<Value, Failure> {
    let mut obj = json!({});
    if let Some(items) = v.get("extensions") {
        for item in items.as_array().ok_or(INVALID)? {
            let k = text(item, "key")?;
            require(
                item["namespace"] == PLUGIN
                    && keys.contains(&k)
                    && obj.get(k).is_none()
                    && !item["value"].is_null(),
            )?;
            obj[k] = item["value"].clone()
        }
    }
    Ok(obj)
}
pub fn basic(v: &Value) -> Result<(&str, Vec<String>), Failure> {
    require(v.get("mode").is_none_or(|m| m == "plain"))?;
    for key in v.as_object().ok_or(INVALID)?.keys() {
        require(
            matches!(
                key.as_str(),
                "schemaVersion"
                    | "text"
                    | "voiceId"
                    | "language"
                    | "mode"
                    | "instruction"
                    | "rate"
                    | "outputPreference"
                    | "extensions"
                    | "outputs"
                    | "watermark"
            ) || (SEED && matches!(key.as_str(), "contentAttribution" | "pitchSemitones"))
                || (!SEED && key == "seed"),
        )?;
    }
    let mut captions = Vec::new();
    if let Some(arr) = v.get("outputs") {
        for item in arr.as_array().ok_or(INVALID)? {
            let role = item.as_str().ok_or(INVALID)?;
            require(
                matches!(role, "subtitle_srt" | "subtitle_jsonl")
                    && !captions.iter().any(|s| s == role),
            )?;
            captions.push(String::from(role));
        }
    }
    require(v["outputPreference"].get("channels").is_none_or(|n| n == 1))?;
    Ok((text(v, "text")?, captions))
}
pub fn language(v: &Value, default: &'static str) -> Result<String, Failure> {
    Ok(String::from(if v.get("language").is_none() {
        default
    } else {
        text(v, "language")?
    }))
}
pub fn copy_flags(src: &Value, dest: &mut Value, keys: &[&str]) -> Result<(), Failure> {
    for k in keys {
        if let Some(v) = src.get(k) {
            require(v.is_boolean())?;
            dest[k] = v.clone()
        }
    }
    Ok(())
}
pub fn status_asset(id: &str, state: &str, uri: &str) -> Value {
    json!({"voiceId":id,"status":state,"voiceUri":uri})
}
