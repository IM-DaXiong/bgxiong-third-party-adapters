use serde_json::{json, Value};

pub const PLUGIN_ID: &str = "local.singing.yingmusic-plus";
pub const PLUGIN_VERSION: &str = "1.0.4";
pub const CAPABILITY_VERSION: u64 = 2;
pub const OP_ALIGN: &str = "std/singing.align";
pub const OP_RELYRICS: &str = "std/singing.relyrics";

pub fn capability_manifest() -> Value {
    json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "capabilityVersion": CAPABILITY_VERSION,
        "operations": [OP_ALIGN, OP_RELYRICS],
        "requiresReferenceTranscript": true,
        "supportsMultilineTiming": true,
        "supportsLineRedo": true,
    })
}

pub fn verify_health_identity(health: &Value, expected_model_revision: &str) -> Result<(), String> {
    if !health["modelReady"].as_bool().unwrap_or(false) {
        return Err("YINGMUSIC_MODEL_NOT_READY".into());
    }
    let actual_rev = health["modelRevision"].as_str().unwrap_or("").trim();
    if !expected_model_revision.is_empty() && !actual_rev.is_empty() && actual_rev != expected_model_revision {
        return Err(format!(
            "YINGMUSIC_REVISION_MISMATCH: expected={expected_model_revision}, actual={actual_rev}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yingmusic_adapter_declares_align_and_relyrics_v2() {
        let m = capability_manifest();
        assert_eq!(m["pluginId"], PLUGIN_ID);
        assert_eq!(m["pluginVersion"], PLUGIN_VERSION);
        assert_eq!(m["capabilityVersion"], 2);
        assert_eq!(m["requiresReferenceTranscript"], true);
        assert_eq!(m["supportsMultilineTiming"], true);
        assert_eq!(m["supportsLineRedo"], true);
    }

    #[test]
    fn yingmusic_health_identity_rejects_unready_or_wrong_revision() {
        assert!(verify_health_identity(&json!({"modelReady": false}), "rev1").is_err());
        assert!(verify_health_identity(&json!({"modelReady": true, "modelRevision": "rev2"}), "rev1").is_err());
        assert!(verify_health_identity(&json!({"modelReady": true, "modelRevision": "rev1"}), "rev1").is_ok());
    }
}
