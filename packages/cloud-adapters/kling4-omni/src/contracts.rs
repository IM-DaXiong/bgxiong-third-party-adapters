use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::PLUGIN;

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn schema(id: &str, raw: &str) -> Value {
    let normalized = raw.replace("\r\n", "\n");
    json!({"id":id,"digest":digest(normalized.as_bytes()),"schemaJson":normalized})
}

pub(crate) fn control(pointer: &str, widget: &str, label: &str, role: Option<&str>) -> Value {
    let mut item = json!({
        "fieldPointer": pointer,
        "widget": widget,
        "label": label,
        "description": "",
        "group": ""
    });
    if let Some(role) = role {
        item["displayRole"] = json!(role);
    }
    item
}

pub(crate) fn validate_kling4_prompt(prompt: &str) -> bool {
    let ascii = prompt.chars().filter(|c| c.is_ascii()).count();
    let other = prompt.chars().count() - ascii;
    ascii <= 26000 && other <= 11000 && ascii * 11000 + other * 26000 <= 26000 * 11000
}

pub(crate) fn valid_https_url(url: &str) -> bool {
    if url.len() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '#'))
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or_default();
    !host.starts_with('.')
        && !host.ends_with('.')
        && host.contains('.')
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
}

pub(crate) fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 64
        && alias
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

pub(crate) fn valid_vendor_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Parses newline-separated entries in either `value` or `alias=value` form.
pub(crate) fn parse_named_lines(
    raw: Option<&str>,
    pointer: &'static str,
    prefix: &str,
    start_index: usize,
    max: usize,
    validate_value: fn(&str) -> bool,
    invalid_message: &'static str,
    seen_ids: &mut BTreeSet<String>,
) -> core::result::Result<Vec<(String, String)>, (&'static str, &'static str)> {
    let mut out = Vec::new();
    let Some(raw) = raw else {
        return Ok(out);
    };
    for line in raw.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if out.len() >= max {
            return Err((pointer, "输入条目数量超出可灵官方上限"));
        }
        let (alias, value) = match line.split_once('=') {
            Some((left, right))
                if !left.contains("://") && !left.trim().is_empty() && !right.trim().is_empty() =>
            {
                let alias = left.trim().to_string();
                if !valid_alias(&alias) {
                    return Err((pointer, "素材引用别名仅支持字母、数字、下划线或短横线"));
                }
                (alias, right.trim())
            }
            _ => (format!("{prefix}_{}", start_index + out.len()), line),
        };
        if !validate_value(value) {
            return Err((pointer, invalid_message));
        }
        if !seen_ids.insert(alias.clone()) {
            return Err((pointer, "同一任务中的素材引用别名重复"));
        }
        out.push((alias, value.to_string()));
    }
    Ok(out)
}

pub(crate) fn capabilities() -> Value {
    let mut contracts = crate::video::capabilities();
    contracts.extend(crate::image::capabilities());
    contracts.push(crate::video_speech::contract());
    json!({
        "schemaVersion": 2,
        "pluginId": PLUGIN,
        "pluginVersion": env!("CARGO_PKG_VERSION"),
        "capabilityContracts": contracts
    })
}
