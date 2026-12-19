use super::*;
fn input() -> Value {
    json!({"inputMode":"image_to_video","prompt":"speak","negativePrompt":"blur","seed":2,"width":512,"height":768,"fps":25,"aspectRatio":"2:3","durationSeconds":10,"cfg":3.5,"steps":9,"referenceImages":[{"mediaId":"img"}],"referenceAudios":[{"mediaId":"driver"}]})
}
#[test]
fn contract() {
    let contract =
        serde_json::from_value(capabilities()["capabilityContracts"][0].clone()).unwrap();
    bgx_adapter_v2_validator::validate_contract(&contract).unwrap();
}
#[test]
fn driving_and_soundtrack_share_one_upload() {
    let mut files = vec![];
    let g = Plan::parse(&input())
        .unwrap()
        .build(|id, kind| {
            files.push(format!("{id}:{kind}"));
            Ok(id.to_string())
        })
        .unwrap();
    assert_eq!(files, ["img:image", "driver:audio"]);
    assert_eq!(g["23"]["inputs"]["audio"], json!(["9", 0]));
    assert_eq!(g["24"]["inputs"]["audio"], json!(["9", 0]));
    assert_eq!(g["23"]["inputs"]["image"], json!(["8", 0]));
    assert_eq!(g["23"]["inputs"]["negative_prompt"], "blur");
    assert_eq!(g["21"]["inputs"]["cfg"], 3.5);
    assert_eq!(g["21"]["inputs"]["steps"], 9);
    assert_eq!(g[OUTPUT_NODE]["class_type"], "SaveVideo");
}
#[test]
fn rejects_extra_or_ambiguous_media() {
    for (key, v) in [
        ("cfg", json!(11)),
        ("steps", json!(101)),
        ("referenceAudios", json!([])),
        ("referenceAudios", json!([{"mediaId":"img"}])),
        (
            "referenceImages",
            json!([{"mediaId":"img"},{"mediaId":"extra"}]),
        ),
        ("voice_timbre", json!(true)),
    ] {
        let mut i = input();
        i[key] = v;
        assert!(Plan::parse(&i).is_err());
    }
    let i = input();
    let plan = Plan::parse(&i).unwrap();
    assert!(!plan.valid_metadata(
        &json!([{"mediaId":"driver","kind":"image"},{"mediaId":"img","kind":"audio"}])
    ));
    assert!(plan.validate_leases(&json!([])).is_err());
}

#[test]
fn remote_cancel_is_scoped_to_one_queued_prompt() {
    for c in capabilities()["capabilityContracts"].as_array().unwrap() {
        assert_eq!(c["operations"][0]["execution"]["cancellation"], "remote");
    }
    let task = json!({"vendorTaskId":"job","resumeToken":{"requestId":"mine"}});
    let row = json!([1,"job",{},{"client_id":"mine"}]);
    assert!(owned_pending(&json!({"queue_running":[],"queue_pending":[row]}), &task));
    for q in [
        json!({"queue_pending":[row]}),
        json!({"queue_running":[row],"queue_pending":[row]}),
        json!({"queue_running":[],"queue_pending":[row,row]}),
        json!({"queue_running":[],"queue_pending":[[1,"job",{},{"client_id":"foreign"}]]}),
        json!({"queue_running":[],"queue_pending":[]}),
    ] {
        assert!(!owned_pending(&q, &task));
    }
}
