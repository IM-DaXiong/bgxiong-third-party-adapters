use alloc::{format, string::{String, ToString}, vec::Vec};
use serde_json::{json, Value};

use crate::error::{mapped_error, Failure, Result};
use crate::parameters::ENDPOINT;
use bgx_adapter_v2_sdk::{host, Host};

pub(crate) const UPLOAD: &str = "https://www.runninghub.cn/openapi/v2/media/upload/binary";
pub(crate) const QUERY: &str = "https://www.runninghub.cn/openapi/v2/query";

pub(crate) fn port(h: &mut dyn Host, method: &str, args: Value) -> Result<Value> {
    host::call(h, method, &args).map_err(|error| {
        if serde_json::to_value(error)
            .ok()
            .is_some_and(|value| value["code"] == "PERMISSION_DENIED")
        {
            return Failure::new("PERMISSION_DENIED", "SDK 拒绝了网络或媒体授权");
        }
        Failure::new("UPSTREAM_ERROR", "SDK 网络或资源操作失败")
    })
}

pub(crate) fn configuration(payload: &Value) -> Result<(&str, &str)> {
    let config = &payload["configuration"];
    let base = config["endpointBaseUrl"]
        .as_str()
        .map(str::trim)
        .map(|url| url.trim_end_matches('/'))
        .filter(|url| !url.is_empty())
        .ok_or(Failure::invalid("RunningHub 地址缺失"))?;
    if base != ENDPOINT {
        return Err(Failure::invalid("RunningHub 地址必须是 https://www.runninghub.cn"));
    }
    let credential = config["credentialRef"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(Failure::invalid("RunningHub API Key 引用缺失"))?;
    Ok((base, credential))
}

pub(crate) fn http(
    host: &mut dyn Host,
    budget: u64,
    credential: &str,
    method: &str,
    url: String,
    body: Value,
    download: bool,
) -> Result<Value> {
    port(
        host,
        "host-http.execute",
        json!({
            "plan": {
                "method": method,
                "url": url,
                "headers": if body["kind"] == "bytes" {
                    json!([{"name":"Content-Type","value":"application/json"}])
                } else {
                    json!([])
                },
                "generatedHeaders": if download {
                    json!([])
                } else {
                    json!([{"name":"Authorization","kind":"bearer","targetField":"Authorization"}])
                },
                "body": body,
                "sink": if download {
                    json!({"kind":"media"})
                } else {
                    json!({"kind":"buffer","maxBytes":1048576})
                },
                "timeoutMs": budget
            },
            "credential": if download { Value::Null } else { json!(credential) }
        }),
    )
}

pub(crate) fn json_body(value: &Value) -> Result<Value> {
    let bytes = serde_json::to_vec(value).map_err(|_| Failure::invalid("请求 JSON 无效"))?;
    if bytes.len() > 1048576 {
        return Err(Failure::new(
            "BUDGET_EXCEEDED",
            "请求超过公开 SDK 的 1MiB 缓冲预算，未截断提示词",
        ));
    }
    Ok(json!({"kind":"bytes","bytes":bytes}))
}

fn nonempty_code(value: &Value) -> Option<String> {
    match value {
        Value::String(code) if !code.is_empty() && code != "0" => Some(code.clone()),
        Value::Number(n) => {
            let text = n.to_string();
            (text != "0").then_some(text)
        }
        _ => None,
    }
}

pub(crate) fn unwrap_response(response: &Value) -> Result<Value> {
    let status = response["status"]
        .as_u64()
        .ok_or_else(|| Failure::new("UPSTREAM_ERROR", "RunningHub HTTP 状态缺失"))?;
    let bytes: Vec<u8> = serde_json::from_value(response["payload"]["bytes"].clone())
        .map_err(|_| Failure::malformed())?;
    if !(200..300).contains(&status) {
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let vendor = parsed.as_ref().and_then(|value| {
            nonempty_code(&value["errorCode"]).or_else(|| nonempty_code(&value["code"]))
        });
        let fallback = format!("RunningHub HTTP {status}，未自动重试");
        let message = vendor.as_deref().map(|code| mapped_error(code, &fallback)).unwrap_or_else(|| {
            if status == 401 || status == 403 {
                String::from("RunningHub 鉴权失败，请检查企业级-共享 API Key。")
            } else if status == 429 {
                String::from("请求频率超限，请降低并发后重试。")
            } else {
                fallback
            }
        });
        let mut error = Failure::new(
            match status {
                401 | 403 => "UNAUTHORIZED",
                429 => "RATE_LIMITED",
                _ => "UPSTREAM_ERROR",
            },
            message,
        );
        error.vendor_code = vendor;
        return Err(error);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::malformed())?;
    if let Some(code) = value.get("code") {
        if code != 0 && code != "0" {
            let raw = value["msg"]
                .as_str()
                .or_else(|| value["message"].as_str())
                .unwrap_or("RunningHub 拒绝请求");
            let vendor = nonempty_code(code);
            let message = vendor
                .as_deref()
                .map(|item| mapped_error(item, raw))
                .unwrap_or_else(|| String::from(raw));
            let mut error = Failure::new("UPSTREAM_ERROR", message);
            error.vendor_code = vendor;
            return Err(error);
        }
    }
    if let Some(code) = nonempty_code(&value["errorCode"]) {
        if value["status"] != "FAILED" {
            let raw = value["errorMessage"]
                .as_str()
                .unwrap_or("RunningHub 拒绝请求");
            let mut error = Failure::new("UPSTREAM_ERROR", mapped_error(&code, raw));
            error.vendor_code = Some(code);
            return Err(error);
        }
    }
    Ok(value)
}

pub(crate) fn upload(host: &mut dyn Host, budget: u64, credential: &str, medium: &Value) -> Result<String> {
    let handle = medium["handle"]
        .as_str()
        .ok_or(Failure::invalid("素材租约缺失"))?;
    let stat = port(host, "host-media.info", json!({"handle": handle}))?;
    for key in ["kind", "mime", "fileName", "byteLength"] {
        if stat[key] != medium[key] {
            return Err(Failure::invalid("原件与冻结描述不一致"));
        }
    }
    let response = unwrap_response(
        &http(
            host,
            budget,
            credential,
            "POST",
            UPLOAD.into(),
            json!({"kind":"multipart","parts":[{
                "kind":"file","name":"file",
                "fileName":medium["fileName"],
                "handle":medium["handle"],
                "mime":medium["mime"]
            }]}),
            false,
        )?,
    )?;
    if response["code"] != 0 && response["code"] != "0" && !response.get("code").is_none() {
        return Err(Failure::malformed());
    }
    let url = response["data"]["download_url"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(Failure::invalid("上传须返回标准模型 API 所用的 download_url，不能以 fileName 代替"))?;
    if !url.starts_with("https://") {
        return Err(Failure::invalid(
            "上传须返回标准模型 API 所用的 download_url，不能以 fileName 代替",
        ));
    }
    Ok(String::from(url))
}

pub(crate) fn download(
    host: &mut dyn Host,
    budget: u64,
    url: &str,
    role: &str,
) -> Result<Value> {
    if !url.starts_with("https://") {
        return Err(Failure::new("UPSTREAM_ERROR", "成片地址不是 HTTPS"));
    }
    let response = http(
        host,
        budget,
        "",
        "GET",
        String::from(url),
        json!({"kind":"none"}),
        true,
    )?;
    if response["status"] != 200 {
        return Err(Failure::new("UPSTREAM_ERROR", "成片下载失败"));
    }
    let handle = response["payload"]["handle"]
        .as_str()
        .ok_or(Failure::new("UPSTREAM_ERROR", "下载结果缺少媒体租约"))?;
    let stat = port(host, "host-media.info", json!({"handle": handle}))?;
    if stat["kind"] != "video" {
        return Err(Failure::new("UPSTREAM_ERROR", "下载字节与成片类型不匹配"));
    }
    Ok(json!({"kind":"media","role":role,"media":{
        "id":stat["id"],"handle":handle,"kind":"video",
        "mime":stat["mime"],"fileName":stat["fileName"],"byteLength":stat["byteLength"]
    }}))
}
