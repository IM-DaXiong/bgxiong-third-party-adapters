use alloc::{format, string::String, vec, vec::Vec};
use bgx_adapter_v2_sdk::{host::HostError, Adapter, Host, HostPortCallV2, Invocation};
use serde_json::{json, Value};

use crate::capabilities;
use crate::parameters::{MODEL, OPERATIONS, PLUGIN};
use crate::RunningHubMagi2;

struct Fixture {
    calls: Vec<Value>,
    media: Value,
    upload: Value,
    submit: Value,
    query: Value,
    download: Value,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            media: json!({}),
            upload: json!({"code":0,"data":{"download_url":"https://rh-images.example.test/a.png","fileName":"openapi/a.png"}}),
            submit: json!({"taskId":"task-1","status":"RUNNING","errorCode":"","errorMessage":"","results":null,"clientId":"","promptTips":""}),
            query: json!({"taskId":"task-1","status":"SUCCESS","errorCode":"","errorMessage":"","results":[{"url":"https://rh-images.example.test/out.mp4","outputType":"mp4"}],"clientId":"","promptTips":""}),
            download: json!({"status":200,"payload":{"handle":"out"}}),
        }
    }
}

fn invocation(operation: &str, payload: &Value) -> Invocation {
    serde_json::from_value(json!({
        "protocolVersion":2,
        "operation":operation,
        "profileId":"dev",
        "capabilitySlot":"generic",
        "requestId":"req-1",
        "budgetMs":60000,
        "payloadJson":payload.to_string(),
        "bindingId":"dev",
        "negotiatedVersion":2,
        "enabledFeatures":[]
    }))
    .unwrap()
}

fn http_json(value: &Value) -> Value {
    json!({"status":200,"payload":{"bytes":serde_json::to_vec(value).unwrap()}})
}

impl Host for Fixture {
    fn call(&mut self, call: HostPortCallV2) -> core::result::Result<Value, HostError> {
        let call = serde_json::to_value(call).unwrap();
        self.calls.push(call.clone());
        let method = call["method"].as_str().unwrap();
        let args = &call["args"];
        match method {
            "host-media.info" if args["handle"] == "out" => Ok(json!({
                "id":"out","kind":"video","mime":"video/mp4","fileName":"out.mp4","byteLength":"100","handle":"out"
            })),
            "host-media.info" => {
                let handle = args["handle"].as_str().unwrap();
                Ok(self.media[handle].clone())
            }
            "host-http.execute" => {
                let url = args["plan"]["url"].as_str().unwrap();
                if url.contains("/media/upload/binary") {
                    return Ok(http_json(&self.upload));
                }
                if url.contains("/openapi/v2/query") {
                    return Ok(http_json(&self.query));
                }
                if url.contains("/sand-ai/magi-2/") {
                    return Ok(http_json(&self.submit));
                }
                if args["plan"]["sink"]["kind"] == "media" {
                    return Ok(self.download.clone());
                }
                Err(serde_json::from_value(json!({"code":"UPSTREAM_ERROR","message":format!("unexpected url {url}")})).unwrap())
            }
            _ => Err(serde_json::from_value(json!({"code":"UNSUPPORTED_FEATURE","message":method})).unwrap()),
        }
    }
}

fn ok_media(id: &str, kind: &str, mime: &str, bytes: &str, duration: Option<&str>) -> (String, Value) {
    let file = match kind {
        "image" => "a.jpg",
        "video" => "a.mp4",
        _ => "a.mp3",
    };
    let mut value = json!({
        "id":id,"kind":kind,"mime":mime,"fileName":file,"byteLength":bytes,"handle":id
    });
    if let Some(ms) = duration {
        value["durationMs"] = json!(ms);
    }
    (id.into(), value)
}

fn payload(operation: &str, input: Value, media: Vec<Value>) -> Value {
    let op = OPERATIONS.iter().find(|item| item.id == operation).unwrap();
    json!({
        "modelId": MODEL,
        "capabilityKey": "video.generate",
        "operationId": op.id(),
        "operationVersion": op.version(),
        "configuration": {"endpointBaseUrl":"https://www.runninghub.cn","credentialRef":"key"},
        "environment": {"ready": true},
        "input": input,
        "media": media,
        "selection": {
            "modelId": MODEL,
            "capabilityKey": "video.generate",
            "operationId": op.id(),
            "operationVersion": op.version()
        }
    })
}

fn invoke(host: &mut Fixture, operation: &str, payload: &Value) -> Value {
    serde_json::from_str(
        &serde_json::to_string(&RunningHubMagi2::invoke(invocation(operation, payload), host)).unwrap(),
    )
    .unwrap()
}

fn result_of(response: &Value) -> Value {
    if let Some(error) = response.get("error") {
        if !error.is_null() {
            return json!({"error": error});
        }
    }
    if let Some(text) = response["dataJson"].as_str() {
        return serde_json::from_str(text).unwrap();
    }
    response.clone()
}

fn submitted_body(host: &Fixture, suffix: &str) -> Value {
    let submit = host
        .calls
        .iter()
        .find(|call| call["args"]["plan"]["url"].as_str().unwrap_or("").ends_with(suffix))
        .unwrap_or_else(|| panic!("missing submit {suffix}"));
    let bytes: Vec<u8> = serde_json::from_value(submit["args"]["plan"]["body"]["bytes"].clone()).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn no_generate_call(host: &Fixture) {
    assert!(host.calls.iter().all(|call| {
        !call["args"]["plan"]["url"]
            .as_str()
            .unwrap_or("")
            .contains("/sand-ai/magi-2/")
    }));
}

fn no_upload_call(host: &Fixture) {
    assert!(host.calls.iter().all(|call| {
        !call["args"]["plan"]["url"]
            .as_str()
            .unwrap_or("")
            .contains("/media/upload")
    }));
}

#[test]
fn capabilities_declare_four_fixed_modes() {
    let caps = capabilities();
    assert_eq!(caps["pluginId"], PLUGIN);
    let modes: Vec<_> = caps["capabilityContracts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|contract| {
            let schema: Value = serde_json::from_str(
                contract["schemas"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|schema| schema["id"] == "input")
                    .unwrap()["schemaJson"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
            schema["properties"]["inputMode"]["const"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        modes,
        vec![
            "text_to_video",
            "image_to_video",
            "first_last_frame",
            "reference_to_video"
        ]
    );
    let reference = &caps["capabilityContracts"][3]["operations"][0]["mediaSlots"];
    assert_eq!(reference[0]["maxCount"], 10);
    assert_eq!(reference[1]["maxCount"], 5);
    assert_eq!(reference[2]["maxCount"], 5);
}

#[test]
fn preflight_rejects_empty_reference_media_and_short_duration() {
    let mut host = Fixture::default();
    let mut body = payload(
        "reference",
        json!({"inputMode":"reference_to_video","prompt":"镜头","durationSeconds":5,"aspectRatio":"16:9","resolution":"1080p","generateAudio":true,"seed":-1}),
        vec![],
    );
    body["kind"] = json!("operation_input_preflight");
    body["requestDigest"] = json!("d1");
    let rejected = result_of(&invoke(&mut host, "probe", &body));
    assert_eq!(rejected["status"], "rejected");
    assert!(rejected["diagnostics"][0]["message"].as_str().unwrap().contains("至少提供"));

    let mut body = payload(
        "text",
        json!({"inputMode":"text_to_video","prompt":"镜头","durationSeconds":3,"aspectRatio":"16:9"}),
        vec![],
    );
    body["kind"] = json!("operation_input_preflight");
    body["requestDigest"] = json!("d2");
    let rejected = result_of(&invoke(&mut host, "probe", &body));
    assert_eq!(rejected["status"], "rejected");
    assert!(rejected["diagnostics"][0]["message"].as_str().unwrap().contains("4 到 30"));
}

#[test]
fn submit_text_to_video_and_query_mp4() {
    let mut host = Fixture::default();
    let body = payload(
        "text",
        json!({"inputMode":"text_to_video","prompt":"巷口下雨","durationSeconds":5,"aspectRatio":"16:9","generateAudio":true,"seed":-1}),
        vec![],
    );
    let accepted = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(accepted["kind"], "accepted");
    assert_eq!(accepted["vendorTaskId"], "task-1");
    let sent = submitted_body(&host, "/text-to-video");
    assert_eq!(sent["prompt"], "巷口下雨");
    assert_eq!(sent["duration"], 5);
    assert_eq!(sent["aspectRatio"], "16:9");
    assert_eq!(sent["resolution"], "1080p");
    assert_eq!(sent["generateAudio"], true);
    assert!(sent.get("seed").is_none());

    let mut query_payload = body.clone();
    query_payload["vendorTaskId"] = json!("task-1");
    query_payload["resumeToken"] = accepted["resumeToken"].clone();
    host.query["usage"] = json!({"taskCostTime":"0","thirdPartyConsumeMoney":" 13.2 ","consumeMoney":null,"chargedPoint":"pending"});
    host.query["taskUsageList"] = json!([
        {"taskId":"child","usage":{"consumeMoney":999}},
        {"taskId":"task-1","usage":{"thirdPartyConsumeMoney":13.2,"consumeMoney":1.25,"consumeCoins":"1.5e-2"}}
    ]);
    let queried = result_of(&invoke(&mut host, "query", &query_payload));
    assert_eq!(queried["status"], "succeeded");
    assert_eq!(queried["outputs"][0]["role"], "video");
    let rows = queried["usage"]["measurements"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["amount"], "0");
    assert_eq!(rows[1]["amount"], "1.25");
    assert_eq!(rows[2]["amount"], "0.015");
    assert_eq!(rows[3]["amount"], "13.2");
    assert_eq!(rows[3]["unit"], "local.thirdparty.runninghub-magi-2/currency");
}

#[test]
fn submit_reference_class_combinations_use_download_url() {
    for (label, input_extra, media_kind, mime, duration) in [
        ("images", "referenceImages", "image", "image/jpeg", None),
        ("videos", "referenceVideos", "video", "video/mp4", Some("5000")),
        ("audios", "referenceAudios", "audio", "audio/mpeg", Some("4000")),
    ] {
        let mut host = Fixture::default();
        let (id, medium) = ok_media("m1", media_kind, mime, "2048", duration);
        host.media = json!({id.clone(): medium.clone()});
        host.upload = json!({"code":0,"data":{"download_url":"https://rh-images.example.test/ref.bin","fileName":"openapi/ref.bin"}});
        let mut input = json!({
            "inputMode":"reference_to_video",
            "prompt":"多参考",
            "durationSeconds":5,
            "aspectRatio":"16:9"
        });
        input[input_extra] = json!([{"mediaId":"m1"}]);
        let accepted = result_of(&invoke(&mut host, "submit", &payload("reference", input, vec![medium])));
        assert_eq!(accepted["kind"], "accepted", "{label}");
        let sent = submitted_body(&host, "/reference-to-video");
        let field = match input_extra {
            "referenceImages" => "imageUrls",
            "referenceVideos" => "videoUrls",
            _ => "audioUrls",
        };
        assert_eq!(sent[field], json!(["https://rh-images.example.test/ref.bin"]));
    }
}

#[test]
fn submit_reference_uploads_download_url_and_queries_mp4() {
    let mut host = Fixture::default();
    let (image_id, image) = ok_media("img", "image", "image/jpeg", "1024", None);
    let (video_id, video) = ok_media("vid", "video", "video/mp4", "2048", Some("5000"));
    let (audio_id, audio) = ok_media("aud", "audio", "audio/mpeg", "1024", Some("4000"));
    host.media = json!({image_id.clone(): image.clone(), video_id.clone(): video.clone(), audio_id.clone(): audio.clone()});
    host.upload = json!({"code":0,"data":{"download_url":"https://rh-images.example.test/ref.bin","fileName":"openapi/ref.bin"}});
    let body = payload(
        "reference",
        json!({
            "inputMode":"reference_to_video",
            "prompt":"多参考同框",
            "durationSeconds":5,
            "aspectRatio":"16:9",
            "resolution":"1080p",
            "generateAudio":true,
            "seed":-1,
            "referenceImages":[{"mediaId":"img"}],
            "referenceVideos":[{"mediaId":"vid"}],
            "referenceAudios":[{"mediaId":"aud"}]
        }),
        vec![image, video, audio],
    );
    let accepted = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(accepted["kind"], "accepted");
    assert_eq!(accepted["vendorTaskId"], "task-1");
    let sent = submitted_body(&host, "/reference-to-video");
    assert_eq!(sent["imageUrls"], json!(["https://rh-images.example.test/ref.bin"]));
    assert_eq!(sent["videoUrls"], json!(["https://rh-images.example.test/ref.bin"]));
    assert_eq!(sent["audioUrls"], json!(["https://rh-images.example.test/ref.bin"]));
    assert!(sent.get("seed").is_none());

    let mut query_payload = body.clone();
    query_payload["vendorTaskId"] = json!("task-1");
    query_payload["resumeToken"] = accepted["resumeToken"].clone();
    host.query["usage"] = json!({"taskCostTime":"0","thirdPartyConsumeMoney":" 13.2 ","consumeMoney":null,"chargedPoint":"pending"});
    host.query["taskUsageList"] = json!([
        {"taskId":"child","usage":{"consumeMoney":999}},
        {"taskId":"task-1","usage":{"thirdPartyConsumeMoney":13.2,"consumeMoney":1.25,"consumeCoins":"1.5e-2"}}
    ]);
    let queried = result_of(&invoke(&mut host, "query", &query_payload));
    assert_eq!(queried["status"], "succeeded");
    assert_eq!(queried["outputs"][0]["role"], "video");
    let rows = queried["usage"]["measurements"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["amount"], "0");
    assert_eq!(rows[1]["amount"], "1.25");
    assert_eq!(rows[2]["amount"], "0.015");
    assert_eq!(rows[3]["amount"], "13.2");
    assert_eq!(rows[3]["unit"], "local.thirdparty.runninghub-magi-2/currency");
}

#[test]
fn upload_rejects_filename_instead_of_download_url() {
    let mut host = Fixture::default();
    host.upload = json!({"code":0,"data":{"fileName":"openapi/a.png"}});
    let (image_id, image) = ok_media("img", "image", "image/png", "1024", None);
    host.media = json!({image_id.clone(): image.clone()});
    let body = payload(
        "image",
        json!({"inputMode":"image_to_video","prompt":"走过去","durationSeconds":5,"aspectRatio":"16:9","firstFrame":[{"mediaId":"img"}]}),
        vec![image],
    );
    let response = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(response["error"]["code"], "INVALID_INPUT");
    assert!(response["error"]["message"].as_str().unwrap().contains("download_url"));
    no_generate_call(&host);
}

#[test]
fn rejects_over_duration_and_eleventh_image_before_upload() {
    let mut host = Fixture::default();
    let (video_id, video) = ok_media("vid", "video", "video/mp4", "2048", Some("31000"));
    host.media = json!({video_id.clone(): video.clone()});
    let body = payload(
        "reference",
        json!({"inputMode":"reference_to_video","prompt":"x","durationSeconds":5,"aspectRatio":"16:9","referenceVideos":[{"mediaId":"vid"}]}),
        vec![video],
    );
    let response = result_of(&invoke(&mut host, "submit", &body));
    assert!(response["error"]["message"].as_str().unwrap().contains("2 到 30 秒"));
    no_upload_call(&host);
    no_generate_call(&host);

    let images: Vec<_> = (0..11)
        .map(|index| {
            let id = format!("i{index}");
            let (_, value) = ok_media(&id, "image", "image/jpeg", "10", None);
            value
        })
        .collect();
    let refs: Vec<_> = (0..11).map(|index| json!({"mediaId":format!("i{index}")})).collect();
    let mut media_map = json!({});
    for item in &images {
        media_map[item["id"].as_str().unwrap()] = item.clone();
    }
    host = Fixture::default();
    host.media = media_map;
    let body = payload(
        "reference",
        json!({"inputMode":"reference_to_video","prompt":"x","durationSeconds":5,"aspectRatio":"16:9","referenceImages":refs}),
        images,
    );
    let response = result_of(&invoke(&mut host, "submit", &body));
    assert!(response["error"]["message"].as_str().unwrap().contains("数量"));
    no_upload_call(&host);
    no_generate_call(&host);
}

#[test]
fn maps_enterprise_key_error_and_does_not_retry_failed_query() {
    let mut host = Fixture::default();
    host.submit = json!({"errorCode":"1014","errorMessage":"Access Denied","status":"","taskId":"","results":null,"clientId":"","promptTips":""});
    let body = payload(
        "text",
        json!({"inputMode":"text_to_video","prompt":"巷口下雨","durationSeconds":5,"aspectRatio":"16:9"}),
        vec![],
    );
    let response = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(response["error"]["vendorCode"], "1014");
    assert!(response["error"]["message"].as_str().unwrap().contains("企业级-共享"));

    host.submit = json!({"taskId":"task-1","status":"RUNNING","errorCode":"","errorMessage":"","results":null,"clientId":"","promptTips":""});
    let accepted = result_of(&invoke(&mut host, "submit", &body));
    host.query = json!({"taskId":"task-1","status":"FAILED","errorCode":"1015","errorMessage":"generation failed","results":null,"clientId":"","promptTips":"","failedReason":{"why":"x"}});
    let mut query_payload = body.clone();
    query_payload["vendorTaskId"] = json!("task-1");
    query_payload["resumeToken"] = accepted["resumeToken"].clone();
    let queried = result_of(&invoke(&mut host, "query", &query_payload));
    assert_eq!(queried["status"], "failed");
    assert_eq!(queried["terminalFailure"]["category"], "vendorTaskFailed");
    assert!(queried.get("error").is_none() || queried["error"].is_null());
}

#[test]
fn first_frame_and_first_last_map_official_fields() {
    let mut host = Fixture::default();
    let (a, first) = ok_media("first", "image", "image/webp", "12", None);
    host.media = json!({a.clone(): first.clone()});
    host.upload = json!({"code":0,"data":{"download_url":"https://rh-images.example.test/frame.png","fileName":"openapi/frame.png"}});
    let body = payload(
        "image",
        json!({"inputMode":"image_to_video","prompt":"走过去","durationSeconds":5,"aspectRatio":"16:9","firstFrame":[{"mediaId":"first"}]}),
        vec![first.clone()],
    );
    let accepted = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(accepted["kind"], "accepted");
    let sent = submitted_body(&host, "/image-to-video");
    assert_eq!(sent["imageUrl"], "https://rh-images.example.test/frame.png");
    assert!(sent.get("endImageUrl").is_none());

    let mut host = Fixture::default();
    let (b, last) = ok_media("last", "image", "image/png", "13", None);
    host.media = json!({a.clone(): first.clone(), b.clone(): last.clone()});
    host.upload = json!({"code":0,"data":{"download_url":"https://rh-images.example.test/frame.png","fileName":"openapi/frame.png"}});
    let body = payload(
        "first-last",
        json!({"inputMode":"first_last_frame","prompt":"走到门口","durationSeconds":8,"aspectRatio":"9:16","firstFrame":[{"mediaId":"first"}],"lastFrame":[{"mediaId":"last"}]}),
        vec![first, last],
    );
    let accepted = result_of(&invoke(&mut host, "submit", &body));
    assert_eq!(accepted["kind"], "accepted");
    let sent = submitted_body(&host, "/image-to-video");
    assert_eq!(sent["imageUrl"], "https://rh-images.example.test/frame.png");
    assert_eq!(sent["endImageUrl"], "https://rh-images.example.test/frame.png");
}

#[test]
fn connectivity_probe_is_refused() {
    let mut host = Fixture::default();
    let mut body = payload("text", json!({"inputMode":"text_to_video","prompt":"x","durationSeconds":5,"aspectRatio":"16:9"}), vec![]);
    body["kind"] = json!("connectivity");
    let response = result_of(&invoke(&mut host, "probe", &body));
    assert_eq!(response["error"]["code"], "UNSUPPORTED_FEATURE");
}
