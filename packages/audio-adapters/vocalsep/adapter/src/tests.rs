use super::*;
use bgx_adapter_v2_sdk::CapabilityContractV2;
use bgx_adapter_v2_validator::{validate_contract, validate_input, validate_result};

struct LocalHost {
    received: Vec<String>,
    damaged: bool,
}
impl Host for LocalHost {
    fn call(
        &mut self,
        call: bgx_adapter_v2_sdk::HostPortCallV2,
    ) -> core::result::Result<Value, host::HostError> {
        let c = serde_json::to_value(call).unwrap();
        let args = &c["args"];
        match c["method"].as_str().unwrap() {
            "host-media.info" => {
                let handle = args["handle"].as_str().unwrap();
                Ok(
                    json!({"id":handle,"kind":"audio","mime":"audio/wav","byteLength":"46","fileName":format!("{handle}.wav"),
                    "sha256":if self.damaged {"b".repeat(64)} else {"a".repeat(64)},"width":null,"height":null,"durationMs":1,"timestampsMs":null}),
                )
            }
            "host-http.execute" => {
                let p = &args["plan"];
                let url = p["url"].as_str().unwrap();
                self.received.push(url.into());
                let payload = if p["method"] == "POST" {
                    assert_eq!(p["body"]["parts"][0]["handle"], "track");
                    let receipt = json!({"sha256":"a".repeat(64),"bytes":"46"});
                    let bytes = serde_json::to_vec(
                        &json!({"token":"1".repeat(32),"vocals":receipt,"instrumental":receipt}),
                    )
                    .unwrap();
                    json!({"kind":"buffered","bytes":bytes})
                } else {
                    json!({"kind":"media","handle":url.rsplit('/').next().unwrap()})
                };
                Ok(json!({"status":200,"headers":[],"payload":payload}))
            }
            _ => panic!("unexpected port"),
        }
    }
}

fn request(quality: &str, backing: bool, model: &str) -> OperationSubmitV2 {
    let cap = caps();
    let op = &cap["capabilityContracts"][0]["operations"][0];
    serde_json::from_value(json!({"schemaVersion":2,"modelId":model,"capabilityKey":"audio.synthesize",
        "operationId":"std/speech.separate","operationVersion":3,"inputSchemaDigest":op["inputSchema"]["digest"],
        "input":{"schemaVersion":1,"source":{"mediaId":"track"},"quality":quality,"outputInstrumental":backing},
        "media":[{"id":"track","handle":"track","kind":"audio","mime":"audio/wav","fileName":"track.wav","byteLength":"46"}],
        "uploads":[],"configuration":{"schemaVersion":1,"origin":"http://127.0.0.1:8512","instanceId":"test","credentialSlot":"none"}})).unwrap()
}

#[test]
fn validates_each_model_quality_and_stem_combination() {
    let cap = caps();
    let raw = &cap["capabilityContracts"][0];
    let contract: CapabilityContractV2 = serde_json::from_value(raw.clone()).unwrap();
    validate_contract(&contract).unwrap();
    for model in raw["modelIds"].as_array().unwrap() {
        for quality in ["standard", "fine"] {
            for backing in [true, false] {
                let model = model.as_str().unwrap();
                let req = request(quality, backing, model);
                let ctx = validate_input(&contract, &req).unwrap();
                let mut h = LocalHost {
                    received: vec![],
                    damaged: false,
                };
                let data = submit(&mut h, &req).unwrap();
                assert!(h.received[0].ends_with(&format!("/{model}/{quality}/{backing}")));
                assert_eq!(h.received.len(), if backing { 3 } else { 2 });
                validate_result(&ctx, &serde_json::from_value(data).unwrap()).unwrap();
            }
        }
    }
}

#[test]
fn refuses_unknown_models_and_corrupt_downloads() {
    let mut h = LocalHost {
        received: vec![],
        damaged: true,
    };
    assert!(submit(&mut h, &request("standard", false, "unknown")).is_err());
    assert!(h.received.is_empty());
    assert!(submit(
        &mut h,
        &request("standard", false, "model_melband_kim_vocals")
    )
    .is_err());
}
