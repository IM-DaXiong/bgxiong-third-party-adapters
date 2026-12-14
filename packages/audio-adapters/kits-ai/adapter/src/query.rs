use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KitsStatus {
    Running,
    Succeeded { output_url: String },
    Failed { code: &'static str },
    Cancelled,
    ExpiredUrlNeedsRefresh,
}

pub fn map_http_error(status: u16) -> &'static str {
    match status {
        401 => "UNAUTHORIZED",
        422 => "INVALID_INPUT",
        429 => "RATE_LIMITED",
        _ => "UPSTREAM_ERROR",
    }
}

pub fn map_job_response(body: &Value) -> KitsStatus {
    match body["status"].as_str().unwrap_or("") {
        "running" | "queued" => KitsStatus::Running,
        "cancelled" => KitsStatus::Cancelled,
        "error" | "failed" => KitsStatus::Failed { code: "UPSTREAM_ERROR" },
        "success" => {
            let url = body["outputFileUrl"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                KitsStatus::ExpiredUrlNeedsRefresh
            } else {
                KitsStatus::Succeeded { output_url: url.to_owned() }
            }
        }
        _ => KitsStatus::Failed { code: "INVALID_RESPONSE" },
    }
}
