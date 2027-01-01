use super::*;

const VOICES: &str = include_str!("voices.json");

fn target(id: &str) -> Option<&str> {
    ["-vd-", "-vc-"].iter().find_map(|mark| {
        id.split_once(mark)
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, _)| name)
    })
}

pub(super) fn compatible_id<'a>(model: &str, input: &'a Value) -> Outcome<&'a str> {
    let id = input["voiceId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or(INVALID)?;
    let lower = id.to_ascii_lowercase();
    let conflict = match target(&lower) {
        Some(name) => name.starts_with("cosyvoice") && name != model,
        None => lower.starts_with("cosyvoice-") && model.starts_with("qwen"),
    };
    if conflict {
        return Err(("INVALID_INPUT", "专属音色须使用登记时的语音模型合成"));
    }
    Ok(id)
}

pub(super) fn list(model: &str, input: &Value) -> Outcome<Value> {
    only(input, &["cursor", "limit"])?;
    let skip = match input.get("cursor") {
        None => 0,
        Some(v) => v
            .as_str()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(INVALID)?,
    };
    let limit = match input.get("limit") {
        None => 100,
        Some(n) => n
            .as_u64()
            .filter(|n| (1..=100).contains(n))
            .ok_or(INVALID)? as usize,
    };
    let rows: Vec<Value> = serde_json::from_str(VOICES).map_err(|_| REPLY)?;
    let filtered: Vec<_> = rows
        .iter()
        .filter(|r| {
            r["models"]
                .as_array()
                .is_some_and(|models| models.iter().any(|m| m == model))
        })
        .collect();
    if skip > filtered.len() {
        return Err(INVALID);
    }
    let end = (skip + limit).min(filtered.len());
    let items:Vec<_> = filtered[skip..end].iter().map(|v| {
        let id = v["id"].as_str().expect("verified voice id");
        let mut asset = json!({"voiceId":id,"voiceUri":format!("dashscope-preset://{model}/{id}"),
            "label":v["labelZh"],"status":"active"});
        if let Some(text) = v.get("traitZh") {
            asset["description"] = text.clone();
        }
        asset
    }).collect();
    let next = (end < filtered.len()).then(|| format!("{end}"));
    Ok(json!({"schemaVersion":1,"items":items,"nextCursor":next}))
}

pub(super) fn manage(
    h: &mut dyn Host,
    req: &Invocation,
    base: &str,
    model: &str,
    input: &Value,
    delete: bool,
) -> Outcome<Value> {
    only(input, &["voiceId"])?;
    let id = compatible_id(model, input)?;
    let lower = id.to_ascii_lowercase();
    // Only provider-owned, model-matching assets are eligible. A preset can
    // never become the target of a destructive customization request.
    if !model.starts_with("cosyvoice-")
        || target(&lower) != Some(model)
        || !lower
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        return Err(INVALID);
    }
    let action = if delete {
        "delete_voice"
    } else {
        "query_voice"
    };
    let body = json!({"model":"voice-enrollment","input":{"action":action,"voice_id":id}});
    let reply = transport::post(h, req, base, CUSTOMIZE, &body)?;
    let out = &reply["output"];
    if out.get("voice_id").is_some_and(|v| v != id)
        || out.get("target_model").is_some_and(|v| v != model)
    {
        return Err(REPLY);
    }
    if delete {
        if out.get("deleted").is_some_and(|flag| flag != true) {
            return Err(REPLY);
        }
        return Ok(json!({"schemaVersion":1,"deleted":true}));
    }
    if !out.is_object() {
        return Err(REPLY);
    }
    let status = match out["status"].as_str().unwrap_or("DEPLOYING") {
        "OK" => "active",
        "DEPLOYING" => "processing",
        "UNDEPLOYED" => "failed",
        _ => "unavailable",
    };
    let mut asset =
        json!({"voiceId":id,"voiceUri":format!("dashscope-voice://{model}/{id}"),"status":status});
    if let Some(description) = out["voice_prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        asset["description"] = json!(description);
    }
    Ok(json!({"schemaVersion":1,"asset":asset}))
}
