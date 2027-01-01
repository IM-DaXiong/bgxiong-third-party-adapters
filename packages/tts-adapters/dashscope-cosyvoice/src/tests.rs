use super::*;
use alloc::{string::ToString, vec};
use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};

const BEIJING: &str = "https://dashscope.aliyuncs.com";
const MODEL: &str = "qwen-audio-3.0-tts-plus";
const DESIGN: &str = "cosyvoice-v3.5-plus";
const ID: &str = "cosyvoice-v3.5-plus-vd-bgx-563493669c10435d8818c158229e208b";
const ENDPOINT: &str =
    "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/prod/x.mp3?Expires=1&Signature=ab%2Fc";

#[derive(Default)]
struct Mock {
    replies: Vec<(u16, Vec<u8>)>,
    plans: Vec<Value>,
    files: Vec<(Value, Vec<u8>)>,
}

fn payload(model: &str, action: &str, input: Value) -> Value {
    let caps: Value = serde_json::from_str(CAPS).unwrap();
    let op = caps["capabilityContracts"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == action)
        .unwrap();
    json!({"schemaVersion":2,"modelId":model,"capabilityKey":"audio.synthesize",
        "operationId":action,"operationVersion":op["version"],"inputSchemaDigest":op["inputSchema"]["digest"],
        "input":input,"configuration":{"endpointBaseUrl":BEIJING},"media":[],"uploads":[]})
}

fn basic() -> Value {
    payload(
        MODEL,
        "std/speech.synthesize",
        json!({"schemaVersion":1,"mode":"plain",
        "text":" 你好\n朋友。 ","voiceId":" longanlingxin ","instruction":"  低声  "}),
    )
}

impl Mock {
    fn with(reply: Value) -> Self {
        Self {
            replies: vec![(200, serde_json::to_vec(&reply).unwrap())],
            ..Self::default()
        }
    }
    fn invoke(&mut self, payload: Value) -> Value {
        let req: Invocation=serde_json::from_value(json!({"protocolVersion":2,"operation":"submit",
            "profileId":"fixture","bindingId":"demo","capabilitySlot":"speech","requestId":"check-dashscope",
            "budgetMs":10000,"negotiatedVersion":2,"enabledFeatures":[],"payloadJson":payload.to_string()})).unwrap();
        let raw = serde_json::to_value(Speech::invoke(req, self)).unwrap();
        if raw["error"].is_object() {
            return raw;
        }
        serde_json::from_str(raw["dataJson"].as_str().unwrap()).unwrap()
    }
    fn body(&self) -> Value {
        serde_json::from_slice(&self.files[0].1).unwrap()
    }
}

impl Host for Mock {
    fn call(&mut self, req: HostPortCallV2) -> Result<Value, HostError> {
        let call = serde_json::to_value(req).unwrap();
        let args = &call["args"];
        Ok(match call["method"].as_str().unwrap() {
            "host-http.execute" => {
                let i = self.plans.len();
                self.plans.push(args.clone());
                json!({"status":self.replies[i].0,"payload":{"handle":format!("reply{i}")}})
            }
            "host-media.create" => {
                let i = self.files.len();
                self.files.push((args.clone(), vec![]));
                json!(i.to_string())
            }
            "host-media.finish" => Value::Null,
            "host-media.info" => {
                let handle = args["handle"].as_str().unwrap();
                if let Some(id) = handle.strip_prefix("reply") {
                    json!({"byteLength":self.replies[id.parse::<usize>().unwrap()].1.len().to_string()})
                } else {
                    let (fields, bytes) = &self.files[handle.parse::<usize>().unwrap()];
                    json!({"id":handle,"kind":fields["kind"],"mime":fields["mimeHint"],"fileName":"clip.mp3","byteLength":bytes.len().to_string()})
                }
            }
            method => panic!("unexpected host call {method}"),
        })
    }
    fn read_media(&mut self, id: &str, offset: u64, max: u32) -> Result<Vec<u8>, HostError> {
        let bytes = &self.replies[id[5..].parse::<usize>().unwrap()].1;
        let start = offset as usize;
        Ok(bytes[start..(start + max as usize).min(bytes.len())].to_vec())
    }
    fn write_media(&mut self, id: &str, data: &[u8]) -> Result<(), HostError> {
        self.files[id.parse::<usize>().unwrap()]
            .1
            .extend_from_slice(data);
        Ok(())
    }
}

#[test]
fn preserves_original_post_and_inline_preference() {
    let mut mock = Mock::with(
        json!({"output":{"audio":{"data":" SUQzYWJj ","url":ENDPOINT}},
        "request_id":"vendor-1","usage":{"characters":5}}),
    );
    let result = mock.invoke(basic());
    assert_eq!(result["kind"], "completed", "{result}");
    assert_eq!(mock.plans.len(), 1);
    assert_eq!(
        mock.plans[0]["plan"]["url"],
        format!("{BEIJING}/api/v1/services/audio/tts/SpeechSynthesizer")
    );
    assert_eq!(mock.plans[0]["credential"], CREDENTIAL);
    assert_eq!(
        mock.plans[0]["plan"]["generatedHeaders"][0]["kind"],
        "bearer"
    );
    assert_eq!(
        mock.body(),
        json!({"model":"qwen-audio-3.0-tts-plus","input":{
        "text":" 你好\n朋友。 ","voice":"longanlingxin","format":"mp3","sample_rate":24000,"instruction":"低声"}})
    );
    assert_eq!(mock.files[1].1, b"ID3abc");
    assert_eq!(result["outputs"][0]["media"]["mime"], "audio/mpeg");
    assert_eq!(
        result["usage"]["measurements"][0],
        json!({"metric":"characters","unit":"characters","source":"reported","amount":"5"})
    );
    assert_eq!(
        result["data"]["attachments"][0]["payload"]["details"]["vendorRequestId"],
        "vendor-1"
    );
    assert!(!result.to_string().contains("Signature"));
}

#[test]
fn retry_only_returns_to_same_unsigned_get() {
    for data in [
        json!(ENDPOINT),
        json!({"url":ENDPOINT.replacen("https://","http://",1),"data":"unusable!"}),
    ] {
        let mut mock = Mock::with(json!({"output":{"audio":data}}));
        mock.replies
            .extend([(503, vec![]), (200, vec![]), (200, b"ID3audio".to_vec())]);
        let result = mock.invoke(basic());
        assert_eq!(result["kind"], "completed", "{result}");
        assert_eq!(mock.plans.len(), 4);
        for get in &mock.plans[1..] {
            assert_eq!(get["credential"], Value::Null);
            assert_eq!(get["plan"]["url"], ENDPOINT);
            assert_eq!(get["plan"]["method"], "GET");
            assert_eq!(get["plan"]["headers"], json!([]));
            assert_eq!(get["plan"]["generatedHeaders"], json!([]));
        }
    }
}

#[test]
fn error_response_does_not_trigger_a_second_submission() {
    let mut mock = Mock::with(json!({"message":"secret","request_id":"private"}));
    mock.replies[0].0 = 429;
    let err = mock.invoke(basic());
    assert_eq!(err["error"]["code"], "RATE_LIMITED");
    assert_eq!(err["error"]["retryable"], false);
    assert!(!err.to_string().contains("secret"));
    assert_eq!(mock.plans.len(), 1);
    let mut mock = Mock::with(json!({"output":{"audio":ENDPOINT}}));
    mock.replies
        .extend([(500, vec![]), (503, vec![]), (502, vec![])]);
    assert!(mock.invoke(basic())["error"].is_object());
    assert_eq!(mock.plans.len(), 4);
}

#[test]
fn result_and_account_scopes_are_not_interchangeable() {
    for url in [
        BEIJING,
        "https://dashscope-intl.aliyuncs.com",
        "https://ws-1.cn-beijing.maas.aliyuncs.com/",
        "https://a.ap-southeast-1.maas.aliyuncs.com",
    ] {
        assert!(transport::origin(url).is_ok());
    }
    for url in [
        "http://dashscope.aliyuncs.com",
        "https://token-plan.cn-beijing.maas.aliyuncs.com",
        "https://other.aliyuncs.com",
        "https://dashscope.aliyuncs.com.evil.example",
        "https://name@dashscope.aliyuncs.com",
        "https://dashscope.aliyuncs.com:443",
        "https://dashscope.aliyuncs.com/api/v1",
        ENDPOINT,
    ] {
        assert!(transport::origin(url).is_err());
    }
    for url in [
        BEIJING,
        "https://user@aaa.oss-cn-beijing.aliyuncs.com/x",
        "https://aaa.oss-cn-beijing.aliyuncs.com.evil.org/x",
        "https://127.0.0.1/file",
    ] {
        let mut mock = Mock::with(json!({"output":{"audio":url}}));
        assert!(mock.invoke(basic())["error"].is_object());
        assert_eq!(mock.plans.len(), 1);
    }
}

#[test]
fn invalid_selection_or_unsupported_fields_make_no_request() {
    let mut mock = Mock::default();
    for (pointer, value) in [
        ("/modelId", json!("other")),
        ("/operationVersion", json!(1)),
        ("/inputSchemaDigest", json!("other")),
        ("/input/mode", json!("voice_design")),
        ("/input/mode", json!("reference_clone")),
        ("/input/voiceId", json!(" ")),
        ("/input/voiceId", json!(ID)),
        ("/input/text", json!(" ")),
    ] {
        let mut input = basic();
        *input.pointer_mut(pointer).unwrap() = value;
        assert!(mock.invoke(input)["error"].is_object());
    }
    let mut input = basic();
    input["input"]["rate"] = json!({"unit":"duration_ratio","value":1.2});
    assert!(mock.invoke(input)["error"].is_object());
    assert!(mock.plans.is_empty());
    assert!(mock.files.is_empty());
}

#[test]
fn original_voice_compatibility_and_optional_instruction() {
    for id in [ID, &ID.replace("-vd-", "-vc-")] {
        let input = json!({"schemaVersion":1,"text":"内容","voiceId":id,"instruction":" "});
        assert!(synthesize_body("cosyvoice-v2", &input).is_err());
        assert!(synthesize_body(MODEL, &input).is_err());
        assert_eq!(
            synthesize_body(DESIGN, &input).unwrap()["input"],
            json!({"text":"内容","voice":id,"format":"mp3","sample_rate":24000})
        );
    }
}

#[test]
fn exact_system_catalog_all_models_and_two_pages_without_network() {
    let mut mock = Mock::default();
    for (model, n, first) in [
        (MODEL, 2, "longanlingxin"),
        ("qwen-audio-3.0-tts-flash", 4, "longanhuan_v3.6"),
        ("cosyvoice-v2", 105, "longyingxiao"),
        ("cosyvoice-v3-flash", 87, "longanyang"),
        ("cosyvoice-v3-plus", 2, "longanyang"),
        (DESIGN, 0, ""),
        ("cosyvoice-v3.5-flash", 0, ""),
    ] {
        let mut input = json!({"schemaVersion":1,"limit":100});
        let mut ids = vec![];
        loop {
            let result = mock.invoke(payload(model, "std/speech.voices.list", input.clone()));
            let data = &result["data"];
            for row in data["items"].as_array().unwrap() {
                assert_eq!(row["status"], "active");
                ids.push(row["voiceId"].clone());
            }
            if data["nextCursor"].is_null() {
                break;
            }
            input["cursor"] = data["nextCursor"].clone();
        }
        assert_eq!(ids.len(), n);
        if n > 0 {
            assert_eq!(ids[0], first);
        }
    }
    assert!(mock.plans.is_empty());
}

#[test]
fn query_voice_enforces_target_and_preserves_lifecycle() {
    let payload = payload(
        DESIGN,
        "std/speech.voice.get",
        json!({"schemaVersion":1,"voiceId":ID}),
    );
    for (state, expected) in [
        ("OK", "active"),
        ("DEPLOYING", "processing"),
        ("UNDEPLOYED", "failed"),
        ("unknown", "unavailable"),
    ] {
        let mut mock = Mock::with(
            json!({"output":{"voice_id":ID,"target_model":DESIGN,"status":state,"voice_prompt":"沉稳"}}),
        );
        let res = mock.invoke(payload.clone());
        assert_eq!(res["data"]["asset"]["status"], expected);
        assert_eq!(res["data"]["asset"]["description"], "沉稳");
        assert_eq!(
            mock.body(),
            json!({"model":"voice-enrollment","input":{"action":"query_voice","voice_id":ID}})
        );
        assert_eq!(
            mock.plans[0]["plan"]["url"],
            format!("{BEIJING}/api/v1/services/audio/tts/customization")
        );
    }
    let mut mock = Mock::with(json!({"output":{"voice_id":"other","status":"OK"}}));
    assert!(mock.invoke(payload)["error"].is_object());
}

#[test]
fn no_deletion_for_preset_or_wrong_model() {
    let mut mock = Mock::with(json!({"output":{},"request_id":"one"}));
    for (model, id) in [
        (MODEL, "longanlingxin"),
        ("cosyvoice-v2", ID),
        (DESIGN, "other"),
    ] {
        assert!(mock.invoke(payload(
            model,
            "std/speech.voice.delete",
            json!({"schemaVersion":1,"voiceId":id})
        ))["error"]
            .is_object());
    }
    assert!(mock.plans.is_empty());
    let res = mock.invoke(payload(
        DESIGN,
        "std/speech.voice.delete",
        json!({"schemaVersion":1,"voiceId":ID}),
    ));
    assert_eq!(res["data"], json!({"schemaVersion":1,"deleted":true}));
    assert_eq!(
        mock.body(),
        json!({"model":"voice-enrollment","input":{"action":"delete_voice","voice_id":ID}})
    );
    assert_eq!(mock.plans.len(), 1);
}
