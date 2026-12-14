use serde_json::{json, Value};

pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

pub fn build_convert_request(input: &Value, file_ext: &str, file_bytes: u64) -> Result<Value, (&'static str, &'static str)> {
    if !matches!(file_ext.to_ascii_lowercase().as_str(), "wav" | "mp3" | "flac") {
        return Err(("INVALID_INPUT", "Kits accepts WAV, MP3, or FLAC only"));
    }
    if file_bytes == 0 || file_bytes > MAX_FILE_BYTES {
        return Err(("INVALID_INPUT", "Kits file size must be within (0, 100MB]"));
    }
    for forbidden in ["key", "prompt", "bpm", "timeSignature", "referenceAudio"] {
        if input.get(forbidden).is_some() {
            return Err(("INVALID_INPUT", "Kits voice conversion forbids style/key or local voice recording upload"));
        }
    }
    let voice_id = input["voiceModelId"].as_str().filter(|s| !s.trim().is_empty())
        .ok_or(("INVALID_INPUT", "voiceModelId is required"))?;
    let mut out = json!({"voiceModelId": voice_id});
    if let Some(shift) = input.get("pitchShift").and_then(Value::as_i64) {
        if !(-24..=24).contains(&shift) {
            return Err(("INVALID_INPUT", "pitchShift must be within -24..=24"));
        }
        out["pitchShift"] = json!(shift);
    }
    for key in ["conversionStrength", "modelVolumeMix"] {
        if let Some(v) = input.get(key).and_then(Value::as_f64) {
            if !(0.0..=1.0).contains(&v) {
                return Err(("INVALID_INPUT", "control value must be within 0..=1"));
            }
            out[key] = json!(v);
        }
    }
    Ok(out)
}
