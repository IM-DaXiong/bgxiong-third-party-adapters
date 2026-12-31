use crate::{guest::Speech, map, CREDENTIAL, MODEL, PLUGIN, PRESETS, SEED};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use bgx_adapter_v2_sdk::{host::HostError, Adapter, Host, HostPortCallV2, Invocation};
use serde_json::{json, Value};
const WORKSPACE: &str = "https://work-1.cn-beijing.maas.aliyuncs.com";
fn sample() -> Value {
    let voice = if SEED {
        "multi_female_tuanzi_v3_uranus_bigtts"
    } else {
        "longanhuan_v4"
    };
    json!({"schemaVersion":1,"voiceId":voice,"text":"你好"})
}
fn ext(key: &str, value: Value) -> Value {
    json!({"namespace":PLUGIN,"key":key,"value":value})
}
fn fixture(input: Value) -> Value {
    json!({"operationId":"std/speech.synthesize","configuration":{"endpointBaseUrl":if SEED{"https://voice.cn-beijing.volces.com"}else{WORKSPACE}},"input":input})
}

#[test]
fn defaults_and_speed() {
    let mut input = sample();
    for (key, expected) in [("duration_ratio", 0.5), ("speed_ratio", 2.)] {
        input["rate"] = json!({"unit":key,"value":2});
        let plan = map::synthesize(&input).unwrap();
        assert_eq!(plan.rate, 24000);
        if SEED {
            assert_eq!(plan.body["model_id"], MODEL);
            assert_eq!(plan.body["voice_settings"]["speed"], expected);
            assert_eq!(plan.body["output_format"]["format"], "mp3");
        } else {
            assert_eq!(plan.body["model"], MODEL);
            assert_eq!(plan.body["input"]["rate"], expected);
            assert_eq!(plan.body["input"]["format"], "wav");
            assert_eq!(plan.body["input"]["voice"], "longanhuan_v4");
        }
    }
    input["rate"]["value"] = json!(2.01);
    assert!(map::synthesize(&input).is_err());
}
#[test]
fn fail_closed() {
    let mut inp = sample();
    for e in [
        json!([ext("volume", json!(1)), ext("volume", json!(1))]),
        json!([ext("wrong", json!(true))]),
        json!([{"key":"volume","namespace":"other","value":1}]),
        json!([ext("custom_voice", json!(true))]),
    ] {
        inp["extensions"] = e;
        assert!(map::synthesize(&inp).is_err());
    }
    inp = sample();
    inp["voiceId"] = json!("unrecognized");
    assert!(map::synthesize(&inp).is_err());
    inp = sample();
    inp["loudness"] = json!(0);
    assert!(map::synthesize(&inp).is_err());
    inp = sample();
    inp["text"] = json!(" ");
    assert!(map::synthesize(&inp).is_err());
}
#[test]
fn snapshots() {
    let voices: Value = serde_json::from_str(PRESETS).unwrap();
    let rows = voices.as_array().unwrap();
    assert_eq!(rows.len(), if SEED { 543 } else { 33 });
    for (i, v) in rows.iter().enumerate() {
        assert!(rows[..i].iter().all(|r| v["id"] != r["id"]))
    }
}
struct Mock {
    replies: Vec<Value>,
    stored: Vec<Vec<u8>>,
    kinds: Vec<Value>,
    plans: Vec<Value>,
    status: u16,
    sample: Vec<u8>,
}
impl Mock {
    fn new(body: Value) -> Self {
        Self {
            replies: vec![body],
            stored: vec![],
            kinds: vec![],
            plans: vec![],
            status: 200,
            sample: vec![],
        }
    }
    fn invoke(&mut self, payload: Value) -> Value {
        let r:Invocation=serde_json::from_value(json!({"protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"demo","capabilitySlot":"speech","requestId":"69ff0d32-48ad-4838-8614-5fe641d77660","budgetMs":10000,"negotiatedVersion":2,"enabledFeatures":[],"payloadJson":payload.to_string()})).unwrap();
        let value = serde_json::to_value(Speech::invoke(r, self)).unwrap();
        if value["error"].is_object() {
            return value;
        }
        serde_json::from_str(value["dataJson"].as_str().unwrap()).unwrap()
    }
}
impl Host for Mock {
    fn call(&mut self, req: HostPortCallV2) -> Result<Value, HostError> {
        let call = serde_json::to_value(req).unwrap();
        let a = &call["args"];
        Ok(match call["method"].as_str().unwrap() {
            "host-http.execute" => {
                let i = self.plans.len();
                self.plans.push(a.clone());
                json!({"status":self.status,"payload":{"handle":format!("reply{i}")}})
            }
            "host-media.create" => {
                let id = self.stored.len();
                self.stored.push(vec![]);
                self.kinds.push(a.clone());
                json!(id.to_string())
            }
            "host-media.info" => {
                let handle = a["handle"].as_str().unwrap();
                if handle == "sample" {
                    json!({"byteLength":self.sample.len().to_string()})
                } else if let Some(i) = handle.strip_prefix("reply") {
                    let content = self.replies[i.parse::<usize>().unwrap()].as_str().unwrap();
                    json!({"byteLength":content.len().to_string()})
                } else {
                    let i = handle.parse::<usize>().unwrap();
                    json!({"id":handle,"kind":self.kinds[i]["kind"],"fileName":format!("{i}.bin"),"mime":self.kinds[i]["mimeHint"],"byteLength":self.stored[i].len().to_string()})
                }
            }
            "host-media.finish" => Value::Null,
            _ => panic!("unexpected call"),
        })
    }
    fn read_media(&mut self, id: &str, offset: u64, max: u32) -> Result<Vec<u8>, HostError> {
        let b = if id == "sample" {
            &self.sample[..]
        } else {
            self.replies[id[5..].parse::<usize>().unwrap()]
                .as_str()
                .unwrap()
                .as_bytes()
        };
        let i = offset as usize;
        Ok(b[i..(i + max as usize).min(b.len())].to_vec())
    }
    fn write_media(&mut self, id: &str, b: &[u8]) -> Result<(), HostError> {
        self.stored[id.parse::<usize>().unwrap()].extend_from_slice(b);
        Ok(())
    }
}
#[test]
fn actual_guest_streams_and_saves() {
    let seed="{\"event\":\"ready\"}\n{\"event\":\"audio\",\"audio\":\"SUQzYWJj\"}\n{\"event\":\"alignment\",\"words\":[{\"word\":\"好\",\"startTime\":0.02,\"endTime\":0.52}]}\n{\"event\":\"final\",\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}";
    let qwen="data:{\"output\":{\"type\":\"sentence-synthesis\",\"audio\":{\"data\":\"SUQzYWJj\"}}}\n\ndata:{\"output\":{\"type\":\"sentence-end\",\"sentence\":{\"words\":[{\"text\":\"好\",\"begin_time\":20,\"end_time\":520}]}},\"usage\":{\"characters\":2}}\n\ndata:{\"output\":{\"finish_reason\":\"stop\"},\"usage\":{\"characters\":4}}";
    let mut m = Mock::new(if SEED { json!(seed) } else { json!(qwen) });
    let mut inp = sample();
    inp["outputs"] = json!(["subtitle_jsonl", "subtitle_srt"]);
    inp["outputPreference"] = json!({"mime":"audio/mpeg"});
    let r = m.invoke(fixture(inp));
    assert_eq!(r["kind"], "completed", "{r}");
    assert_eq!(r["outputs"].as_array().unwrap().len(), 3);
    assert_eq!(m.stored[1], b"ID3abc");
    assert!(String::from_utf8_lossy(&m.stored[3]).contains("00:00:00,520"));
    assert_eq!(m.plans.len(), 1);
    assert_eq!(m.plans[0]["credential"], CREDENTIAL);
    if SEED {
        assert!(r["usage"].is_null());
        assert_eq!(m.plans[0]["plan"]["headers"][1]["name"], "X-Request-Id")
    } else {
        assert_eq!(r["usage"]["measurements"][0]["amount"], "4");
        assert_eq!(m.plans[0]["plan"]["headers"][1]["name"], "X-DashScope-SSE")
    }
}
#[test]
fn no_retry() {
    for status in [400, 401, 402, 403, 404, 429, 500, 502] {
        let mut m = Mock::new(Value::Null);
        m.status = status;
        let r = m.invoke(fixture(sample()));
        assert_eq!(m.plans.len(), 1);
        assert_eq!(r["error"]["retryable"], false);
    }
}
#[test]
fn enrollment_limit() {
    let mut m = Mock::new(json!(if SEED {
        r#"{"code":0,"speaker_id":"StudioVoice01","status":2,"speaker_status":[{"model_type":5}]}"#
    } else {
        r#"{"output":{"voice_id":"qwen-audio-4-tts-voice-0123"}}"#
    }));
    let mut payload = fixture(
        json!({"schemaVersion":1,"sampleAudio":{"mediaId":"voice-sample"},"displayName":if SEED{"StudioVoice01"}else{"voice"}}),
    );
    payload["operationId"] = json!("std/speech.voice.enroll");
    payload["media"] =
        json!([{"id":"voice-sample","kind":"audio","mime":"audio/wav","handle":"sample"}]);
    m.sample = vec![0; 10 * 1024 * 1024 + 1];
    let err = m.invoke(payload.clone());
    assert!(err["error"].is_object());
    assert!(m.plans.is_empty());
    m.sample.pop();
    let result = m.invoke(payload);
    assert_eq!(result["kind"], "completed", "{result}");
    assert_eq!(m.stored.len(), 1);
    assert!(m.stored[0].len() > 13_000_000);
    let sent: Value = serde_json::from_slice(&m.stored[0]).unwrap();
    if SEED {
        assert_eq!(sent["speaker_id"], "custom_speaker_id");
        assert_eq!(
            result["data"]["asset"]["voiceUri"],
            "seed-tts://trained/StudioVoice01"
        );
    } else {
        assert_eq!(sent["input"]["target_model"], MODEL);
        assert!(sent["input"]["audio"]
            .as_str()
            .unwrap()
            .starts_with("data:audio/wav;base64,"));
        assert_eq!(result["data"]["asset"]["status"], "processing");
    }
}
#[test]
fn no_auth_on_download() {
    if SEED {
        let mut m = Mock::new(json!(
            r#"{"code":0,"status":2,"speaker_id":"S_abc","demo_audio":"https://cdn.example.org/example.mp3"}"#
        ));
        m.replies.push(json!("ID3abc"));
        let mut payload = fixture(
            json!({"schemaVersion":1,"design":{"voiceId":"S_abc","previewText":"试听"},"description":"声音描述","language":"en"}),
        );
        payload["operationId"] = json!("std/speech.voice.enroll");
        let r = m.invoke(payload);
        assert_eq!(r["kind"], "completed", "{r}");
        assert_eq!(m.plans.len(), 2);
        assert_eq!(m.plans[1]["credential"], Value::Null);
        return;
    }
    let mut m = Mock::new(json!(
        r#"{"output":{"finish_reason":"stop","audio":{"url":"https://abc.oss-cn-beijing.aliyuncs.com/result.mp3"}},"usage":{"characters":0}}"#
    ));
    m.replies.push(json!("ID3abc"));
    let mut inp = sample();
    inp["outputPreference"] = json!({"mime":"audio/mpeg"});
    let r = m.invoke(fixture(inp));
    assert_eq!(r["kind"], "completed");
    assert_eq!(m.plans.len(), 2);
    assert_eq!(m.plans[1]["credential"], Value::Null);
    assert_eq!(m.plans[1]["plan"]["generatedHeaders"], json!([]));
    assert_eq!(m.plans[1]["plan"]["headers"], json!([]));
    assert_eq!(r["usage"]["measurements"][0]["amount"], "0");
}

#[test]
fn long_stream_over_32_mib() {
    let mut stream = crate::events::Events::new(!SEED);
    let b64 = "A".repeat(64 * 1024);
    let (chunk, end) = if SEED {
        stream.feed(b"{\"event\":\"ready\"}\n").unwrap();
        (
            format!("{{\"event\":\"audio\",\"audio\":\"{b64}\"}}\n"),
            "{\"event\":\"final\",\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}",
        )
    } else {
        (format!("data:{{\"output\":{{\"type\":\"sentence-synthesis\",\"audio\":{{\"data\":\"{b64}\"}}}}}}\n\n"),"data:{\"output\":{\"finish_reason\":\"stop\"}}")
    };
    for _ in 0..720 {
        stream.feed(chunk.as_bytes()).unwrap()
    }
    stream.feed(end.as_bytes()).unwrap();
    assert_eq!(stream.finish().unwrap().data.len(), 720 * 48 * 1024);
}

#[test]
fn pcm_returns_raw_and_playable() {
    let mut inp = sample();
    inp["outputPreference"] = json!({"mime":"audio/pcm","sampleRateHz":24000});
    if !SEED {
        inp["extensions"] = json!([ext("stream", json!(true))])
    }
    let content = if SEED {
        "{\"event\":\"ready\"}\n{\"event\":\"audio\",\"audio\":\"AAECBA==\"}\n{\"event\":\"final\",\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}"
    } else {
        "data:{\"output\":{\"type\":\"sentence-synthesis\",\"audio\":{\"data\":\"AAECBA==\"}}}\n\ndata:{\"output\":{\"finish_reason\":\"stop\"}}"
    };
    let mut m = Mock::new(json!(content));
    let r = m.invoke(fixture(inp));
    assert_eq!(r["kind"], "completed", "{r}");
    assert_eq!(m.stored[2], [0, 1, 2, 4]);
    assert_eq!(&m.stored[1][44..], &m.stored[2]);
    assert_eq!(&m.stored[1][24..28], &24000u32.to_le_bytes());
    assert_eq!(r["outputs"][1]["role"], "raw_audio");
    if SEED {
        let mut data = m.stored[1][..44].to_vec();
        data.resize(480000 + 44, 0);
        data[4..8].copy_from_slice(&480036u32.to_le_bytes());
        data[40..44].copy_from_slice(&480000u32.to_le_bytes());
        let media_id = "voice-sample-pcm24k-s16le";
        let mut payload = fixture(
            json!({"schemaVersion":1,"sampleAudio":{"mediaId":media_id},"displayName":"StudioVoice01"}),
        );
        payload["operationId"] = json!("std/speech.voice.enroll");
        payload["media"] =
            json!([{"id":media_id,"kind":"audio","mime":"audio/x-wav","handle":"sample"}]);
        let mut m = Mock::new(json!(
            r#"{"code":0,"speaker_id":"StudioVoice01","status":2,"speaker_status":[{"model_type":5}]}"#
        ));
        m.sample = data.clone();
        m.sample[24] = 0;
        assert!(m.invoke(payload.clone())["error"].is_object());
        assert!(m.plans.is_empty());
        m.sample = data;
        let result = m.invoke(payload);
        assert_eq!(result["kind"], "completed", "{result}");
        let sent: Value = serde_json::from_slice(&m.stored[0]).unwrap();
        assert_eq!(sent["audio"]["format"], "pcm");
        assert_eq!(sent["audio"]["data"].as_str().unwrap().len(), 640000);
    }
}

#[test]
fn only_exact_oss_results_upgrade_without_credential() {
    let make = |url: &str| {
        Mock::new(json!(
            json!({"output":{"finish_reason":"stop","audio":{"url":url}}}).to_string()
        ))
    };
    let mut inp = sample();
    inp["outputPreference"] = json!({"mime":"audio/mpeg"});
    let attempt = |url: &str| {
        let mut m = make(url);
        m.replies.push(json!("ID3abc"));
        let r = m.invoke(fixture(inp.clone()));
        (m, r)
    };
    for scheme in ["http", "https"] {
        let path = "abc-3.oss-cn-beijing.aliyuncs.com/a.wav?x=a%2Fb&y=2";
        let (m, r) = attempt(&format!("{scheme}://{path}"));
        if SEED {
            assert_eq!(m.plans.len(), 1);
            continue;
        }
        assert_eq!(r["kind"], "completed", "{r}");
        assert_eq!(m.plans.len(), 2);
        assert_eq!(m.plans[1]["plan"]["method"], "GET");
        assert_eq!(m.plans[1]["plan"]["url"], format!("https://{path}"));
        assert_eq!(m.plans[1]["credential"], Value::Null);
        assert_eq!(m.plans[1]["plan"]["generatedHeaders"], json!([]));
        assert_eq!(m.plans[1]["plan"]["headers"], json!([]));
    }
    for scheme in ["http", "https"] {
        let (m, r) = attempt(&format!("{scheme}://abc.oss-ap-southeast-1.aliyuncs.com/f"));
        assert!(r["error"].is_object());
        assert_eq!(m.plans.len(), 1);
    }
    for domain in [
        "abc.oss-cn-beijing.aliyuncs.com.evil.test",
        "abc.oss-cn-beijing.aliyuncs.com:80",
        "abc.oss-cn-hangzhou.aliyuncs.com",
        "foo@abc.oss-cn-beijing.aliyuncs.com",
        "-abc.oss-cn-beijing.aliyuncs.com",
        "x.oss-cn-beijing.aliyuncs.com",
        "abc.foo.oss-cn-beijing.aliyuncs.com",
    ] {
        let (m, r) = attempt(&format!("http://{domain}/f"));
        assert!(r["error"].is_object());
        assert_eq!(m.plans.len(), 1);
    }
}
