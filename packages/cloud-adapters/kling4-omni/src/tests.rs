use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};

fn invocation(operation: &str, payload: &Value) -> Invocation {
    serde_json::from_value(json!({
        "protocolVersion": 2,
        "operation": operation,
        "profileId": "test",
        "bindingId": "test",
        "capabilitySlot": "video",
        "requestId": "test-request",
        "budgetMs": 10000,
        "negotiatedVersion": 2,
        "enabledFeatures": [],
        "payloadJson": payload.to_string()
    }))
    .unwrap()
}

fn video_contract(local_id: &str) -> Value {
    let caps = contracts::capabilities();
    caps["capabilityContracts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["localId"] == local_id)
        .unwrap()
        .clone()
}

fn video_payload(local_id: &str, model: &str, input: Value, media: Value) -> Value {
    let contract = video_contract(local_id);
    let op = &contract["operations"][0];
    let selection = json!({
        "schemaVersion": 2,
        "modelId": model,
        "capabilityKey": contract["capabilityKey"],
        "operationId": op["id"],
        "operationVersion": 1,
        "inputSchemaDigest": op["inputSchema"]["digest"],
        "input": input,
        "media": media,
        "uploads": [],
        "configuration": {
            "endpointBaseUrl": API,
            "credentialRef": "managed-test-key"
        }
    });
    if selection["capabilityKey"] == "video.speech" { return selection; }
    let mat = video::material(&selection, &selection["input"]).unwrap();
    let mut payload = selection;
    payload["preparation"] = json!({"material": mat});
    payload
}

#[derive(Default)]
struct Fixture {
    calls: Vec<Value>,
    staged: Vec<u8>,
    posted: Option<Value>,
    posted_url: Option<String>,
    checkpoint: Option<Value>,
    unknown_submit: bool,
    deny_download: bool,
    nested_video_output: bool,
    draft: bool,
    signatures: usize,
}

fn buffered(body: Value) -> Value {
    json!({
        "status": 200,
        "headers": [],
        "payload": {"kind": "buffered", "bytes": body.to_string().into_bytes()}
    })
}

const BINDING: &str = r#"{"url":"https://media.example.test/src.mp4?sig=fake"}"#;
fn binding_lease() -> Value {
    json!({"id":"repaintBinding","kind":"file","mime":"application/octet-stream",
        "handle":"binding","byteLength":BINDING.len().to_string()})
}

impl Host for Fixture {
    fn call(&mut self, request: HostPortCallV2) -> core::result::Result<Value, HostError> {
        let request = serde_json::to_value(request).unwrap();
        let args = &request["args"];
        self.calls.push(request.clone());
        Ok(match request["method"].as_str().unwrap() {
            "host-credential.sign" => {
                self.signatures += 1;
                json!(format!("synthetic.video.{}", self.signatures))
            }
            "host-checkpoint.read" => json!({
                "revision": "0",
                "valueJson": json!({
                    "revision": "0",
                    "requestId": "test-request",
                    "requestDigest": "fixture",
                    "state": "acceptance_unknown",
                    "vendorTaskId": null,
                    "resumeToken": null,
                    "result": null
                }).to_string()
            }),
            "host-checkpoint.write" => {
                assert_eq!(args["expectedRevision"], "0");
                self.checkpoint =
                    Some(serde_json::from_str(args["valueJson"].as_str().unwrap()).unwrap());
                json!({"revision": "1"})
            }
            "host-media.info" if args["handle"] == "binding" => binding_lease(),
            "host-media.read" if args["handle"] == "binding" => json!(BINDING.as_bytes()),
            "host-media.info" if args["handle"] == "image-handle" => json!({
                "id": "photo",
                "kind": "image",
                "mime": "image/png",
                "fileName": "source.png",
                "byteLength": "1100001",
                "width": 1024,
                "height": 768
            }),
            "host-media.info" if args["handle"] == "speech-handle" => json!({
                "id":"speech","kind":"audio","mime":"audio/wav","durationMs":"5000",
                "byteLength":"3","sha256":"a".repeat(64)
            }),
            "host-media.info" if args["handle"] == "first-handle" => json!({
                "id": "first",
                "kind": "image",
                "mime": "image/png",
                "fileName": "first.png",
                "byteLength": "3",
                "width": 1024,
                "height": 768
            }),
            "host-media.info" if args["handle"] == "last-handle" => json!({
                "id": "last",
                "kind": "image",
                "mime": "image/jpeg",
                "fileName": "last.jpg",
                "byteLength": "3",
                "width": 1024,
                "height": 768
            }),
            "host-media.info" => json!({
                "id": "result",
                "kind": "video",
                "mime": "video/mp4",
                "fileName": "result.mp4",
                "byteLength": "100",
                "durationMs": "5000",
                "width": 1920,
                "height": 1080
            }),
            "host-media.create" => json!("staged-json"),
            "host-media.read" => {
                let handle = args["handle"].as_str().unwrap();
                if handle == "first-handle" {
                    json!([1u8, 2u8, 3u8])
                } else if handle == "last-handle" {
                    json!([4u8, 5u8, 6u8])
                } else {
                    let count = args["maxBytes"].as_u64().unwrap();
                    assert!(count <= 48 * 1024);
                    json!(alloc::vec![19u8; count as usize])
                }
            }
            "host-media.write" => {
                let bytes: Vec<u8> = serde_json::from_value(args["bytes"].clone()).unwrap();
                assert!(bytes.len() <= 64 * 1024);
                self.staged.extend(bytes);
                Value::Null
            }
            "host-media.finish" | "host-media.release" => Value::Null,
            "host-http.execute" => {
                let plan = &args["plan"];
                if plan["method"] == "POST" {
                    self.posted_url = plan["url"].as_str().map(ToString::to_string);
                    assert_eq!(args["credential"], "managed-test-key");
                    let bytes = if plan["body"]["kind"] == "media" {
                        assert_eq!(plan["body"]["handle"], "staged-json");
                        self.staged.clone()
                    } else {
                        serde_json::from_value(plan["body"]["bytes"].clone()).unwrap()
                    };
                    self.posted = Some(serde_json::from_slice(&bytes).unwrap());
                    if plan["url"] == format!("{API}/v1/videos/avatar/image2video") {
                        buffered(json!({"code":0,"data":{"task_id":"av-1","task_status":"submitted"}}))
                    } else if self.unknown_submit {
                        buffered(json!({"code": 0, "data": {}}))
                    } else {
                        buffered(json!({"code": 0, "data": {"id": "task-71", "status": "submitted"}}))
                    }
                } else if plan["url"].as_str().is_some_and(|u| u.contains("/v1/general/")) {
                    assert_eq!(plan["method"],"GET");
                    assert_eq!(args["credential"],"managed-test-key");
                    let custom = plan["url"].as_str().unwrap().contains("custom-voices");
                    let id = if custom {"123"} else {"456"};
                    buffered(json!({"code":0,"data":[{"task_result":{"voices":[{"voice_id":id,"voice_name":"角色"}]}}]}))
                } else if plan["url"] == format!("{API}/v1/videos/avatar/image2video/av-1") {
                    buffered(json!({"code":0,"data":{"task_id":"av-1","task_status":"succeed",
                        "final_unit_deduction":"1.5",
                        "task_result":{"videos":[{"url":"https://v2-kling.klingai.com/av.mp4"}]}}}))
                } else if plan["url"]
                    .as_str()
                    .is_some_and(|u| u.ends_with("/tasks?task_ids=task-71"))
                {
                    let output = if self.draft { json!({"type":"video","id":"draft_123","expires_at":1796781696000u64,"url":"https://v2-kling.klingai.com/result.mp4","duration":"4.7"}) } else if self.nested_video_output {
                        json!({"type": "video", "video": {"url": "https://v4-fdl.kechuangai.com/result.mp4?sig=synthetic", "duration": "8.0"}})
                    } else {
                        json!({"type": "video", "url": "https://p2-kling.klingai.com/result.mp4?sig=synthetic", "duration": "5.0"})
                    };
                    buffered(json!({
                        "code": 0,
                        "data": [{
                            "id": "task-71",
                            "status": "succeeded",
                            "outputs": [output],
                            "usage": {"input_duration": "3", "output_duration": "5"}
                        }]
                    }))
                } else {
                    assert!(args["credential"].is_null());
                    assert_eq!(plan["generatedHeaders"], json!([]));
                    assert_eq!(
                        plan["headers"],
                        json!([{"name": "Referer", "value": "https://www.klingai.com/"}])
                    );
                    json!({
                        "status": if self.deny_download { 403 } else { 200 },
                        "headers": [],
                        "payload": {"kind": "media", "handle": "video-handle"}
                    })
                }
            }
            other => panic!("unexpected port: {other}"),
        })
    }
}

#[test]
fn capabilities_declare_model_specific_video_and_image_operations() {
    let caps = contracts::capabilities();
    let list = caps["capabilityContracts"].as_array().unwrap();
    assert_eq!(list.len(), 26);
    assert_eq!(
        list.iter()
            .filter(|c| c["capabilityKey"] == "video.generate")
            .count(),
        17
    );
    assert_eq!(
        list.iter()
            .filter(|c| c["capabilityKey"] == "image.generate")
            .count(),
        7
    );
    assert!(list
        .iter()
        .filter(|c| c["capabilityKey"] != "video.edit" && c["capabilityKey"] != "video.speech")
        .all(|c| c["operations"][0]["inputProfile"] == "operation-input-v1"));
    assert!(!list.iter().any(|c| c["localId"] == "kling4-video-first-last-frame-flash"));
}

#[test]
fn submit_and_query_use_frozen_task_and_never_send_key_to_media_origin() {
    let mut host = Fixture {
        nested_video_output: true,
        ..Fixture::default()
    };
    let mut p = video_payload(
        "kling4-video-text",
        "kling-4.0",
        json!({
            "inputMode": "text_to_video",
            "prompt": "雨夜赛博霓虹街道",
            "durationSeconds": -1,
            "resolution": "4k",
            "dynamicRange": "hdr",
            "aspectRatio": "21:9",
            "watermarkEnabled": false
        }),
        json!([]),
    );
    let accepted = video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    assert_eq!(accepted["vendorTaskId"], "task-71");
    assert_eq!(
        host.posted_url.as_deref(),
        Some("https://api-beijing.klingai.com/omni-video/kling-4.0")
    );
    let sent = host.posted.as_ref().unwrap();
    assert!(sent["settings"].get("duration").is_none());
    assert_eq!(sent["settings"]["resolution"], "4k");
    assert_eq!(sent["settings"]["dynamic_range"], "hdr");
    assert_eq!(sent["settings"]["aspect_ratio"], "21:9");
    assert_eq!(host.checkpoint.as_ref().unwrap()["state"], "accepted");

    p["vendorTaskId"] = accepted["vendorTaskId"].clone();
    p["resumeToken"] = accepted["resumeToken"].clone();
    host.deny_download = true;
    assert!(video::query(&mut host, &invocation("query", &p), &p)
        .unwrap_err()
        .retryable);
    host.deny_download = false;
    let result = video::query(&mut host, &invocation("query", &p), &p).unwrap();
    assert_eq!(result["status"], "succeeded");
    assert_eq!(result["outputs"][0]["media"]["kind"], "video");
    assert_eq!(result["data"]["actualDuration"], "8.0");
    assert_eq!(result["usage"]["measurements"].as_array().unwrap().len(), 2);
}

#[test]
fn flash_sends_its_own_specs_and_accepts_an_old_frozen_query() {
    let mut host = Fixture { nested_video_output: true, ..Fixture::default() };
    let mut payload = video_payload("kling4-video-text-flash", "kling-4.0-flash", json!({
        "inputMode": "text_to_video", "prompt": "测试可灵 Flash", "durationSeconds": 20,
        "aspectRatio": "3:4"
    }), json!([]));
    let accepted = video::submit(&mut host, &invocation("submit", &payload), &payload).unwrap();
    assert_eq!(host.posted.as_ref().unwrap()["settings"], json!({
        "resolution":"720p", "aspect_ratio":"3:4", "duration":20, "audio":"native"
    }));
    payload["input"]["durationSeconds"] = json!(21);
    assert_eq!(video::material(&payload, &payload["input"]).unwrap_err().0, "/durationSeconds");
    payload["input"]["durationSeconds"] = json!(20);
    payload["input"]["resolution"] = json!("1080p");
    assert_eq!(video::material(&payload, &payload["input"]).unwrap_err().0, "/resolution");
    let mut token = accepted["resumeToken"].clone();
    let original = video_contract("kling4-video-text");
    payload["operationId"] = original["operations"][0]["id"].clone();
    token["operationId"] = payload["operationId"].clone();
    payload["resumeToken"] = token;
    payload["vendorTaskId"] = accepted["vendorTaskId"].clone();
    assert_eq!(video::query(&mut host, &invocation("query", &payload), &payload).unwrap()["status"], "succeeded");
}

#[test]
fn flash_model_and_singapore_endpoint_and_jwt_mode_work_cleanly() {
    let mut host = Fixture::default();
    let mut p = video_payload(
        "kling4-video-first-frame-flash",
        "kling-4.0-flash",
        json!({
            "inputMode": "image_to_video",
            "prompt": "从 @image_1 开始推进镜头",
            "durationSeconds": 8,
            "resolution": "720p",
            "dynamicRange": "sdr",
            "aspectRatio": "adaptive",
            "firstFrame": ["first"]
        }),
        json!([
            {"id": "first", "kind": "image", "mime": "image/png", "handle": "first-handle", "byteLength": "3"}
        ]),
    );
    p["configuration"]["endpointBaseUrl"] = json!("https://api-singapore.klingai.com");
    p["configuration"]["credentialMode"] = json!("jwt-hs256");

    let accepted = video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    assert_eq!(
        host.posted_url.as_deref(),
        Some("https://api-singapore.klingai.com/omni-video/kling-4.0-flash")
    );
    let sent = host.posted.as_ref().unwrap();
    assert_eq!(sent["contents"][1]["type"], "first_frame");
    assert_eq!(sent["contents"][1]["id"], "image_1");
    assert_eq!(sent["contents"].as_array().unwrap().len(), 2);
    assert_eq!(sent["settings"]["duration"], 8);
    assert!(sent["settings"].get("dynamic_range").is_none());

    p["vendorTaskId"] = accepted["vendorTaskId"].clone();
    p["resumeToken"] = accepted["resumeToken"].clone();
    assert_eq!(
        video::query(&mut host, &invocation("query", &p), &p).unwrap()["status"],
        "succeeded"
    );
    assert_eq!(host.signatures, 2);
}

#[test]
fn omni_and_edit_assemble_multimodal_assets_and_enforce_official_rules() {
    let mut host = Fixture::default();
    let p = video_payload(
        "kling4-video-omni",
        "kling-4.0",
        json!({
            "inputMode": "reference_to_video",
            "prompt": "按 @cam 运镜，让 @hero 说台词，保留 @image_1 首帧和 @image_2 尾帧",
            "durationSeconds": 10,
            "resolution": "1080p",
            "dynamicRange": "hdr",
            "aspectRatio": "16:9",
            "firstFrame": ["first"],
            "lastFrame": ["last"],
            "featureVideoSources": "cam=https://cdn.example.com/camera.mp4",
            "elementIds": "hero=el_12345",
            "voiceIds": "narrator=vc_999",
            "audioMode": "native"
        }),
        json!([
            {"id": "first", "kind": "image", "mime": "image/png", "handle": "first-handle", "byteLength": "3"},
            {"id": "last", "kind": "image", "mime": "image/jpeg", "handle": "last-handle", "byteLength": "3"}
        ]),
    );
    video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    let sent = host.posted.as_ref().unwrap();
    assert_eq!(sent["contents"][1]["type"], "first_frame");
    assert_eq!(sent["contents"][2]["type"], "last_frame");
    assert_eq!(
        sent["contents"][3],
        json!({"type": "feature_video", "id": "cam", "url": "https://cdn.example.com/camera.mp4"})
    );
    assert_eq!(
        sent["contents"][4],
        json!({"type": "element", "id": "hero", "element_id": "el_12345"})
    );
    assert_eq!(
        sent["contents"][5],
        json!({"type": "voice", "id": "narrator", "voice_id": "vc_999"})
    );

    // Original audio + voice must be rejected in preflight.
    let contract = video_contract("kling4-video-omni");
    let op = &contract["operations"][0];
    let bad = json!({
        "environment": {"ready": true},
        "requestDigest": "req-1",
        "selection": {
            "modelId": "kling-4.0",
            "capabilityKey": "video.generate",
            "operationId": op["id"],
            "operationVersion": 1,
            "inputSchemaDigest": op["inputSchema"]["digest"]
        },
        "input": {
            "inputMode": "reference_to_video",
            "prompt": "测试互斥",
            "featureVideoSources": "https://cdn.example.com/v.mp4",
            "voiceIds": "vc_1",
            "audioMode": "original"
        }
    });
    let pre = video::preflight(&bad);
    assert_eq!(pre["status"], "rejected");
    assert_eq!(pre["diagnostics"][0]["fieldPointer"], "/audioMode");

    // 720p + HDR must be rejected.
    let mut bad_hdr = bad.clone();
    bad_hdr["input"] = json!({
        "inputMode": "reference_to_video",
        "prompt": "测试 HDR 门禁",
        "resolution": "720p",
        "dynamicRange": "hdr",
        "featureVideoSources": "https://cdn.example.com/v.mp4"
    });
    let pre_hdr = video::preflight(&bad_hdr);
    assert_eq!(pre_hdr["status"], "rejected");
    assert_eq!(pre_hdr["diagnostics"][0]["fieldPointer"], "/dynamicRange");

    // Video edit requires baseVideoSource and emits base_video.
    let mut edit_host = Fixture::default();
    let edit_p = video_payload(
        "kling4-video-edit-flash",
        "kling-4.0-flash",
        json!({
            "inputMode": "video_edit",
            "prompt": "把 @video_1 中的天气改为暴风雪",
            "baseVideoSource": "https://cdn.example.com/source.mp4",
            "audioMode": "original"
        }),
        json!([]),
    );
    video::submit(&mut edit_host, &invocation("submit", &edit_p), &edit_p).unwrap();
    let edit_sent = edit_host.posted.unwrap();
    assert_eq!(
        edit_sent["contents"][1],
        json!({"type": "base_video", "id": "video_1", "url": "https://cdn.example.com/source.mp4"})
    );
    assert_eq!(edit_sent["settings"]["audio"], "original");
}

#[test]
fn large_reference_body_is_chunked_and_preserves_original_bytes() {
    let mut host = Fixture::default();
    let p = video_payload(
        "kling4-video-multi-image",
        "kling-4.0",
        json!({
            "inputMode": "multi_image_to_video",
            "prompt": "参考 @image_1",
            "durationSeconds": 5,
            "resolution": "1080p",
            "aspectRatio": "16:9",
            "referenceImages": ["photo"]
        }),
        json!([{
            "id": "photo",
            "kind": "image",
            "mime": "image/png",
            "fileName": "source.png",
            "handle": "image-handle",
            "byteLength": "1100001"
        }]),
    );
    video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    let sent = host.posted.unwrap();
    assert_eq!(sent["contents"][1]["id"], "image_1");
    assert_eq!(
        STANDARD
            .decode(sent["contents"][1]["url"].as_str().unwrap())
            .unwrap(),
        alloc::vec![19u8; 1100001]
    );
    assert!(sent.get("model_name").is_none());
}

#[test]
fn missing_task_id_preserves_unknown_and_local_rejection_never_posts() {
    let mut host = Fixture {
        unknown_submit: true,
        ..Fixture::default()
    };
    let mut p = video_payload(
        "kling4-video-text",
        "kling-4.0",
        json!({
            "inputMode": "text_to_video",
            "prompt": "测试未知受理",
            "durationSeconds": 5
        }),
        json!([]),
    );
    assert_eq!(
        video::submit(&mut host, &invocation("submit", &p), &p)
            .unwrap_err()
            .code,
        "ACCEPTANCE_UNKNOWN"
    );
    assert!(host.checkpoint.is_none());
    host.calls.clear();
    p["input"]["durationSeconds"] = json!(31);
    assert_eq!(
        video::submit(&mut host, &invocation("submit", &p), &p)
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
    assert_eq!(host.checkpoint.unwrap()["state"], "rejected");
    assert!(host
        .calls
        .iter()
        .all(|c| c["method"] != "host-http.execute"));
}

fn repaint_payload() -> Value {
    let contract = video_contract("repaint");
    let op = &contract["operations"][0];
    assert_eq!(op["label"], "视频重绘");
    assert_eq!(contract["capabilityKey"], "video.edit");
    json!({
        "modelId":"kling-4.0","operationId":op["id"],"operationVersion":op["version"],
        "capabilityKey":contract["capabilityKey"],"inputSchemaDigest":op["inputSchema"]["digest"],
        "input":{"source":{"mediaId":"source"},"sourceRange":{"mediaId":"source","startMs":0,"endMs":8500},
            "prompt":"改成蓝色","width":1280,"height":720,"fps":24,"audio":"source","advanced":{"resolution":"720p"}},
        "configuration":{"endpointBaseUrl":API,"credentialRef":"managed-test-key"},
        "media":[{"id":"source","kind":"video","handle":"clip"},binding_lease()]
    })
}

#[test]
fn repaint_sends_one_managed_source_and_resumes_without_its_url() {
    let mut p = repaint_payload();
    let mut host = Fixture::default();
    let accepted = video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    let sent = host.posted.as_ref().unwrap();
    assert_eq!(
        sent["contents"],
        json!([
            {"type":"prompt","text":"编辑 @video_1。改成蓝色"},
            {"type":"base_video","id":"video_1","url":"https://media.example.test/src.mp4?sig=fake"}
        ])
    );
    assert_eq!(
        sent["settings"],
        json!({"resolution":"720p","aspect_ratio":"adaptive","audio":"original","duration":9})
    );
    assert!(!host
        .checkpoint
        .as_ref()
        .unwrap()
        .to_string()
        .contains("sig=fake"));
    p["vendorTaskId"] = accepted["vendorTaskId"].clone();
    p["resumeToken"] = accepted["resumeToken"].clone();
    p["media"] = json!([]);
    assert_eq!(
        video::query(&mut host, &invocation("query", &p), &p).unwrap()["status"],
        "succeeded"
    );
    p["modelId"] = json!("kling-4.0-flash");
    assert!(video::query(&mut host, &invocation("query", &p), &p).is_err());
}

#[test]
fn repaint_binds_only_selected_images_and_rejects_bad_range_or_missing_lease() {
    let mut p = repaint_payload();
    p["input"]["outfitImage"] = json!({"mediaId":"outfitImage"});
    let mat = video::material(&p, &p["input"]).unwrap();
    assert_eq!(mat["prompt"], "编辑 @video_1。服装图 @image_1。改成蓝色");
    p["input"]["backgroundImage"] = json!({"mediaId":"backgroundImage"});
    let mat = video::material(&p, &p["input"]).unwrap();
    assert_eq!(
        mat["prompt"],
        "编辑 @video_1。背景图 @image_1。服装图 @image_2。改成蓝色"
    );
    assert_eq!(mat["images"][1]["mediaId"], "outfitImage");
    for ms in [2999, 3000, 30000, 30001] {
        p["input"]["sourceRange"]["endMs"] = json!(ms);
        assert_eq!(
            video::material(&p, &p["input"]).is_ok(),
            (3000..=30000).contains(&ms)
        );
    }
    let mut p = repaint_payload();
    p["media"].as_array_mut().unwrap().pop();
    p["input"]["baseVideoSource"] = json!("https://media.example.test/untrusted.mp4");
    let mut host = Fixture::default();
    assert!(video::submit(&mut host, &invocation("submit", &p), &p).is_err());
    assert!(host.posted.is_none());
}

#[test]
fn keyframes_preserve_order_and_reject_flash_or_eleven_images() {
    let mut p = video_payload("kling4-video-keyframes", "kling-4.0", json!({
        "inputMode":"reference_to_video", "prompt":"镜头推进", "firstFrame":["a"],
        "middleFrames":["b","c"], "lastFrame":["d"]
    }), json!([]));
    let mat = video::material(&p, &p["input"]).unwrap();
    assert_eq!(mat["images"], json!([
        {"type":"first_frame","id":"image_1","mediaId":"a"},
        {"type":"middle_frame","id":"image_2","mediaId":"b"},
        {"type":"middle_frame","id":"image_3","mediaId":"c"},
        {"type":"last_frame","id":"image_4","mediaId":"d"}
    ]));
    p["modelId"] = json!("kling-4.0-flash");
    assert!(video::material(&p, &p["input"]).is_err());
    p["modelId"] = json!("kling-4.0");
    p["input"]["middleFrames"] = json!(["1","2","3","4","5","6","7","8"]);
    assert!(video::material(&p, &p["input"]).is_ok());
    p["input"]["middleFrames"].as_array_mut().unwrap().push(json!("9"));
    assert!(video::material(&p, &p["input"]).is_err());
}

#[test]
fn last_frame_only_submits_original_and_rejects_missing_frame() {
    let mut p = video_payload("kling4-video-last-frame", "kling-4.0", json!({
        "inputMode":"last_frame_only", "prompt":"落日在画面右侧", "lastFrame":["last"]
    }), json!([{"id":"last","kind":"image","mime":"image/jpeg","handle":"last-handle","byteLength":"3"}]));
    let mut host = Fixture::default();
    video::submit(&mut host, &invocation("submit", &p), &p).unwrap();
    assert_eq!(host.posted.unwrap()["contents"][1]["type"], "last_frame");
    p["input"]["lastFrame"] = json!([]);
    assert!(video::material(&p, &p["input"]).is_err());
}

#[test]
fn package_exhaustion_is_not_a_bad_key_or_a_rate_limit() {
    let exhausted = api_failure(429, Some(1102));
    assert_eq!(exhausted.vendor_code.as_deref(), Some("1102"));
    assert_eq!(exhausted.code, "RESOURCE_UNAVAILABLE");
    assert!(!exhausted.retryable);
    assert_eq!(api_failure(401, Some(1002)).code, "UNAUTHORIZED");
    assert_eq!(api_failure(429, Some(1302)).code, "RATE_LIMITED");
}

#[test]
fn driving_audio_preserves_recording_and_resumes_without_resending() {
    let mut p = video_payload("driving-audio","kling-avatar",json!({
        "schemaVersion":1,"portrait":[{"mediaId":"first"}],"drivingAudio":[{"mediaId":"speech"}],
        "audio":{"durationMs":5000,"sampleRateHz":48000,"channels":1,"sha256":"a".repeat(64)},
        "instruction":"微笑","parameters":{"mode":"pro"}
    }),json!([
        {"id":"first","kind":"image","mime":"image/png","handle":"first-handle","byteLength":"3"},
        {"id":"speech","kind":"audio","mime":"audio/wav","handle":"speech-handle","byteLength":"3"}
    ]));
    p["capabilityKey"]=json!("video.speech");
    p["environmentReady"]=json!(true);
    p["requestDigest"]=json!("e".repeat(64));
    let report=video_speech::preflight(&p).unwrap();
    assert_eq!(report["specification"]["videoSpecMode"], "measured");
    assert!(report["specification"].get("fps").is_none());
    let mut host=Fixture::default();
    let accepted=video_speech::submit(&mut host,&invocation("submit",&p),&p).unwrap();
    assert_eq!(host.posted.unwrap_or_default(),json!({
        "image":"AQID","sound_file":STANDARD.encode([19u8;3]),"prompt":"微笑","mode":"pro"
    }));
    p["vendorTaskId"]=accepted["vendorTaskId"].clone();
    p["resumeToken"]=accepted["resumeToken"].clone();
    p["media"]=json!([]);
    let mut query=Fixture::default();
    let result=video_speech::query(&mut query,&invocation("query",&p),&p).unwrap();
    assert_eq!(result["status"],"succeeded");
    assert_eq!(result["data"]["receipt"]["drivingAudioSha256"],"a".repeat(64));
    assert_eq!(result["usage"]["measurements"][0]["amount"],"1.5");
    assert!(query.posted.is_none());
    p["vendorTaskId"]=json!("av-2");
    assert!(video_speech::query(&mut query,&invocation("query",&p),&p).is_err());
    for ms in [1999,300001] {
        p["input"]["audio"]["durationMs"]=json!(ms);
        assert!(video_speech::preflight(&p).is_err());
    }
}

mod preview;

#[test]
fn download_hosts_match_the_installation_without_expanding_credential_scope() {
    use crate::authentication::{is_allowed_download_url, ALLOWED_DOWNLOAD_HOSTS};
    let manifest: Value = serde_json::from_str(include_str!("../manifest.json")).unwrap();
    let install: Value = serde_json::from_str(include_str!("../installation-template.json")).unwrap();
    assert_eq!(manifest["requestedCapabilities"]["networkHosts"], json!(ALLOWED_DOWNLOAD_HOSTS));
    let origins: Vec<_> = ALLOWED_DOWNLOAD_HOSTS.iter().map(|h| format!("https://{h}")).collect();
    assert_eq!(install["hostConfig"]["network"]["origins"], json!(origins));
    assert_eq!(install["authentication"]["fields"][0]["origins"], json!([API]));
    for host in ALLOWED_DOWNLOAD_HOSTS {
        assert!(is_allowed_download_url(&format!("https://{host}/result?sig=synthetic")));
        for url in [
            format!("http://{host}/result"),
            format!("https://{host}.example.invalid/result"),
            format!("https://{host}@example.invalid/result"),
            format!("https://{host}:8443/result"),
        ] {
            assert!(!is_allowed_download_url(&url));
        }
    }
}

#[test]
fn bound_voices_list_and_submit_use_ids_not_display_names() {
    let mut host = Fixture::default();
    let mut p = video_payload("kling4-video-omni","kling-4.0",json!({
        "inputMode":"reference_to_video","prompt":"@voice_1 和 @voice_3 对话",
        "useVoice1":true,"voiceChoice1":"自定义 · 角色 · 123",
        "useVoice3":true,"voiceChoice3":"预置 · 角色 · 456"
    }),json!([]));
    let options = video::voices::options(&mut host,&invocation("probe",&p),&p).unwrap();
    assert_eq!(options["fields"].as_array().unwrap().len(),3);
    assert_eq!(options["fields"][0]["choices"].as_array().unwrap().len(),2);
    video::submit(&mut host,&invocation("submit",&p),&p).unwrap();
    let sent=&host.posted.unwrap()["contents"];
    assert_eq!(sent[1],json!({"type":"voice","id":"voice_1","voice_id":"123"}));
    assert_eq!(sent[2],json!({"type":"voice","id":"voice_3","voice_id":"456"}));
    p["input"]["voiceChoice3"]=json!("预置 · 角色 · unknown");
    p["preparation"]["material"]=video::material(&p,&p["input"]).unwrap();
    let mut stale=Fixture::default();
    assert!(video::submit(&mut stale,&invocation("submit",&p),&p).is_err());
    assert!(stale.posted.is_none());
    p["input"]["voiceIds"]=json!("voice_1=duplicate");
    assert!(video::material(&p,&p["input"]).is_err());
}
