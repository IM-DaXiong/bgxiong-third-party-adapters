use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KitsVoiceRef {
    pub account_scope: String,
    pub voice_model_id: String,
    pub title: String,
}

pub fn validate_account_bound_voice(voice: &KitsVoiceRef, active_account_scope: &str) -> Result<(), &'static str> {
    if voice.voice_model_id.trim().is_empty() {
        return Err("INVALID_INPUT");
    }
    if voice.account_scope != active_account_scope {
        return Err("ACCOUNT_SCOPE_MISMATCH");
    }
    Ok(())
}
