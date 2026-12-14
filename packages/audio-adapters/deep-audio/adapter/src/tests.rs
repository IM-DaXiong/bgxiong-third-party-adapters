use super::*;

#[test]
fn deep_audio_requires_tls_explicit_voice_and_approved_callback() {
    let target = reference::DeepAudioVoiceTarget::SentenceReference { sentence_uuid: "s-1".into() };
    assert_eq!(convert::validate_convert_target(Some(&target), true, false, true), Err("CALLBACK_RECEIVER_REQUIRED"));
    assert_eq!(convert::validate_convert_target(None, false, false, true), Err("EXPLICIT_VOICE_TARGET_REQUIRED"));
    assert_eq!(convert::validate_convert_target(Some(&target), false, false, false), Err("TLS_UNVERIFIED"));
    assert_eq!(convert::validate_convert_target(Some(&target), true, true, true), Ok(()));
    assert_eq!(relyrics::validate_relyrics_granularity(true, false), Err("LINE_TIMED_UNSUPPORTED_USE_FULL_SONG"));
    assert_eq!(relyrics::validate_relyrics_granularity(false, false), Ok("fullSong"));
}
