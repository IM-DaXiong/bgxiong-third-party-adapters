//! 比格熊临时媒体。只用宿主的文件级短票，百炼凭据不离开工作空间。
use super::invalid;
use crate::{media_bytes, put_media, Failure};
use alloc::{
    format,
    string::{String, ToString},
};
use bgx_adapter_v2_sdk::{host, Host};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn request(host: &mut dyn Host, budget: u64, path: &str, data: &[u8]) -> Result<Value, Failure> {
    let resolve = path == "resolve";
    let method = if resolve { "POST" } else { "PUT" };
    let mime = if resolve {
        "application/json"
    } else {
        "application/octet-stream"
    };
    let handle = put_media(host, "file", "application/octet-stream", data)?;
    let plan = json!({
        "method":method,"url":format!("https://www.bgxiong.com/client/v1/temp-media/{path}"),
        "headers":[{"name":"Content-Type","value":mime}],
        "generatedHeaders":[{"name":"Authorization","kind":"bearer","targetField":"Authorization"}],
        "body":{"kind":"media","handle":handle},"sink":{"kind":"media"},"timeoutMs":budget
    });
    let failed = || {
        Failure::new(
            "UPSTREAM_ERROR",
            "比格熊临时媒体服务不可用，请检查客户端版本和登录状态，未提交视频任务",
        )
    };
    let response: Value = host::call(
        host,
        "host-http.execute",
        &json!({"plan":plan,"credential":"bgx-temp-media"}),
    )
    .map_err(|_| failed())?;
    match response["status"].as_u64() {
        Some(200) => {}
        Some(409 | 429) => {
            return Err(Failure::new(
                "UPSTREAM_ERROR",
                "参考音频上传繁忙，请稍后重试",
            ))
        }
        Some(413 | 415 | 422) => return Err(invalid("请检查参考音频大小和格式，支持 WAV 或 MP3")),
        _ => return Err(failed()),
    }
    let handle = response["payload"]["handle"].as_str().ok_or_else(failed)?;
    serde_json::from_slice(&media_bytes(host, handle, 64 * 1024)?).map_err(|_| failed())
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn valid_url(url: &str) -> bool {
    let Some(path) = url.strip_prefix("https://r.bgxiong.com/temp-media/v1/") else {
        return false;
    };
    let mut parts = path.split('/');
    matches!((parts.next(),parts.next(),parts.next(),parts.next()),(Some(id),Some(time),Some(sig),None)
        if hex(id,64) && time.len()==10 && time.bytes().all(|b| b.is_ascii_digit()) && hex(sig,64))
}

pub(super) fn upload(host: &mut dyn Host, budget: u64, data: &[u8]) -> Result<String, Failure> {
    let spec =
        json!({"sha256":format!("{:x}",Sha256::digest(data)),"bytes":data.len(),"kind":"audio"});
    let mut result = request(host, budget, "resolve", spec.to_string().as_bytes())?;
    if result["state"] == "upload" {
        let id = result["uploadId"]
            .as_str()
            .filter(|s| hex(s, 48))
            .ok_or_else(|| invalid("临时上传凭证无效"))?;
        result = request(host, budget, &format!("objects/{id}"), data)?;
    }
    result["url"]
        .as_str()
        .filter(|u| result["state"] == "ready" && valid_url(u))
        .map(String::from)
        .ok_or_else(|| invalid("临时媒体读取地址无效"))
}

#[test]
fn rejects_untrusted_read_urls() {
    let path = format!("{}/1800000000/{}", "a".repeat(64), "b".repeat(64));
    assert!(!valid_url(&format!(
        "https://r.bgxiong.com.example/temp-media/v1/{path}"
    )));
    assert!(!valid_url(&format!(
        "https://r.bgxiong.com/temp-media/v1/{path}?key=x"
    )));
}
