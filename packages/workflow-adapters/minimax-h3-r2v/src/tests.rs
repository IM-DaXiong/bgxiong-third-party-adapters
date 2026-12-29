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
    for declaration in c["capabilityContracts"].as_array().unwrap() {
        let contract = serde_json::from_value(declaration.clone()).unwrap();
        bgx_adapter_v2_validator::validate_contract(&contract).unwrap();
    }
    let manifest: Value = serde_json::from_str(include_str!("../manifest.template.json")).unwrap();
    assert_eq!(c["pluginId"], manifest["pluginId"]);
    assert_eq!(c["pluginVersion"], manifest["version"]);
}
#[test]
fn ordered_turbo_inputs_keep_generated_dialogue() {
    for (n, m) in [(1, 0), (7, 1), (9, 3)] {
        let i = input(n, m);
        let g = Plan::parse(catalog::ALL[0], &i)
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
        assert!(Plan::parse(catalog::ALL[0], &input(n, m)).is_err());
    }
    let mut i = input(7, 1);
    i["advanced"] = json!({"audioUsage":"soundtrack_copy"});
    assert!(Plan::parse(catalog::ALL[0], &i).is_err());
}
#[test]
fn preflight_checks_voice_identity_and_never_duplicates_reference() {
    let mut i = input(1, 1);
    i["prompt"] = json!("<Audio 1> belongs to the speaker.");
    let plan = Plan::parse(catalog::ALL[0], &i).unwrap();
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
        &json!({"queue_running":[],"queue_pending":[[1,"job",{},{"client_id":"mine"}]]}),
        &p
    ));
}
#[test]
fn aspect_ratio_controls_resolution() {
    let mut i = input(1, 0);
    i["aspectRatio"] = json!("9:16");
    assert!(Plan::parse(catalog::ALL[0], &i).is_err());
    i["resolution"] = json!("480x864");
    assert!(Plan::parse(catalog::ALL[0], &i).is_ok());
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
        let plan = Plan::parse(catalog::ALL[0], &i).unwrap();
        assert_eq!((plan.width % 32, plan.height % 32), (0, 0));
        let graph = plan.build(|id, _| Ok(id.to_owned())).unwrap();
        let consumer = &graph["136"]["inputs"];
        assert_eq!(consumer["audio_vae"], json!(["120", 0]));
        assert_eq!(consumer["width"], plan.width);
        assert_eq!(consumer["height"], plan.height);
    }
}

#[test]
fn all_local_models_bind_their_exact_sampler_and_frame_roles() {
    use catalog::Mode::*;
    let catalog = capabilities();
    let contracts = catalog["capabilityContracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 13);
    let mut models = std::collections::BTreeSet::new();
    for contract in contracts {
        let op = &contract["operations"][0];
        let selection = json!({"operationId":op["id"],"modelId":contract["modelIds"][0]});
        let variant = Variant::resolve(&selection).unwrap();
        assert!(models.insert(variant.model_id()));
        assert!(Variant::resolve(&json!({"operationId":op["id"],"modelId":"wrong"})).is_err());
        let s = variant.input();
        let mut i = json!({});
        for (name, field) in s["properties"].as_object().unwrap() {
            if let Some(default) = field.get("default").or_else(|| field.get("const")) {
                i[name] = default.clone();
            }
        }
        i["prompt"] = json!("A traveler");
        for slot in op["mediaSlots"].as_array().unwrap() {
            let key = slot["inputPointer"]
                .as_str()
                .unwrap()
                .trim_start_matches('/');
            i[key] = json!([{"mediaId":key}]);
        }
        assert!(s["properties"]["prompt"].get("maxLength").is_none());
        let mut long = i.clone();
        long["prompt"] = json!("  \n");
        assert!(Plan::parse(variant, &long).is_err());
        for len in [8000, 8001, 8946, 32768] {
            let suffix = if variant.reference() {
                "<Audio 1>尾🎬"
            } else {
                "尾🎬"
            };
            long["prompt"] = json!(format!(
                "{}{suffix}",
                "长".repeat(len - suffix.chars().count())
            ));
            let graph = Plan::parse(variant, &long)
                .unwrap()
                .build(|id, _| Ok(id.into()))
                .unwrap();
            assert_eq!(
                graph["138"]["inputs"]["value"], long["prompt"],
                "{}",
                op["id"]
            );
        }
        for seconds in [1, 15, 16, 20, 30] {
            let mut draft = i.clone();
            draft["durationSeconds"] = json!(seconds);
            draft["fps"] = json!(30);
            draft["steps"] = json!(if variant.turbo { 6 } else { 60 });
            let graph = Plan::parse(variant, &draft)
                .unwrap()
                .build(|id, _| Ok(id.into()))
                .unwrap();
            assert_eq!(graph["132"]["inputs"]["value"], seconds);
            assert_eq!(graph["130"]["inputs"]["fps"], 30);
            assert_eq!(
                graph["131"]["inputs"]["expression"]
                    .as_str()
                    .unwrap()
                    .matches("* 30")
                    .count(),
                2
            );
        }
        let plan = Plan::parse(variant, &i).unwrap();
        let g = plan.build(|id, _| Ok(id.to_owned())).unwrap();
        let cond = &g["136"]["inputs"];
        assert_eq!(
            cond.get("first_frame").is_some(),
            matches!(variant.mode, First | Both)
        );
        assert_eq!(
            cond.get("last_frame").is_some(),
            matches!(variant.mode, Last | Both)
        );
        if variant.mode == Both {
            assert_eq!(cond["last_frame"], json!(["201", 0]));
        }
        assert_eq!(
            cond.get("ref_images.ref_image_0").is_some(),
            variant.reference()
        );
        assert_eq!(
            cond.get("ref_audios.ref_audio_0").is_some(),
            variant.reference()
        );
        assert_eq!(g["124"]["inputs"]["steps"], variant.steps());
        assert_eq!(g.get("141").is_some(), variant.turbo);
        assert_eq!(
            g["142"]["class_type"],
            if variant.turbo {
                "MiniMaxH3TurboSampler"
            } else {
                "KSamplerSelect"
            }
        );
        let model = if variant.fast() {
            "152"
        } else if variant.turbo {
            "141"
        } else {
            "127"
        };
        for id in ["124", "126"] {
            assert_eq!(g[id]["inputs"]["model"], json!([model, 0]));
        }
        assert_eq!(
            g["130"]["inputs"]["audio"],
            json!([
                if variant.mode == Soundtrack {
                    "300"
                } else {
                    "121"
                },
                0
            ])
        );
        if variant.mode == Soundtrack {
            i["referenceAudios"] = json!([]);
            assert!(Plan::parse(variant, &i).is_err());
        } else if !variant.reference() {
            i["referenceAudios"] = json!([{"mediaId":"unexpected"}]);
            assert!(Plan::parse(variant, &i).is_err());
        }
    }
}

#[test]
fn remote_cancel_is_scoped_to_one_queued_prompt() {
    for c in capabilities()["capabilityContracts"].as_array().unwrap() {
        assert_eq!(c["operations"][0]["execution"]["cancellation"], "remote");
    }
    let task = json!({"vendorTaskId":"job","resumeToken":{"requestId":"mine"}});
    let row = json!([1,"job",{},{"client_id":"mine"}]);
    assert!(owned_pending(
        &json!({"queue_running":[],"queue_pending":[row]}),
        &task
    ));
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

#[test]
fn original_resolution_selector_and_sampling() {
    let mut i = input(1, 0);
    i["scheduler"] = json!("karras");
    i["strength"] = json!(-0.75);
    i["lowVram"] = json!(true);
    i["denoise"] = json!(0.8);
    i["refImageSize"] = json!("max");
    for (mp, w, h) in [
        (0.3, 736, 416),
        (0.4, 864, 480),
        (0.98, 1344, 768),
        (1.0, 1376, 768),
        (1.2, 1504, 832),
    ] {
        i["customMegapixels"] = json!(mp);
        let g = Plan::parse(catalog::ALL[0], &i)
            .unwrap()
            .build(|id, _| Ok(id.into()))
            .unwrap();
        assert_eq!(g["136"]["inputs"]["width"], w);
        assert_eq!(g["136"]["inputs"]["height"], h);
        assert_eq!(g["136"]["inputs"]["ref_image_size"], "max");
        assert_eq!(g["124"]["inputs"]["scheduler"], "karras");
        assert_eq!(g["124"]["inputs"]["denoise"], 0.8);
        assert_eq!(g["141"]["inputs"]["strength"], -0.75);
        assert_eq!(g["141"]["inputs"]["low_vram"], true);
    }
    for (k, v) in [
        ("durationSeconds", json!(31)),
        ("fps", json!(121)),
        ("customMegapixels", json!(0.333)),
        ("scheduler", json!("wrong")),
        ("strength", json!(11)),
    ] {
        let mut bad = i.clone();
        bad[k] = v;
        assert!(Plan::parse(catalog::ALL[0], &bad).is_err());
    }
}
