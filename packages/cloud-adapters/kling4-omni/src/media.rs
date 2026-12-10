use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{Host, Invocation};
use serde_json::{json, Value};

use crate::{
    authentication::is_allowed_download_url, failure, http, invalid, malformed, port, Result,
};

// Multiple of 3 bytes so only the final block emits Base64 padding.
const CHUNK: usize = 48 * 1024;
pub(crate) const KLING4_IMAGE_MAX_BYTES: usize = 30_000_000;
pub(crate) const CLASSIC_IMAGE_MAX_BYTES: usize = 10_000_000;

pub(crate) fn write_media_bytes(h: &mut dyn Host, handle: &str, bytes: &[u8]) -> Result<()> {
    h.write_media(handle, bytes).map_err(|error| {
        let code = serde_json::to_value(&error).unwrap_or(Value::Null);
        failure(
            match code["code"].as_str() {
                Some("PERMISSION_DENIED") => "PERMISSION_DENIED",
                Some("BUDGET_EXCEEDED") => "BUDGET_EXCEEDED",
                Some("TIMEOUT") => "TIMEOUT",
                _ => "RESOURCE_UNAVAILABLE",
            },
            "SDK 受管端口未完成请求",
        )
    })?;
    Ok(())
}

pub(crate) fn media_id_from_value(value: &Value) -> Option<&str> {
    value
        .as_str()
        .or_else(|| value["mediaId"].as_str())
        .filter(|id| !id.is_empty())
}

pub(crate) fn measured_image<'a>(
    host: &mut dyn Host,
    payload: &'a Value,
    id: &str,
    max_bytes: usize,
) -> Result<(&'a str, usize)> {
    let lease = payload["media"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|media| media["id"] == id || media["mediaId"] == id)
        .ok_or_else(|| invalid("可灵参考图租约缺失"))?;
    let handle = lease["handle"]
        .as_str()
        .filter(|handle| !handle.is_empty())
        .ok_or_else(|| invalid("可灵参考图句柄无效"))?;
    let stat = port(host, "host-media.info", json!({"handle":handle}))?;
    if stat["id"] != id
        || stat["byteLength"] != lease["byteLength"]
        || stat["mime"] != lease["mime"]
    {
        return Err(invalid("可灵参考图与冻结媒体租约不一致"));
    }
    let invalid_image = || {
        if max_bytes <= CLASSIC_IMAGE_MAX_BYTES {
            invalid("可灵参考图须为 JPEG 或 PNG，宽高至少 300 像素，画幅 2:5 到 5:2，且不超过 10 MB")
        } else {
            invalid("可灵参考图须为 JPEG 或 PNG，宽高至少 300 像素，画幅 2:5 到 5:2，且不超过 30 MB")
        }
    };
    let width = stat["width"]
        .as_u64()
        .filter(|n| (300..=u32::MAX as u64).contains(n))
        .ok_or_else(invalid_image)?;
    let height = stat["height"]
        .as_u64()
        .filter(|n| (300..=u32::MAX as u64).contains(n))
        .ok_or_else(invalid_image)?;
    if stat["kind"] != "image"
        || !matches!(stat["mime"].as_str(), Some("image/jpeg" | "image/png"))
        || width * 5 < height * 2
        || height * 5 < width * 2
    {
        return Err(invalid_image());
    }
    let length = stat["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (1..=max_bytes).contains(n))
        .ok_or_else(invalid_image)?;
    Ok((handle, length))
}

pub(crate) fn append_base64(
    host: &mut dyn Host,
    target: &str,
    source: &str,
    length: usize,
) -> Result<()> {
    let mut offset = 0;
    while offset < length {
        let count = CHUNK.min(length - offset);
        let bytes = host.read_media(source, offset as u64, count as u32).map_err(|error| {
            let code = serde_json::to_value(&error).unwrap_or(Value::Null);
            failure(
                match code["code"].as_str() {
                    Some("PERMISSION_DENIED") => "PERMISSION_DENIED",
                    Some("BUDGET_EXCEEDED") => "BUDGET_EXCEEDED",
                    Some("TIMEOUT") => "TIMEOUT",
                    _ => "RESOURCE_UNAVAILABLE",
                },
                "SDK 受管端口未完成请求",
            )
        })?;
        if bytes.len() != count {
            return Err(invalid("读取参考图时字节长度与冻结租约不一致"));
        }
        write_media_bytes(host, target, STANDARD.encode(&bytes).as_bytes())?;
        offset += count;
    }
    Ok(())
}

/// Streams a Kling 4.0 `contents` JSON payload into a managed file handle so
/// large images (up to 10 × 30 MB) never expand into a giant in-memory Vec.
pub(crate) fn stream_kling4_contents_body(
    host: &mut dyn Host,
    payload: &Value,
    prompt_text: &str,
    image_items: &[(&str, &str, &str)], // (content_type, alias_id, media_id)
    static_items: &[Value],
    settings: &Value,
    options: &Value,
) -> Result<Value> {
    if image_items.is_empty() {
        let mut contents = Vec::with_capacity(1 + static_items.len());
        contents.push(json!({"type":"prompt","text":prompt_text}));
        contents.extend(static_items.iter().cloned());
        let body = json!({"contents":contents,"settings":settings,"options":options});
        return Ok(json!({"kind":"bytes","bytes":body.to_string().into_bytes()}));
    }

    let mut measured = Vec::with_capacity(image_items.len());
    for &(content_type, alias_id, media_id) in image_items {
        let (handle, size) = measured_image(host, payload, media_id, KLING4_IMAGE_MAX_BYTES)?;
        measured.push((content_type, alias_id, handle, size));
    }

    let handle = port(
        host,
        "host-media.create",
        json!({"kind":"file","mimeHint":"application/octet-stream"}),
    )?
    .as_str()
    .ok_or_else(malformed)?
    .to_string();

    let result = (|| {
        let prompt_item = json!({"type":"prompt","text":prompt_text});
        write_media_bytes(
            host,
            &handle,
            format!("{{\"contents\":[{prompt_item}").as_bytes(),
        )?;
        for (content_type, alias_id, source, size) in measured {
            let ct = serde_json::to_string(content_type).map_err(|_| malformed())?;
            let id = serde_json::to_string(alias_id).map_err(|_| malformed())?;
            write_media_bytes(
                host,
                &handle,
                format!(",{{\"type\":{ct},\"id\":{id},\"url\":\"").as_bytes(),
            )?;
            append_base64(host, &handle, source, size)?;
            write_media_bytes(host, &handle, b"\"}")?;
        }
        for item in static_items {
            write_media_bytes(host, &handle, format!(",{item}").as_bytes())?;
        }
        write_media_bytes(
            host,
            &handle,
            format!("],\"settings\":{settings},\"options\":{options}}}").as_bytes(),
        )?;
        port(host, "host-media.finish", json!({"handle":handle}))?;
        Ok(json!({"kind":"media","handle":handle}))
    })();
    if result.is_err() {
        let _ = port(host, "host-media.release", json!({"handle":handle}));
    }
    result
}

pub(crate) fn download_video(h: &mut dyn Host, r: &Invocation, task: &Value) -> Result<(Value, Option<String>)> {
    let mut videos = task["outputs"]
        .as_array()
        .ok_or_else(malformed)?
        .iter()
        .filter(|row| row["type"] == "video" || row["video"].is_object());
    let video = videos
        .next()
        .filter(|_| videos.next().is_none())
        .ok_or_else(malformed)?;
    let url = video["url"]
        .as_str()
        .or_else(|| video["video"]["url"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(malformed)?;
    let duration = video["duration"]
        .as_str()
        .or_else(|| video["video"]["duration"].as_str())
        .map(ToString::to_string);
    if !is_allowed_download_url(url) {
        return Err(failure(
            "PERMISSION_DENIED",
            "云端任务已完成，原片地址超出已核定的可灵下载域名",
        ));
    }
    let response = http(h, r, "GET", url.into(), json!({"kind":"none"}), None)?;
    if response["status"] != 200 {
        return Err(failure(
            "UPSTREAM_ERROR",
            "云端任务已完成，原片下载未完成，可按原任务续查",
        ));
    }
    let handle = response["payload"]["handle"]
        .as_str()
        .ok_or_else(malformed)?;
    let stat = port(h, "host-media.info", json!({"handle":handle}))?;
    let positive = |value: &Value| {
        value
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n > 0)
    };
    if stat["kind"] != "video"
        || !stat["mime"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("video/"))
        || !positive(&stat["byteLength"])
        || !positive(&stat["durationMs"])
        || !stat["width"].as_u64().is_some_and(|n| n > 0)
        || !stat["height"].as_u64().is_some_and(|n| n > 0)
    {
        return Err(failure("UPSTREAM_ERROR", "原片未通过 SDK 视频探测"));
    }
    Ok((
        json!({"kind":"media","role":"video","media":{
            "id":stat["id"],"kind":"video","handle":handle,"mime":stat["mime"],
            "fileName":stat["fileName"],"byteLength":stat["byteLength"]
        }}),
        duration,
    ))
}
