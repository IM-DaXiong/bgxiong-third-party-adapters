#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

mod authentication;
mod contracts;
mod image;
mod media;
mod video;
mod video_speech;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use authentication::{authorization, Authorization};
use bgx_adapter_v2_sdk::{guest, host, submission_rejection, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};

pub const PLUGIN: &str = "local.thirdparty.kling4-omni";
#[cfg(test)]
pub(crate) const API: &str = authentication::API_BEIJING;

#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) code: &'static str,
    pub(crate) message: &'static str,
    pub(crate) retryable: bool,
    pub(crate) vendor_code: Option<String>,
}

pub(crate) type Result<T> = core::result::Result<T, Failure>;

pub(crate) fn failure(code: &'static str, message: &'static str) -> Failure {
    Failure {
        code,
        message,
        retryable: false,
        vendor_code: None,
    }
}

pub(crate) fn invalid(message: &'static str) -> Failure {
    failure("INVALID_INPUT", message)
}

pub(crate) fn malformed() -> Failure {
    failure("UPSTREAM_ERROR", "可灵返回了不完整或未知的任务数据")
}

pub(crate) fn parse_decimal(value: &Value) -> Option<&str> {
    let amount = value.as_str()?;
    let mut parts = amount.split('.');
    let whole = parts.next()?;
    if whole.is_empty()
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || parts
            .next()
            .is_some_and(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
        || parts.next().is_some()
    {
        return None;
    }
    Some(amount)
}

pub(crate) fn port(h: &mut dyn Host, method: &str, args: Value) -> Result<Value> {
    host::call(h, method, &args).map_err(|error| {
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
    })
}

pub(crate) fn http(
    h: &mut dyn Host,
    r: &Invocation,
    method: &str,
    url: String,
    body: Value,
    authorization: Option<Authorization<'_>>,
) -> Result<Value> {
    let download = authorization.is_none();
    let mut headers = Vec::new();
    let mut generated_headers = Vec::new();
    if method == "POST" {
        headers.push(json!({"name":"Content-Type","value":"application/json"}));
    }
    if download {
        headers.push(json!({"name":"Referer","value":"https://www.klingai.com/"}));
    }
    let credential = match authorization {
        Some(Authorization::Bearer(reference)) => {
            generated_headers.push(
                json!({"name":"Authorization","kind":"bearer","targetField":"Authorization"}),
            );
            Some(reference)
        }
        Some(Authorization::SignedJwt { reference, token }) => {
            headers.push(json!({"name":"Authorization","value":format!("Bearer {token}")}));
            Some(reference)
        }
        None => None,
    };
    port(
        h,
        "host-http.execute",
        json!({
            "plan":{
                "method":method,"url":url,
                "headers":headers,
                "generatedHeaders":generated_headers,
                "body":body,"sink":if download {json!({"kind":"media"})} else {json!({"kind":"buffer","maxBytes":1048576})},
                "timeoutMs":r.r#budget_ms
            },
            "credential":credential
        }),
    )
}

pub(crate) fn response_json(response: &Value) -> Result<Value> {
    let bytes: Vec<u8> =
        serde_json::from_value(response["payload"]["bytes"].clone()).map_err(|_| malformed())?;
    serde_json::from_slice(&bytes).map_err(|_| malformed())
}

pub(crate) fn api_failure(status: u64, code: Option<i64>) -> Failure {
    let mut result = match (status, code) {
        (_, Some(1102)) => failure("RESOURCE_UNAVAILABLE", "可灵资源包不可用，请核对当前账号对应的图片或视频资源包余额、有效期和适用型号"),
        (_, Some(1002)) => failure("UNAUTHORIZED", "可灵访问密钥无效，请在账号中心更新当前账号密钥"),
        (_, Some(1103)) => failure("UNAUTHORIZED", "请核对当前可灵账号的接口权限"),
        (401 | 403, _) | (_, Some(1000..=1004)) => {
            failure("UNAUTHORIZED", "可灵鉴权或账号权限校验未通过")
        }
        (429, _) | (_, Some(1302 | 1303)) => failure("RATE_LIMITED", "可灵请求频率或并发达到限制"),
        (_, Some(1200..=1203)) => invalid("可灵拒绝了生成参数"),
        (_, Some(1301)) => failure("UPSTREAM_ERROR", "可灵内容安全校验未通过"),
        _ => failure("UPSTREAM_ERROR", "可灵 API 请求未完成"),
    };
    result.vendor_code = code.map(|n| n.to_string());
    result
}

pub(crate) fn checkpoint(h: &mut dyn Host, r: &Invocation) -> Result<Value> {
    let row = port(
        h,
        "host-checkpoint.read",
        json!({"requestId":r.r#request_id}),
    )?;
    let raw = row["valueJson"].as_str().ok_or_else(malformed)?;
    let value: Value = serde_json::from_str(raw).map_err(|_| malformed())?;
    if row["revision"] != value["revision"] || value["requestId"] != r.r#request_id {
        return Err(malformed());
    }
    Ok(value)
}

pub(crate) fn write_checkpoint(h: &mut dyn Host, r: &Invocation, old: &Value, next: &Value) -> Result<()> {
    let saved = port(
        h,
        "host-checkpoint.write",
        json!({
            "requestId":r.r#request_id,"expectedRevision":old["revision"],"valueJson":next.to_string()
        }),
    )?;
    if saved["revision"] != next["revision"] {
        return Err(malformed());
    }
    Ok(())
}

pub(crate) fn reject_before_submit(h: &mut dyn Host, r: &Invocation, error: &Failure) -> Result<()> {
    let old = checkpoint(h, r)?;
    let next = submission_rejection::checkpoint_candidate(
        &old,
        "before_submission",
        error.message,
        &json!({"code":error.code}),
    )
    .map_err(|_| malformed())?;
    write_checkpoint(h, r, &old, &next)
}

pub struct KlingOmni;

impl Adapter for KlingOmni {
    fn invoke(r: Invocation, h: &mut dyn Host) -> Response {
        let result = (|| {
            let p: Value =
                serde_json::from_str(&r.r#payload_json).map_err(|_| invalid("请求 JSON 无效"))?;
            let operation = serde_json::to_value(&r.r#operation).expect("operation");
            match operation.as_str() {
                Some("capabilities") => Ok(contracts::capabilities()),
                Some("probe") if p["kind"] == "operation_form_options" => video::voices::options(h,&r,&p),
                Some("probe") if p["kind"] == "package_validation" => Ok(
                    json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
                ),
                Some("probe") if p["kind"] == "operation_preflight" => video_speech::preflight(&p),
                Some("submit") if p["capabilityKey"] == "video.speech" => video_speech::submit(h,&r,&p),
                Some("query") if p["capabilityKey"] == "video.speech" => video_speech::query(h,&r,&p),
                Some("probe") if p["kind"] == "operation_input_preflight" => {
                    match p["selection"]["capabilityKey"].as_str() {
                        Some("video.generate" | "video.edit") => Ok(video::preflight(&p)),
                        Some("image.generate") => Ok(image::preflight(&p)),
                        _ => Ok(json!({
                            "kind": "operation_input_preflight",
                            "status": "rejected",
                            "requestDigest": p["requestDigest"],
                            "diagnostics": [{
                                "code": format!("{PLUGIN}/unsupported_capability"),
                                "fieldPointer": "",
                                "message": "可灵适配器未声明此能力预检"
                            }]
                        })),
                    }
                }
                Some("submit") if p["capabilityKey"] == "image.generate" => {
                    image::submit(h, &r, &p)
                }
                Some("query") if p["capabilityKey"] == "image.generate" => image::query(h, &r, &p),
                Some("submit") if matches!(p["capabilityKey"].as_str(), Some("video.generate" | "video.edit")) => {
                    video::submit(h, &r, &p)
                }
                Some("query") if matches!(p["capabilityKey"].as_str(), Some("video.generate" | "video.edit")) => video::query(h, &r, &p),
                Some("cancel") => Ok(json!({"outcome":"unsupported"})),
                _ => Err(failure("UNSUPPORTED_FEATURE", "可灵接口未开放此操作")),
            }
        })();
        match result {
            Ok(value) => guest::completed_response(&r, &value).expect("public result"),
            Err(error) => {
                serde_json::from_value(json!({"protocolVersion":2,"operation":r.r#operation,
                "error":{"code":error.code,"message":error.message,"retryable":error.retryable,
                    "vendorCode":error.vendor_code,"vendorRequestId":null}}))
                .expect("public error")
            }
        }
    }
}

bgx_adapter_v2_sdk::export_adapter!(KlingOmni);

#[cfg(test)]
mod tests;
