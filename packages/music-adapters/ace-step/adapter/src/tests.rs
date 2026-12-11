use super::*;
use bgx_adapter_v2_sdk::{CapabilityContractV2, HostPortCallV2, OperationResultV2};
use bgx_adapter_v2_validator::{result::validate_declared_result, validate_contract};

struct MockHost {
    replies: std::collections::VecDeque<Value>,
    calls: Vec<Value>,
}

impl Host for MockHost {
    fn call(&mut self, call: HostPortCallV2) -> core::result::Result<Value, host::HostError> {
        self.calls.push(serde_json::to_value(call).unwrap());
        self.replies
            .pop_front()
            .ok_or_else(|| host::invalid_wire("unexpected call"))
    }
}

fn response(value: Value) -> Value {
    json!({"status":200,"payload":{"bytes":serde_json::to_vec(&json!({"code":200,"data":value})).unwrap()}})
}

fn contract() -> CapabilityContractV2 {
    let capabilities: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/capabilities.json"))).unwrap();
    for declaration in capabilities["capabilityContracts"].as_array().unwrap() {
        validate_contract(&serde_json::from_value(declaration.clone()).unwrap()).unwrap();
    }
    serde_json::from_value(capabilities["capabilityContracts"][0].clone()).unwrap()
}

#[test]
fn submission_and_query_return_all_audio_candidates_through_v2() {
    let contract = contract();
    let mut mock = MockHost {
        replies: [
            response(json!({"task_id":"job-1"})),
            response(json!([{"task_id":"job-1","status":0}])),
            response(json!([{"task_id":"job-1","status":1,"result":serde_json::to_string(&json!([
                {"status":1,"file":"/v1/audio?path=one.mp3"},
                {"status":1,"file":"/v1/audio?path=two.mp3"}
            ])).unwrap()}])),
            json!({"status":200,"payload":{"handle":"one"}}),
            json!({"id":"one","kind":"audio","mime":"audio/mpeg","fileName":"one.mp3","byteLength":"16"}),
            json!({"status":200,"payload":{"handle":"two"}}),
            json!({"id":"two","kind":"audio","mime":"audio/mpeg","fileName":"two.mp3","byteLength":"16"}),
        ].into(),
        calls: Vec::new(),
    };
    let configuration = json!({"origin":"http://127.0.0.1:10010","instanceId":"one"});
    let submit_result = submit(
        &mut mock,
        &json!({
            "operationId":"std/music.generate","modelId":"acestep-v15-turbo",
            "configuration":configuration,"input":{"prompt":"Soft piano","instrumental":true}
        }),
    )
    .unwrap();
    let task = json!({"vendorTaskId":"job-1","resumeToken":submit_result["resumeToken"],
        "configuration":configuration});
    validate_declared_result(
        &contract,
        "std/music.generate",
        1,
        "submit",
        &serde_json::from_value(submit_result).unwrap(),
    )
    .unwrap();
    assert_eq!(query(&mut mock, &task).unwrap()["status"], "running");
    let finished = query(&mut mock, &task).unwrap();
    assert_eq!(finished["outputs"].as_array().unwrap().len(), 2);
    let result: OperationResultV2 = serde_json::from_value(finished.clone()).unwrap();
    validate_declared_result(&contract, "std/music.generate", 1, "query", &result).unwrap();
    let mut invalid = finished;
    invalid["data"]["primaryOutputId"] = json!("missing");
    assert!(validate_declared_result(
        &contract,
        "std/music.generate",
        1,
        "query",
        &serde_json::from_value(invalid).unwrap()
    )
    .is_err());
    assert_eq!(mock.calls.len(), 7);
    assert!(mock.replies.is_empty());
    let mut changed = task;
    changed["configuration"]["instanceId"] = json!("another-process");
    assert!(query(&mut mock, &changed).is_err());
    assert_eq!(mock.calls.len(), 7);
}

#[test]
fn audio_roles_and_track_operations_translate_explicitly() {
    for (operation, model, input) in [
        ("cover", "turbo", json!({"sourceAudio":"source"})),
        (
            "repaint",
            "turbo",
            json!({"sourceAudio":"source","startSec":0,"endSec":5}),
        ),
        (
            "extract",
            "base",
            json!({"sourceAudio":"source","tracks":["vocals"]}),
        ),
        (
            "lego",
            "base",
            json!({"sourceAudio":"source","tracks":["bass"]}),
        ),
        (
            "complete",
            "base",
            json!({"sourceAudio":"source","tracks":["bass","drums"]}),
        ),
    ] {
        let payload = json!({"modelId":format!("acestep-v15-{model}"),"operationId":format!("std/music.{operation}"),
            "input":input,"media":[{"id":"source","kind":"audio","fileName":"safe.wav","handle":"source-handle","mime":"audio/wav"}]});
        let body = request_body(&payload).unwrap();
        assert_eq!(body["kind"], "multipart");
        let parts = body["parts"].as_array().unwrap();
        assert!(parts
            .iter()
            .any(|part| part["name"] == "task_type" && part["value"] == operation));
        assert!(parts
            .iter()
            .any(|part| part["name"] == "src_audio" && part["handle"] == "source-handle"));
    }
}

#[test]
fn time_signature_converts_generic_notation_and_rejects_vendor_digits() {
    for (notation, code) in [("2/4", 2), ("3/4", 3), ("4/4", 4), ("6/8", 6)] {
        let payload = json!({"modelId":"acestep-v15-turbo","operationId":"std/music.generate",
            "input":{"timeSignature":notation}});
        let fields = request_fields(&payload).unwrap();
        assert_eq!(fields["time_signature"], code);
    }
    for notation in ["5/4", "4"] {
        let payload = json!({"modelId":"acestep-v15-turbo","operationId":"std/music.generate",
            "input":{"timeSignature":notation}});
        assert_eq!(request_fields(&payload).unwrap_err().0, "INVALID_INPUT");
    }
}

#[test]
fn quality_settings_select_model_defaults_and_forward_user_values() {
    let mut payload = json!({"modelId":"acestep-v15-base", "operationId":"std/music.cover",
        "input":{"quality":{"inferenceSteps":56,"guidanceScale":5.5,"coverStrength":0.55,"seed":0}}});
    let fields = request_fields(&payload).unwrap();
    assert_eq!(fields["inference_steps"], 56);
    assert_eq!(fields["guidance_scale"], 5.5);
    assert_eq!(fields["audio_cover_strength"], 0.55);
    assert_eq!(fields["seed"], 0);
    assert_eq!(fields["use_random_seed"], false);
    payload["input"] = json!({});
    assert_eq!(request_fields(&payload).unwrap()["inference_steps"], 48);
    payload["modelId"] = json!("acestep-v15-xl-sft");
    payload["operationId"] = json!("local.music.acestep/music.cover.xl-sft");
    let xl = request_fields(&payload).unwrap();
    assert_eq!(xl["inference_steps"], 50);
    assert_eq!(xl["cover_noise_strength"], 0.55);
    payload["operationId"] = json!("std/music.cover");
    payload["modelId"] = json!("acestep-v15-turbo");
    let fields = request_fields(&payload).unwrap();
    assert_eq!(fields["inference_steps"], 8);
    assert!(!fields.contains_key("guidance_scale"));
    assert!(!fields.contains_key("use_random_seed"));
    contract();
}
