use alloc::{borrow::ToOwned, format, string::{String, ToString}, vec, vec::Vec};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

use crate::map::ark_body;

const ORIGIN: &str = "https://ark.cn-beijing.volces.com";
const CREDENTIAL: &str = "seed-audio-15-key";
const CHUNK: usize = 512 * 1024;
type Failure = (&'static str, &'static str);
const PACKAGE: Failure = ("INVALID_PACKAGE", "方舟适配器能力声明无效");
const INPUT: Failure = ("INVALID_INPUT", "方舟音频请求不符合操作合同");
const RESPONSE: Failure = ("UPSTREAM_ERROR", "方舟响应缺少预期的内容");
const STORAGE: Failure = ("RESOURCE_UNAVAILABLE", "无法读取或保存语音媒体");

fn call(host: &mut dyn Host, method: &str, input: Value) -> Result<Value, Failure> {
    host::call(host, method, &input).map_err(|_| STORAGE)
}

fn read(host: &mut dyn Host, handle: &str, limit: usize) -> Result<Vec<u8>, Failure> {
    let info = call(host, "host-media.info", json!({"handle":handle}))?;
    let count = info["byteLength"].as_str().and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0 && *n <= limit).ok_or(STORAGE)?;
    let mut bytes = Vec::with_capacity(count);
    while bytes.len() < count {
        let size = CHUNK.min(count - bytes.len());
        let chunk = host.read_media(handle, bytes.len() as u64, size as u32).map_err(|_| STORAGE)?;
        if chunk.is_empty() || chunk.len() > size {
            return Err(STORAGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn write(host: &mut dyn Host, kind: &str, mime: &str, bytes: &[u8]) -> Result<String, Failure> {
    let reply = call(host, "host-media.create", json!({"kind":kind,"mimeHint":mime}))?;
    let handle = reply.as_str().ok_or(STORAGE)?;
    for chunk in bytes.chunks(CHUNK) {
        host.write_media(handle, chunk).map_err(|_| STORAGE)?;
    }
    call(host, "host-media.finish", json!({"handle":handle}))?;
    Ok(handle.to_owned())
}

fn request(
    host: &mut dyn Host,
    invocation: &Invocation,
    method: &str,
    url: &str,
    body: Value,
    authenticated: bool,
) -> Result<Value, Failure> {
    let auth_headers = if authenticated {
        json!([{"name":"Authorization","kind":"bearer","targetField":"Authorization"}])
    } else {
        json!([])
    };
    let is_json = body["kind"] == "media";
    let mut headers = json!([]);
    if is_json {
        headers = json!([{"name":"Content-Type","value":"application/json"}]);
    }
    let result = host::call::<_,Value>(host, "host-http.execute", &json!({
        "plan":{"method":method,"url":url,"body":body,"headers":headers,
            "generatedHeaders":auth_headers,"sink":{"kind":"media"},"timeoutMs":invocation.r#budget_ms},
        "credential": authenticated.then_some(CREDENTIAL)
    })).map_err(|error| {
        // A lost POST reply cannot safely be submitted again.
        let error = serde_json::to_value(error).unwrap_or(Value::Null);
        match (method, error["code"].as_str()) {
            (_, Some("PERMISSION_DENIED")) => ("PERMISSION_DENIED", "方舟地址或账号不在允许范围内"),
            ("POST", _) => ("ACCEPTANCE_UNKNOWN", "暂时无法确认方舟是否已受理"),
            _ => RESPONSE,
        }
    })?;
    match result["status"].as_u64() {
        Some(200..=299) => Ok(result),
        Some(401 | 403) => Err(("UNAUTHORIZED", "请检查火山方舟账号及模型开通权限")),
        Some(429) => Err(("RATE_LIMITED", "方舟请求过多，请稍后再试")),
        Some(400 | 422) => Err(("INVALID_INPUT", "方舟拒绝了本次音频参数")),
        _ => Err(RESPONSE),
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Failure> {
    value[key].as_str().filter(|text| !text.is_empty()).ok_or(RESPONSE)
}

fn input_media<'a>(payload: &'a Value, id: &str, kind: &str) -> Result<&'a Value, Failure> {
    payload["media"].as_array().into_iter().flatten()
        .find(|item| item["id"] == id && item["kind"] == kind)
        .ok_or(INPUT)
}

fn materialize_references(host: &mut dyn Host, payload: &Value, body: &mut Value) -> Result<(), Failure> {
    for item in body["content"].as_array_mut().ok_or(INPUT)? {
        let field = match item["role"].as_str() {
            Some("reference_audio") => "audio_url",
            Some("reference_image") => "image_url",
            _ => continue,
        };
        let Some(id) = item[field]["url"].as_str().and_then(|url| url.strip_prefix("media://")) else {
            continue;
        };
        let kind = if field == "audio_url" {"audio"} else {"image"};
        let media = input_media(payload, id, kind)?;
        let mime = match text(media, "mime")? {
            "audio/x-wav" => "audio/wav",
            "audio/mpeg" => "audio/mp3",
            mime => mime,
        };
        let limit = match mime {
            "audio/wav" | "audio/mp3" if kind == "audio" => 15_000_000,
            "image/jpeg" | "image/png" | "image/webp" | "image/bmp" | "image/tiff"
            | "image/gif" | "image/heic" | "image/heif" if kind == "image" => 10_000_000,
            _ => return Err(INPUT),
        };
        let bytes = read(host, text(media, "handle")?, limit)?;
        item[field]["url"] = json!(format!("data:{mime};base64,{}", STANDARD.encode(bytes)));
    }
    Ok(())
}

fn download(host: &mut dyn Host, invocation: &Invocation, input: &Value, role: &str, kind: &str) -> Result<Value, Failure> {
    let handle = download_handle(host, invocation, input)?;
    media_output(host, &handle, role, kind)
}

fn download_handle(host: &mut dyn Host, invocation: &Invocation, input: &Value) -> Result<String, Failure> {
    let url = input.as_str().filter(|url| url.starts_with("https://")).ok_or(RESPONSE)?;
    let response = request(host, invocation, "GET", url, json!({"kind":"none"}), false)?;
    Ok(text(&response["payload"], "handle")?.to_owned())
}

fn media_output(host: &mut dyn Host, handle: &str, role: &str, kind: &str) -> Result<Value, Failure> {
    let meta = call(host, "host-media.info", json!({"handle":handle}))?;
    if meta["kind"] != kind || text(&meta, "byteLength")? == "0" {
        return Err(RESPONSE);
    }
    Ok(json!({"kind":"media","role":role,"media":{
        "id":meta["id"],"kind":kind,"handle":handle,"mime":meta["mime"],
        "fileName":meta["fileName"],"byteLength":meta["byteLength"]
    }}))
}

fn parse_json(host: &mut dyn Host, response: &Value) -> Result<Value, Failure> {
    let bytes = read(host, text(&response["payload"], "handle")?, 8_000_000)?;
    serde_json::from_slice(&bytes).map_err(|_| RESPONSE)
}

fn generate(host: &mut dyn Host, invocation: &Invocation, payload: &Value) -> Result<Value, Failure> {
    let operation = text(payload, "operationId")?;
    let mut body = ark_body(operation, &payload["input"]).map_err(|message| ("INVALID_INPUT", message))?;
    materialize_references(host, payload, &mut body)?;
    let bytes = serde_json::to_vec(&body).map_err(|_| INPUT)?;
    if bytes.len() > 128_000_000 {
        return Err(("INVALID_INPUT","提交的参考文件总量超出方舟请求限制"));
    }
    let handle = write(host, "file", "application/octet-stream", &bytes)?;
    let response = request(host, invocation, "POST", &format!("{ORIGIN}/api/v3/contents/generations"), json!({"kind":"media","handle":handle}), true)?;
    let parsed = parse_json(host, &response)?;
    let content = &parsed["content"];
    let audios = content["audios"].as_array().filter(|items| !items.is_empty()).ok_or(RESPONSE)?;
    if audios.len() > if operation == "std/speech.separate" { 6 } else { 1 } {
        return Err(RESPONSE);
    }
    let mut outputs = Vec::new();
    let mut tracks = Vec::new();
    let format = parsed["output_format"].as_str().or_else(|| body["output_format"].as_str());
    let rate = parsed["audio_config"]["sample_rate"].as_u64()
        .or_else(|| body["audio_config"]["sample_rate"].as_u64()).unwrap_or(44_100) as u32;
    for audio in audios {
        let output = if format == Some("pcm") {
            let downloaded = download_handle(host, invocation, &audio["url"])?;
            let samples = read(host, &downloaded, 120_000_000)?;
            let playback = crate::pcm::wrap_for_playback(&samples, rate).ok_or(RESPONSE)?;
            let wav = write(host, "audio", "audio/wav", &playback)?;
            let raw = write(host, "file", "application/octet-stream", &samples)?;
            outputs.push(media_output(host, &raw, "raw_audio", "file")?);
            media_output(host, &wav, "audio", "audio")?
        } else {
            download(host, invocation, &audio["url"], "audio", "audio")?
        };
        tracks.push(json!({"mediaId":output["media"]["id"],"type":audio["type"],"description":audio["description"]}));
        outputs.push(output);
    }
    for key in ["subtitles", "subtitles_source"] {
        for subtitle in content[key].as_array().into_iter().flatten() {
            let role = match (key, subtitle["format"].as_str()) {
                ("subtitles", Some("srt")) => "subtitle_srt",
                ("subtitles", Some("jsonl")) => "subtitle_jsonl",
                ("subtitles_source", Some("srt")) => "source_subtitle_srt",
                ("subtitles_source", Some("jsonl")) => "source_subtitle_jsonl",
                _ => return Err(RESPONSE),
            };
            outputs.push(download(host, invocation, &subtitle["url"], role, "file")?);
        }
    }
    if content["video_url"].is_string() {
        outputs.push(download(host, invocation, &content["video_url"], "dubbed_video", "video")?);
    }
    for include in body["include"].as_array().into_iter().flatten() {
        let custom_subtitle = body["dubbing_config"]["custom_subtitle"].is_object();
        let role = match include.as_str() {
            Some("video_url") => "dubbed_video",
            Some(_) if custom_subtitle => continue,
            Some("subtitles.srt") => "subtitle_srt",
            Some("subtitles.jsonl") => "subtitle_jsonl",
            Some("subtitles_source.srt") => "source_subtitle_srt",
            Some("subtitles_source.jsonl") => "source_subtitle_jsonl",
            _ => return Err(INPUT),
        };
        if !outputs.iter().any(|output| output["role"] == role) {
            return Err(RESPONSE);
        }
    }
    let usage = parsed["usage"]["duration_ms"].as_u64().map(|duration| json!({
        "measurements":[{"metric":"duration","unit":"milliseconds","amount":duration.to_string(),"source":"reported"}]
    }));
    let result = json!({"kind":"completed","vendorTaskId":parsed["id"].as_str(),"appliedParams":null,
        "usage":usage,"outputs":outputs,"data":{
        "schemaVersion":1,"attachments":[{"kind":"diagnostic","payload":{"code":"seed_audio_result","details":{
            "requestId":parsed["id"],"tracks":tracks,"finalDurationMs":parsed["usage"]["final_duration_ms"]
        }}}]
    }});
    Ok(result)
}

fn valid_file_id(id: &str) -> bool {
    id.starts_with("file-v-") && (8..=128).contains(&id.len())
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn voice_asset(reply: &Value) -> Result<Value, Failure> {
    let id = reply["id"].as_str().filter(|id| valid_file_id(id)).ok_or(RESPONSE)?;
    if reply["purpose"] != "voice" {
        return Err(RESPONSE);
    }
    let status = match reply["status"].as_str() {
        Some("active") => "active",
        Some("processing") => "processing",
        Some("failed") => "failed",
        _ => "unavailable",
    };
    let mut asset = json!({"voiceId":id,"voiceUri":format!("file://{id}"),"status":status});
    for (vendor, wire) in [("filename","label"),("description","description")] {
        if let Some(value) = reply[vendor].as_str().filter(|value| !value.is_empty()) {
            asset[wire] = json!(value);
        }
    }
    for (vendor, wire, minimum) in [("created_at","createdAt",0),("expire_at","expiresAt",-1)] {
        if let Some(value) = reply[vendor].as_i64().filter(|value| *value >= minimum) {
            asset[wire] = json!(value);
        }
    }
    Ok(asset)
}

fn read_voice_page(host: &mut dyn Host, invocation: &Invocation, endpoint: &str, input: &Value) -> Result<Value, Failure> {
    let limit = input["limit"].as_u64().unwrap_or(40);
    if !(1..=100).contains(&limit) {
        return Err(INPUT);
    }
    // The generic Files API may paginate over other uses, so filter the authoritative
    // response and keep its cursor even when the current page has no voice entries.
    let mut url = format!("{endpoint}?limit={limit}&purpose=voice");
    if let Some(cursor) = input["cursor"].as_str() {
        if cursor.is_empty() || cursor.len() > 128
            || !cursor.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_') {
            return Err(INPUT);
        }
        url.push_str("&after=");
        url.push_str(cursor);
    }
    let response = request(host, invocation, "GET", &url, json!({"kind":"none"}), true)?;
    let reply = parse_json(host, &response)?;
    if reply.is_null() || reply.get("data") == Some(&Value::Null) && reply["has_more"] != true {
        return Ok(json!({"schemaVersion":1,"items":[],"nextCursor":null}));
    }
    let mut items = Vec::new();
    for file in reply["data"].as_array().ok_or(RESPONSE)? {
        if file["purpose"] == "voice" {
            items.push(voice_asset(file)?);
        }
    }
    let next = if reply["has_more"] == true {
        json!(text(&reply, "last_id").map_err(|_| RESPONSE)?)
    } else {
        Value::Null
    };
    Ok(json!({"schemaVersion":1,"items":items,"nextCursor":next}))
}

fn manage_voice(host: &mut dyn Host, invocation: &Invocation, payload: &Value) -> Result<Value, Failure> {
    let input = &payload["input"];
    let endpoint = format!("{ORIGIN}/api/v3/files");
    let operation = text(payload, "operationId")?;
    let data = match operation {
        "std/speech.voice.enroll" => {
            let media = input_media(payload, text(&input["sampleAudio"], "mediaId")?, "audio")?;
            if !matches!(media["mime"].as_str(), Some("audio/wav" | "audio/x-wav" | "audio/mpeg"))
                || text(media, "byteLength")?.parse::<u64>().ok().is_none_or(|n| n == 0 || n > 15_000_000) {
                return Err(INPUT);
            }
            let mut parts = vec![
                json!({"kind":"field","name":"purpose","value":"voice"}),
                json!({"kind":"field","name":"model","value":"doubao-seed-audio-1-5-261128"}),
                json!({"kind":"file","name":"file","fileName":text(media,"fileName")?,
                    "handle":text(media,"handle")?,"mime":text(media,"mime")?}),
            ];
            if let Some(description) = input["description"].as_str() {
                parts.push(json!({"kind":"field","name":"description","value":description}));
            }
            if let Some(expires_at) = input["expiresAt"].as_i64() {
                parts.push(json!({"kind":"field","name":"expire_at","value":expires_at.to_string()}));
            }
            let result = request(host, invocation, "POST", &endpoint, json!({"kind":"multipart","parts":parts}), true)?;
            let reply = parse_json(host, &result)?;
            json!({"schemaVersion":1,"asset":voice_asset(&reply)?})
        }
        "std/speech.voices.list" => read_voice_page(host, invocation, &endpoint, input)?,
        "std/speech.voice.get" => {
            let id = input["voiceId"].as_str().filter(|id| valid_file_id(id)).ok_or(INPUT)?;
            let response = request(host, invocation, "GET", &format!("{endpoint}/{id}"), json!({"kind":"none"}), true)?;
            let reply = parse_json(host, &response)?;
            if reply["id"] != id {
                return Err(RESPONSE);
            }
            json!({"schemaVersion":1,"asset":voice_asset(&reply)?})
        }
        "std/speech.voice.delete" => {
            let id = input["voiceId"].as_str().filter(|id| valid_file_id(id)).ok_or(INPUT)?;
            request(host, invocation, "DELETE", &format!("{endpoint}/{id}"), json!({"kind":"none"}), true)?;
            json!({"schemaVersion":1,"deleted":true})
        }
        _ => return Err(("UNSUPPORTED_FEATURE", "此适配器没有实现该音色操作")),
    };
    Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":null,"outputs":[],"data":data}))
}

pub struct SeedAudio15;

impl Adapter for SeedAudio15 {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("closed operation");
        let result = match operation.as_str() {
            Some("capabilities") => serde_json::from_str(include_str!("capabilities.json")).map_err(|_| PACKAGE),
            Some("probe") => Ok(json!({"packageValid":true,"connection":"not_checked",
                "authentication":"not_checked","resources":"not_checked","issues":[]})),
            Some("submit") => serde_json::from_str::<Value>(&request.r#payload_json)
                .map_err(|_| INPUT)
                .and_then(|payload| match payload["operationId"].as_str() {
                    Some("std/speech.synthesize" | "std/speech.separate" | "std/speech.dub") => generate(host, &request, &payload),
                    _ => manage_voice(host, &request, &payload),
                }),
            _ => Err(("UNSUPPORTED_FEATURE", "此适配器没有实现该操作")),
        };
        match result {
            Ok(data) => guest::completed_response(&request, &data).expect("closed result"),
            Err((code, message)) => serde_json::from_value(json!({
                "protocolVersion":2,"operation":request.r#operation,
                "error":{"code":code,"message":message,"retryable":false,"vendorCode":null,"vendorRequestId":null}
            })).expect("closed error"),
        }
    }
}

bgx_adapter_v2_sdk::export_adapter!(SeedAudio15);

#[cfg(test)]
mod tests {
    use super::*;
    use bgx_adapter_v2_sdk::HostPortCallV2;

    #[derive(Default)]
    struct FixtureHost {
        outgoing: Vec<u8>,
        remote_reply: Vec<u8>,
        sent: Vec<Value>,
    }

    impl Host for FixtureHost {
        fn call(&mut self, request: HostPortCallV2) -> Result<Value, host::HostError> {
            let request = serde_json::to_value(request).unwrap();
            let args = &request["args"];
            Ok(match request["method"].as_str().unwrap() {
                "host-media.create" => json!("request-body"),
                "host-media.finish" => Value::Null,
                "host-media.info" => match args["handle"].as_str() {
                    Some("response-json") => json!({"byteLength":self.remote_reply.len().to_string()}),
                    Some("result-audio") => json!({"id":"output","kind":"audio","mime":"audio/wav",
                        "fileName":"output.wav","byteLength":"44"}),
                    Some("result-file") => json!({"id":"caption","kind":"file","mime":"application/octet-stream",
                        "fileName":"caption.bin","byteLength":"14"}),
                    Some("result-video") => json!({"id":"video","kind":"video","mime":"video/mp4",
                        "fileName":"output.mp4","byteLength":"100"}),
                    _ => panic!("unexpected media handle"),
                },
                "host-http.execute" => {
                    self.sent.push(args.clone());
                    if args["plan"]["method"] == "POST"
                        || args["plan"]["url"].as_str().is_some_and(|url| url.starts_with(&format!("{ORIGIN}/api/v3/files"))) {
                        json!({"status":200,"payload":{"handle":"response-json"}})
                    } else {
                        let url = args["plan"]["url"].as_str().unwrap();
                        let handle = if url.ends_with(".mp4") { "result-video" }
                            else if url.ends_with(".srt") || url.ends_with(".jsonl") { "result-file" }
                            else { "result-audio" };
                        json!({"status":200,"payload":{"handle":handle}})
                    }
                }
                other => panic!("unexpected port {other}"),
            })
        }

        fn read_media(&mut self, handle: &str, offset: u64, amount: u32) -> Result<Vec<u8>, host::HostError> {
            assert_eq!(handle, "response-json");
            let offset = offset as usize;
            Ok(self.remote_reply[offset..(offset + amount as usize).min(self.remote_reply.len())].to_vec())
        }

        fn write_media(&mut self, handle: &str, bytes: &[u8]) -> Result<(), host::HostError> {
            assert_eq!(handle, "request-body");
            self.outgoing.extend_from_slice(bytes);
            Ok(())
        }
    }

    #[test]
    fn synchronous_synthesis_materializes_output_and_counts_original_duration() {
        let mut host = FixtureHost {
            remote_reply: serde_json::to_vec(&json!({"id":"test","content":{"audios":[{"url":
                "https://ark-acg-cn-beijing.tos-cn-beijing.volces.com/demo.wav"}]},
                "usage":{"duration_ms":1234,"final_duration_ms":700}})).unwrap(),
            ..FixtureHost::default()
        };
        let invocation = serde_json::from_value(json!({
            "protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"fixture",
            "capabilitySlot":"speech","requestId":"req","budgetMs":10000,
            "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":"{}"
        })).unwrap();
        let payload = json!({"operationId":"std/speech.synthesize","input":{
            "schemaVersion":1,"text":"你来了。","instruction":"生气地说",
            "referenceItems":[{"kind":"preset_voice","voiceId":"demo"}]
        }});
        let result = generate(&mut host, &invocation, &payload).unwrap();
        let _: bgx_adapter_v2_sdk::SubmitCompletedV2 = serde_json::from_value(result.clone()).unwrap();
        let body: Value = serde_json::from_slice(&host.outgoing).unwrap();
        assert!(body["content"][0]["text"].as_str().unwrap().contains("生气地说"));
        assert_eq!(body["content"][1]["audio_url"]["url"], "speaker://demo");
        assert_eq!(host.sent[0]["credential"], CREDENTIAL);
        assert!(host.sent[1]["credential"].is_null());
        assert_eq!(result["outputs"][0]["media"]["handle"], "result-audio");
        assert_eq!(result["usage"]["measurements"][0]["amount"], "1234");
    }

    #[test]
    fn ark_voice_list_preserves_cursor_and_filters_non_voice_files() {
        let mut host = FixtureHost {
            remote_reply: serde_json::to_vec(&json!({
                "data":[{"id":"file-v-test","purpose":"voice","status":"active","expire_at":-1,"filename":"sample.wav"},
                    {"id":"file-other","purpose":"user_data","status":"active"}],
                "has_more":true,"last_id":"file-other"
            })).unwrap(),
            ..FixtureHost::default()
        };
        let invocation = serde_json::from_value(json!({
            "protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"fixture",
            "capabilitySlot":"speech","requestId":"req","budgetMs":10000,
            "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":"{}"
        })).unwrap();
        let result = manage_voice(&mut host, &invocation, &json!({
            "operationId":"std/speech.voices.list","operationVersion":2,
            "input":{"schemaVersion":1,"cursor":"file-prev","limit":12}
        })).unwrap();
        let _: bgx_adapter_v2_sdk::SubmitCompletedV2 = serde_json::from_value(result.clone()).unwrap();
        assert_eq!(host.sent[0]["plan"]["method"], "GET");
        assert_eq!(host.sent[0]["credential"], CREDENTIAL);
        assert!(host.sent[0]["plan"]["url"].as_str().unwrap().ends_with("?limit=12&purpose=voice&after=file-prev"));
        assert_eq!(result["data"]["nextCursor"], "file-other");
        assert_eq!(result["data"]["items"], json!([{
            "voiceId":"file-v-test","voiceUri":"file://file-v-test","label":"sample.wav","status":"active","expiresAt":-1
        }]));
        host.remote_reply = b"null".to_vec();
        let empty = manage_voice(&mut host, &invocation, &json!({
            "operationId":"std/speech.voices.list","operationVersion":2,
            "input":{"schemaVersion":1}
        })).unwrap();
        assert_eq!(empty["data"], json!({"schemaVersion":1,"items":[],"nextCursor":null}));
    }

    #[test]
    fn video_dub_requires_requested_attachments_and_distinguishes_caption_roles() {
        let domain = "https://ark-acg-cn-beijing.tos-cn-beijing.volces.com";
        let reply = json!({"id":"test","content":{
            "audios":[{"url":format!("{domain}/test.wav")}],
            "subtitles":[{"format":"jsonl","url":format!("{domain}/target.jsonl")}],
            "subtitles_source":[{"format":"srt","url":format!("{domain}/source.srt")}],
            "video_url":format!("{domain}/test.mp4")
        }});
        let mut host = FixtureHost { remote_reply: serde_json::to_vec(&reply).unwrap(), ..FixtureHost::default() };
        let invocation = serde_json::from_value(json!({
            "protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"fixture",
            "capabilitySlot":"speech","requestId":"req","budgetMs":10000,
            "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":"{}"
        })).unwrap();
        let payload = json!({"operationId":"std/speech.dub","input":{
            "schemaVersion":1,"videoUrl":format!("{domain}/input.mp4"),"targetLanguage":"en",
            "outputs":["subtitle_jsonl","source_subtitle_srt","video"]
        }});
        let result = generate(&mut host, &invocation, &payload).unwrap();
        let roles: Vec<_> = result["outputs"].as_array().unwrap().iter()
            .map(|item| item["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["audio","subtitle_jsonl","source_subtitle_srt","dubbed_video"]);
        let _: bgx_adapter_v2_sdk::SubmitCompletedV2 = serde_json::from_value(result).unwrap();
        assert!(host.sent[1..].iter().all(|call| call["credential"].is_null()));
        let mut incomplete = reply;
        incomplete["content"].as_object_mut().unwrap().remove("video_url");
        host.remote_reply = serde_json::to_vec(&incomplete).unwrap();
        assert_eq!(generate(&mut host, &invocation, &payload), Err(RESPONSE));
    }
}
