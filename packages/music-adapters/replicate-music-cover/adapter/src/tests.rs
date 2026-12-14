use super::*;

#[test]
fn validates_prompt_boundaries_1999_2000_2001_and_omits_wav_bitrate() {
    let p1999 = "a".repeat(1999);
    let p2000 = "a".repeat(2000);
    let p2001 = "a".repeat(2001);
    let url = "https://ephemeral.invalid/source.wav";

    let ok1999 = build_replicate_input(&json!({"prompt": p1999, "audio_format": "wav", "sample_rate": 44100, "bitrate": 320000}), url, true).unwrap();
    assert!(ok1999.get("bitrate").is_none());
    assert_eq!(ok1999["audio_format"], "wav");
    assert_eq!(ok1999["sample_rate"], 44100);

    assert!(build_replicate_input(&json!({"prompt": p2000, "audio_format": "mp3", "bitrate": 256000}), url, true).is_ok());
    assert_eq!(build_replicate_input(&json!({"prompt": p2001}), url, true).unwrap_err().0, "INVALID_INPUT");
    assert_eq!(build_replicate_input(&json!({"prompt": "jazz", "bpm": 98}), url, true).unwrap_err().0, "INVALID_INPUT");
    assert_eq!(build_replicate_input(&json!({"prompt": "jazz"}), url, false).unwrap_err().0, "TRANSFER_UNAVAILABLE");
    assert_eq!(RECIPIENTS, &["replicate.com", "minimax.io"]);
}
