//! All network and media access goes through the SDK broker.
use super::*;
use bgx_adapter_v2_sdk::host;

const CHUNK: usize = 256 * 1024;
const MEDIA: (&str, &str) = ("RESOURCE_UNAVAILABLE", "无法读取或保存语音媒体");
const DENIED: (&str, &str) = ("PERMISSION_DENIED", "请检查百炼账号和服务地址");
const UNKNOWN: (&str, &str) = (
    "ACCEPTANCE_UNKNOWN",
    "无法确认语音服务是否已受理，请先核对原任务",
);

fn label(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

// The host supplies only the origin of the bound account. Never accept userinfo,
// a path on the credentialed URL, or arbitrary subdomains of the cloud provider.
pub(super) fn origin(s: &str) -> Outcome<&str> {
    let value = s.strip_suffix('/').unwrap_or(s);
    let name = value.strip_prefix("https://").ok_or(DENIED)?;
    let public = matches!(
        name,
        "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com"
    );
    let workspace = name.split_once('.').is_some_and(|(space, zone)| {
        label(space)
            && space != "token-plan"
            && matches!(
                zone,
                "cn-beijing.maas.aliyuncs.com" | "ap-southeast-1.maas.aliyuncs.com"
            )
    });
    if !public && !workspace {
        return Err(DENIED);
    }
    Ok(value)
}

fn rpc(h: &mut dyn Host, method: &str, args: Value) -> Outcome<Value> {
    host::call(h, method, &args).map_err(|_| MEDIA)
}

fn write(h: &mut dyn Host, kind: &str, mime: &str, bytes: &[u8]) -> Outcome<String> {
    let id = rpc(h, "host-media.create", json!({"kind":kind,"mimeHint":mime}))?;
    let id = id.as_str().ok_or(MEDIA)?;
    for part in bytes.chunks(CHUNK) {
        h.write_media(id, part).map_err(|_| MEDIA)?;
    }
    rpc(h, "host-media.finish", json!({"handle":id}))?;
    Ok(String::from(id))
}

fn read(h: &mut dyn Host, reply: &Value) -> Outcome<Vec<u8>> {
    let id = reply["payload"]["handle"].as_str().ok_or(REPLY)?;
    let info = rpc(h, "host-media.info", json!({"handle":id}))?;
    let size = info["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .ok_or(REPLY)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| MEDIA)?;
    while bytes.len() < size {
        let n = CHUNK.min(size - bytes.len());
        let part = h
            .read_media(id, bytes.len() as u64, n as u32)
            .map_err(|_| MEDIA)?;
        if part.is_empty() || part.len() > n {
            return Err(MEDIA);
        }
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}

pub(super) fn mp3(h: &mut dyn Host, data: &[u8]) -> Outcome<Value> {
    if !(data.starts_with(b"ID3")
        || data
            .get(..2)
            .is_some_and(|b| b[0] == 0xff && b[1] & 0xe0 == 0xe0))
    {
        return Err(REPLY);
    }
    let id = write(h, "audio", "audio/mpeg", data)?;
    let info = rpc(h, "host-media.info", json!({"handle":id}))?;
    if info["kind"] != "audio" || info["byteLength"] != format!("{}", data.len()) {
        return Err(MEDIA);
    }
    Ok(json!({"kind":"media","role":"audio","media":{
        "id":info["id"],"kind":"audio","handle":id,"mime":info["mime"],
        "fileName":info["fileName"],"byteLength":info["byteLength"]
    }}))
}

pub(super) fn post(
    h: &mut dyn Host,
    req: &Invocation,
    base: &str,
    path: &str,
    body: &Value,
) -> Outcome<Value> {
    let id = write(
        h,
        "file",
        "application/octet-stream",
        &serde_json::to_vec(body).map_err(|_| INVALID)?,
    )?;
    let plan = json!({"credential":CREDENTIAL,"plan":{
        "method":"POST","url":format!("{base}{path}"),
        "headers":[{"name":"Content-Type","value":"application/json"}],
        "generatedHeaders":[{"name":"Authorization","kind":"bearer","targetField":"Authorization"}],
        "body":{"kind":"media","handle":id},"sink":{"kind":"media"},"timeoutMs":req.r#budget_ms
    }});
    let response: Value = host::call(h, "host-http.execute", &plan).map_err(|e| {
        if serde_json::to_value(e).unwrap_or(Value::Null)["code"] == "PERMISSION_DENIED" {
            DENIED
        } else {
            UNKNOWN
        }
    })?;
    match response["status"].as_u64() {
        Some(200..=299) => {}
        Some(401 | 403) => return Err(("UNAUTHORIZED", "请检查百炼账号授权")),
        Some(400 | 404 | 422) => return Err(INVALID),
        Some(429) => return Err(("RATE_LIMITED", "请求过多，请稍后再试")),
        _ => return Err(UNKNOWN),
    }
    let reply: Value = serde_json::from_slice(&read(h, &response)?).map_err(|_| REPLY)?;
    if !reply.is_object()
        || (reply.get("code").is_some() && !reply["code"].is_null() && reply["code"] != 0)
    {
        return Err(REPLY);
    }
    Ok(reply)
}

// Only the successful API response can grant a link lease. Preserve the signed
// resource path and query literally. Never send any account headers on GET.
pub(super) fn result_audio(h: &mut dyn Host, req: &Invocation, raw: &str) -> Outcome<Vec<u8>> {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .ok_or(REPLY)?;
    let (name, path) = rest.split_once('/').ok_or(REPLY)?;
    let (bucket, zone) = name.split_once('.').ok_or(REPLY)?;
    if !label(bucket)
        || bucket.len() < 3
        || !matches!(
            zone,
            "oss-cn-beijing.aliyuncs.com" | "oss-ap-southeast-1.aliyuncs.com"
        )
        || path.is_empty()
        || rest.contains(['#', '\\'])
        || rest.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(REPLY);
    }
    let get = json!({"credential":null,"plan":{
        "method":"GET","url":format!("https://{rest}"),"headers":[],"generatedHeaders":[],
        "body":{"kind":"none"},"sink":{"kind":"media"},"timeoutMs":req.r#budget_ms
    }});
    // A network retry can repeat only the exact output GET, never synthesis or deletion.
    for _ in 0..3 {
        let reply: Result<Value, _> = host::call(h, "host-http.execute", &get);
        match reply {
            Ok(res) if matches!(res["status"].as_u64(), Some(200..=299)) => {
                if let Ok(data) = read(h, &res) {
                    return Ok(data);
                }
            }
            Err(err)
                if serde_json::to_value(&err).unwrap_or(Value::Null)["code"]
                    == "PERMISSION_DENIED" =>
            {
                return Err(DENIED)
            }
            _ => {}
        }
    }
    Err(MEDIA)
}
