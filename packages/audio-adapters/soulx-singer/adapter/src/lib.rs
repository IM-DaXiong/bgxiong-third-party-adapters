use serde_json::{json, Value};

pub fn build_svc_request(input: &Value) -> Result<Value, &'static str> {
    let policy = input["pitchPolicy"].as_str().unwrap_or("preserve_original");
    let auto_shift = input["autoShift"].as_bool().unwrap_or(false);
    let pitch_shift = input["pitchShiftSemitones"].as_i64().unwrap_or(0);
    if policy == "preserve_original" && (auto_shift || pitch_shift != 0) {
        return Err("STRICT_ORIGINAL_CONFLICT");
    }
    if policy == "manual_shift" && auto_shift {
        return Err("MANUAL_AND_AUTO_SHIFT_MUTUALLY_EXCLUSIVE");
    }
    Ok(json!({
        "mode": "svc",
        "auto_shift": auto_shift,
        "pitch_shift": pitch_shift,
        "separate_reference_f0": true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soulx_svc_enforces_strict_original_and_mutual_exclusion() {
        let ok = build_svc_request(&json!({"pitchPolicy": "preserve_original", "autoShift": false, "pitchShiftSemitones": 0})).unwrap();
        assert_eq!(ok["auto_shift"], false);
        assert_eq!(ok["pitch_shift"], 0);
        assert_eq!(build_svc_request(&json!({"pitchPolicy": "preserve_original", "autoShift": true})), Err("STRICT_ORIGINAL_CONFLICT"));
        assert_eq!(build_svc_request(&json!({"pitchPolicy": "manual_shift", "autoShift": true, "pitchShiftSemitones": 2})), Err("MANUAL_AND_AUTO_SHIFT_MUTUALLY_EXCLUSIVE"));
    }
}
