use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use bgx_adapter_v2_sdk::{host, Host};
use serde_json::{json, Value};

use super::{
    media,
    parameters::{self, Operation},
};

const TASKS: &str = "/contents/generations/tasks";

pub(crate) struct Failure {
    pub code: &'static str,
    pub message: &'static str,
    pub vendor_code: Option<String>,
    pub vendor_task_id: Option<String>,
}
pub(crate) type Result<T> = core::result::Result<T, Failure>;

impl Failure {
    pub(crate) fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code,
            message,
            vendor_code: None,
            vendor_task_id: None,
        }
    }
    pub(crate) fn invalid(message: &'static str) -> Self {
        Self::new("INVALID_INPUT", message)
    }
}

pub(crate) fn port(host: &mut dyn Host, method: &str, args: Value) -> Result<Value> {
    host::call(host, method, &args).map_err(|error| {
        if serde_json::to_value(error)
            .ok()
            .is_some_and(|value| value["code"] == "PERMISSION_DENIED")
        {
            return Failure::new("PERMISSION_DENIED", "SDK 拒绝了网络或媒体授权");
        }
        Failure::new("UPSTREAM_ERROR", "SDK 网络或资源操作失败")
    })
}

struct Endpoint<'a> {
    url: String,
    credential: &'a str,
    budget: u64,
}

impl<'a> Endpoint<'a> {
    fn new(payload: &'a Value, budget: u64) -> Result<Self> {
        let config = &payload["configuration"];
        let base = config["endpointBaseUrl"]
            .as_str()
            .map(str::trim)
            .map(|url| url.trim_end_matches('/'))
            .filter(|url| !url.is_empty())
            .ok_or(Failure::invalid("方舟 API 地址缺失"))?;
        let credential = config["credentialRef"]
            .as_str()
            .ok_or(Failure::invalid("方舟账号引用缺失"))?;
        let base = base.strip_suffix("/chat/completions").unwrap_or(base);
        let url = if base.ends_with(TASKS) {
            String::from(base)
        } else {
            format!("{base}{TASKS}")
        };
        Ok(Self {
            url,
            credential,
            budget,
        })
    }

    fn request(
        &self,
        host: &mut dyn Host,
        method: &str,
        task: Option<&str>,
        body: Option<&Value>,
    ) -> Result<Value> {
        let url = task.map_or_else(|| self.url.clone(), |id| format!("{}/{id}", self.url));
        let (headers, body) = match body {
            Some(value) => {
                let handle = media::request_body(host, value)?;
                (
                    json!([{"name":"Content-Type","value":"application/json"}]),
                    json!({"kind":"media","handle":handle}),
                )
            }
            None => (json!([]), json!({"kind":"none"})),
        };
        let response = port(host, "host-http.execute", json!({"plan":{
            "method":method,"url":url,"headers":headers,
            "generatedHeaders":[{"name":"Authorization","kind":"bearer","targetField":"Authorization"}],
            "body":body,"sink":{"kind":"buffer","maxBytes":65536},"timeoutMs":self.budget,
        },"credential":self.credential})).map_err(|error| {
            if method == "POST" && error.code == "UPSTREAM_ERROR" {
                return Failure::new("ACCEPTANCE_UNKNOWN", "方舟提交结果未确认");
            }
            error
        })?;
        let status = response["status"]
            .as_u64()
            .ok_or_else(|| Failure::new("UPSTREAM_ERROR", "方舟 HTTP 状态缺失"))?;
        let bytes = serde_json::from_value::<Vec<u8>>(response["payload"]["bytes"].clone())
            .unwrap_or_default();
        let parsed = serde_json::from_slice::<Value>(&bytes);
        if !(200..300).contains(&status) {
            if method == "POST" && (status >= 500 || status == 408) {
                return Err(Failure::new("ACCEPTANCE_UNKNOWN", "方舟提交结果未确认"));
            }
            let code = match status {
                401 | 403 => "UNAUTHORIZED",
                429 => "RATE_LIMITED",
                400 | 422 => "INVALID_INPUT",
                _ => "UPSTREAM_ERROR",
            };
            let mut failure = Failure::new(code, "方舟拒绝请求");
            failure.vendor_code = parsed.as_ref().ok().and_then(|value| {
                value
                    .pointer("/error/code")
                    .or_else(|| value.get("code"))
                    .and_then(Value::as_str)
                    .map(String::from)
            });
            failure.vendor_task_id = task.map(String::from);
            return Err(failure);
        }
        if method == "DELETE" && bytes.is_empty() {
            return Ok(Value::Null);
        }
        parsed.map_err(|_| {
            Failure::new(
                if method == "POST" {
                    "ACCEPTANCE_UNKNOWN"
                } else {
                    "UPSTREAM_ERROR"
                },
                "方舟返回了无法识别的响应",
            )
        })
    }
}

fn task_id(payload: &Value) -> Result<&str> {
    let id = payload["vendorTaskId"]
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 120
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or(Failure::invalid("原任务编号无效"))?;
    if payload["resumeToken"]["taskId"] != id {
        return Err(Failure::invalid("原任务编号和恢复凭证不一致"));
    }
    Ok(id)
}

fn usage(value: &Value) -> Value {
    let mut measurements: Vec<_> = [
        ("prompt_tokens", "input_tokens"),
        ("completion_tokens", "output_tokens"),
        ("total_tokens", "total_tokens"),
    ]
    .into_iter()
    .filter_map(|(field, metric)| {
        value["usage"][field].as_u64().map(|amount| {
            json!({"metric":metric,"unit":"tokens","amount":amount.to_string(),"source":"reported"})
        })
    })
    .collect();
    if let Some(amount) = value
        .pointer("/usage/tool_usage/web_search")
        .and_then(Value::as_u64)
    {
        measurements.push(json!({"metric":"local.bgx.seedance-video/web_search","unit":"local.bgx.seedance-video/searches",
            "amount":amount.to_string(),"source":"reported"}));
    }
    if measurements.is_empty() {
        Value::Null
    } else {
        json!({"measurements":measurements})
    }
}

pub(crate) fn probe(host: &mut dyn Host, budget: u64, payload: &Value) -> Result<Value> {
    Endpoint::new(payload, budget)?.request(host, "GET", None, None)?;
    Ok(
        json!({"packageValid":true,"connection":"ready","authentication":"ready","resources":"not_checked","issues":[]}),
    )
}

pub(crate) fn submit(
    host: &mut dyn Host,
    budget: u64,
    operation: &Operation,
    payload: &Value,
) -> Result<Value> {
    let input = &payload["input"];
    let mut fields =
        parameters::material(operation, input).map_err(|(_, reason)| Failure::invalid(reason))?;
    if payload["preparation"]["material"] != Value::Object(fields.clone()) {
        return Err(Failure::invalid("冻结参数与操作预检不一致"));
    }
    if operation.from_draft() {
        if payload["modelId"] != parameters::MODEL || !payload["media"].as_array().is_some_and(Vec::is_empty) {
            return Err(Failure::invalid("样片来源与当前操作不一致"));
        }
        fields.insert(String::from("model"), json!(parameters::MODEL));
        return create(host, budget, payload, &Value::Object(fields));
    }
    let mut content = Vec::new();
    if let Some(prompt) = input["prompt"]
        .as_str()
        .filter(|prompt| !prompt.trim().is_empty())
    {
        content.push(json!({"type":"text","text":prompt}));
    }
    let sources = payload["media"]
        .as_array()
        .ok_or(Failure::invalid("素材租约列表缺失"))?;
    for slot in operation.slots {
        let link_type = format!("{}_url", slot.kind);
        for reference in input[slot.field].as_array().into_iter().flatten() {
            let medium = sources
                .iter()
                .find(|medium| medium["id"] == *reference)
                .ok_or(Failure::invalid("操作素材与 SDK 租约不一致"))?;
            let url = media::data_url(host, medium, slot.kind)?;
            content
                .push(json!({"type":link_type,(link_type.clone()):{"url":url},"role":slot.role}));
        }
    }
    for url in parameters::take_video_sources(&mut fields) {
        content.push(json!({"type":"video_url","video_url":{"url":url},"role":"reference_video"}));
    }
    let mut body = Value::Object(fields);
    body["model"] = json!(parameters::selected_model(payload)
        .ok_or(Failure::invalid("Seedance 模型无效"))?);
    body["content"] = json!(content);
    create(host, budget, payload, &body)
}

pub(crate) fn create(host: &mut dyn Host, budget: u64, payload: &Value, body: &Value) -> Result<Value> {
    let response = Endpoint::new(payload, budget)?.request(host, "POST", None, Some(body))?;
    let Some(id) = response["id"].as_str().filter(|id| !id.trim().is_empty()) else {
        let mut failure = Failure::new("ACCEPTANCE_UNKNOWN", "方舟提交回执缺少任务编号");
        failure.vendor_code = response["error"]["code"].as_str().map(String::from);
        return Err(failure);
    };
    let mut token = json!({"taskId":id});
    if body["draft"] == true && body["model"] == parameters::MODEL {
        token["draft"] = json!(true);
    }
    Ok(json!({"kind":"accepted","vendorTaskId":id,"appliedParams":null,
        "resumeToken":token,"usage":usage(&response)}))
}

// Expiry starts at creation, even when a queued job completes much later.
fn expiry_ms(created: u64) -> Option<u64> {
    const CHANGE: u64 = 1_793_152_800; // 2026-10-28 10:00 UTC+8
    let days = if created >= CHANGE { 14 } else { 7 };
    if created == 0 {
        return None;
    }
    created.checked_add(days * 86_400)?.checked_mul(1000)
        .filter(|v| *v <= 253_402_300_799_999)
}

pub(crate) fn query(host: &mut dyn Host, budget: u64, payload: &Value) -> Result<Value> {
    let id = task_id(payload)?;
    let response = Endpoint::new(payload, budget)?.request(host, "GET", Some(id), None)?;
    if response["id"] != id {
        return Err(Failure::new("UPSTREAM_ERROR", "方舟任务回执身份不一致"));
    }
    let mut outputs = Vec::new();
    let mut data = Value::Null;
    let status = match response["status"].as_str() {
        Some("queued") => "queued",
        Some("running") => "running",
        Some("succeeded") => {
            let video = response
                .pointer("/content/video_url")
                .and_then(Value::as_str)
                .ok_or(Failure::new("UPSTREAM_ERROR", "方舟成功回执缺少视频地址"))?;
            outputs.push(media::download(host, video, "video", "video", budget)?);
            if let Some(frame) = response
                .pointer("/content/last_frame_url")
                .and_then(Value::as_str)
                .filter(|_| !crate::repaint::selected(payload))
            {
                outputs.push(media::download(host, frame, "image", "last-frame", budget)?);
            }
            data = json!({"taskId":id});
            if payload["resumeToken"]["draft"] == true
                && payload["modelId"] == parameters::MODEL
                && response.get("model").is_none_or(|m| m == parameters::MODEL)
                && response.get("draft").is_none_or(|v| v == true)
                && response.get("resolution").is_none_or(|r| r == "480p")
            {
                if let Some(expires) = response["created_at"].as_u64().and_then(expiry_ms) {
                    data["draftId"] = json!(id);
                    data["draftExpiresAt"] = json!(expires);
                    data["publicFields"] = json!([
                        {"key":"draftId","label":"样片 ID","format":"text"},
                        {"key":"draftExpiresAt","label":"样片转正截止时间","format":"timestamp_ms"}
                    ]);
                }
            }
            "succeeded"
        }
        Some("failed") => "failed",
        Some("cancelled" | "canceled") => "cancelled",
        Some("expired") => "expired",
        _ => return Err(Failure::new("UPSTREAM_ERROR", "无法识别方舟视频任务状态")),
    };
    let terminal_failure = match status {
        "failed" => Some(("vendorTaskFailed", "方舟视频任务失败")),
        "cancelled" => Some(("vendorTaskCancelled", "方舟视频任务已取消")),
        "expired" => Some(("vendorTaskExpired", "方舟视频任务已过期")),
        _ => None,
    }
    .map_or(Value::Null, |(category, message)| {
        json!({"category":category,"message":message,
        "vendorCode":response.pointer("/error/code").and_then(Value::as_str),"details":null})
    });
    Ok(
        json!({"status":status,"progress":null,"outputs":outputs,"data":data,
        "usage":usage(&response),"terminalFailure":terminal_failure,"resumeToken":payload["resumeToken"]}),
    )
}

pub(crate) fn cancel(host: &mut dyn Host, budget: u64, payload: &Value) -> Result<Value> {
    let id = task_id(payload)?;
    let endpoint = Endpoint::new(payload, budget)?;
    if crate::repaint::selected(payload) {
        let current = endpoint.request(host, "GET", Some(id), None)?;
        if current["id"] != id || current["status"] != "queued" {
            return Err(Failure::new("UNSUPPORTED_FEATURE", "只能取消排队中的原视频任务"));
        }
    }
    endpoint.request(host, "DELETE", Some(id), None)?;
    Ok(json!({"outcome":"remote_requested"}))
}

#[cfg(test)]
mod tests {
    use crate::parameters::MODEL;
    use super::*;
    use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};

    #[derive(Default)]
    struct ArkFixture {
        binding: Vec<u8>,
        request_bytes: Vec<u8>,
        http_calls: Vec<Value>,
    }

    impl Host for ArkFixture {
        fn call(&mut self, call: HostPortCallV2) -> core::result::Result<Value, HostError> {
            let call = serde_json::to_value(call).unwrap();
            let args = &call["args"];
            let value = match call["method"].as_str().unwrap() {
                "host-media.info" if args["handle"] == "proof" => json!({
                    "kind":"file","mime":"application/octet-stream","byteLength":self.binding.len().to_string()
                }),
                "host-media.read" if args["handle"] == "proof" => json!(self.binding),
                "host-media.info" if args["handle"] == "ref" => json!({
                    "kind":"image","mime":"image/jpeg","byteLength":"3","id":"source","fileName":"ref.jpg"
                }),
                "host-media.info" => json!({
                    "kind":"video","mime":"video/mp4","byteLength":"3","id":"video","fileName":"source.mp4"
                }),
                "host-media.read" => json!([255, 216, 255]),
                "host-media.create" => json!("body"),
                "host-media.write" => {
                    let bytes: Vec<u8> = serde_json::from_value(args["bytes"].clone()).unwrap();
                    self.request_bytes.extend(bytes);
                    Value::Null
                }
                "host-media.finish" => Value::Null,
                "host-http.execute" => {
                    self.http_calls.push(args.clone());
                    let plan = &args["plan"];
                    let json_response = |data: Value| {
                        json!({
                            "status":200,"payload":{"bytes":serde_json::to_vec(&data).unwrap()}
                        })
                    };
                    match plan["method"].as_str().unwrap() {
                        "POST" => json_response(json!({"id":"cgt-fixture"})),
                        "GET" if plan["sink"]["kind"] == "media" => json!({
                            "status":200,"payload":{"handle":"result"}
                        }),
                        "GET" => json_response(json!({"id":"cgt-fixture","status":"succeeded","created_at":1793152800,
                            "content":{"video_url":"https://media.example.test/original.mp4"},
                            "usage":{"completion_tokens":7,"total_tokens":7}})),
                        "DELETE" => json!({"status":204,"payload":{"bytes":[]}}),
                        _ => panic!("unexpected method"),
                    }
                }
                _ => panic!("unexpected port"),
            };
            Ok(value)
        }
    }

    #[test]
    fn edit_uses_documented_video_sources_and_rejects_embedded_video_before_sending() {
        let operation = parameters::OPERATIONS.iter().find(|op| op.id == "edit").unwrap();
        let configuration = json!({"endpointBaseUrl":"https://ark.example.test/api/v3","credentialRef":"key"});
        let mut input = json!({"inputMode":"video_edit","durationSeconds":-1,"aspectRatio":"adaptive",
            "referenceVideoSources":"data:video/mp4;base64,AAAA"});
        let mut host = ArkFixture::default();
        let payload = |input: &Value, material: Value| json!({"modelId":parameters::FLASH,"input":input,"configuration":configuration,
            "preparation":{"material":material},"media":[]});
        assert!(submit(&mut host, 5000, operation, &payload(&input, Value::Null)).is_err());
        assert!(host.http_calls.is_empty());
        input["referenceVideoSources"] = json!("https://media.example.test/original.mp4\r\nasset://asset-20261116-demo");
        let material = parameters::material(operation, &input).unwrap();
        let result = submit(&mut host, 5000, operation, &payload(&input, Value::Object(material)))
            .unwrap_or_else(|error| panic!("{}", error.message));
        let sent: Value = serde_json::from_slice(&host.request_bytes).unwrap();
        assert_eq!(sent["model"], parameters::FLASH);
        assert_eq!(sent["omni_reference_task_type"], "edit");
        assert_eq!(sent["duration"], -1);
        assert!(sent.get("referenceVideoSources").is_none());
        assert_eq!(sent["content"], json!([
            {"type":"video_url","video_url":{"url":"https://media.example.test/original.mp4"},"role":"reference_video"},
            {"type":"video_url","video_url":{"url":"asset://asset-20261116-demo"},"role":"reference_video"}
        ]));
        assert_eq!(result["vendorTaskId"], "cgt-fixture");
        assert_eq!(host.http_calls.len(), 1);
    }

    #[test]
    fn draft_and_final_are_two_distinct_requests_bound_to_the_same_model() {
        let sample = parameters::operations().find(|op| op.id == "text").unwrap();
        let convert = parameters::operations().find(|op| op.from_draft()).unwrap();
        let config = json!({"endpointBaseUrl":"https://ark.example.test/api/v3","credentialRef":"key"});
        for resolution in ["1080p", "4k"] {
            let input = json!({"inputMode":"text_to_video","prompt":"a","durationSeconds":6,
                "resolution":"480p","finalResolution":resolution,"generateAudio":true,"aspectRatio":"16:9"});
            let mut host = ArkFixture::default();
            let prepared = parameters::material(&sample, &input).unwrap();
            let accepted = submit(&mut host, 5000, &sample, &json!({"modelId":MODEL,"input":input,"configuration":config,
                "preparation":{"material":prepared},"media":[]})).unwrap_or_else(|e| panic!("{}", e.message));
            let sent: Value = serde_json::from_slice(&host.request_bytes).unwrap();
            assert_eq!(sent["draft"], true);
            assert_eq!(sent["resolution"], "480p");
            assert!(sent.get("finalResolution").is_none());
            let mut original = json!({"modelId":MODEL,"configuration":config,
                "vendorTaskId":accepted["vendorTaskId"],"resumeToken":accepted["resumeToken"]});
            let result = query(&mut host, 5000, &original).unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(result["data"]["draftId"], "cgt-fixture");
            assert_eq!(result["data"]["draftExpiresAt"], 1_794_362_400_000u64);
            assert_eq!(result["data"]["publicFields"][0]["key"], "draftId");
            original["resumeToken"].as_object_mut().unwrap().remove("draft");
            let ordinary = query(&mut host, 5000, &original).unwrap_or_else(|e| panic!("{}", e.message));
            assert!(ordinary["data"].get("draftId").is_none());
            let mut bound = json!({"inputMode":"text_to_video","sourceRef":result["data"]["draftId"],"resolution":resolution});
            let prepared = parameters::material(&convert, &bound).unwrap();
            let mut host = ArkFixture::default();
            let accepted = submit(&mut host, 5000, &convert, &json!({"modelId":MODEL,"input":bound,"configuration":config,
                "preparation":{"material":prepared},"media":[]})).unwrap_or_else(|e| panic!("{}", e.message));
            let sent: Value = serde_json::from_slice(&host.request_bytes).unwrap();
            assert_eq!(sent, json!({"model":MODEL,"resolution":resolution,
                "content":[{"type":"draft_task","draft_task":{"id":"cgt-fixture"}}]}));
            assert!(accepted["resumeToken"].get("draft").is_none());
            assert_eq!(host.http_calls.len(), 1);
            bound["prompt"] = json!("must not pass through");
            assert!(parameters::material(&convert, &bound).is_err());
        }
    }

    #[test]
    fn draft_rejects_other_models_and_ineligible_resolutions() {
        assert_eq!(expiry_ms(1_793_152_799), Some(1_793_757_599_000));
        assert!(expiry_ms(u64::MAX).is_none());
        for op in parameters::operations().filter(|op| op.id == "text") {
            for resolution in ["480p", "720p"] {
                let mut input = json!({"inputMode":op.mode,"prompt":"a","resolution":resolution,"finalResolution":"1080p"});
                assert_eq!(parameters::material(&op, &input).is_ok(),
                    op.profile.models == [MODEL] && resolution == "480p");
                if op.profile.models == [MODEL] {
                    input["finalResolution"] = json!("none");
                    assert!(parameters::material(&op, &input).unwrap().get("draft").is_none());
                } else {
                    assert!(op.input_schema()["properties"].get("finalResolution").is_none());
                }
            }
        }
    }

    #[test]
    fn generation_contracts_route_only_compatible_models() {
        let template: Value = serde_json::from_str(include_str!("../installation/adapter-install.template.json")).unwrap();
        assert_eq!(template["modelPresentation"][parameters::FLASH]["displayName"], "Seedance 2.5 Flash");
        let caps = crate::capabilities();
        let text = &parameters::OPERATIONS[0];
        for resolution in ["480p", "720p", "1080p", "4k"] {
            let input = json!({"inputMode":text.mode,"prompt":"snow","resolution":resolution});
            assert_eq!(parameters::material(text, &input).is_ok(), matches!(resolution, "480p" | "720p"));
        }
        for (index, op) in parameters::operations().enumerate() {
            let contract = &caps["capabilityContracts"][index];
            assert_eq!(contract["modelIds"], json!(op.profile.models));
            let expected = match op.profile.models {
                [parameters::STANDARD26] => format!("Seedance 2.6 · {}", op.label),
                [parameters::FLASH26] => format!("Seedance 2.6 Flash · {}", op.label),
                [MODEL] => format!("Seedance 2.5 · {}", op.label),
                [parameters::FLASH] => format!("Seedance 2.5 Flash · {}", op.label),
                _ => panic!("unexpected profile"),
            };
            assert_eq!(contract["operations"][0]["label"], expected);
            for model in [MODEL, parameters::FLASH, parameters::STANDARD26, parameters::FLASH26, "unknown"] {
                let selection = json!({"modelId":model,"capabilityKey":"video.generate",
                    "operationId":op.id(),"operationVersion":op.version()});
                let resolved = parameters::operation(&selection);
                assert_eq!(resolved.as_ref().is_some_and(|r| r.local_id() == op.local_id()),
                    op.profile.models.contains(&model));
            }
        }
    }

    #[test]
    fn keyframe_submission_and_resume_keep_one_original_and_confine_credentials() {
        let operation = parameters::OPERATIONS
            .iter()
            .find(|op| op.id == "first-last-frame")
            .unwrap();
        let input = json!({"inputMode":"first_last_frame","firstFrame":["source"],"lastFrame":["source"],
            "durationSeconds":4,"generateAudio":false,"prompt":"original text"});
        let material = parameters::material(operation, &input).unwrap();
        let configuration =
            json!({"endpointBaseUrl":"https://ark.example.test/api/v3","credentialRef":"key"});
        let mut host = ArkFixture::default();
        let result = submit(&mut host, 5000, operation, &json!({"modelId":MODEL,"input":input,"configuration":configuration,
            "preparation":{"material":material},"media":[{"id":"source","handle":"ref","kind":"image"}]}))
            .unwrap_or_else(|error| panic!("{}", error.message));
        assert_eq!(result["vendorTaskId"], "cgt-fixture");
        let sent: Value = serde_json::from_slice(&host.request_bytes).unwrap();
        assert_eq!(sent["model"], MODEL);
        assert_eq!(
            sent["content"],
            json!([
                {"type":"text","text":"original text"},
                {"type":"image_url","image_url":{"url":"data:image/jpeg;base64,/9j/"},"role":"first_frame"},
                {"type":"image_url","image_url":{"url":"data:image/jpeg;base64,/9j/"},"role":"last_frame"}
            ])
        );
        assert_eq!(sent["ratio"], "adaptive");
        assert_eq!(sent["generate_audio"], false);

        let mut original = json!({"configuration":configuration,"vendorTaskId":"cgt-fixture","resumeToken":result["resumeToken"]});
        assert_eq!(
            query(&mut host, 5000, &original).unwrap_or_else(|error| panic!("{}", error.message))
                ["status"],
            "succeeded"
        );
        assert_eq!(
            host.http_calls[1]["plan"]["url"],
            "https://ark.example.test/api/v3/contents/generations/tasks/cgt-fixture"
        );
        assert!(host.http_calls[2]["credential"].is_null());
        assert_eq!(host.http_calls[2]["plan"]["generatedHeaders"], json!([]));
        original["vendorTaskId"] = json!("other");
        assert!(cancel(&mut host, 5000, &original).is_err());
        assert_eq!(host.http_calls.len(), 3);
        original["vendorTaskId"] = json!("cgt-fixture");
        assert_eq!(
            cancel(&mut host, 5000, &original).unwrap_or_else(|error| panic!("{}", error.message))
                ["outcome"],
            "remote_requested"
        );
        assert_eq!(host.http_calls[3]["plan"]["method"], "DELETE");
    }

    #[test]
    fn seedance26_resolution_and_request_match_selection() {
        for (model, allowed) in [
            (parameters::STANDARD26, &["720p", "1080p", "4k"][..]),
            (parameters::FLASH26, &["720p", "1080p"][..]),
        ] {
            let op = parameters::operations()
                .find(|op| op.id == "text" && op.profile.models.contains(&model)).unwrap();
            assert_eq!(op.input_schema()["properties"]["resolution"]["enum"], json!(allowed));
            for resolution in ["480p", "720p", "1080p", "4k"] {
                let input = json!({"inputMode":op.mode,"prompt":"snow","resolution":resolution,"durationSeconds":30});
                let material = parameters::material(&op, &input);
                assert_eq!(material.is_ok(), allowed.contains(&resolution));
                if let Ok(fields) = material {
                    let mut host = ArkFixture::default();
                    let payload = json!({"modelId":model,"input":input,"media":[],
                        "configuration":{"endpointBaseUrl":"https://ark.example.test/api/v3","credentialRef":"key"},
                        "preparation":{"material":fields}});
                    submit(&mut host, 5000, &op, &payload).unwrap_or_else(|e| panic!("{}", e.message));
                    let sent: Value = serde_json::from_slice(&host.request_bytes).unwrap();
                    assert_eq!(sent["model"], model);
                    assert_eq!(sent["resolution"], resolution);
                    assert_eq!(sent["duration"], 30);
                }
            }
        }
    }

    #[test]
    fn flash26_reference_limits_match_schema() {
        let op = parameters::operations().find(|op| {
            op.task_type == Some("reference") && op.profile.models == [parameters::FLASH26]
        }).unwrap();
        for (key, limit) in [("referenceImages", 10), ("referenceAudios", 5)] {
            assert_eq!(op.input_schema()["properties"][key]["maxItems"], limit);
            for count in [limit, limit + 1] {
                let input = json!({"inputMode":op.mode, (key):vec!["ref"; count]});
                assert_eq!(parameters::material(&op, &input).is_ok(), count == limit);
            }
        }
        for count in [5, 6] {
            let input = json!({"inputMode":op.mode,"referenceVideoSources":"asset://ref\n".repeat(count)});
            assert_eq!(parameters::material(&op, &input).is_ok(), count == 5);
        }
    }

    #[test]
    fn shared_25_ids_resolve_limits_before_preflight_and_submit() {
        for id in ["reference", "edit", "extend"] {
            for (model, images, sounds) in [(parameters::FLASH, 10, 5), (MODEL, 30, 10)] {
                let version = if model == parameters::FLASH { 3 } else { 2 };
                let sel = json!({"modelId":model,"operationVersion":version,"capabilityKey":"video.generate",
                    "operationId":format!("local.bgx.seedance-video/{id}")});
                let op = parameters::operation(&sel).unwrap();
                let caps = crate::capabilities();
                let rows: Vec<_> = caps["capabilityContracts"].as_array().unwrap().iter()
                    .filter(|c| c["operations"][0]["id"] == sel["operationId"]
                        && c["modelIds"].as_array().unwrap().contains(&sel["modelId"])).collect();
                assert_eq!(rows.len(), 1);
                if version == 3 {
                    assert_eq!(rows[0]["operations"][0]["promptProjection"],json!({"profileId":"seedance","version":1}));
                }
                let slots = rows[0]["operations"][0]["mediaSlots"].as_array().unwrap();
                for (key, limit) in [("referenceImages",images),("referenceAudios",sounds)] {
                    assert_eq!(op.input_schema()["properties"][key]["maxItems"],limit);
                    assert_eq!(slots.iter().find(|s|s["inputPointer"] == format!("/{key}")).unwrap()["maxCount"],limit);
                }
                let input = json!({"inputMode":op.mode, "referenceImages":vec!["img"; images],
                    "referenceAudios":vec!["sound"; sounds],"referenceVideoSources":"asset://v\n".repeat(sounds)});
                assert!(parameters::material(&op,&input).is_ok());
                for (key, value) in [("referenceImages",json!(vec!["img"; images+1])),
                    ("referenceAudios",json!(vec!["sound"; sounds+1])),
                    ("referenceVideoSources",json!("asset://v\n".repeat(sounds+1)))] {
                    let mut invalid = input.clone();
                    invalid[key] = value;
                    assert_eq!(parameters::material(&op,&invalid).unwrap_err().0,format!("/{key}"));
                }
            }
        }
    }

    fn repaint_payload() -> Value {
        let caps = crate::capabilities();
        let contracts = caps["capabilityContracts"].as_array().unwrap();
        assert_eq!(contracts.iter().filter(|op|op["capabilityKey"]=="video.generate").count(),25);
        let op = &contracts.iter().find(|op|op["capabilityKey"]=="video.edit").unwrap()["operations"][0];
        assert_eq!(op["label"], "视频重绘");
        json!({"modelId":MODEL,"capabilityKey":"video.edit","operationId":op["id"],"operationVersion":op["version"],
            "input":{"source":{"mediaId":"source"},"sourceRange":{"mediaId":"source","startMs":0,"endMs":4000},
                "outfitImage":{"mediaId":"outfitImage"},"width":1920,"height":1080,"fps":24,"audio":"source",
                "prompt":"换黑色西装","advanced":{"resolution":"1080p"}},
            "media":[{"id":"source","kind":"video","handle":"clip"},{"id":"repaintBinding","kind":"file","handle":"proof"},
                {"id":"outfitImage","kind":"image","handle":"ref"}],
            "configuration":{"endpointBaseUrl":"https://ark.example.test/api/v3","credentialRef":"key"}})
    }

    fn invoke(host:&mut ArkFixture, operation:&str, payload:&Value) -> Result<Value>{
        let req = json!({"protocolVersion":2,"operation":operation,"profileId":"test","bindingId":"test",
            "capabilitySlot":"video","requestId":"test-request","budgetMs":5000,"negotiatedVersion":2,
            "enabledFeatures":[],"payloadJson":payload.to_string()});
        crate::respond(&serde_json::from_value(req.clone()).unwrap(),&req,host)
    }

    #[test]
    fn repaint_authorized_video_orders_images_and_resumes_original_task() {
        let mut host = ArkFixture { binding: br#"{"url":"asset://mock-clip"}"#.to_vec(), ..Default::default() };
        let mut p = repaint_payload();
        let result = invoke(&mut host,"submit",&p).unwrap_or_else(|e|panic!("{}",e.message));
        let sent:Value = serde_json::from_slice(&host.request_bytes).unwrap();
        assert_eq!(sent,json!({"model":MODEL,"duration":-1,"ratio":"adaptive","resolution":"1080p",
            "omni_reference_task_type":"edit","generate_audio":false,
            "content":[{"type":"text","text":"编辑视频 @video1，服装参考 @image1，换黑色西装"},
                {"type":"image_url","role":"reference_image","image_url":{"url":"data:image/jpeg;base64,/9j/"}},
                {"type":"video_url","role":"reference_video","video_url":{"url":"asset://mock-clip"}}]}));
        p["vendorTaskId"]=result["vendorTaskId"].clone();
        p["resumeToken"]=result["resumeToken"].clone();
        p["media"]=json!([]);
        let done=invoke(&mut host,"query",&p).unwrap_or_else(|e|panic!("{}",e.message));
        assert_eq!(done["status"],"succeeded");
        assert_eq!(done["outputs"][0]["role"],"video");
        assert_eq!(host.http_calls.len(),3);
        assert!(host.http_calls[2]["credential"].is_null());
        assert!(invoke(&mut host,"cancel",&p).is_err());
        assert_eq!(host.http_calls.last().unwrap()["plan"]["method"],"GET");
    }

    #[test]
    fn repaint_requires_verified_binding_and_exact_range_before_http() {
        let mut p=repaint_payload();
        let mut host=ArkFixture::default();
        for url in ["https://media.example.test/clip.mp4","asset://","asset://bad?signature=1","asset://bad/path"] {
            host.binding=serde_json::to_vec(&json!({"url":url})).unwrap();
            assert!(invoke(&mut host,"submit",&p).is_err());
        }
        host.binding=br#"{"url":"asset://mock-clip"}"#.to_vec();
        for end in [3999,30001] {
            p["input"]["sourceRange"]["endMs"]=json!(end);
            assert!(invoke(&mut host,"submit",&p).is_err());
        }
        p["input"]["sourceRange"]["endMs"]=json!(30000);
        p["input"]["backgroundImage"]=json!({"mediaId":"backgroundImage"});
        p["media"].as_array_mut().unwrap().push(json!({"id":"backgroundImage","kind":"image","handle":"ref"}));
        let body=crate::repaint::body(&mut host,&p).unwrap_or_else(|e|panic!("{}",e.message));
        assert_eq!(body["content"][0]["text"],"编辑视频 @video1，背景参考 @image1，服装参考 @image2，换黑色西装");
        p["input"]["prompt"]=json!(" ");
        assert!(invoke(&mut host,"submit",&p).is_err());
        assert!(host.http_calls.is_empty());
    }
}
