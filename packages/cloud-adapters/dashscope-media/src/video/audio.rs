use super::media_inputs::control;
use crate::{media_bytes, Failure};
use alloc::{format, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use bgx_adapter_v2_sdk::{host, Host};
use serde_json::{json, Value};
#[cfg(test)]
mod tests;
mod upload;

const FIELD: &str = "/referenceAudios";
pub(super) fn declare(schema: &mut Value, controls: &mut Vec<Value>, max: usize) -> Value {
    schema["properties"]["referenceAudios"] =
        json!({"type":"array","minItems":0,"maxItems":max,"items":{"type":"string","minLength":1}});
    controls.push(control(FIELD, "media", "参考音频", None));
    json!({"inputPointer":FIELD,"role":"reference_audio","mediaKind":"audio","minCount":0,"maxCount":max})
}
pub(super) fn append(
    media: &mut Vec<Value>,
    input: &Value,
    max: usize,
) -> Result<usize, (&'static str, &'static str)> {
    let Some(ids) = input.pointer(FIELD) else {
        return Ok(0);
    };
    let ids = ids
        .as_array()
        .filter(|a| a.len() <= max)
        .ok_or((FIELD, "参考音频数量超限"))?;
    for id in ids {
        let id = id
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or((FIELD, "参考音频引用无效"))?;
        media.push(json!({"type":"reference_audio","mediaId":id}));
    }
    Ok(ids.len())
}
fn invalid(msg: &'static str) -> Failure {
    Failure::new("INVALID_INPUT", msg)
}
fn u32le(data: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(offset..offset + 4)?.try_into().ok()?) as usize)
}
// Media leases can omit duration. Read RIFF chunks or count MPEG Layer III
// samples (including variable bitrate), without trusting the filename.
fn duration(data: &[u8], wav: bool) -> Option<u64> {
    if wav {
        if !data.starts_with(b"RIFF") || data.get(8..12)? != b"WAVE" {
            return None;
        }
        let (mut rate, mut len, mut i) = (0, 0, 12);
        while i + 8 <= data.len() {
            let n = u32le(data, i + 4)?;
            let chunk = data.get(i + 8..(i + 8).checked_add(n)?)?;
            match &data[i..i + 4] {
                b"fmt " => rate = u32le(chunk, 8)?,
                b"data" => len = n,
                _ => {}
            }
            i += 8 + n + (n & 1);
        }
        return (rate > 0 && len > 0).then(|| (len as u64 * 1000).div_ceil(rate as u64));
    }
    let mut i = 0;
    if data.starts_with(b"ID3") {
        let mut size = 0;
        for b in data.get(6..10)? {
            if *b >= 128 {
                return None;
            }
            size = size * 128 + *b as usize
        }
        i = 10 + size;
    }
    let mut micros = 0f64;
    while i + 4 <= data.len() {
        let h = &data[i..];
        if h.starts_with(b"TAG") || h.starts_with(b"APETAGEX") || h.iter().take(4).all(|b| *b == 0)
        {
            break;
        }
        let version = (h[1] >> 3) & 3;
        if h[0] != 255 || h[1] & 0xe6 != 0xe2 || version == 1 {
            return None;
        }
        let m1 = version == 3;
        let rates = if m1 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
            ]
        } else {
            [
                0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
            ]
        };
        let rate = [44100, 48000, 32000, 0][((h[2] >> 2) & 3) as usize] >> (3 - version).min(2);
        let kbps = rates[(h[2] >> 4) as usize];
        if rate == 0 || kbps == 0 {
            return None;
        }
        let samples = if m1 { 1152 } else { 576 };
        i += samples * 125 * kbps / rate + ((h[2] >> 1) & 1) as usize;
        if i > data.len() {
            return None;
        }
        micros += samples as f64 * 1_000_000.0 / rate as f64;
    }
    (micros > 0.0).then_some((micros / 1000.0 + 0.5) as u64)
}

pub(super) fn convert(
    host: &mut dyn Host,
    payload: &Value,
    budget: u64,
    items: &mut [Value],
    happy: bool,
    total: &mut usize,
) -> Result<(), Failure> {
    let mut ms = 0;
    let mut pending = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if item["type"] != "reference_audio" {
            continue;
        }
        let Some(id) = item["mediaId"].as_str() else {
            continue;
        };
        let handle = payload["media"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["id"] == id && v["kind"] == "audio")
            .and_then(|v| v["handle"].as_str())
            .ok_or_else(|| invalid("参考音频租约缺失"))?;
        let stat: Value = host::call(host, "host-media.info", &json!({"handle":handle}))
            .map_err(|_| invalid("无法读取参考音频"))?;
        if stat["kind"] != "audio" {
            return Err(invalid("参考音频类型不符"));
        }
        let wav = match stat["mime"].as_str() {
            Some("audio/wav" | "audio/x-wav" | "audio/wave") => true,
            Some("audio/mpeg" | "audio/mp3") => false,
            _ => return Err(invalid("请选择 WAV 或 MP3 参考音频")),
        };
        let bytes = media_bytes(host, handle, 15 * 1024 * 1024)?;
        let n = duration(&bytes, wav).ok_or_else(|| invalid("参考音频格式或长度无效"))?;
        ms += n;
        if happy && (n < 2000 || ms > 45000) {
            return Err(invalid("HappyWan 参考音频每段至少 2 秒，合计最多 45 秒"));
        }
        if !happy && (n < 1000 || ms > 15000) {
            return Err(invalid("万相参考音频每段至少 1 秒，合计最多 15 秒"));
        }
        if happy {
            *total += bytes.len();
            if *total > 42 * 1024 * 1024 {
                return Err(invalid("内嵌参考素材过大，请缩小文件"));
            }
        }
        pending.push((index, bytes, wav));
    }
    for (index, bytes, wav) in pending {
        let ext = if wav { "wav" } else { "mp3" };
        let url = if happy {
            format!("data:audio/{ext};base64,{}", STANDARD.encode(bytes))
        } else {
            upload::upload(host, payload, budget, &bytes, ext, index)?
        };
        items[index] = json!({"type":"reference_audio","url":url});
    }
    Ok(())
}
