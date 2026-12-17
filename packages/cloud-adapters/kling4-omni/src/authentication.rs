use alloc::string::{String, ToString};
use bgx_adapter_v2_sdk::Host;
use serde_json::{json, Value};

use crate::{failure, invalid, port, Result};

pub(crate) const API_BEIJING: &str = "https://api-beijing.klingai.com";
pub(crate) const API_SINGAPORE: &str = "https://api-singapore.klingai.com";

pub(crate) const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "api-beijing.klingai.com",
    "api-singapore.klingai.com",
    "p1-kling.klingai.com",
    "p2-kling.klingai.com",
    "p3-kling.klingai.com",
    "p4-kling.klingai.com",
    "v1-kling.klingai.com",
    "v2-kling.klingai.com",
    "v15-kling.klingai.com",
    "v21-kling.klingai.com",
    "s2-kling.klingai.com",
    "s16-kling.klingai.com",
    "cdn.klingai.com",
    "kcdn.klingai.com",
    "p2-fdl.klingai.com",
    "p4-fdl.klingai.com",
    "v4-fdl.kechuangai.com",
];

pub(crate) enum Authorization<'a> {
    Bearer(&'a str),
    SignedJwt { reference: &'a str, token: String },
}

pub(crate) struct AuthContext<'a> {
    pub(crate) base_url: &'a str,
    pub(crate) authorization: Authorization<'a>,
}

pub(crate) fn is_allowed_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    ALLOWED_DOWNLOAD_HOSTS.contains(&host)
}

pub(crate) fn authorization<'a>(
    host: &mut dyn Host,
    payload: &'a Value,
) -> Result<AuthContext<'a>> {
    let config = payload["configuration"]
        .as_object()
        .ok_or_else(|| invalid("可灵 API 配置无效"))?;
    if config.keys().any(|key| {
        !matches!(
            key.as_str(),
            "endpointBaseUrl" | "credentialRef" | "credentialMode"
        )
    }) {
        return Err(invalid("可灵 API 配置包含未声明字段"));
    }
    let base_url = match config.get("endpointBaseUrl").and_then(Value::as_str) {
        Some(API_BEIJING) => API_BEIJING,
        Some(API_SINGAPORE) => API_SINGAPORE,
        _ => return Err(invalid("可灵仅支持北京或新加坡官方 API 地址")),
    };
    let reference = config
        .get("credentialRef")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("请配置可灵凭据"))?;
    let authorization = match config.get("credentialMode").map(Value::as_str) {
        None | Some(Some("bearer")) => Authorization::Bearer(reference),
        Some(Some("jwt-hs256")) => {
            let spec = json!({
                "version":1,
                "kind":"jwt-hs256",
                "claimsJson":"{}",
                "hostTime":{"lifetimeSeconds":1800,"notBeforeLeewaySeconds":5}
            });
            let token = port(
                host,
                "host-credential.sign",
                json!({"handle":reference,"specJson":spec.to_string()}),
            )?;
            let token = token
                .as_str()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| failure("RESOURCE_UNAVAILABLE", "SDK 未完成可灵 JWT 签发"))?;
            Authorization::SignedJwt {
                reference,
                token: token.to_string(),
            }
        }
        _ => return Err(invalid("可灵凭据模式无效")),
    };
    Ok(AuthContext {
        base_url,
        authorization,
    })
}
