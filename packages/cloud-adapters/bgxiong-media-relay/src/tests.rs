use super::*;
use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};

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
                "models":[{"id":"m1","displayName":"Alias","order":9,"entryRevision":"r4","modality":"image","parameters":{"maxReferenceImages":4,"operations":["text-to-image","image-to-image"]}}]})
        } else if plan["headers"]
            .as_array()
            .unwrap()
            .contains(&json!({"name":"X-Relay-Contract","value":"2"}))
        {
            let bytes: Vec<u8> = serde_json::from_value(plan["body"]["bytes"].clone()).unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            json!({"taskId":"u2_test","contractVersion":2,"operation":body["operation"],"variantId":body["variantId"]})
        } else {
            json!({"jobId":"j1","clientRequestId":"r1"})
        };
        Ok(json!({"status":202,"payload":{"bytes":serde_json::to_vec(&response).unwrap()}}))
    }
}

#[test]
fn catalog_and_authorized_submit() {
    let mut host = Recorder::default();
    let mut payload = json!({
        "kind":"model_catalog","operationId":OP_IMAGE,"operationVersion":1,"modelId":"m1",
        "configuration":{"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF},
        "input":{"prompt":"hi"}
    });
    let catalog = probe_model_catalog(&mut host, &payload["configuration"], &payload).unwrap();
    assert_eq!(
        catalog["models"][0]["parameters"]["/parameters"],
        json!({"maxReferenceImages":4,"operations":["text-to-image","image-to-image"]})
    );
    println!("catalog={catalog}");
    assert_eq!(catalog["sourceRevision"], "cat");
    assert_eq!(catalog["sourceExpiresAt"], "2030-01-01T00:00:00Z");
    assert_eq!(catalog["models"][0]["revision"], "r4");
    assert_eq!(catalog["models"][0]["order"], 9);
    assert_eq!(host.0[0]["headers"], json!([]));
    payload["configuration"]["submission"] = json!({"modelId":"m1","quoteId":"q1","clientRequestId":"r1","referenceAssetIds":["slot-a","slot-b"]});
    let request:Invocation=serde_json::from_value(json!({"protocolVersion":2,"operation":"submit","profileId":"p1","capabilitySlot":"image","requestId":"r1","budgetMs":60000,"payloadJson":payload.to_string(),"bindingId":"b1","negotiatedVersion":2,"enabledFeatures":[]})).unwrap();
    submit_media(&mut host, &request, &payload).unwrap();
    assert!(host.0[1]["headers"]
        .as_array()
        .unwrap()
        .contains(&json!({"name":"Idempotency-Key","value":"r1"})));
    payload["configuration"]["submission"]["clientRequestId"] = json!("other");
    assert_eq!(
        submit_media(&mut host, &request, &payload),
        Err("INVALID_INPUT")
    );
    assert_eq!(host.0.len(), 2);
}

#[test]
fn v2_submit_contract() {
    let mut host = Recorder::default();
    for (id, op, params, variant) in [
        (
            "seedream",
            OP_IMAGE,
            json!({"size":"1600x1600"}),
            "text-to-image",
        ),
        (
            "runninghub",
            OP_IMAGE,
            json!({"megapixels":8}),
            "text-to-image",
        ),
        (
            "seedance",
            OP_VIDEO,
            json!({"durationSeconds":4,"resolution":"480p","aspectRatio":"16:9"}),
            "standard",
        ),
    ] {
        let mut payload = json!({"operationId":op,"operationVersion":1,"modelId":id,
            "configuration":{"endpointBaseUrl":ORIGIN_PROD,"credentialRef":CREDENTIAL_REF,"contractVersion":2,
            "submission":{"modelId":id,"quoteId":"q2_test","clientRequestId":"r1","requestDigest":"f".repeat(64)}},
            "input":{"prompt":"test","parameters":params}});
        let request:Invocation=serde_json::from_value(json!({"protocolVersion":2,"operation":"submit","profileId":"p1","capabilitySlot":if op==OP_IMAGE {"image"}else{"video"},"requestId":"r1","budgetMs":60000,"payloadJson":payload.to_string(),"bindingId":"b1","negotiatedVersion":2,"enabledFeatures":[]})).unwrap();
        let accepted = submit_media(&mut host, &request, &payload).unwrap();
        assert_eq!(accepted["vendorTaskId"], "u2_test");
        let bytes: Vec<u8> =
            serde_json::from_value(host.0.last().unwrap()["body"]["bytes"].clone()).unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body,
            json!({"contractVersion":2,"operation":op.split('/').last().unwrap(),"variantId":variant,
            "quoteId":"q2_test","clientRequestId":"r1","requestDigest":"f".repeat(64),
            "input":{"prompt":"test","parameters":params,"referenceAssetIds":[]}})
        );
        if op == OP_VIDEO {
            for roles in [vec!["first_frame"],vec!["first_frame","last_frame"],
                          vec!["reference_image","reference_audio","reference_video"]] {
                payload["input"]["parameters"]["inputMode"] = json!(if roles.len()==3 {"reference_to_video"} else {"first_last_frame"});
                payload["input"]["parameters"]["referenceRoles"] = json!(roles);
                payload["configuration"]["submission"]["referenceAssetIds"] = json!(vec!["ref"; roles.len()]);
                submit_media(&mut host,&request,&payload).unwrap();
                let bytes: Vec<u8> = serde_json::from_value(host.0.last().unwrap()["body"]["bytes"].clone()).unwrap();
                let video: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(video["input"]["parameters"]["referenceRoles"],json!(roles));
                assert_eq!(video["input"]["referenceAssetIds"].as_array().unwrap().len(),roles.len());
                assert_eq!(video["variantId"],"standard");
            }
        }
        if op == OP_IMAGE {
            payload["configuration"]["submission"]["referenceAssetIds"] = json!(vec!["ref";10]);
            submit_media(&mut host,&request,&payload).unwrap();
            let bytes: Vec<u8> = serde_json::from_value(host.0.last().unwrap()["body"]["bytes"].clone()).unwrap();
            let edit: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(edit["variantId"],"image-to-image");
            assert_eq!(edit["input"]["referenceAssetIds"].as_array().unwrap().len(),10);
            payload["configuration"]["submission"]["referenceAssetIds"] = json!(vec!["ref";11]);
            assert_eq!(submit_media(&mut host,&request,&payload), Err("INVALID_INPUT"));
            payload["configuration"]["submission"]["referenceAssetIds"] = json!([]);
        }
        payload["configuration"]["submission"]["requestDigest"] = json!("bad");
        assert_eq!(
            submit_media(&mut host, &request, &payload),
            Err("INVALID_INPUT")
        );
    }
    assert_eq!(host.0.len(), 8);
}

#[test]
fn queue_rejections_keep_their_own_identity() {
    for code in ["QUEUE_FULL","USER_QUEUE_FULL","BUDGET_EXCEEDED","SINGLE_LIMIT_EXCEEDED"] {
        assert_eq!(submit_error(429,&json!({"code":code})),code);
    }
    assert_eq!(submit_error(402,&json!({"code":"QUEUE_FULL"})), "INVALID_RESPONSE");
    assert_eq!(submit_error(429,&json!({"code":"INSUFFICIENT_CREDIT"})), "RATE_LIMITED");
    assert_eq!(submit_error(402,&json!({"code":"INSUFFICIENT_CREDIT"})), "INSUFFICIENT_CREDIT");
    assert_eq!(submit_error(503,&json!({"code":"QUEUE_PAUSED"})), "QUEUE_PAUSED");
}
