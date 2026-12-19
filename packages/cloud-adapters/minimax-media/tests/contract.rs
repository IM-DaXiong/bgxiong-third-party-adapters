use std::collections::BTreeMap;

use bgx_adapter_v2_sdk::{host::HostError, Adapter, Host, HostPortCallV2, Invocation};
use bgx_minimax_media::MiniMax;
use serde_json::{json, Value};

#[derive(Default)]
struct Fixture {
    media: BTreeMap<String, (String, Vec<u8>)>,
    requests: Vec<Value>,
}

impl Fixture {
    fn store(&mut self, id: &str, kind: &str, bytes: &[u8]) {
        self.media.insert(id.into(), (kind.into(), bytes.into()));
    }
}

impl Host for Fixture {
    fn call(&mut self, call: HostPortCallV2) -> Result<Value, HostError> {
        let call = serde_json::to_value(call).unwrap();
        let args = &call["args"];
        let handle = || args["handle"].as_str().unwrap();
        let result = match call["method"].as_str().unwrap() {
            "host-media.create" => {
                self.store("request", "file", &[]);
                json!("request")
            }
            "host-media.write" => {
                self.media
                    .get_mut(handle())
                    .unwrap()
                    .1
                    .extend(serde_json::from_value::<Vec<u8>>(args["bytes"].clone()).unwrap());
                Value::Null
            }
            "host-media.finish" => Value::Null,
            "host-media.info" => {
                let (kind, bytes) = &self.media[handle()];
                json!({"kind":kind,"id":handle(),"byteLength":bytes.len().to_string(),
                    "mime":if kind=="video" {"video/mp4"} else {"application/octet-stream"},"fileName":handle()})
            }
            "host-media.read" => {
                let offset = args["offset"].as_str().unwrap().parse::<usize>().unwrap();
                let bytes = &self.media[handle()].1;
                let end = (offset + args["maxBytes"].as_u64().unwrap() as usize).min(bytes.len());
                json!(&bytes[offset..end])
            }
            "host-http.execute" => {
                self.requests.push(args.clone());
                let plan = &args["plan"];
                assert_eq!(args["credential"], "mock-key");
                assert_eq!(plan["method"], "POST");
                self.store("accepted", "file", br#"{"task_id":"h3-123"}"#);
                json!({"status":200,"payload":{"handle":"accepted"}})
            }
            other => panic!("unexpected host port: {other}"),
        };
        Ok(result)
    }
}

fn invoke(fixture: &mut Fixture, operation: &str, payload: Value) -> Value {
    let request: Invocation = serde_json::from_value(json!({"protocolVersion":2,"operation":operation,
        "bindingId":"fixture","profileId":"fixture","capabilitySlot":"video","requestId":"fixture","budgetMs":5000,
        "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":payload.to_string()})).unwrap();
    let response = serde_json::to_value(MiniMax::invoke(request, fixture)).unwrap();
    response["dataJson"]
        .as_str()
        .map_or(response.clone(), |value| {
            serde_json::from_str(value).unwrap()
        })
}

fn selection(key: &str) -> Value {
    json!({"modelId":"MiniMax-H3","capabilityKey":"video.generate","operationId":format!("local.bgx.minimax-media/h3-{key}"),"operationVersion":1})
}
fn probe(f: &mut Fixture, key: &str, input: &Value) -> Value {
    invoke(
        f,
        "probe",
        json!({"kind":"operation_input_preflight","environment":{"ready":true},
        "selection":selection(key),"input":input}),
    )
}
fn request(f: &mut Fixture, key: &str, input: &Value) -> Value {
    let receipt = probe(f, key, input);
    assert_eq!(receipt["status"], "ready", "{receipt}");
    let mut submit = selection(key);
    submit["input"] = input.clone();
    submit["configuration"] =
        json!({"endpointBaseUrl":"https://mock.invalid","credentialRef":"mock-key"});
    submit["media"] = Value::Array(
        f.media
            .iter()
            .map(|(k, (kind, _))| json!({"id":k,"handle":k,"kind":kind}))
            .collect(),
    );
    submit["preparation"] = json!({"material":receipt["material"]});
    submit
}

#[test]
fn declared_operations_route_the_frozen_media_to_only_their_own_endpoint() {
    let mut f = Fixture::default();
    let capabilities = invoke(&mut f, "capabilities", json!({}));
    let ops: Vec<_> = capabilities["capabilityContracts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["capabilityKey"] == "video.generate")
        .collect();
    assert_eq!(ops.len(), 6);
    f.store("i", "image", b"\xff\xd8\xff");
    f.store("j", "image", b"\x89PNG\r\n\x1a\n");
    f.store("v", "video", b"\0\0\0\x18ftypisom");
    f.store("a", "audio", b"RIFF\0\0\0\0WAVE");
    for (key, mode, fields, roles) in [
        ("text", "text_to_video", json!({}), vec![]),
        (
            "first",
            "image_to_video",
            json!({"firstFrame":["i"]}),
            vec!["first_frame"],
        ),
        (
            "last",
            "last_frame_only",
            json!({"lastFrame":["j"]}),
            vec!["last_frame"],
        ),
        (
            "frames",
            "first_last_frame",
            json!({"firstFrame":["i"],"lastFrame":["j"]}),
            vec!["first_frame", "last_frame"],
        ),
        (
            "reference",
            "reference_to_video",
            json!({"referenceImages":["j","i"],"referenceVideos":["v"],"referenceAudios":["a"]}),
            vec![
                "reference_image",
                "reference_image",
                "reference_video",
                "reference_audio",
            ],
        ),
        (
            "regenerate",
            "video_edit",
            json!({"baseVideo":["v"],"referenceImages":["i"],"referenceAudios":["a"]}),
            vec!["reference_image", "reference_audio", "base_video"],
        ),
    ] {
        let op = &ops
            .iter()
            .find(|o| o["operations"][0]["id"] == selection(key)["operationId"])
            .unwrap()["operations"][0];
        assert_eq!(op["inputProfile"], "operation-input-v1");
        assert_eq!(op["outputSlots"][0]["maxCount"], 1);
        if fields.get("referenceAudios").is_some() {
            assert!(op["mediaSlots"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["mediaKind"] == "audio" && s["role"] == "voice_timbre"));
        }
        let mut input = fields;
        input["prompt"] = json!("spoken line\nsecond line");
        input["resolution"] = json!("2K");
        input["inputMode"] = json!(mode);
        if key != "regenerate" {
            input["durationSeconds"] = json!(5);
            input["aspectRatio"] = json!(if key == "text" { "16:9" } else { "adaptive" });
        }
        let submit = request(&mut f, key, &input);
        let accepted = invoke(&mut f, "submit", submit);
        assert_eq!(accepted["vendorTaskId"], "h3-123", "{accepted}");
        let path = if key == "regenerate" {
            "video_regeneration"
        } else {
            "video_generation"
        };
        assert_eq!(
            f.requests.last().unwrap()["plan"]["url"],
            format!("https://mock.invalid/v2/{path}")
        );
        let body: Value = serde_json::from_slice(&f.media["request"].1).unwrap();
        assert_eq!(body["content"][0]["text"], input["prompt"]);
        assert_eq!(body["resolution"], "2K");
        assert_eq!(body.get("duration").is_none(), key == "regenerate");
        assert_eq!(body.get("ratio").is_none(), key == "regenerate");
        let parts = body["content"].as_array().unwrap();
        assert_eq!(parts.len(), roles.len() + 1);
        for (part, role) in parts.iter().skip(1).zip(roles) {
            assert_eq!(part["role"], role);
            assert!(part.get("mediaId").is_none());
            let url = part[part["type"].as_str().unwrap()]["url"]
                .as_str()
                .unwrap();
            assert!(url.starts_with("data:"));
            if role == "reference_audio" {
                assert_eq!(url, "data:audio/wav;base64,UklGRgAAAABXQVZF");
            }
        }
        if key == "reference" {
            assert!(body["content"][1]["image_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;"));
        }
    }
}

#[test]
fn invalid_reference_does_not_send_a_paid_request() {
    let mut f = Fixture::default();
    for input in [
        json!({"inputMode":"reference_to_video","referenceAudios":["a"]}),
        json!({"inputMode":"reference_to_video","referenceImages":["i"],"firstFrame":["i"]}),
        json!({"inputMode":"reference_to_video","referenceImages":["i"],"referenceAudios":["a","b","c","d"]}),
    ] {
        let mut input = input;
        input["prompt"] = json!("test");
        assert_eq!(probe(&mut f, "reference", &input)["status"], "rejected");
    }
    assert_eq!(
        probe(
            &mut f,
            "regenerate",
            &json!({"inputMode":"video_edit","prompt":"x","resolution":"2K"})
        )["status"],
        "rejected"
    );
    let input = json!({"inputMode":"reference_to_video","prompt":"test","referenceImages":["i"],"referenceAudios":["a"],"resolution":"768P","durationSeconds":5,"aspectRatio":"adaptive"});
    let mut submit = request(&mut f, "reference", &input);
    assert_eq!(
        invoke(&mut f, "submit", submit.clone())["error"]["code"],
        "INVALID_INPUT"
    );
    submit["input"]["referenceAudios"] = json!([]);
    assert_eq!(
        invoke(&mut f, "submit", submit)["error"]["code"],
        "INVALID_INPUT"
    );
    assert!(f.requests.is_empty());
}
