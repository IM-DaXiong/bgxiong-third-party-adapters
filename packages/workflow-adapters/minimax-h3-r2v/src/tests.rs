use super::*;
fn input(images: usize, voices: usize) -> Value {
    let media = |kind: &str, count: usize| {
        (0..count)
            .map(|n| json!({"mediaId":format!("{kind}{n}")}))
            .collect::<Vec<_>>()
    };
    json!({"inputMode":"multi_image_to_video","prompt":"A speaks.","seed":75,"durationSeconds":5,"fps":24,"steps":6,"aspectRatio":"16:9","resolution":"864x480","referenceImages":media("img",images),"referenceAudios":media("voice",voices)})
}
#[test]
fn catalog() {
    let c = capabilities();
    let contract = serde_json::from_value(c["capabilityContracts"][0].clone()).unwrap();
    bgx_adapter_v2_validator::validate_contract(&contract).unwrap();
    let manifest: Value = serde_json::from_str(include_str!("../manifest.template.json")).unwrap();
    assert_eq!(c["pluginId"], manifest["pluginId"]);
    assert_eq!(c["pluginVersion"], manifest["version"]);
}
#[test]
fn ordered_turbo_inputs_keep_generated_dialogue() {
    for (n, m) in [(1, 0), (7, 1), (9, 3)] {
        let i = input(n, m);
        let g = Plan::parse(&i)
            .unwrap()
            .build(|id, _| Ok(id.into()))
            .unwrap();
        for (kind, count, prefix) in [("image", n, "img"), ("audio", m, "voice")] {
            for j in 0..count {
                let edge = &g["136"]["inputs"][format!("ref_{kind}s.ref_{kind}_{j}")];
                assert_eq!(
                    g[edge[0].as_str().unwrap()]["inputs"][kind],
                    format!("{prefix}{j}")
                );
            }
        }
        assert_eq!(
            g["138"]["inputs"]["value"]
                .as_str()
                .unwrap()
                .matches("<Audio ")
                .count(),
            m
        );
        assert_eq!(g["130"]["inputs"]["audio"], json!(["121", 0]));
        assert_eq!(g["121"]["class_type"], "VAEDecodeAudio");
        assert_eq!(g["142"]["class_type"], "MiniMaxH3TurboSampler");
    }
}
#[test]
fn bounds() {
    for (n, m) in [(0, 0), (10, 1), (1, 4)] {
        assert!(Plan::parse(&input(n, m)).is_err());
    }
    let mut i = input(7, 1);
    i["advanced"] = json!({"audioUsage":"soundtrack_copy"});
    assert!(Plan::parse(&i).is_err());
}
#[test]
fn preflight_checks_voice_identity_and_never_duplicates_reference() {
    let mut i = input(1, 1);
    i["prompt"] = json!("<Audio 1> belongs to the speaker.");
    let plan = Plan::parse(&i).unwrap();
    let graph = plan.build(|id, _| Ok(id.into())).unwrap();
    assert_eq!(graph["138"]["inputs"]["value"], i["prompt"]);
    let mut p = json!({"selection":{"operationId":OPERATION},"environment":{"ready":true},"input":i,"mediaMetadata":[{"mediaId":"img0","kind":"image"},{"mediaId":"voice0","kind":"audio"}]});
    assert_eq!(preflight(&p)["status"], "ready");
    p["mediaMetadata"][1]["mediaId"] = json!("other");
    assert_eq!(preflight(&p)["status"], "rejected");
}
#[test]
fn cancellation_never_interrupts_a_running_or_unrelated_prompt() {
    let p = json!({"vendorTaskId":"job","resumeToken":{"requestId":"mine"}});
    let queue = json!({"queue_running":[[0,"job",{},{"client_id":"mine"}]],"queue_pending":[[1,"job",{},{"client_id":"other"}]]});
    assert!(!owned_pending(&queue, &p));
    assert!(owned_pending(
        &json!({"queue_pending":[[1,"job",{},{"client_id":"mine"}]]}),
        &p
    ));
}
#[test]
fn aspect_ratio_controls_resolution() {
    let mut i = input(1, 0);
    i["aspectRatio"] = json!("9:16");
    assert!(Plan::parse(&i).is_err());
    i["resolution"] = json!("480x864");
    assert!(Plan::parse(&i).is_ok());
}
#[test]
fn all_declared_sizes_align_with_the_local_h3_latent_grid() {
    let schema: Value = serde_json::from_str(INPUT_SCHEMA).unwrap();
    for r in schema["properties"]["resolution"]["enum"]
        .as_array()
        .unwrap()
    {
        let rules: Vec<_> = schema["allOf"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|rule| {
                rule["then"]["properties"]["resolution"]["enum"]
                    .as_array()
                    .unwrap()
                    .contains(r)
            })
            .collect();
        assert_eq!(rules.len(), 1);
        let mut i = input(7, 1);
        i["aspectRatio"] = rules[0]["if"]["properties"]["aspectRatio"]["const"].clone();
        i["resolution"] = r.clone();
        let plan = Plan::parse(&i).unwrap();
        assert_eq!((plan.width % 32, plan.height % 32), (0, 0));
        let graph = plan.build(|id, _| Ok(id.to_owned())).unwrap();
        let consumer = &graph["136"]["inputs"];
        assert_eq!(consumer["audio_vae"], json!(["120", 0]));
        assert_eq!(consumer["width"], plan.width);
        assert_eq!(consumer["height"], plan.height);
    }
}
