use super::*;
use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};

struct Immediate(Value);
impl Host for Immediate {
    fn call(&mut self, _: HostPortCallV2) -> Result<Value, HostError> {
        Ok(json!({"status":200,"payload":{"bytes":serde_json::to_vec(&self.0).unwrap()}}))
    }
}

#[derive(Default)]
struct Recorder(Vec<Value>);
impl Host for Recorder {
    fn call(&mut self, call: HostPortCallV2) -> Result<Value, HostError> {
        let call = serde_json::to_value(call).unwrap();
        let args = &call["args"];
        assert_eq!(args["credential"], CREDENTIAL_REF);
        let plan = &args["plan"];
        self.0.push(plan.clone());
        let response = if plan["method"] == "GET" {
            json!({"catalogRevision":"cat","expiresAt":"2030-01-01T00:00:00Z",
                "models":[{"id":"m1","displayName":"Alias","order":9,"entryRevision":"r4","modality":"text","parameters":{"supportsThinking":true,"defaultThinking":true,"effortLevels":["low","medium","high"]}}]})
        } else if plan["body"]["bytes"].as_array().is_some_and(|_| {
            let bytes: Vec<u8> = serde_json::from_value(plan["body"]["bytes"].clone()).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()["contractVersion"] == 2
        }) {
            json!({"contractVersion":2,"operation":"text.generate","variantId":"standard","taskId":"t1","state":"SETTLED"})
        } else {
            json!({"jobId":"j1","clientRequestId":"r1"})
        };
        Ok(json!({"status":202,"payload":{"bytes":serde_json::to_vec(&response).unwrap()}}))
    }
}

#[test]
fn contract_v2_uses_only_signed_submission_fields() {
    let submitted = json!({"contractVersion":2,"requestDigest":"a".repeat(64),"quoteId":"q2_abc","clientRequestId":"r1"});
    let input = json!({"messages":[{"role":"user","content":"test"}],"parameters":{"maxTokens":128,"thinking":true,"effort":"low","temperature":0.1}});
    let body = contract_submission(&submitted, &input).unwrap();
    assert_eq!(body["input"], input);
    let mut invalid = input.clone();
    invalid["price"] = json!(1);
    assert!(contract_submission(&submitted, &invalid).is_err());
    assert!(contract_submission(&submitted, &json!({"messages":[],"maxTokens":128})).is_err());
    assert_eq!(body["clientRequestId"], "r1");
    assert_eq!(body["operation"], "text.generate");
    assert!(contract_submission(&json!({"contractVersion":2}), &input).is_err());
}

#[test]
fn catalog_and_authorized_submit() {
    let mut host = Recorder::default();
    let mut payload = json!({
        "kind":"model_catalog","operationId":OP_COMPLETE,"operationVersion":1,"modelId":"m1",
        "configuration":{"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF},
        "input":{"messages":[{"role":"user","content":"hi"}]}
    });
    let catalog = probe_model_catalog(&mut host, &payload["configuration"], &payload).unwrap();
    assert_eq!(
        catalog["models"][0]["parameters"]["/parameters"],
        json!({"supportsThinking":true,"defaultThinking":true,"effortLevels":["low","medium","high"]})
    );
    println!("catalog={catalog}");
    assert_eq!(catalog["sourceRevision"], "cat");
    assert_eq!(catalog["sourceExpiresAt"], "2030-01-01T00:00:00Z");
    assert_eq!(catalog["models"][0]["revision"], "r4");
    assert_eq!(catalog["models"][0]["order"], 9);
    assert_eq!(host.0[0]["headers"], json!([]));
    payload["configuration"]["submission"] =
        json!({"modelId":"m1","quoteId":"q1","clientRequestId":"r1"});
    let request:Invocation=serde_json::from_value(json!({"protocolVersion":2,"operation":"submit","profileId":"p1","capabilitySlot":"text","requestId":"r1","budgetMs":60000,"payloadJson":payload.to_string(),"bindingId":"b1","negotiatedVersion":2,"enabledFeatures":[]})).unwrap();
    submit_complete(&mut host, &request, &payload).unwrap();
    assert!(host.0[1]["headers"]
        .as_array()
        .unwrap()
        .contains(&json!({"name":"Idempotency-Key","value":"r1"})));
    payload["configuration"]["submission"]["clientRequestId"] = json!("other");
    assert_eq!(
        submit_complete(&mut host, &request, &payload),
        Err("INVALID_INPUT")
    );
    assert_eq!(host.0.len(), 2);
    payload["configuration"]["submission"] = json!({"modelId":"m1","quoteId":"q2_abc",
        "clientRequestId":"r1","contractVersion":2,"requestDigest":"a".repeat(64)});
    payload["input"]["parameters"] = json!({"maxTokens":128,"effort":"low"});
    let result = submit_complete(&mut host, &request, &payload).unwrap();
    assert_eq!(result["kind"], "accepted");
    assert_eq!(host.0.len(), 3);
    let bytes: Vec<u8> = serde_json::from_value(host.0[2]["body"]["bytes"].clone()).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["input"], payload["input"]);
    assert_eq!(wire["requestDigest"], "a".repeat(64));
    assert!(wire.get("modelId").is_none());
    assert!(wire.get("grantToken").is_none());
    if let Ok(path) = std::env::var("BGX_TEXT_CONTRACT_FIXTURE") {
        let fixture: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut expected = fixture["submit"].clone();
        expected["quoteId"] = json!("q2_abc");
        expected["clientRequestId"] = json!("r1");
        expected["input"]["messages"] = payload["input"]["messages"].clone();
        assert_eq!(wire, expected);
    }
}

#[test]
fn charges_are_only_reported_after_settlement() {
    for (status, expected) in [("settled", json!("2")), ("pending", Value::Null)] {
        let data = receipt_data(&json!({"receipt":{"status":status,"credits":"2"}}), "r1");
        assert_eq!(data["credits"], expected);
    }
}

#[test]
fn v2_tool_result_preserves_wire_and_never_falls_back_to_chat() {
    let turn = json!({
        "system":"read only","maxTokens":128,
        "tools":[{"name":"resource_search","description":"search","input_schema":{"type":"object"}}],
        "messages":[
            {"role":"user","content":"lookup"},
            {"role":"assistant","content":[{"type":"tool_use","id":"c1","name":"resource_search","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"c1","content":[{"type":"text","text":"s1"}]}]}
        ]
    });
    let payload = json!({
        "operationId":OP_COMPLETE,"operationVersion":1,"modelId":"m1",
        "configuration":{"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF,
            "submission":{"modelId":"m1","quoteId":"q2_tools","clientRequestId":"r1",
                "contractVersion":2,"requestDigest":"a".repeat(64)}},
        "input":{"parameters":{"maxTokens":128},"agentTurn":{
            "profile":"text-tools-v1","action":"invoke","turnJson":turn.to_string()}}
    });
    let request: Invocation = serde_json::from_value(json!({
        "protocolVersion":2,"operation":"submit","profileId":"p1","capabilitySlot":"text",
        "requestId":"r1","budgetMs":60000,"payloadJson":payload.to_string(),
        "bindingId":"b1","negotiatedVersion":2,"enabledFeatures":[]
    }))
    .unwrap();
    let mut host = Recorder::default();
    let result = submit_complete(&mut host, &request, &payload).unwrap();
    assert_eq!(result["kind"], "accepted");
    assert_eq!(
        host.0[0]["url"],
        "https://www.bgxiong.com/client/ai-service/v1/text/tools/submit"
    );
    let bytes: Vec<u8> = serde_json::from_value(host.0[0]["body"]["bytes"].clone()).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["input"], payload["input"]);
    for (path, value) in [
        ("/input/agentTurn/action", json!("measure")),
        ("/input/agentTurn/action", json!("prepare")),
        ("/input/agentTurn/profile", json!("unknown")),
        ("/input/agentTurn/turnJson", json!("{}")),
        ("/input/parameters/maxTokens", json!(64)),
        ("/configuration/submission/contractVersion", json!(1)),
    ] {
        let mut invalid = payload.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert_eq!(
            submit_complete(&mut host, &request, &invalid),
            Err("INVALID_INPUT")
        );
    }
    let mut mixed = payload.clone();
    mixed["input"]["messages"] = json!([{"role":"user","content":"hi"}]);
    assert_eq!(
        submit_complete(&mut host, &request, &mixed),
        Err("INVALID_INPUT")
    );
    let mut legacy = payload;
    legacy["configuration"]["submission"] =
        json!({"modelId":"m1","clientRequestId":"r1","quoteId":"q1"});
    assert_eq!(host.0.len(), 1);
    let result = submit_complete(&mut host, &request, &legacy).unwrap();
    assert_eq!(result["kind"], "accepted");
    assert_eq!(result["vendorTaskId"], "r1");
    assert_eq!(host.0[1]["url"], host.0[0]["url"]);
    assert_eq!(host.0[1]["headers"], host.0[0]["headers"]);
    let bytes: Vec<u8> = serde_json::from_value(host.0[1]["body"]["bytes"].clone()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({
            "modelId":"m1","quoteId":"q1","agentTurn":legacy["input"]["agentTurn"],
            "parameters":{"maxTokens":128}
        })
    );
    let mut immediate = Immediate(json!({
        "clientRequestId":"r1", "profile":"text-tools-v1",
        "agentTurnJson":json!({"content":[{"type":"text","text":"ok"}]}).to_string()
    }));
    assert_eq!(
        submit_complete(&mut immediate, &request, &legacy).unwrap()["kind"],
        "accepted"
    );
    immediate.0["clientRequestId"] = json!("other");
    assert_eq!(
        submit_complete(&mut immediate, &request, &legacy),
        Err("INVALID_RESPONSE")
    );
    immediate.0 = json!({"clientRequestId":"r1","answer":"wrong path"});
    assert_eq!(
        submit_complete(&mut immediate, &request, &legacy),
        Err("INVALID_RESPONSE")
    );
    legacy["configuration"]["submission"]["requestDigest"] = json!("a".repeat(64));
    assert_eq!(
        submit_complete(&mut host, &request, &legacy),
        Err("INVALID_INPUT")
    );
    assert_eq!(host.0.len(), 2);
}

#[test]
fn queue_rejections_keep_their_own_identity() {
    for code in [
        "QUEUE_FULL",
        "USER_QUEUE_FULL",
        "BUDGET_EXCEEDED",
        "SINGLE_LIMIT_EXCEEDED",
    ] {
        assert_eq!(submit_error(429, &json!({"code":code})), code);
    }
    assert_eq!(
        submit_error(402, &json!({"code":"QUEUE_FULL"})),
        "INVALID_RESPONSE"
    );
    assert_eq!(
        submit_error(429, &json!({"code":"INSUFFICIENT_CREDIT"})),
        "RATE_LIMITED"
    );
    assert_eq!(
        submit_error(402, &json!({"code":"INSUFFICIENT_CREDIT"})),
        "INSUFFICIENT_CREDIT"
    );
    assert_eq!(
        submit_error(503, &json!({"code":"QUEUE_PAUSED"})),
        "QUEUE_PAUSED"
    );
}

#[test]
fn catalog_preserves_unknown_denied_and_per_revision_vision_limits() {
    let config = json!({"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF});
    let caps = json!({
        "supportsVision":true, "maxImages":4, "maxImageBytes":100000,
        "maxTotalBytes":300000, "maxPixels":1000000, "mimeTypes":["image/webp","image/png"],
        "supportsToolImages":false, "supportsThinkingImages":true
    });
    let mut server = Immediate(json!({
        "catalogRevision":"cat","expiresAt":"2030-01-01T00:00:00Z",
        "models":[
            {"id":"m0","entryRevision":"r0","order":0},
            {"id":"m1","entryRevision":"r1","order":1,"parameters":{"visionInputCaps":{"supportsVision":false}}},
            {"id":"m2","entryRevision":"v2_r2","order":2,"parameters":{"supportsThinking":true,"visionInputCaps":caps}}
        ]
    }));
    let catalog = probe_model_catalog(&mut server, &config, &json!({})).unwrap();
    assert_eq!(catalog["models"][0]["parameters"]["/parameters"], json!({}));
    for i in [1, 2] {
        assert_eq!(
            catalog["models"][i]["parameters"]["/parameters"],
            server.0["models"][i]["parameters"]
        );
        assert_eq!(
            catalog["models"][i]["revision"],
            server.0["models"][i]["entryRevision"]
        );
    }
    for key in caps.as_object().unwrap().keys() {
        let mut missing = caps.clone();
        missing.as_object_mut().unwrap().remove(key);
        server.0["models"][2]["parameters"]["visionInputCaps"] = missing;
        assert_eq!(
            probe_model_catalog(&mut server, &config, &json!({})),
            Err("INVALID_RESPONSE")
        );
    }
    for (key, value) in [
        ("maxImages", json!(0)),
        ("maxImageBytes", json!(-2)),
        ("maxTotalBytes", json!("3000")),
        ("maxPixels", json!(1.2)),
        ("mimeTypes", json!([])),
        ("mimeTypes", json!(["image/png", false])),
        ("mimeTypes", json!(["https://host"])),
        ("supportsToolImages", json!(1)),
        ("supportsThinkingImages", Value::Null),
        ("supportsVision", json!(false)),
    ] {
        let mut bad = caps.clone();
        bad[key] = value;
        server.0["models"][2]["parameters"]["visionInputCaps"] = bad;
        assert_eq!(
            probe_model_catalog(&mut server, &config, &json!({})),
            Err("INVALID_RESPONSE")
        );
    }
}

fn image_turn() -> Value {
    json!({
        "system":"", "tools":[], "messages":[
            {"role":"user","content":[{"type":"image","assetId":"asset_1"}]},
            {"role":"assistant","reasoning_content":"opaque","content":[
                {"type":"tool_use","id":"c.1","name":"read","input":{"type":"image","assetId":"not_media"}},
                {"type":"tool_use","id":"c.2","name":"read","input":{}}
            ]},
            {"role":"user","content":[
                {"type":"tool_result","tool_use_id":"c.2","content":[
                    {"type":"image","assetId":"asset-2"},{"type":"text","text":" 原文\n"},
                    {"type":"image","assetId":"asset_1"},{"type":"image","assetId":"asset-2"}
                ]},
                {"type":"tool_result","tool_use_id":"c.1","content":"ok"},
                {"type":"text","text":"follow up"}
            ]}
        ]
    })
}

fn image_request(v2: bool, tools: bool) -> Value {
    let mut submission =
        json!({"modelId":"m","clientRequestId":"r1","quoteId":"tq_x","entryRevision":"legacy"});
    if v2 {
        submission["quoteId"] = json!("q2b_x");
        submission["entryRevision"] = json!("v2_x");
        submission["contractVersion"] = json!(2);
        submission["requestDigest"] = json!("b".repeat(64));
    }
    let mut input =
        json!({"parameters":{"thinking":true,"effort":"high","maxTokens":256,"temperature":0.3}});
    if tools {
        input["agentTurn"] = json!({"profile":"text-tools-v1","action":"invoke","turnJson":image_turn().to_string()});
    } else {
        input["messages"] = json!([
            {"role":"system","content":"original"},
            {"role":"user","content":[{"type":"image","assetId":"asset_1"}]},
            {"role":"assistant","content":"continued"},
            {"role":"user","content":image_turn()["messages"][2]["content"][0]["content"]}
        ]);
    }
    json!({"operationId":OP_COMPLETE,"operationVersion":1,"modelId":"m",
        "configuration":{"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF,"submission":submission},
        "input":input})
}

fn submit(payload: &Value, host: &mut dyn Host) -> Result<Value, &'static str> {
    let request: Invocation = serde_json::from_value(json!({
        "protocolVersion":2,"operation":"submit","profileId":"p1","capabilitySlot":"text",
        "requestId":"r1","budgetMs":60000,"payloadJson":payload.to_string(),
        "bindingId":"b1","negotiatedVersion":2,"enabledFeatures":[]
    }))
    .unwrap();
    invoke(&request, host)
}

#[test]
fn both_order_versions_preserve_pure_images_mixed_history_repeats_and_tool_links() {
    for v2 in [false, true] {
        for tools in [false, true] {
            let payload = image_request(v2, tools);
            let mut host = Recorder::default();
            let response = submit(&payload, &mut host).unwrap();
            assert_eq!(response["vendorTaskId"], "r1");
            assert_eq!(host.0.len(), 1);
            let path = if tools {
                "/tools/submit"
            } else {
                "/completions"
            };
            assert_eq!(host.0[0]["url"], format!("{ORIGIN_PROD}{BASE}{path}"));
            let bytes: Vec<u8> =
                serde_json::from_value(host.0[0]["body"]["bytes"].clone()).unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            if v2 {
                assert_eq!(body["input"], payload["input"]);
                assert_eq!(body["requestDigest"], "b".repeat(64));
                assert_eq!(body["clientRequestId"], "r1");
                assert_eq!(body["quoteId"], "q2b_x");
                assert!(body.get("modelId").is_none());
            } else {
                let mut expected = payload["input"].clone();
                expected["modelId"] = json!("m");
                expected["quoteId"] = json!("tq_x");
                assert_eq!(body, expected);
            }
            let mut wrong = payload.clone();
            wrong["configuration"]["submission"]["entryRevision"] =
                json!(if v2 { "r" } else { "v2_r" });
            assert_eq!(submit(&wrong, &mut host), Err("INVALID_INPUT"));
            wrong = payload.clone();
            wrong["configuration"]["submission"]["quoteId"] =
                json!(if v2 { "tq_x" } else { "q2b_x" });
            assert_eq!(submit(&wrong, &mut host), Err("INVALID_INPUT"));
            wrong = payload.clone();
            wrong["input"]["parameters"]["visionInputCaps"] = json!({"supportsVision":true});
            assert_eq!(submit(&wrong, &mut host), Err("INVALID_INPUT"));
            assert_eq!(host.0.len(), 1);
            let mut mismatch = Immediate(
                json!({"contractVersion":2,"operation":"text.generate","variantId":"standard",
                "taskId":"t","clientRequestId":"other","answer":"wrong"}),
            );
            assert_eq!(submit(&payload, &mut mismatch), Err("INVALID_RESPONSE"));
        }
    }
}

#[test]
fn invalid_assets_roles_and_unpaired_results_never_reach_http() {
    let mut host = Recorder::default();
    for v2 in [false, true] {
        let chat = image_request(v2, false);
        let tools = image_request(v2, true);
        for invalid in [
            json!([]),
            json!([{"type":"image","assetId":""}]),
            json!([{"type":"image","assetId":"../x"}]),
            json!([{"type":"image","assetId":"C:\\x.png"}]),
            json!([{"type":"image","assetId":"https://host/x"}]),
            json!([{"type":"image","assetId":"data:image/png;base64,YQ=="}]),
            json!([{"type":"image","source":{"type":"base64","data":"YQ=="}}]),
            json!([{"type":"image_url","url":"https://host"}]),
            json!([{"type":"image","assetId":"a","bytes":[1]}]),
            json!([{"type":"text","text":"a","assetId":"x"}]),
            json!([{"type":"text","text":1}]),
            json!([{"type":"image","assetId":"a".repeat(257)}]),
            json!([{"type":"video","assetId":"a"}]),
        ] {
            let mut bad = chat.clone();
            bad["input"]["messages"][1]["content"] = invalid.clone();
            assert_eq!(submit(&bad, &mut host), Err("INVALID_INPUT"));
            for path in ["/messages/0/content", "/messages/2/content/0/content"] {
                let mut turn = image_turn();
                *turn.pointer_mut(path).unwrap() = invalid.clone();
                let mut bad = tools.clone();
                bad["input"]["agentTurn"]["turnJson"] = json!(turn.to_string());
                assert_eq!(submit(&bad, &mut host), Err("INVALID_INPUT"));
            }
        }
        for role in ["system", "assistant", "tool"] {
            let mut bad = chat.clone();
            bad["input"]["messages"][1]["role"] = json!(role);
            assert_eq!(submit(&bad, &mut host), Err("INVALID_INPUT"));
        }
        for (path, value) in [
            (
                "/messages/1/content/1",
                json!({"type":"image","assetId":"x"}),
            ),
            ("/messages/2/content/0/tool_use_id", json!("unknown")),
            ("/messages/2/content/1/tool_use_id", json!("c.2")),
            ("/messages/1/content/0/id", json!("c.2")),
            (
                "/messages/2/content/0/content",
                json!([{"type":"tool_result","tool_use_id":"c.1","content":"x"}]),
            ),
        ] {
            let mut turn = image_turn();
            *turn.pointer_mut(path).unwrap() = value;
            let mut bad = tools.clone();
            bad["input"]["agentTurn"]["turnJson"] = json!(turn.to_string());
            assert_eq!(submit(&bad, &mut host), Err("INVALID_INPUT"));
        }
    }
    assert!(host.0.is_empty());
}
