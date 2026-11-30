use alloc::string::{String, ToString};

pub(crate) struct Failure {
    pub code: &'static str,
    pub message: String,
    pub vendor_code: Option<String>,
}

pub(crate) type Result<T> = core::result::Result<T, Failure>;

impl Failure {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            vendor_code: None,
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new("INVALID_INPUT", message)
    }

    pub(crate) fn malformed() -> Self {
        Self::new("UPSTREAM_ERROR", "RunningHub 返回不完整或未知结构，未自动重试")
    }
}

pub(crate) fn mapped_error(code: &str, raw: &str) -> String {
    match code {
        "1002" => "API Key 无效或已被禁用，请检查 RunningHub 密钥。".into(),
        "1003" => "请求频率超限，请降低并发后重试。".into(),
        "1004" => "任务不存在或已过期，请确认任务编号。".into(),
        "1006" => "任务执行超时，请重新提交。".into(),
        "1007" => "请求参数校验失败，请检查提示词、时长、画幅或素材规格。".into(),
        "1008" => "文件大小超出限制，请缩小图片、视频或音频后再试。".into(),
        "1010" => "RunningHub 服务暂不可用，请稍后重试。".into(),
        "1011" => "模型当前较忙，请稍后重试。".into(),
        "1014" => "权限不足：MAGI-2 属于标准模型 API，仅支持企业级-共享 API Key，消费级会员 Key 无法调用。".into(),
        "1015" => "生成失败，请查看错误详情后重新提交，并以 RunningHub「任务与账单」核对是否扣费。".into(),
        "1501" => "内容安全审查未通过，请修改提示词或参考素材。".into(),
        "1013" => "文件处理失败，请检查素材链接是否可访问或文件是否损坏。".into(),
        "1516" => "RunningHub 无法下载参考素材，请确认上传链接仍有效后重试。".into(),
        "1517" => "文件上传失败，请重试。".into(),
        "1520" => "账号并发已达上限，请等待已有任务完成后再提交。".into(),
        _ => raw.to_string(),
    }
}
