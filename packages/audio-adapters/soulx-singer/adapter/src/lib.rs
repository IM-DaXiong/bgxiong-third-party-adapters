use serde_json::{json, Value};
use std::path::Path;

pub const PLUGIN_ID: &str = "local.singing.soulx";
pub const PLUGIN_VERSION: &str = "1.0.0";
pub const OP_CONVERT: &str = "std/singing.convert";
pub const OP_RELYRICS: &str = "std/singing.relyrics";

pub fn capability_manifest() -> Value {
    json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operations": [OP_CONVERT, OP_RELYRICS],
        "operationWeights": {
            "std/singing.convert": ["config.yaml", "model-svc.pt"],
            "std/singing.relyrics": ["config.yaml", "model.pt"]
        },
        "supportsStrictOriginalPitch": true,
        "supportsLineRedo": false
    })
}

pub fn validate_operation_weights(operation_id: &str, weights_dir: &Path) -> Result<Vec<String>, String> {
    let required: &[&str] = match operation_id {
        OP_CONVERT => &["config.yaml", "model-svc.pt"],
        OP_RELYRICS => &["config.yaml", "model.pt"],
        other => return Err(format!("UNSUPPORTED_OPERATION:{other}")),
    };
    let mut resolved = Vec::with_capacity(required.len());
    for name in required {
        let p = weights_dir.join(name);
        if !p.is_file() {
            return Err(format!("WEIGHTS_MISSING:{operation_id}:{name}"));
        }
        resolved.push(p.to_string_lossy().into_owned());
    }
    Ok(resolved)
}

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
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OP_CONVERT,
        "mode": "svc",
        "auto_shift": auto_shift,
        "pitch_shift": pitch_shift,
        "separate_reference_f0": true,
    }))
}

pub fn build_relyrics_request(input: &Value) -> Result<Value, &'static str> {
    let new_lyrics = input["newLyrics"].as_str().unwrap_or("").trim();
    if new_lyrics.is_empty() {
        return Err("NEW_LYRICS_REQUIRED");
    }
    let pitch_shift = input["pitchShiftSemitones"].as_i64().unwrap_or(0);
    Ok(json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OP_RELYRICS,
        "mode": "relyrics",
        "new_lyrics": new_lyrics,
        "pitch_shift": pitch_shift,
    }))
}

pub fn build_health_receipt(operation_id: &str, checkpoint_name: &str, sha256: &str) -> Value {
    json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": operation_id,
        "checkpoint": checkpoint_name,
        "sha256": sha256,
        "ready": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soulx_svc_enforces_strict_original_and_mutual_exclusion() {
        let ok = build_svc_request(&json!({"pitchPolicy": "preserve_original", "autoShift": false, "pitchShiftSemitones": 0})).unwrap();
        assert_eq!(ok["auto_shift"], false);
        assert_eq!(ok["pitch_shift"], 0);
        assert_eq!(ok["pluginId"], PLUGIN_ID);
        assert_eq!(build_svc_request(&json!({"pitchPolicy": "preserve_original", "autoShift": true})), Err("STRICT_ORIGINAL_CONFLICT"));
        assert_eq!(build_svc_request(&json!({"pitchPolicy": "manual_shift", "autoShift": true, "pitchShiftSemitones": 2})), Err("MANUAL_AND_AUTO_SHIFT_MUTUALLY_EXCLUSIVE"));
    }

    #[test]
    fn soulx_isolates_svc_and_relyrics_weights() {
        let dir = std::env::temp_dir().join(format!("soulx_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.yaml"), b"cfg").unwrap();
        std::fs::write(dir.join("model-svc.pt"), b"svc").unwrap();

        // G2 passes while G3 fails because model.pt is absent.
        assert!(validate_operation_weights(OP_CONVERT, &dir).is_ok());
        let err = validate_operation_weights(OP_RELYRICS, &dir).unwrap_err();
        assert!(err.contains("model.pt"));

        // Adding model.pt and removing model-svc.pt flips the result.
        std::fs::write(dir.join("model.pt"), b"relyrics").unwrap();
        std::fs::remove_file(dir.join("model-svc.pt")).unwrap();
        assert!(validate_operation_weights(OP_RELYRICS, &dir).is_ok());
        assert!(validate_operation_weights(OP_CONVERT, &dir).unwrap_err().contains("model-svc.pt"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
