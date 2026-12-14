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
fn model_declarations_cover_official_dits_and_limit_track_operations() {
    let capabilities: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/capabilities.json"))).unwrap();
    let official: Value = serde_json::from_str(include_str!("../../resources.json")).unwrap();
    let advertised = capabilities["capabilityContracts"].as_array().unwrap();
    let covered = advertised.iter().map(|contract| contract["modelIds"][0].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    let locked = official["modelCatalog"]["components"].as_array().unwrap().iter()
        .filter(|entry| entry["kind"] == "dit").map(|entry| entry["id"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(covered, locked);
    for contract in advertised {
        let model = contract["modelIds"][0].as_str().unwrap();
        let tracks = contract["operations"].as_array().unwrap().iter().filter(|operation| {
            matches!(operation["id"].as_str(), Some("std/music.extract" | "std/music.lego" | "std/music.complete"))
        }).count();
        assert_eq!(tracks, if matches!(model, "acestep-v15-base" | "acestep-v15-xl-base") { 3 } else { 0 });
    }
    let fields_for = |variant| quality::fields(variant, "generate").collect::<Vec<_>>();
    let fixed = fields_for("turbo-shift3");
    assert!(fixed.iter().all(|row| row["key"] != "shift"));
    let continuous = fields_for("turbo-continuous");
    assert!(continuous.iter().any(|row| row["key"] == "shift" && row["schema"]["maximum"] == 5));
    let xl = fields_for("xl-turbo");
    assert!(xl.iter().any(|row| row["key"] == "shift" && row["schema"]["enum"] == json!([1, 2, 3])));
    assert!(xl.iter().all(|row| row["key"] != "inferenceSteps"));
    contract();
}

#[test]
fn analysis_and_code_extraction_deliver_structured_results_without_audio_files() {
    let contract = contract();
    let configuration = json!({"origin":"http://127.0.0.1:10010","instanceId":"one"});
    for (operation, message, kind, outbound_flag) in [
        ("audio-analysis", "Full Hardware Analysis Success", "analysis", "full_analysis_only"),
        ("audio-codes", "Audio Codes Extraction Success", "codes", "extract_codes_only"),
    ] {
        let operation_id = format!("local.music.acestep/music.{operation}.turbo");
        let fields = request_fields(&json!({"operationId":operation_id,"modelId":"acestep-v15-turbo",
            "input":{"sourceAudio":"source","quality":{"plannerModel":"acestep-5Hz-lm-4B"}}})).unwrap();
        assert_eq!(fields[outbound_flag], true);
        assert_eq!(fields["thinking"], operation == "audio-analysis");
        let rows = json!([{"status_message":message,"audio_codes":"<|audio_code_1|>",
            "bpm":"120","duration":8,"prompt":"Synthetic sample"}]).to_string();
        let mut host = MockHost {
            calls: Vec::new(),
            replies: [response(json!([{"task_id":"job","status":1,"result":rows}]))].into(),
        };
        let result = query(&mut host, &json!({"vendorTaskId":"job","operationId":operation_id,
            "configuration":configuration,"resumeToken":{"schemaVersion":1,"token":{"instanceId":"one"}}})).unwrap();
        assert_eq!(result["data"]["kind"], kind);
        assert_eq!(result["outputs"], json!([]));
        assert_eq!(host.calls.len(), 1);
        validate_declared_result(&contract, &operation_id, 1, "query",
            &serde_json::from_value(result).unwrap()).unwrap();
    }
}

#[test]
fn formatting_and_random_examples_are_distinct_declared_text_operations() {
    let contract = contract();
    let configuration = json!({"origin":"http://127.0.0.1:10010","instanceId":"one"});
    let format_id = "local.music.acestep/music.format-text.turbo";
    let fields = request_fields(&json!({"operationId":format_id,"modelId":"acestep-v15-turbo",
        "input":{"lyrics":"Synthetic song"}})).unwrap();
    assert_eq!(fields["bgx_format_only"], true);
    assert_eq!(fields["use_format"], true);
    let rows = json!([{"kind":"format","caption":"Piano","lyrics":"Synthetic song"}]).to_string();
    let mut host = MockHost {
        calls: Vec::new(),
        replies: [response(json!([{"task_id":"job","status":1,"result":rows}]))].into(),
    };
    let formatted = query(&mut host,&json!({"operationId":format_id,"vendorTaskId":"job",
        "configuration":configuration,"resumeToken":{"schemaVersion":1,"token":{"instanceId":"one"}}})).unwrap();
    validate_declared_result(&contract, format_id, 1, "query",
        &serde_json::from_value(formatted).unwrap()).unwrap();
    let sample_id = "local.music.acestep/music.random-example.turbo";
    host.replies.push_back(response(json!({"description":"Soft strings"})));
    let sample = submit(&mut host,&json!({"operationId":sample_id,"configuration":configuration,
        "input":{"sampleMode":"简易"}})).unwrap();
    assert_eq!(sample["data"]["caption"], "Soft strings");
    validate_declared_result(&contract, sample_id, 1, "submit",
        &serde_json::from_value(sample).unwrap()).unwrap();
}

#[test]
fn v2_carries_vendor_music_text_timed_lyrics_and_training_artifacts() {
    const NAMESPACE: &str = "local.music.acestep";
    let mut declaration = serde_json::to_value(contract()).unwrap();
    let template = declaration["operations"][0].clone();
    declaration["capabilityKey"] = json!("local.music.acestep/tools");

    let media = |role: &str, id: &str, kind: &str, mime: &str, name: &str| {
        json!({"kind":"media","role":role,"media":{
            "id":id,"kind":kind,"handle":format!("lease-{id}"),
            "mime":mime,"fileName":name,"byteLength":"42"
        }})
    };
    let cases = [
        (
            "analysis",
            json!({"schemaVersion":1,"bpm":120}),
            json!({"bpm":{"type":"integer","minimum":1}}),
            vec![],
        ),
        (
            "format",
            json!({"schemaVersion":1}),
            json!({}),
            vec![("lyrics", "text", json!({"kind":"text","role":"lyrics","text":"Synthetic lyrics"}))],
        ),
        (
            "timed-lyrics",
            json!({"schemaVersion":1,"sourceOutputId":"candidate-2"}),
            json!({"sourceOutputId":{"type":"string","minLength":1}}),
            vec![("lrc", "file", media("lrc", "timed", "file", "text/plain", "lyrics.lrc"))],
        ),
        (
            "train",
            json!({"schemaVersion":1,"baseModelId":"acestep-v15-turbo"}),
            json!({"baseModelId":{"type":"string","minLength":1}}),
            vec![("weights", "file", media("weights", "trained", "file", "application/octet-stream", "adapter.safetensors"))],
        ),
    ];
    for (name, data, metadata_properties, outputs) in cases {
        let operation_id = format!("{NAMESPACE}/{name}");
        let schema_id = format!("https://local.music.acestep.invalid/fixtures/{name}.json");
        let mut properties = metadata_properties.as_object().unwrap().clone();
        properties.insert("schemaVersion".into(), json!({"const":1}));
        let schema_json = json!({
            "$id":schema_id,"type":"object","properties":properties,
            "required":properties.keys().collect::<Vec<_>>(),"additionalProperties":false
        }).to_string();
        let digest = bgx_adapter_v2_validator::hash_bytes(schema_json.as_bytes());
        let mut candidate = declaration.clone();
        candidate["schemas"].as_array_mut().unwrap().push(
            json!({"id":schema_id,"digest":digest,"schemaJson":schema_json})
        );
        let mut operation = template.clone();
        operation["id"] = json!(operation_id);
        operation["outputSchema"] = json!({"id":schema_id,"digest":digest});
        operation["outputSlots"] = json!(outputs.iter().map(|(role, kind, _)| {
            json!({"role":role,"kind":kind,"minCount":1,"maxCount":1})
        }).collect::<Vec<_>>());
        candidate["operations"] = json!([operation]);
        let vendor_contract = serde_json::from_value(candidate).unwrap();
        let output_values: Vec<_> = outputs.iter().map(|(_, _, value)| value.clone()).collect();
        let (transport, payload) = if name == "train" {
            ("query", json!({"status":"succeeded","outputs":output_values,"data":data,"usage":null,
                "progress":null,"terminalFailure":null,
                "resumeToken":{"schemaVersion":1,"token":{"job":"training-fixture"}}}))
        } else {
            ("submit", json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
                "outputs":output_values,"data":data,"usage":null}))
        };
        let result = serde_json::from_value(payload).unwrap();
        validate_declared_result(&vendor_contract, &operation_id, 1, transport, &result)
            .unwrap_or_else(|error| panic!("{operation_id}: {error}"));
    }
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

#[test]
fn composition_inputs_match_task_and_preserve_explicit_values() {
    let mut payload = json!({"modelId":"acestep-v15-turbo","operationId":"local.music.acestep/music.generate.turbo","input":{}});
    let defaults = request_fields(&payload).unwrap();
    assert_eq!(defaults["thinking"], true);
    assert_eq!(defaults["lm_model_path"], "acestep-5Hz-lm-1.7B");
    payload["input"] = json!({"quality":{"planning":false,"plannerModel":"acestep-5Hz-lm-4B","lmTemperature":0,"topP":1,"waveletCorrection":false,"variationSeed":0}});
    let chosen = request_fields(&payload).unwrap();
    assert_eq!(chosen["thinking"], false);
    assert_eq!(chosen["lm_model_path"], "acestep-5Hz-lm-4B");
    assert_eq!(chosen["lm_temperature"], 0);
    assert_eq!(chosen["lm_top_p"], 1);
    assert_eq!(chosen["dcw_enabled"], false);
    assert_eq!(chosen["retake_seed"], 0);
    payload["operationId"] = json!("std/music.cover");
    let cover = request_fields(&payload).unwrap();
    assert!(!cover.contains_key("thinking"));
    assert!(cover.contains_key("flow_edit_morph"));
    assert!(!cover.contains_key("repaint_mode"));
}

#[test]
fn xl_sft_cover_outbound_matches_structured_contract_across_bpm_and_strength_tiers() {
    let tier_a = request_fields(&json!({
        "modelId": "acestep-v15-xl-sft",
        "operationId": "local.music.acestep/music.cover.xl-sft",
        "input": {
            "bpm": 98,
            "timeSignature": "6/8",
            "key": "D minor",
            "prompt": "jazz, piano, swing",
            "quality": { "coverStrength": 0.55 }
        }
    }))
    .unwrap();
    assert_eq!(tier_a["task_type"], "cover");
    assert_eq!(tier_a["bpm"], 98);
    assert_eq!(tier_a["time_signature"], 6);
    assert_eq!(tier_a["key_scale"], "D minor");
    assert_eq!(tier_a["audio_cover_strength"], 0.55);
    assert_eq!(tier_a["cover_noise_strength"], 0.55);
    assert_eq!(tier_a["prompt"], "jazz, piano, swing");

    let tier_b = request_fields(&json!({
        "modelId": "acestep-v15-xl-sft",
        "operationId": "local.music.acestep/music.cover.xl-sft",
        "input": {
            "bpm": 128,
            "timeSignature": "4/4",
            "key": "C major",
            "prompt": "synthwave, driving bass",
            "quality": { "coverStrength": 0.85, "coverNoiseStrength": 0.28 }
        }
    }))
    .unwrap();
    assert_eq!(tier_b["bpm"], 128);
    assert_eq!(tier_b["time_signature"], 4);
    assert_eq!(tier_b["key_scale"], "C major");
    assert_eq!(tier_b["audio_cover_strength"], 0.85);
    assert_eq!(tier_b["cover_noise_strength"], 0.28);
    assert_eq!(tier_b["prompt"], "synthwave, driving bass");
}
