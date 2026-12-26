use super::*;

const PREVIEW: &str = "kling-4.5-preview";
const TEXT: &str = "kling45-video-text";
const DRAFT: &str = "kling45-video-draft";

#[test]
fn preview_operations_lead_the_video_picker_with_versioned_labels() {
    let caps = contracts::capabilities();
    let rows = caps["capabilityContracts"].as_array().unwrap();
    for (row, label) in rows.iter().take(4).zip([
        "可灵 4.5 文生视频",
        "可灵 4.5 首帧生视频",
        "可灵 4.5 首尾帧生视频",
        "可灵 4.5 · 样片转正",
    ]) {
        assert_eq!(row["modelIds"][0], PREVIEW);
        assert_eq!(row["operations"][0]["label"], label);
    }
    assert_eq!(rows[4]["modelIds"][0], "kling-4.0");
}

#[test]
fn text_and_draft_have_distinct_wire_bodies_and_billing_duration() {
    let mut p = video_payload(
        TEXT,
        PREVIEW,
        json!({"inputMode":"text_to_video","prompt":"测试","durationSeconds":5,"aspectRatio":"21:9","promptMode":"precision","resolution":"480p","watermarkEnabled":true}),
        json!([]),
    );
    let mut host = Fixture {
        draft: true,
        ..Fixture::default()
    };
    let accepted = video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    assert_eq!(
        host.posted_url.unwrap(),
        format!("{API}/text-to-video/kling-4.5-preview")
    );
    host.posted_url = None;
    let body = host.posted.take().unwrap();
    assert_eq!(body["prompt"], "测试");
    assert!(body.get("contents").is_none());
    assert_eq!(
        body["settings"],
        json!({"duration":5,"aspect_ratio":"21:9","prompt_mode":"precision","resolution":"480p"})
    );
    assert_eq!(body["options"]["watermark_info"]["enabled"], true);
    p["vendorTaskId"] = accepted["vendorTaskId"].clone();
    p["resumeToken"] = accepted["resumeToken"].clone();
    let result = video::query(&mut host, &invocation("query", &p), &p).unwrap();
    assert_eq!(result["data"]["remoteTaskId"], "task-71");
    assert_eq!(result["data"]["draftId"], "draft_123");
    assert_eq!(result["data"]["draftExpiresAt"], 1796781696000u64);
    assert_eq!(result["data"]["publicFields"][0]["key"], "draftId");
    assert_eq!(result["data"]["publicFields"][1]["format"], "timestamp_ms");
    assert_eq!(result["data"]["actualDuration"], "4.7");
    assert_eq!(result["usage"]["measurements"][1]["amount"], "5");
    p["operationId"] = video_contract(DRAFT)["operations"][0]["id"].clone();
    assert!(video::query(&mut host, &invocation("query", &p), &p).is_err());

    let mut final_p = video_payload(
        DRAFT,
        PREVIEW,
        json!({"inputMode":"text_to_video","sourceRef":result["data"]["draftId"],"resolution":"1080p"}),
        json!([]),
    );
    let mut final_host = Fixture::default();
    let accepted =
        video::submit(&mut final_host, &invocation("submit", &final_p), &final_p).unwrap();
    assert_eq!(
        final_host.posted_url.take().unwrap(),
        format!("{API}/draft-to-video/kling-4.5-preview")
    );
    let mut body = final_host.posted.take().unwrap();
    assert!(body["options"].take().is_object());
    assert_eq!(body["draft_id"], "draft_123");
    assert_eq!(body["settings"], json!({"resolution":"1080p"}));
    assert_eq!(body.as_object().unwrap().len(), 3);
    final_p["vendorTaskId"] = accepted["vendorTaskId"].clone();
    final_p["resumeToken"] = accepted["resumeToken"].clone();
    let result = video::query(&mut final_host, &invocation("query", &final_p), &final_p).unwrap();
    assert!(result["data"].get("draftId").is_none());
    assert!(result["data"].get("publicFields").is_none());
    for value in [
        json!({"inputMode":"text_to_video","sourceRef":"draft_123","resolution":"480p"}),
        json!({"inputMode":"text_to_video","sourceRef":"draft_123","resolution":"1080p","prompt":"draft_123"}),
        json!({"inputMode":"text_to_video","sourceRef":"a b","resolution":"1080p"}),
        json!({"inputMode":"text_to_video","prompt":"draft_123","resolution":"480p"}),
        json!({"inputMode":"text_to_video","prompt":"https://invalid"}),
        json!({"inputMode":"text_to_video","prompt":"a b"}),
    ] {
        assert!(video::material(&final_p, &value).is_err());
    }
}

#[test]
fn preview_bounds_and_mixed_prompt_weights_are_independent_of_v4() {
    let mut input = json!({"inputMode":"text_to_video","prompt":"a"});
    let p = video_payload(TEXT, PREVIEW, input.clone(), json!([]));
    assert_eq!(
        video::material(&p, &input).unwrap()["settings"],
        json!({"aspect_ratio":"adaptive","duration":30,"resolution":"1080p","prompt_mode":"director"})
    );
    input["durationSeconds"] = json!(-1);
    assert!(video::material(&p, &input).unwrap()["settings"]
        .get("duration")
        .is_none());
    for n in [3, 45] {
        input["durationSeconds"] = json!(n);
        assert_eq!(
            video::material(&p, &input).unwrap()["settings"]["duration"],
            n
        );
    }
    for n in [json!(2), json!(46), json!(4.5), json!("5")] {
        input["durationSeconds"] = n;
        assert!(video::material(&p, &input).is_err());
    }
    input["durationSeconds"] = json!(5);
    for (k, v) in [
        ("resolution", "720p"),
        ("promptMode", "auto"),
        ("aspectRatio", "5:4"),
        ("dynamicRange", "hdr"),
        ("audioMode", "native"),
    ] {
        let mut bad = input.clone();
        bad[k] = json!(v);
        assert!(video::material(&p, &bad).is_err());
    }
    for text in [
        "a".repeat(52000),
        "字".repeat(22000),
        format!("{}{}", "x".repeat(26000), "字".repeat(11000)),
    ] {
        input["prompt"] = json!(text);
        assert!(video::material(&p, &input).is_ok());
        input["prompt"] = json!(format!("{text}a"));
        assert!(video::material(&p, &input).is_err());
    }
}
#[test]
fn preview_frames_require_first_and_never_send_aspect_ratio() {
    for (op, mode, pair) in [
        ("kling45-video-first-frame", "image_to_video", false),
        ("kling45-video-first-last-frame", "first_last_frame", true),
    ] {
        let mut input =
            json!({"inputMode":mode,"prompt":"测试","firstFrame":["first"],"durationSeconds":45});
        let mut media = vec![
            json!({"id":"first","kind":"image","mime":"image/png","handle":"first-handle","byteLength":"3"}),
        ];
        if pair {
            input["lastFrame"] = json!(["last"]);
            media.push(json!({"id":"last","kind":"image","mime":"image/jpeg","handle":"last-handle","byteLength":"3"}));
        }
        let p = video_payload(op, PREVIEW, input.clone(), json!(media));
        let mut host = Fixture::default();
        video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
        assert_eq!(
            host.posted_url.unwrap(),
            format!("{API}/image-to-video/kling-4.5-preview")
        );
        let body = host.posted.unwrap();
        assert_eq!(
            body["settings"],
            json!({"duration":45,"resolution":"1080p","prompt_mode":"director"})
        );
        assert_eq!(body["contents"][0]["type"], "prompt");
        assert_eq!(body["contents"][1]["type"], "first_frame");
        assert_eq!(body["contents"][1]["id"], "image_1");
        if pair {
            assert_eq!(body["contents"][2]["type"], "last_frame");
        }
        let mut bad = input.clone();
        bad["firstFrame"] = json!([]);
        assert!(video::material(&p, &bad).is_err());
        input["aspectRatio"] = json!("16:9");
        assert!(video::material(&p, &input).is_err());
    }
}
