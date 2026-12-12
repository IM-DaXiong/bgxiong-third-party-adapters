//! 阿里云临时存储仅供开发验证，有效期 48 小时，不适用于生产。
//! 自有服务上线时替换此模块与安装信封内的源站，返回短期 HTTPS URL。
//! 账号令牌仅由宿主注入百炼工作空间，绝不转交给存储服务。
use super::invalid;
use crate::{exchange, put_media, Failure};
use alloc::{format, string::String, vec::Vec};
use bgx_adapter_v2_sdk::{host, Host};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
// Development only. No bearer credential is passed to the storage origin.
pub(super) fn upload(
    host: &mut dyn Host,
    payload: &Value,
    budget: u64,
    data: &[u8],
    ext: &str,
    index: usize,
) -> Result<String, Failure> {
    let model = payload["modelId"]
        .as_str()
        .filter(|s| super::super::MODELS.contains(s))
        .ok_or_else(|| invalid("万相模型无效"))?;
    let (result, _) = exchange(
        host,
        payload,
        &format!("/api/v1/uploads?action=getPolicy&model={model}"),
        "GET",
        None,
        json!([]),
        budget,
    )?;
    let policy = &result["data"];
    let field = |name: &str| {
        policy[name]
            .as_str()
            .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
            .ok_or_else(|| invalid("百炼临时上传凭证不完整"))
    };
    let origin = field("upload_host")?.trim_end_matches('/');
    if !origin.starts_with("https://dashscope-instant.oss-")
        || !origin.ends_with(".aliyuncs.com")
        || !origin[8..]
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    {
        return Err(invalid("百炼临时上传源站未获授权"));
    }
    let dir = field("upload_dir")?.trim_end_matches('/');
    if dir.is_empty()
        || dir.split('/').any(|s| {
            s.is_empty()
                || s == "."
                || s == ".."
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        })
    {
        return Err(invalid("百炼临时路径无效"));
    }
    let hash = Sha256::digest(data);
    let file = format!("{hash:x}-{index}.{ext}");
    let key = format!("{dir}/{file}");
    let boundary = format!("bgx{hash:x}");
    let mut body = Vec::new();
    for (name, value) in [
        ("OSSAccessKeyId", field("oss_access_key_id")?),
        ("Signature", field("signature")?),
        ("policy", field("policy")?),
        ("x-oss-object-acl", field("x_oss_object_acl")?),
        ("x-oss-forbid-overwrite", field("x_oss_forbid_overwrite")?),
        ("key", &key),
        ("success_action_status", "200"),
    ] {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file}\"\r\nContent-Type: audio/{ext}\r\n\r\n").as_bytes());
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let handle = put_media(host, "file", "application/octet-stream", &body)?;
    let failed = || Failure::new("UPSTREAM_ERROR", "参考音频上传失败，未提交视频任务");
    let plan = json!({
        "method":"POST","url":origin,
        "headers":[{"name":"Content-Type","value":format!("multipart/form-data; boundary={boundary}")}],
        "generatedHeaders":[], "body":{"kind":"media","handle":handle},
        "sink":{"kind":"media"},"timeoutMs":budget
    });
    let response: Value = host::call(host, "host-http.execute", &json!({"plan":plan,"credential":null}))
        .map_err(|_| failed())?;
    if response["status"] != 200 {
        return Err(failed());
    }
    Ok(format!("oss://{key}"))
}
