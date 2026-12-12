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
