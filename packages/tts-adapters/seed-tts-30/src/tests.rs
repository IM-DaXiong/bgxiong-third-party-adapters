use crate::{map::*, PLUGIN};
use alloc::string::ToString;
use serde_json::{json, Value};
fn sample() -> Value {
    json!({"schemaVersion":1,"text":"你好","voiceId":"multi_female_tuanzi_v3_uranus_bigtts"})
}
fn ext(key: &str, value: Value) -> Value {
    json!({"namespace":PLUGIN,"key":key,"value":value})
}
#[test]
fn text_and_label_boundaries() {
    let mut p = sample();
    p["text"] = json!("中".repeat(10000));
    assert!(synthesize(&p).is_ok());
    p["text"] = json!("A".repeat(10001));
    assert!(synthesize(&p).is_err());
    p["text"] = json!("[bored]今天");
    assert!(synthesize(&p).is_err());
    p["extensions"] = json!([ext("fidelity_boost", json!(false))]);
    assert!(synthesize(&p).is_ok());
    p["extensions"] = json!([ext("enable_inline_tag", json!(false))]);
    assert_eq!(synthesize(&p).unwrap().body["text"], "[bored]今天");
    p["extensions"] = json!([ext("enable_ssml", json!(true))]);
    p["text"] = json!("<speak>你好</speak>");
    let body = synthesize(&p).unwrap().body;
    assert!(body.get("text").is_none());
    assert_eq!(body["ssml"], p["text"]);
}
#[test]
fn single_url_segment() {
    let mut p = sample();
    p["voiceId"] = json!("a/b ?#");
    p["extensions"] = json!([ext("custom_voice", json!(true))]);
    assert_eq!(
        synthesize(&p).unwrap().path,
        "/api/v3/text-to-speech/a%2Fb%20%3F%23/streaming"
    );
    p["voiceId"] = json!("..");
    assert!(synthesize(&p).is_err())
}
#[test]
fn format_and_speech_controls() {
    let mut p = sample();
    p["outputPreference"] = json!({"mime":"audio/ogg","sampleRateHz":24000});
    assert!(synthesize(&p).is_err());
    p["outputPreference"] = json!({"mime":"audio/mpeg","sampleRateHz":8000});
    p["extensions"] = json!([ext("bit_rate", json!(160000))]);
    assert!(synthesize(&p).is_err());
    p["outputPreference"] = json!({"mime":"audio/ogg","sampleRateHz":48000});
    p["extensions"] = json!([
        ext("bit_rate", json!(160000)),
        ext("volume", json!(1.3)),
        ext("silence_duration", json!(30000)),
        ext("instructions", json!(["生动", "缓慢"]))
    ]);
    p["pitchSemitones"] = json!(-12);
    p["contentAttribution"] = json!({"enabled":true,"productionId":"A"});
    let body = synthesize(&p).unwrap().body;
    assert_eq!(body["output_format"]["bit_rate"], 160000);
    assert_eq!(body["voice_settings"]["volume"], 1.3);
    assert_eq!(body["voice_settings"]["pitch"], -12);
    assert_eq!(body["voice_settings"]["instructions"][1], "缓慢");
    assert_eq!(body["watermark"]["aigc_metadata"]["produce_id"], "A");
    p["language"] = json!("af");
    p["outputs"] = json!(["subtitle_srt"]);
    assert!(synthesize(&p).is_err())
}
#[test]
fn clone_design_status() {
    let mut p = json!({"displayName":"StudioVoice01","language":"af"});
    let create = |v: &Value| voice(v, false, Some(("audio/wav", "AA==".to_string())));
    assert!(create(&p).is_err());
    p["prompt"] = json!("转写");
    p["prosodyBoost"] = json!(true);
    assert!(create(&p).is_err());
    p["language"] = json!("zh-CN-x-shanghai");
    assert!(create(&p).is_err());
    p["prosodyBoost"] = json!(false);
    p["disableVolumeNormalization"] = json!(true);
    let data = create(&p).unwrap().1;
    assert_eq!(data["language_code"], "zh");
    assert_eq!(data["extra_params"]["disable_volume_normalization"], true);
    let design = json!({"design":{"voiceId":"S_abc","previewText":"例子"},"description":"声音描述","language":"en"});
    let req = voice(&design, false, Some(("image/png", "AA==".to_string()))).unwrap();
    assert_eq!(req.1["prompt"]["image_prompt"]["image_bytes"], "AA==");
    assert_eq!(req.1["language"], 1);
    for status in [2, 4] {
        let design_ok = json!({"speaker_id":"S_abc","status":status});
        assert_eq!(
            asset(&design_ok, &design, false).unwrap().0["voiceUri"],
            "seed-tts://prepaid/S_abc"
        );
    }
    let id = json!({"voiceId":"StudioVoice01"});
    let resp = json!({"speaker_id":"StudioVoice01","status":4,"speaker_status":[{"model_type":5}]});
    assert_eq!(
        asset(&resp, &id, true).unwrap().0["voiceUri"],
        "seed-tts://active/StudioVoice01"
    );
    assert!(asset(
        &json!({"speaker_id":"StudioVoice01","status":4,"speaker_status":[{"model_type":1}]}),
        &id,
        true
    )
    .is_err());
}

#[test]
fn tag_locations_preserve_input() {
    let mut p = sample();
    for s in [
        "[注释]和[optional]或[0]",
        "[bored](https://example.com)",
        "[happy][happy]内容",
        "\\[bored]",
    ] {
        p["text"] = json!(s);
        assert_eq!(synthesize(&p).unwrap().body["text"], s);
    }
    for (s, pos) in [("秘密\n[bored]", 4), ("🙂[happy][bored]", 9)] {
        p["text"] = json!(s);
        let msg = synthesize(&p).err().unwrap().1;
        assert!(msg.contains(&format!("第 {pos} 个字符")), "{msg}");
        assert!(!msg.contains("秘密"));
    }
}
