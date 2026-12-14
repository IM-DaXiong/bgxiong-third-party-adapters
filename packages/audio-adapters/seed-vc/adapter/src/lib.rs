use serde_json::{json, Value};

pub fn build_singing_vc_request(input: &Value, singing_weights_present: bool) -> Result<Value, &'static str> {
    if !singing_weights_present {
        return Err("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK");
    }
    let shift = input["pitchShiftSemitones"].as_i64().unwrap_or(0);
    Ok(json!({
        "sample_rate": 44100,
        "f0_condition": true,
        "auto_f0_adjust": false,
        "semi_tone_shift": shift,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seed_vc_requires_singing_weights_and_uses_44100_f0_condition() {
        assert_eq!(build_singing_vc_request(&json!({}), false), Err("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK"));
        let ok = build_singing_vc_request(&json!({"pitchShiftSemitones": 0}), true).unwrap();
        assert_eq!(ok["sample_rate"], 44100);
        assert_eq!(ok["f0_condition"], true);
        assert_eq!(ok["auto_f0_adjust"], false);
        assert_eq!(ok["semi_tone_shift"], 0);
    }
}
