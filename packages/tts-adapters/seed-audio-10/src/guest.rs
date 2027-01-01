use alloc::{format, string::String, vec, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

use crate::map::openspeech_body;

const ORIGIN: &str = "https://openspeech.bytedance.com";
const CHUNK: usize = 512 * 1024;
const CREDENTIAL: &str = "seed-audio-10-key";

fn fail(request: &Invocation, code: &str, message: &str) -> Response {
    serde_json::from_value(json!({
        "protocolVersion": 2,
        "operation": request.r#operation,
        "error": {"code": code, "message": message, "retryable": false, "vendorCode": null, "vendorRequestId": null}
    }))
    .expect("closed public error")
}

fn capabilities() -> Value {
    serde_json::from_str(include_str!("capabilities.json")).expect("speech capabilities")
}

pub struct SeedAudio10;

impl Adapter for SeedAudio10 {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("closed operation");
        let name = operation.as_str().unwrap_or("");
        if name == "capabilities" {
            return guest::completed_response(&request, &capabilities()).expect("capabilities");
        }
        if name == "probe" {
            let probe = json!({"packageValid": true, "connection": "not_checked", "authentication": "not_checked", "resources": "not_checked", "issues": []});
            return guest::completed_response(&request, &probe).expect("probe");
        }
        if name != "submit" {
            return fail(&request, "UNSUPPORTED_FEATURE", "这个包只提供语音合成和音色管理");
        }
        let payload: Value = match serde_json::from_str(&request.r#payload_json) {
            Ok(value) => value,
            Err(_) => return fail(&request, "INVALID_INPUT", "提交内容不符合公开语音合同"),
        };
        match execute(&request, host, &payload) {
            Ok(result) => guest::completed_response(&request, &result).expect("completed"),
            Err((code, message)) => fail(&request, code, message),
        }
    }
}

type Failure = (&'static str, &'static str);
const INVALID: Failure = ("INVALID_INPUT", "火山语音输入不符合操作合同");
const STORAGE: Failure = ("RESOURCE_UNAVAILABLE", "无法读取或保存语音媒体");
const RESPONSE: Failure = ("UPSTREAM_ERROR", "火山语音响应缺少预期内容");

fn media_port(host: &mut dyn Host, name: &str, value: Value) -> Result<Value, Failure> {
    host::call(host, name, &value).map_err(|_| STORAGE)
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, Failure> {
    value[key].as_str().filter(|text| !text.is_empty()).ok_or(INVALID)
}

fn read(host: &mut dyn Host, handle: &str, max_bytes: usize) -> Result<Vec<u8>, Failure> {
    let info = media_port(host, "host-media.info", json!({"handle":handle}))?;
    let length = text(&info, "byteLength")?.parse::<usize>().ok()
        .filter(|n| *n > 0 && *n <= max_bytes).ok_or(STORAGE)?;
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        let count = CHUNK.min(length - bytes.len());
        let chunk = host.read_media(handle, bytes.len() as u64, count as u32).map_err(|_| STORAGE)?;
        if chunk.is_empty() || chunk.len() > count {
            return Err(STORAGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn write(host: &mut dyn Host, kind: &str, mime: &str, bytes: &[u8]) -> Result<String, Failure> {
    let reply = media_port(host, "host-media.create", json!({"kind":kind,"mimeHint":mime}))?;
    let handle = reply.as_str().ok_or(STORAGE)?;
    for block in bytes.chunks(CHUNK) {
        host.write_media(handle, block).map_err(|_| STORAGE)?;
    }
    media_port(host, "host-media.finish", json!({"handle":handle}))?;
    Ok(handle.into())
}

fn output(host: &mut dyn Host, kind: &str, role: &str, handle: &str) -> Result<Value, Failure> {
    let info = media_port(host, "host-media.info", json!({"handle":handle}))?;
    if info["kind"] != kind || text(&info,"byteLength")? == "0" {
        return Err(RESPONSE);
    }
    Ok(json!({"kind":"media","role":role,"media":{
        "id":info["id"],"kind":kind,"handle":handle,"mime":info["mime"],
        "fileName":info["fileName"],"byteLength":info["byteLength"]
    }}))
}

fn materialize_references(host: &mut dyn Host, payload: &Value, body: &mut Value) -> Result<(), Failure> {
    for item in body["references"].as_array_mut().into_iter().flatten() {
        for (field, dest, kind) in [("audio_url","audio_data","audio"),("image_url","image_data","image")] {
            let Some(id) = item[field].as_str().and_then(|url| url.strip_prefix("media://")) else {
                continue;
            };
            let media = payload["media"].as_array().into_iter().flatten()
                .find(|item| item["id"] == id && item["kind"] == kind).ok_or(INVALID)?;
            let mime = text(media, "mime")?;
            let supported = match kind {
                "audio" => matches!(mime, "audio/wav" | "audio/x-wav" | "audio/mpeg" | "audio/pcm" | "audio/ogg"),
                _ => matches!(mime, "image/jpeg" | "image/png" | "image/webp"),
            };
            if !supported {
                return Err(INVALID);
            }
            let bytes = read(host, text(media, "handle")?, 10_000_000)?;
            let object = item.as_object_mut().ok_or(INVALID)?;
            object.remove(field);
            object.insert(dest.into(), Value::String(STANDARD.encode(bytes)));
        }
    }
    Ok(())
}

fn post(request: &Invocation, host: &mut dyn Host, endpoint: &str, body: Value) -> Result<(Value, Value), Failure> {
    let body = serde_json::to_vec(&body).map_err(|_| INVALID)?;
    let handle = write(host, "file", "application/octet-stream", &body)?;
    let response: Value = host::call(host, "host-http.execute", &json!({
        "plan": {
            "method":"POST","url":format!("{ORIGIN}/api/v3/tts/{endpoint}"),
            "headers":[{"name":"Content-Type","value":"application/json"},
                {"name":"X-Api-Request-Id","value":request.r#request_id}],
            "generatedHeaders":[{"name":"X-Api-Key","kind":"custom-header","targetField":"X-Api-Key"}],
            "body":{"kind":"media","handle":handle},
            "sink":{"kind":"media"},"timeoutMs":request.r#budget_ms
        },
        "credential":CREDENTIAL
    })).map_err(|error| {
        let error = serde_json::to_value(error).unwrap_or(Value::Null);
        if error["code"] == "PERMISSION_DENIED" {
            ("PERMISSION_DENIED", "火山语音账号权限或目标地址不符合安装声明")
        } else {
            ("ACCEPTANCE_UNKNOWN", "暂时无法确认火山语音是否已受理")
        }
    })?;
    match response["status"].as_u64() {
        Some(200) => (),
        Some(401 | 403) => return Err(("UNAUTHORIZED","请检查火山语音账号和模型授权")),
        Some(429) => return Err(("RATE_LIMITED","火山语音请求过多，请稍后再试")),
        Some(400 | 422) => return Err(("INVALID_INPUT","火山语音拒绝了本次音频参数")),
        _ => return Err(RESPONSE),
    }
    let bytes = read(host, text(&response["payload"], "handle")?, 40_000_000)?;
    let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| RESPONSE)?;
    if parsed["code"].as_i64().is_some_and(|code| !matches!(code, 0 | 20000000)) {
        return Err(("UPSTREAM_ERROR","火山语音拒绝了本次合成或登记"));
    }
    Ok((parsed, response))
}

fn subtitles(value: &Value) -> String {
    fn stamp(ms: u64) -> String {
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1_000) % 60, ms % 1_000)
    }
    let mut output = String::new();
    let mut index = 1;
    for sentence in value["sentences"].as_array().into_iter().flatten() {
        use core::fmt::Write;
        if let (Some(start), Some(end), Some(text)) = (sentence["start_time"].as_u64(), sentence["end_time"].as_u64(), sentence["text"].as_str()) {
            if end > start {
                let _ = write!(output, "{index}\n{} --> {}\n{text}\n\n", stamp(start), stamp(end));
                index += 1;
            }
        }
    }
    output
}

fn design_preview(request: &Invocation, host: &mut dyn Host, url: &str) -> Result<Value, Failure> {
    if !url.starts_with("https://") {
        return Err(RESPONSE);
    }
    let response: Value = host::call(host, "host-http.execute", &json!({
        "plan":{"method":"GET","url":url,"headers":[],"generatedHeaders":[],
            "body":{"kind":"none"},"sink":{"kind":"media"},"timeoutMs":request.r#budget_ms},
        "credential":null
    })).map_err(|_| STORAGE)?;
    if response["status"] != 200 {
        return Err(STORAGE);
    }
    let bytes = read(host, text(&response["payload"],"handle")?, 15_000_000)?;
    let mime = if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        "audio/wav"
    } else if bytes.starts_with(b"ID3") || bytes.get(..2).is_some_and(|header| header[0] == 0xFF && header[1] & 0xE0 == 0xE0) {
        "audio/mpeg"
    } else if bytes.starts_with(b"OggS") {
        "audio/ogg"
    } else {
        return Err(RESPONSE);
    };
    let handle = write(host, "audio", mime, &bytes)?;
    output(host, "audio", "audio", &handle)
}

fn enroll_voice(request: &Invocation, host: &mut dyn Host, payload: &Value) -> Result<Value, Failure> {
    let input = &payload["input"];
    let design = &input["design"];
    let voice = text(design, "voiceId")?;
    let preview_text = text(design, "previewText")?;
    let description = text(input, "prompt")?;
    if !voice.starts_with("S_") || !(3..=128).contains(&voice.len())
        || !voice.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || preview_text.chars().count() > 300 || description.chars().count() > 200 {
        return Err(INVALID);
    }
    let mut prompt = json!({"text_prompt":description});
    if let Some(id) = design["image"]["mediaId"].as_str() {
        if !design["imageUrl"].is_null() {
            return Err(INVALID);
        }
        let media = payload["media"].as_array().into_iter().flatten()
            .find(|item| item["id"] == id && item["kind"] == "image").ok_or(INVALID)?;
        if !matches!(media["mime"].as_str(), Some("image/png" | "image/jpeg" | "image/webp")) {
            return Err(INVALID);
        }
        let bytes = read(host, text(media,"handle")?, 10_000_000)?;
        prompt["image_prompt"] = json!({"image_bytes":STANDARD.encode(bytes)});
    } else if let Some(url) = design["imageUrl"].as_str() {
        prompt["image_prompt"] = json!({"image_url":url});
    }
    let language = match input["language"].as_str().unwrap_or("zh").trim().to_ascii_lowercase().as_str() {
        "zh" | "chinese" => 0,
        "en" | "english" => 1,
        _ => return Err(INVALID),
    };
    let (reply, _) = post(request, host, "voice_design", json!({
        "speaker_id":voice,"text":preview_text,"language":language,
        "prompt":prompt
    }))?;
    if reply["speaker_id"] != voice {
        return Err(RESPONSE);
    }
    let status = match reply["status"].as_u64() {
        Some(1) => "processing",
        Some(2 | 4) => "active",
        Some(3) => "failed",
        Some(0) => "unavailable",
        _ => return Err(RESPONSE),
    };
    let mut outputs = vec![];
    if let Some(url) = reply["demo_audio"].as_str().filter(|value| !value.is_empty()) {
        outputs.push(design_preview(request, host, url)?);
    } else if reply["status"] == 2 {
        return Err(RESPONSE);
    }
    let mut asset = json!({"voiceId":voice,"voiceUri":format!("speaker://{voice}"),"status":status});
    if let Some(count) = reply["available_training_times"].as_u64() {
        asset["remainingUses"] = json!(count);
    }
    if let Some(created) = reply["create_time"].as_u64() {
        asset["createdAt"] = json!(created / 1000);
    }
    if let Some(label) = input["displayName"].as_str().filter(|value| !value.is_empty()) {
        asset["label"] = json!(label);
    }
    Ok(json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":null,
        "outputs":outputs,"data":{"schemaVersion":1,"asset":asset}}))
}

fn execute(request: &Invocation, host: &mut dyn Host, payload: &Value) -> Result<Value, Failure> {
    let input = &payload["input"];
    if payload["operationId"] == "std/speech.voice.enroll" {
        return enroll_voice(request, host, payload);
    }
    if payload["operationId"] != "std/speech.synthesize" {
        return Err(("UNSUPPORTED_FEATURE","火山语音 1.0 不支持所选任务"));
    }
    let mut body = openspeech_body(input).map_err(|message| ("INVALID_INPUT",message))?;
    materialize_references(host, payload, &mut body)?;
    let mime = match body["audio_config"]["format"].as_str() {
        Some("mp3") => "audio/mpeg",
        Some("ogg_opus") => "audio/ogg",
        Some("pcm") => "audio/pcm",
        _ => "audio/wav",
    };
    let sample_rate = body["audio_config"]["sample_rate"].as_u64().unwrap_or(40_000) as u32;
    let expect_subtitle = body["audio_config"]["enable_subtitle"] == true;
    let (parsed, response) = post(request, host, "create", body)?;
    let bytes = STANDARD.decode(text(&parsed,"audio").map_err(|_| RESPONSE)?).map_err(|_| RESPONSE)?;
    if bytes.is_empty() {
        return Err(RESPONSE);
    }
    let mut outputs = if mime == "audio/pcm" {
        let playback = crate::pcm::wrap_for_playback(&bytes, sample_rate).ok_or(RESPONSE)?;
        let wav = write(host, "audio", "audio/wav", &playback)?;
        let raw = write(host, "file", "application/octet-stream", &bytes)?;
        vec![output(host, "audio", "audio", &wav)?, output(host, "file", "raw_audio", &raw)?]
    } else {
        let handle = write(host, "audio", mime, &bytes)?;
        vec![output(host, "audio", "audio", &handle)?]
    };
    if expect_subtitle {
        let srt = subtitles(&parsed["subtitle"]);
        if srt.is_empty() {
            return Err(RESPONSE);
        }
        let handle = write(host, "file", "application/octet-stream", srt.as_bytes())?;
        outputs.push(output(host, "file", "subtitle_srt", &handle)?);
    }
    let request_id = response["headers"].as_array().into_iter().flatten()
        .find(|entry| entry["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case("X-Tt-Logid")))
        .map(|entry| &entry["value"]);
    let usage = usage_from_duration(parsed.get("original_duration"));
    let result = json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":usage,"outputs":outputs,"data":{
        "schemaVersion":1,"attachments":[{"kind":"diagnostic","payload":{"code":"seed_audio_result","details":{
            "requestId":request_id,"finalDurationSeconds":parsed["duration"]
        }}}]
    }});
    Ok(result)
}

fn usage_from_duration(value: Option<&Value>) -> Value {
    let Some(seconds) = value.and_then(|item| item.as_f64()).filter(|n| *n >= 0.0) else {
        return Value::Null;
    };
    json!({"measurements": [{"metric": "duration", "unit": "seconds", "amount": format!("{seconds}"), "source": "reported"}]})
}

bgx_adapter_v2_sdk::export_adapter!(SeedAudio10);

#[cfg(test)]
mod tests {
    use super::*;
    use bgx_adapter_v2_sdk::HostPortCallV2;

    struct FixtureHost {
        audio: Vec<u8>,
        provider_reply: Vec<u8>,
        sent: Vec<u8>,
        wrote: Vec<u8>,
    }

    impl Host for FixtureHost {
        fn call(&mut self, request: HostPortCallV2) -> Result<Value, host::HostError> {
            let request = serde_json::to_value(request).unwrap();
            let args = &request["args"];
            let result = match request["method"].as_str().unwrap() {
                "host-media.create" if args["kind"] == "file" => {
                    assert_eq!(args["mimeHint"], "application/octet-stream");
                    json!("request")
                }
                "host-media.create" => json!("output"),
                "host-media.finish" => Value::Null,
                "host-media.info" => match args["handle"].as_str() {
                    Some("reference") => json!({"byteLength":self.audio.len().to_string()}),
                    Some("result") => json!({"byteLength":self.provider_reply.len().to_string()}),
                    Some("output") => json!({"id":"out","kind":"audio","mime":"audio/wav","fileName":"out.wav",
                        "byteLength":self.wrote.len().to_string()}),
                    _ => panic!("unexpected media handle"),
                },
                "host-http.execute" => {
                    assert_eq!(args["credential"], "seed-audio-10-key");
                    assert_eq!(args["plan"]["generatedHeaders"][0]["name"], "X-Api-Key");
                    json!({"status":200,"payload":{"handle":"result"}})
                }
                unexpected => panic!("unexpected port {unexpected}"),
            };
            Ok(result)
        }

        fn read_media(&mut self, handle: &str, offset: u64, amount: u32) -> Result<Vec<u8>, host::HostError> {
            let bytes = match handle {
                "reference" => &self.audio,
                "result" => &self.provider_reply,
                _ => panic!("unexpected read"),
            };
            let start = offset as usize;
            Ok(bytes[start..(start + amount as usize).min(bytes.len())].to_vec())
        }

        fn write_media(&mut self, handle: &str, bytes: &[u8]) -> Result<(), host::HostError> {
            match handle {
                "request" => self.sent.extend_from_slice(bytes),
                "output" => self.wrote.extend_from_slice(bytes),
                _ => panic!("unexpected write"),
            }
            Ok(())
        }
    }

    #[test]
    fn openspeech_receives_inline_reference_and_returns_the_audio_bytes() {
        let bytes = vec![82, 73, 70, 70];
        let mut host = FixtureHost {
            audio: bytes.clone(),
            provider_reply: serde_json::to_vec(&json!({"audio":STANDARD.encode(&bytes),"original_duration":1.25})).unwrap(),
            sent: vec![],
            wrote: vec![],
        };
        let invocation = serde_json::from_value(json!({
            "protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"fixture",
            "capabilitySlot":"speech","requestId":"req","budgetMs":10000,
            "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":"{}"
        })).unwrap();
        let payload = json!({
            "operationId":"std/speech.synthesize",
            "input":{
                "schemaVersion":1,"text":"你来了。","instruction":"用 @音频1 的声音，开心地说。",
                "referenceItems":[{"kind":"media","media":{"mediaId":"sample"}}]
            },
            "media":[{"id":"sample","kind":"audio","mime":"audio/wav","handle":"reference"}]
        });
        let result = execute(&invocation, &mut host, &payload).unwrap();
        let _: bgx_adapter_v2_sdk::SubmitCompletedV2 = serde_json::from_value(result.clone()).unwrap();
        let body: Value = serde_json::from_slice(&host.sent).unwrap();
        assert_eq!(body["references"], json!([{"audio_data":STANDARD.encode(&bytes)}]));
        assert!(body["text_prompt"].as_str().unwrap().contains("开心"));
        assert_eq!(result["outputs"][0]["media"]["handle"], "output");
        assert_eq!(result["usage"]["measurements"][0]["amount"], "1.25");
        assert_eq!(host.wrote, bytes);
    }

    #[test]
    fn voice_design_reports_processing_and_preserves_owned_speaker_id() {
        let mut host = FixtureHost {
            audio: vec![],
            provider_reply: serde_json::to_vec(&json!({
                "speaker_id":"S_trial","status":1,"available_training_times":4,"create_time":1796989000000u64
            })).unwrap(),
            sent: vec![],
            wrote: vec![],
        };
        let invocation = serde_json::from_value(json!({
            "protocolVersion":2,"operation":"submit","profileId":"fixture","bindingId":"fixture",
            "capabilitySlot":"speech","requestId":"req","budgetMs":10000,
            "negotiatedVersion":2,"enabledFeatures":[],"payloadJson":"{}"
        })).unwrap();
        for (bad_id, prompt, preview, lang) in [
            ("古风少女", "描述".to_string(), "试听".to_string(), "zh"),
            ("S_valid", "字".repeat(201), "试听".to_string(), "zh"),
            ("S_valid", "描述".to_string(), "字".repeat(301), "zh"),
            ("S_valid", "描述".to_string(), "试听".to_string(), "invalid"),
        ] {
            assert!(execute(&invocation, &mut host, &json!({
                "operationId":"std/speech.voice.enroll","operationVersion":3,"input":{
                    "schemaVersion":1,"prompt":prompt,"language":lang,
                    "design":{"voiceId":bad_id,"previewText":preview}
                }
            })).is_err());
            assert!(host.sent.is_empty());
        }
        let response = execute(&invocation, &mut host, &json!({
            "operationId":"std/speech.voice.enroll","operationVersion":3,"input":{
                "schemaVersion":1,"prompt":"缓慢、平静","design":{"voiceId":"S_trial","previewText":"明天见。"}
            }
        })).unwrap();
        let _: bgx_adapter_v2_sdk::SubmitCompletedV2 = serde_json::from_value(response.clone()).unwrap();
        let body: Value = serde_json::from_slice(&host.sent).unwrap();
        assert_eq!(body["speaker_id"], "S_trial");
        assert_eq!(body["prompt"]["text_prompt"], "缓慢、平静");
        assert_eq!(response["data"]["asset"], json!({
            "voiceId":"S_trial","voiceUri":"speaker://S_trial","status":"processing",
            "remainingUses":4,"createdAt":1796989000
        }));
        assert_eq!(response["outputs"], json!([]));
    }
}
