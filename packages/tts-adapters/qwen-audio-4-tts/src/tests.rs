use crate::{map::*, PLUGIN};
use serde_json::{json, Value};
fn sample() -> Value {
    json!({"schemaVersion":1,"text":"你好"})
}
fn ext(key: &str, value: Value) -> Value {
    json!({"namespace":PLUGIN,"key":key,"value":value})
}
#[test]
fn workspace() {
    let uri = "https://ws-123.cn-beijing.maas.aliyuncs.com";
    for endpoint in [uri.to_string(), format!("{uri}/")] {
        assert_eq!(
            origin(&json!({"configuration":{"endpointBaseUrl":endpoint}})).unwrap(),
            uri
        );
    }
    for bad in [
        "https://ws.ap-southeast-1.maas.aliyuncs.com",
        "https://token-plan.cn-beijing.maas.aliyuncs.com",
        "http://ws.cn-beijing.maas.aliyuncs.com",
        "https://ws.cn-beijing.maas.aliyuncs.com/x",
        "https://a.b.cn-beijing.maas.aliyuncs.com",
        "https://ws.au.maas.aliyuncs.com",
        "https://a@ws.cn-beijing.maas.aliyuncs.com",
    ] {
        assert!(origin(&json!({"configuration":{"endpointBaseUrl":bad}})).is_err());
    }
}
#[test]
fn timing_format() {
    let mut p = sample();
    assert!(!synthesize(&p).unwrap().stream);
    for d in [-1., 0., 0.5, 60., 60.1] {
        p["extensions"] = json!([ext("duration", json!(d))]);
        let r = synthesize(&p);
        if d == 0. {
            assert!(r.unwrap().body["input"].get("duration").is_none())
        } else if d > 0. && d <= 60. {
            assert_eq!(r.unwrap().body["input"]["duration"], d)
        } else {
            assert!(r.is_err())
        }
    }
    p["extensions"] = json!([ext("bit_rate", json!(510))]);
    assert!(synthesize(&p).is_err());
    p["outputPreference"] = json!({"mime":"audio/opus","sampleRateHz":44100});
    assert!(synthesize(&p).is_err());
    p["outputPreference"]["sampleRateHz"] = json!(24000);
    assert_eq!(synthesize(&p).unwrap().body["input"]["bit_rate"], 510);
    p["extensions"][0]["value"] = json!(511);
    assert!(synthesize(&p).is_err());
    p["extensions"] = json!([]);
    p["outputPreference"]["mime"] = json!("audio/pcm");
    p["watermark"] = json!(true);
    assert!(synthesize(&p).is_err());
}
#[test]
fn text_and_markers() {
    let mut p = sample();
    p["instruction"] = json!("你".repeat(51));
    assert!(synthesize(&p).is_err());
    p["instruction"] = json!("你".repeat(50));
    p["extensions"] = json!([
        ext("enable_ssml", json!(true)),
        ext("stream", json!(true)),
        ext("pitch", json!(1.01)),
        ext("enable_markdown_filter", json!(true)),
        ext("hot_fix", json!({"replace":[{"一":"壹"}]}))
    ]);
    p["text"] = json!("<speak>一</speak>");
    p["seed"] = json!("65535");
    let plan = synthesize(&p).unwrap();
    assert!(plan.stream);
    let input = &plan.body["input"];
    assert_eq!(input["text"], p["text"]);
    assert_eq!(input["enable_ssml"], true);
    assert_eq!(input["hot_fix"]["replace"][0]["一"], "壹");
    assert_eq!(input["pitch"], 1.01);
    assert_eq!(input["enable_markdown_filter"], true);
    assert_eq!(input["seed"], 65535);
    p["seed"] = json!("65536");
    assert!(synthesize(&p).is_err());
}
#[test]
fn voice_controls() {
    let mut p = sample();
    let id = "qwen-audio-4-tts-vc-123";
    p["extensions"] = json!([ext("speech_mode", json!("similarity"))]);
    assert!(synthesize(&p).is_err());
    p["voiceId"] = json!(id);
    assert!(synthesize(&p).is_err());
    p["extensions"] = json!([
        ext("speech_mode", json!("similarity")),
        ext("speaker_timbre", json!(id)),
        ext("speaker_prosody", json!(id)),
        ext("custom_voice", json!(true))
    ]);
    assert_eq!(
        synthesize(&p).unwrap().body["input"]["speech_mode"],
        "similarity"
    );
    p["extensions"][2]["value"] = json!("longanhuan_v4");
    assert!(synthesize(&p).is_err());
    let make = |prefix: &str| {
        voice(
            &json!({"displayName":prefix}),
            false,
            Some(("audio/mpeg", "AA==".to_string())),
        )
    };
    for bad in ["", "12345678901", "用户", "ab_cd"] {
        assert!(make(bad).is_err())
    }
    let req = make("Voice12345").unwrap().1;
    assert_eq!(req["input"]["prefix"], "Voice12345");
    assert_eq!(req["input"]["audio"], "data:audio/mpeg;base64,AA==");
    let get = json!({"voiceId":id});
    assert_eq!(
        voice(&get, true, None).unwrap().1["input"]["action"],
        "query_voice"
    );
    let resp = json!({"output":{"status":"OK","target_model":"qwen-audio-4-tts"}});
    assert_eq!(
        asset(&resp, &get, true).unwrap().0["voiceUri"],
        format!("qwen-tts://active/{id}")
    );
    assert!(asset(
        &json!({"output":{"status":"OK","target_model":"other"}}),
        &get,
        true
    )
    .is_err());
}

#[test]
fn language_codes() {
    let mut p = sample();
    assert!(synthesize(&p).unwrap().body["input"].get("language_hints").is_none());
    for code in ["zh", "en", "zh-sh", "zh-yue", "zh-cmn-tw", "en-gb", "ja", "crs"] {
        p["language"] = json!(code);
        assert_eq!(
            synthesize(&p).unwrap().body["input"]["language_hints"],
            json!([code])
        );
    }
    for bad in ["auto", "zh-CN", "上海话", "xx", "ZH"] {
        p["language"] = json!(bad);
        match synthesize(&p) {
            Err(err) => {
                assert_eq!(err.0, "INVALID_INPUT");
                assert!(err.1.contains("语言"));
            }
            Ok(_) => panic!("invalid language accepted: {bad}"),
        }
    }
    let bundle: Value = serde_json::from_str(include_str!("../tts-bundle.json")).unwrap();
    let declared: Vec<&str> = bundle["models"][0]["speech"]["languages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(declared, crate::map::LANGUAGES.to_vec());
    assert_eq!(declared.len(), 178);
    assert!(bundle["models"][0]["speech"]["references"]["durationMs"]
        .get("min")
        .is_none());
}
