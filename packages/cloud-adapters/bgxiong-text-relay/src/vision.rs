//! The host uploads and freezes assets. Only opaque references travel in messages.
use alloc::collections::BTreeSet;
use serde_json::Value;

pub(super) fn valid_caps(caps: &Value) -> bool {
    let Some(enabled) = caps["supportsVision"].as_bool() else {
        return false;
    };
    if !enabled && caps.as_object().is_some_and(|fields| fields.len() == 1) {
        return true;
    }
    ["maxImages", "maxImageBytes", "maxTotalBytes", "maxPixels"]
        .iter()
        .all(|key| caps[*key].as_u64().is_some_and(|n| n > 0))
        && ["supportsToolImages", "supportsThinkingImages"]
            .iter()
            .all(|key| caps[*key].as_bool().is_some_and(|v| enabled || !v))
        && caps["mimeTypes"].as_array().is_some_and(|types| {
            !types.is_empty()
                && types.iter().all(|mime| {
                    mime.as_str()
                        .and_then(|s| s.strip_prefix("image/"))
                        .is_some_and(|s| {
                            !s.is_empty()
                                && s.bytes().all(|b| {
                                    b.is_ascii_alphanumeric()
                                        || matches!(b, b'+' | b'-' | b'.' | b'_')
                                })
                        })
                })
        })
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}

fn valid_part(part: &Value, user: bool) -> bool {
    if !part.as_object().is_some_and(|obj| obj.len() == 2) {
        return false;
    }
    match part["type"].as_str() {
        Some("text") => nonempty(&part["text"]),
        Some("image") if user => part["assetId"].as_str().is_some_and(super::valid_id),
        _ => false,
    }
}

fn valid_user_content(content: &Value) -> bool {
    nonempty(content)
        || content
            .as_array()
            .is_some_and(|parts| !parts.is_empty() && parts.iter().all(|p| valid_part(p, true)))
}

pub(super) fn valid_chat(messages: &Value) -> bool {
    messages.as_array().is_some_and(|rows| {
        !rows.is_empty()
            && rows.iter().all(|row| {
                row.as_object().is_some_and(|obj| obj.len() == 2)
                    && match row["role"].as_str() {
                        Some("user") => valid_user_content(&row["content"]),
                        Some("system" | "assistant") => nonempty(&row["content"]),
                        _ => false,
                    }
            })
    })
}

fn call_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| {
        !id.is_empty()
            && id.len() <= 256
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    })
}

// Only inspect declared content positions. Tool schemas and input arguments are
// opaque application data, never interpreted as image references.
pub(super) fn validate_history(messages: &Value) -> Result<(), &'static str> {
    let rows = messages.as_array().ok_or("INVALID_INPUT")?;
    let mut seen = BTreeSet::new();
    let mut pending = BTreeSet::new();
    for row in rows {
        let user = match row["role"].as_str() {
            Some("user") => true,
            Some("assistant") if pending.is_empty() => false,
            _ => return Err("INVALID_INPUT"),
        };
        let fields = row.as_object().ok_or("INVALID_INPUT")?;
        if !(fields.len() == 2
            || (!user && fields.len() == 3 && row["reasoning_content"].is_string()))
        {
            return Err("INVALID_INPUT");
        }
        let content = &row["content"];
        if nonempty(content) && pending.is_empty() {
            continue;
        }
        let parts = content
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("INVALID_INPUT")?;
        for part in parts {
            match part["type"].as_str() {
                Some("tool_use") if !user => {
                    let id = call_id(&part["id"]).ok_or("INVALID_INPUT")?;
                    if !part.as_object().is_some_and(|obj| obj.len() == 4)
                        || call_id(&part["name"]).is_none()
                        || !part["input"].is_object()
                        || !seen.insert(id)
                    {
                        return Err("INVALID_INPUT");
                    }
                    pending.insert(id);
                }
                Some("tool_result") if user => {
                    let id = call_id(&part["tool_use_id"]).ok_or("INVALID_INPUT")?;
                    let fields = part.as_object().ok_or("INVALID_INPUT")?;
                    if !pending.remove(id)
                        || !(fields.len() == 3
                            || (fields.len() == 4 && part["is_error"].is_boolean()))
                        || !valid_user_content(&part["content"])
                    {
                        return Err("INVALID_INPUT");
                    }
                }
                _ if (!user || pending.is_empty()) && valid_part(part, user) => {}
                _ => return Err("INVALID_INPUT"),
            }
        }
    }
    if !pending.is_empty() || !rows.last().is_some_and(|row| row["role"] == "user") {
        return Err("INVALID_INPUT");
    }
    Ok(())
}
