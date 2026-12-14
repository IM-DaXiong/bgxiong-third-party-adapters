use crate::reference::DeepAudioVoiceTarget;

pub fn validate_convert_target(
    target: Option<&DeepAudioVoiceTarget>,
    callback_required: bool,
    has_approved_callback_receiver: bool,
    tls_verified: bool,
) -> Result<(), &'static str> {
    if !tls_verified {
        return Err("TLS_UNVERIFIED");
    }
    if target.is_none() {
        return Err("EXPLICIT_VOICE_TARGET_REQUIRED");
    }
    if callback_required && !has_approved_callback_receiver {
        return Err("CALLBACK_RECEIVER_REQUIRED");
    }
    Ok(())
}
