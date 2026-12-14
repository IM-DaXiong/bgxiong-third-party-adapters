use serde_json::{json, Value};

pub const RECIPIENTS: &[&str] = &["replicate.com", "minimax.io"];
pub const MAX_PROMPT_CHARS: usize = 2000;

pub fn build_replicate_input(input: &Value, audio_url: &str, ephemeral_available: bool) -> Result<Value, (&'static str, &'static str)> {
    if !ephemeral_available {
        return Err(("TRANSFER_UNAVAILABLE", "ephemeral URL transfer capability is unavailable"));
    }
    if !audio_url.starts_with("https://") {
        return Err(("INVALID_INPUT", "audio_url must be an HTTPS ephemeral URL"));
    }
    for forbidden in ["bpm", "key", "timeSignature", "voiceId", "voiceModelId"] {
        if input.get(forbidden).is_some() {
            return Err(("INVALID_INPUT", "hosted Replicate MiniMax cover does not accept independent bpm/key/timeSignature/voiceId"));
        }
    }
    let prompt = input["prompt"].as_str().map(str::trim).unwrap_or("");
    if prompt.is_empty() {
        return Err(("INVALID_INPUT", "prompt is required"));
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return Err(("INVALID_INPUT", "prompt exceeds 2000 character limit"));
    }
    let audio_format = input["audio_format"].as_str().unwrap_or("mp3");
    if !matches!(audio_format, "mp3" | "wav" | "flac") {
        return Err(("INVALID_INPUT", "unsupported audio_format"));
    }
    let mut out = json!({
        "audio_url": audio_url,
        "prompt": prompt,
        "audio_format": audio_format,
    });
    if let Some(sr) = input.get("sample_rate").and_then(Value::as_u64) {
        out["sample_rate"] = json!(sr);
    }
    if audio_format == "mp3" {
        if let Some(br) = input.get("bitrate").and_then(Value::as_u64) {
            out["bitrate"] = json!(br);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
