#![cfg_attr(target_arch = "wasm32", no_std)]

include!("../../bailian-chat-common/lib.rs");

const PLUGIN: &str = "local.bgx.qwen-38-max";
const PLAN_ORIGIN: &str = "https://token-plan.cn-beijing.maas.aliyuncs.com";
fn valid_origin(base: &str) -> bool {
    base.starts_with("https://") && base.trim_end_matches('/') != PLAN_ORIGIN
}
const QUOTA_MESSAGE: &str = "百炼账号额度不足，请在百炼恢复额度后重试。";
const MODELS: &[Model] = &[
    Model { id: "qwen3.8-max", local_id: "chat", operation: "local.bgx.qwen-38-max/chat", label: "通义千问 3.8 Max" },
    Model { id: "qwen4-max", local_id: "chat-qwen4", operation: "local.bgx.qwen-38-max/chat-qwen4", label: "通义千问 4 Max" },
];

#[cfg(test)]
mod tests {
    use super::*;
    const MODEL: &str = "qwen3.8-max";
    const QWEN4: &str = "qwen4-max";
    const OPERATION: &str = "local.bgx.qwen-38-max/chat";
    const QWEN4_OPERATION: &str = "local.bgx.qwen-38-max/chat-qwen4";
    #[test]
    fn sends_ordered_text_image_and_video_with_thinking_and_fps() {
        let payload = json!({"modelId":MODEL,"operationId":OPERATION,"input":{"messages":[{"role":"user","content":[
            {"type":"text","text":"compare"}, {"type":"image","mediaId":"p"},
            {"type":"video","url":"https://example.com/clip.mp4","fps":1.5}
        ]}],"imageMedia":["p"],"parameters":{"thinking":false,"maxTokens":32}}});
        let body = request_body(&payload, |id, kind| {
            assert_eq!((id, kind), ("p", "image"));
            Ok("data:image/png;base64,YQ==".into())
        }).unwrap();
        assert_eq!(body["messages"][0]["content"], json!([
            {"type":"text","text":"compare"}, {"type":"image_url","image_url":{"url":"data:image/png;base64,YQ=="}},
            {"type":"video_url","video_url":{"url":"https://example.com/clip.mp4","fps":1.5}}
        ]));
        assert_eq!(body["enable_thinking"], false);
        assert_eq!(body["max_tokens"], 32);
    }

    #[test]
    fn preserves_provider_reasoning_and_reported_zero_usage() {
        let response = json!({"model":"qwen3.8-max-0902","id":"fixture",
            "choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"answer","reasoning_content":"reason"}}],
            "usage":{"prompt_tokens":0,"completion_tokens":2,"total_tokens":2}});
        let result = complete(&response, MODEL).unwrap();
        assert_eq!(result["data"]["reasoningContent"], "reason");
        assert_eq!(result["usage"]["measurements"][0]["amount"], "0");
    }

    #[test]
    fn qwen4_uses_its_own_operation_and_response_model() {
        let mut payload = json!({"modelId":QWEN4,"operationId":QWEN4_OPERATION,"input":{"messages":[
            {"role":"assistant","content":"prior","reasoningContent":"history"},
            {"role":"user","content":"continue"}]}});
        let body = request_body(&payload, |_, _| unreachable!()).unwrap();
        assert_eq!(body["model"], QWEN4);
        assert_eq!(body["messages"][0]["reasoning_content"], "history");
        let response = json!({"model":QWEN4,"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"OK"}}]});
        assert_eq!(complete(&response, QWEN4).unwrap()["data"]["model"], QWEN4);
        assert!(complete(&response, MODEL).is_err());
        payload["operationId"] = json!(OPERATION);
        assert!(request_body(&payload, |_, _| unreachable!()).is_err());
    }

    #[test]
    fn distinguishes_vendor_quota_from_invalid_credentials() {
        let quota = http_failure(403, Some(&json!({"error":{"code":"insufficient_quota"}})));
        assert_eq!(quota.0, "RESOURCE_UNAVAILABLE");
        assert_eq!(quota.2.as_deref(), Some("insufficient_quota"));
        let capped = http_failure(403, Some(&json!({"error":{"code":"insufficient_quota","message":"Please disable the use free tier only mode"}})));
        assert!(capped.1.contains("免费额度用完即停"));
        assert_eq!(http_failure(403, None).0, "UNAUTHORIZED");
    }
}
