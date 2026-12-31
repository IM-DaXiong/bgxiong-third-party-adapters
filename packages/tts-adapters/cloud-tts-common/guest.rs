use crate::{
    events::{usage, Events, ResultAudio},
    map,
    options::*,
    CAPABILITIES, CREDENTIAL, SEED,
};
use alloc::{format, string::String, vec, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

const CHUNK: usize = 256 * 1024;
pub struct Speech;
impl Adapter for Speech {
    fn invoke(request: Invocation, host: &mut dyn Host) -> Response {
        let operation = serde_json::to_value(&request.r#operation).expect("operation");
        let result = match operation.as_str() {
            Some("capabilities") => serde_json::from_str(CAPABILITIES).map_err(|_| INVALID),
            Some("probe") => Ok(
                json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
            ),
            Some("submit") => serde_json::from_str(&request.r#payload_json)
                .map_err(|_| INVALID)
                .and_then(|p| execute(host, &request, &p)),
            _ => Err(("UNSUPPORTED_FEATURE", "请使用语音合成或音色管理操作".into())),
        };
        match result{
   Ok(v)=>guest::completed_response(&request,&v).expect("completed"),
   Err((code,message))=>serde_json::from_value(json!({"protocolVersion":2,"operation":operation,"error":{"code":code,"message":message.as_ref(),"retryable":false,"vendorCode":null,"vendorRequestId":null}})).expect("error")
  }
    }
}
fn media(host: &mut dyn Host, method: &str, args: Value) -> Result<Value, Failure> {
    host::call(host, method, &args).map_err(|_| STORAGE)
}
fn chunks(
    host: &mut dyn Host,
    handle: &str,
    max: usize,
    mut sink: impl FnMut(&[u8]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let info = media(host, "host-media.info", json!({"handle":handle}))?;
    let n = info["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| *n > 0 && *n <= max)
        .ok_or(STORAGE)?;
    let mut offset = 0;
    while offset < n {
        let count = CHUNK.min(n - offset);
        let block = host
            .read_media(handle, offset as u64, count as u32)
            .map_err(|_| STORAGE)?;
        if block.is_empty() || block.len() > count {
            return Err(STORAGE);
        }
        sink(&block)?;
        offset += block.len()
    }
    Ok(())
}
fn read(host: &mut dyn Host, handle: &str, limit: usize) -> Result<Vec<u8>, Failure> {
    let mut data = Vec::new();
    chunks(host, handle, limit, |b| {
        data.try_reserve(b.len()).map_err(|_| STORAGE)?;
        data.extend_from_slice(b);
        Ok(())
    })?;
    Ok(data)
}
fn write(host: &mut dyn Host, kind: &str, mime: &str, bytes: &[u8]) -> Result<String, Failure> {
    let created = media(
        host,
        "host-media.create",
        json!({"kind":kind,"mimeHint":mime}),
    )?;
    let id = created.as_str().ok_or(STORAGE)?;
    for block in bytes.chunks(CHUNK) {
        host.write_media(id, block).map_err(|_| STORAGE)?
    }
    media(host, "host-media.finish", json!({"handle":id}))?;
    Ok(String::from(id))
}
fn output(host: &mut dyn Host, role: &str, mime: &str, bytes: &[u8]) -> Result<Value, Failure> {
    let kind = if role == "audio" { "audio" } else { "file" };
    let id = write(host, kind, mime, bytes)?;
    let info = media(host, "host-media.info", json!({"handle":id}))?;
    if info["kind"] != kind || info["byteLength"] != format!("{}", bytes.len()) || bytes.is_empty()
    {
        return Err(STORAGE);
    }
    Ok(
        json!({"kind":"media","role":role,"media":{"id":info["id"],"kind":kind,"handle":id,"mime":info["mime"],"fileName":info["fileName"],"byteLength":info["byteLength"]}}),
    )
}
fn post(
    host: &mut dyn Host,
    r: &Invocation,
    p: &Value,
    path: &str,
    body: Value,
    sse: bool,
) -> Result<Value, Failure> {
    let url = format!("{}{}", map::origin(p)?, path);
    let bytes = serde_json::to_vec(&body).map_err(|_| INVALID)?;
    drop(body);
    let handle = write(host, "file", "application/octet-stream", &bytes)?;
    drop(bytes);
    let mut headers = vec![json!({"name":"Content-Type","value":"application/json"})];
    let auth = if SEED {
        let header = if path.ends_with("/streaming") {
            "X-Request-Id"
        } else {
            "X-Api-Request-Id"
        };
        headers.push(json!({"name":header,"value":r.r#request_id}));
        json!({"name":"X-Api-Key","kind":"custom-header","targetField":"X-Api-Key"})
    } else {
        if sse {
            headers.push(json!({"name":"X-DashScope-SSE","value":"enable"}))
        }
        json!({"name":"Authorization","kind":"bearer","targetField":"Authorization"})
    };
    let response:Value=host::call(host,"host-http.execute",&json!({
   "plan":{"method":"POST","url":url,"headers":headers,"generatedHeaders":[auth],
   "body":{"kind":"media","handle":handle},"sink":{"kind":"media"},"timeoutMs":r.r#budget_ms},"credential":CREDENTIAL
 })).map_err(|err|{
  let code=serde_json::to_value(err).unwrap_or(Value::Null);
  if code["code"]=="PERMISSION_DENIED"{("PERMISSION_DENIED","请核对所选账号和语音服务地址".into())}else{("ACCEPTANCE_UNKNOWN","无法确认语音服务是否已受理，请先核对原任务".into())}
 })?;
    match response["status"].as_u64() {
        Some(200) => Ok(response),
        Some(401 | 403) => Err(("UNAUTHORIZED", "请检查语音账号与模型授权".into())),
        Some(402) => Err((
            "RESOURCE_UNAVAILABLE",
            "请检查语音账号余额和服务状态".into(),
        )),
        Some(400 | 404 | 422) => Err(("INVALID_INPUT", "请检查音色编号、语种与音频参数".into())),
        Some(429) => Err(("RATE_LIMITED", "请求过多，请稍后再试".into())),
        _ => Err((
            "ACCEPTANCE_UNKNOWN",
            "语音服务未返回确定结果，请先核对原任务".into(),
        )),
    }
}
// Only this field in a successful Qwen synthesis response may request the
// broker's exact HTTPS result-link lease. Do not rewrite the signed path/query.
fn qwen_result_url(body: &Value) -> Result<String, Failure> {
    let url = text(&body["output"]["audio"], "url").map_err(|_| REPLY)?;
    if url.starts_with("https://") {
        return Ok(String::from(url));
    }
    let raw = url.strip_prefix("http://").ok_or(REPLY)?;
    let (domain, path) = raw.split_once('/').ok_or(REPLY)?;
    let (bucket, endpoint) = domain.split_once('.').ok_or(REPLY)?;
    if SEED
        || path.is_empty()
        || raw.contains(['#', '\\'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !matches!(
            endpoint,
            "oss-cn-beijing.aliyuncs.com" | "oss-ap-southeast-1.aliyuncs.com"
        )
        || !(3..=63).contains(&bucket.len())
        || bucket.starts_with('-')
        || bucket.ends_with('-')
        || !bucket
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(REPLY);
    }
    Ok(format!("https://{raw}"))
}

fn download(host: &mut dyn Host, url: &str, budget: u64) -> Result<Vec<u8>, Failure> {
    let domain = url
        .strip_prefix("https://")
        .and_then(|u| u.split_once('/'))
        .map(|t| t.0)
        .ok_or(REPLY)?;
    if domain.contains(['@', ':', '\\'])
        || !domain.contains('.')
        || url.contains('#')
        || url.chars().any(char::is_control)
    {
        return Err(REPLY);
    }
    let response:Value=host::call(host,"host-http.execute",&json!({"plan":{"method":"GET","url":url,
 "headers":[],"generatedHeaders":[],"body":{"kind":"none"},"sink":{"kind":"media"},"timeoutMs":budget},"credential":null})).map_err(|_|STORAGE)?;
    if response["status"] != 200 {
        return Err(STORAGE);
    }
    read(host, text(&response["payload"], "handle")?, usize::MAX)
}
fn file_mime(bytes: &[u8]) -> Result<&'static str, Failure> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Ok("audio/wav")
    } else if bytes.starts_with(b"OggS") {
        Ok("audio/ogg")
    } else if bytes.starts_with(b"ID3")
        || bytes
            .get(..2)
            .is_some_and(|b| b[0] == 0xff && b[1] & 0xe0 == 0xe0)
    {
        Ok("audio/mpeg")
    } else {
        Err(REPLY)
    }
}
fn wav(samples: &[u8], rate: u32) -> Result<Vec<u8>, Failure> {
    if samples.is_empty() || samples.len() % 2 != 0 {
        return Err(REPLY);
    }
    let size = u32::try_from(samples.len()).map_err(|_| STORAGE)?;
    let mut data = Vec::new();
    data.try_reserve_exact(44 + samples.len())
        .map_err(|_| STORAGE)?;
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&size.checked_add(36).ok_or(STORAGE)?.to_le_bytes());
    data.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 2).to_le_bytes());
    data.extend_from_slice(b"\x02\0\x10\0data");
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(samples);
    Ok(data)
}

// A streaming provider may split one WAV across events or send complete WAVs.
// Only splice explicit, matching PCM frames; never reinterpret a different rate.
fn check_wav(data: &mut Vec<u8>, rate: u32) -> Result<(), Failure> {
    let number = |b: &[u8]| -> Result<u32, Failure> {
        Ok(u32::from_le_bytes(
            b.get(..4).ok_or(REPLY)?.try_into().map_err(|_| REPLY)?,
        ))
    };
    // Qwen can leave encoder placeholders in both lengths of a complete
    // mono PCM result. Never repair an arbitrary truncated or mismatched WAV.
    if !SEED
        && data.len() >= 44
        && data.starts_with(b"RIFF")
        && number(&data[4..])? == 0x7fff_ffbf
        && number(&data[40..])? == 0x7fff_ff9b
    {
        let size = u32::try_from(data.len() - 44).map_err(|_| REPLY)?;
        if size == 0
            || size % 2 != 0
            || data[8..24] != *b"WAVEfmt \x10\0\0\0\x01\0\x01\0"
            || number(&data[24..])? != rate
            || number(&data[28..])? != rate.checked_mul(2).ok_or(REPLY)?
            || data[32..40] != *b"\x02\0\x10\0data"
        {
            return Err(REPLY);
        }
        data[4..8].copy_from_slice(&size.checked_add(36).ok_or(REPLY)?.to_le_bytes());
        data[40..44].copy_from_slice(&size.to_le_bytes());
    }
    let mut next = data.as_slice();
    let mut samples = Vec::new();
    while !next.is_empty() {
        if file_mime(next)? != "audio/wav" {
            return Err(REPLY);
        }
        let size = number(&next[4..])?;
        let total = if matches!(size, 0 | u32::MAX) {
            next.len()
        } else {
            (size as usize).checked_add(8).ok_or(REPLY)?
        };
        let mut chunks = next.get(12..total).ok_or(REPLY)?;
        next = &next[total..];
        let mut fmt = false;
        let mut block = None;
        while !chunks.is_empty() {
            let header = chunks.get(..8).ok_or(REPLY)?;
            let n = number(&header[4..])?;
            chunks = &chunks[8..];
            let n = if &header[..4] == b"data" && matches!(n, 0 | u32::MAX) {
                chunks.len()
            } else {
                n as usize
            };
            let chunk = chunks.get(..n).ok_or(REPLY)?;
            match &header[..4] {
                b"fmt " if chunk.len() >= 16 => {
                    if fmt
                        || chunk[..4] != [1, 0, 1, 0]
                        || number(&chunk[4..])? != rate
                        || chunk[12..16] != [2, 0, 16, 0]
                    {
                        return Err(REPLY);
                    }
                    fmt = true
                }
                b"data" => {
                    if !fmt || block.is_some() || chunk.is_empty() || n % 2 != 0 {
                        return Err(REPLY);
                    }
                    block = Some(chunk)
                }
                _ => (),
            }
            chunks = chunks.get(n + (n % 2)..).ok_or(REPLY)?;
        }
        let block = block.ok_or(REPLY)?;
        if samples.is_empty() && next.is_empty() {
            return Ok(());
        }
        samples.try_reserve(block.len()).map_err(|_| STORAGE)?;
        samples.extend_from_slice(block);
    }
    *data = wav(&samples, rate)?;
    Ok(())
}

#[cfg(test)]
mod wave_tests {
    use super::*;
    #[test]
    fn qwen_placeholder_lengths_preserve_all_pcm_frames() {
        let canonical = wav(&vec![1; 38400], 24000).unwrap();
        let mut bytes = canonical.clone();
        bytes[4..8].copy_from_slice(&0x7fff_ffbfu32.to_le_bytes());
        bytes[40..44].copy_from_slice(&0x7fff_ff9bu32.to_le_bytes());
        let mut bad = bytes.clone();
        bad.pop();
        assert!(check_wav(&mut bad, 24000).is_err());
        let mut bad = bytes.clone();
        bad[40] = 0;
        assert!(check_wav(&mut bad, 24000).is_err());
        let mut bad = bytes.clone();
        bad[28] = 0;
        assert!(check_wav(&mut bad, 24000).is_err());
        if SEED {
            assert!(check_wav(&mut bytes, 24000).is_err());
        } else {
            check_wav(&mut bytes, 24000).unwrap();
            assert_eq!(bytes, canonical);
        }
    }

    #[test]
    fn validates_wav_across_sentences() {
        let mut data = wav(&[0, 1, 2, 3], 24000).unwrap();
        assert!(check_wav(&mut data, 8000).is_err());
        data.extend_from_slice(&wav(&[4, 5], 24000).unwrap());
        check_wav(&mut data, 24000).unwrap();
        assert_eq!(data, wav(&[0, 1, 2, 3, 4, 5], 24000).unwrap());
        data.pop();
        assert!(check_wav(&mut data, 24000).is_err());
    }
}

fn json_response(host: &mut dyn Host, h: &str) -> Result<Value, Failure> {
    let bytes = read(host, h, 16 * 1024 * 1024)?;
    let response: Value = serde_json::from_slice(&bytes).map_err(|_| REPLY)?;
    if !response["code"].is_null() && response["code"] != 0 && response["code"] != 20000000 {
        return Err(REPLY);
    }
    Ok(response)
}
fn execute(host: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value, Failure> {
    let input = &p["input"];
    match text(p, "operationId")? {
        "std/speech.voice.enroll" | "std/speech.voice.get" => {
            let query = p["operationId"] == "std/speech.voice.get";
            let image = &input["design"]["image"]["mediaId"];
            let media_id = if image.is_string() {
                image
            } else {
                &input["sampleAudio"]["mediaId"]
            };
            let media = if let Some(id) = media_id.as_str() {
                let slot = p["media"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|m| {
                        m["id"] == id
                            && m["kind"] == if image.is_string() { "image" } else { "audio" }
                    })
                    .ok_or(INVALID)?;
                let mime = text(slot, "mime")?;
                let pcm = SEED && !image.is_string() && id == "voice-sample-pcm24k-s16le";
                let bytes = read(
                    host,
                    text(slot, "handle")?,
                    10 * 1024 * 1024 + if pcm { 44 } else { 0 },
                )?;
                if pcm {
                    // The host wraps raw mono 24 kHz s16le in a canonical WAV for SDK probing.
                    require(matches!(mime, "audio/wav" | "audio/x-wav"))?;
                    let samples = bytes.get(44..).ok_or(INVALID)?;
                    require(
                        (48000 * 10..=48000 * 60).contains(&samples.len())
                            && wav(samples, 24000)? == bytes,
                    )?;
                    Some(("audio/pcm", STANDARD.encode(samples)))
                } else {
                    Some((mime, STANDARD.encode(bytes)))
                }
            } else {
                None
            };
            let (path, body) = map::voice(input, query, media)?;
            let response = post(host, r, p, path, body, false)?;
            let reply = json_response(host, text(&response["payload"], "handle")?)?;
            let (asset, preview) = map::asset(&reply, input, query)?;
            let mut outputs = vec![];
            // An expired preview must not turn accepted enrollment into a second attempt.
            if !query {
                if let Some(url) = preview {
                    if let Ok(audio) = download(host, url, r.r#budget_ms)
                        .and_then(|data| output(host, "audio", file_mime(&data)?, &data))
                    {
                        outputs.push(audio)
                    }
                }
            }
            Ok(
                json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":null,"outputs":outputs,"data":{"schemaVersion":1,"asset":asset}}),
            )
        }
        "std/speech.synthesize" => {
            let plan = map::synthesize(input)?;
            let response = post(host, r, p, &plan.path, plan.body, plan.stream && !SEED)?;
            let handle = text(&response["payload"], "handle")?;
            let mut audio = if plan.stream {
                let mut events = Events::new(!SEED);
                chunks(host, handle, usize::MAX, |block| events.feed(block))?;
                events.finish()?
            } else {
                let body = json_response(host, handle)?;
                if body["output"]["finish_reason"] != "stop" {
                    return Err(REPLY);
                }
                ResultAudio {
                    data: download(host, &qwen_result_url(&body)?, r.r#budget_ms)?,
                    request_id: body["request_id"].as_str().map(String::from),
                    characters: body["usage"]["characters"].as_u64(),
                    ..ResultAudio::default()
                }
            };
            let mut outputs = if plan.mime == "audio/pcm" {
                let playback = wav(&audio.data, plan.rate)?;
                vec![
                    output(host, "audio", "audio/wav", &playback)?,
                    output(host, "raw_audio", "application/octet-stream", &audio.data)?,
                ]
            } else {
                if plan.mime == "audio/wav" {
                    check_wav(&mut audio.data, plan.rate)?
                }
                let mime = file_mime(&audio.data)?;
                if mime != plan.mime && !(mime == "audio/ogg" && plan.mime == "audio/opus") {
                    return Err(REPLY);
                }
                vec![output(host, "audio", plan.mime, &audio.data)?]
            };
            for role in plan.captions {
                outputs.push(output(
                    host,
                    &role,
                    "application/octet-stream",
                    audio.caption(&role)?.as_bytes(),
                )?)
            }
            let id = audio.request_id.as_deref().or_else(|| {
                response["headers"]
                    .as_array()?
                    .iter()
                    .find(|h| {
                        h["name"]
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case("x-tt-logid"))
                    })?
                    .get("value")?
                    .as_str()
            });
            Ok(
                json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,"usage":usage(audio.characters),"outputs":outputs,
    "data":{"schemaVersion":1,"attachments":[{"kind":"diagnostic","payload":{"code":"speech_request","details":{"requestId":r.r#request_id,"vendorRequestId":id}}}]}}),
            )
        }
        _ => Err(INVALID),
    }
}
