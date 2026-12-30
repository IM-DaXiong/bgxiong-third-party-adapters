#![recursion_limit = "512"]
#![cfg_attr(target_arch = "wasm32", no_std)]
//! Local EchoV3 video. One audio drives motion and supplies the soundtrack.
extern crate alloc;
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use bgx_adapter_v2_sdk::{guest, host, Adapter, Host, Invocation, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const PLUGIN_ID: &str = "local.bgx.echov3-flash";
const OPERATION: &str = "local.bgx.echov3-flash/driving-audio";
const MODEL: &str = "echov3-flash";
mod graph;
mod profiles;
use graph::{capabilities, resolve, Plan};
const OUTPUT_NODE: &str = "25";
const MAX_PROMPT: usize = 8000;
const MAX_SEED: u64 = 9007199254740991;
const INPUT_SCHEMA: &str = include_str!("../schemas/input.json");
const OUTPUT_SCHEMA: &str = r#"{"type":"object","properties":{"description":{"type":"string"}},"required":["description"],"additionalProperties":false}"#;
const CONFIG_SCHEMA: &str = r#"{"type":"object","properties":{"endpointBaseUrl":{"type":"string","minLength":1},"credentialRef":{"type":"null"}},"required":["endpointBaseUrl"],"additionalProperties":false}"#;
const RESUME_SCHEMA: &str = include_str!("../schemas/resume.json");

type Outcome<T> = Result<T, Failure>;
#[derive(Debug)]
struct Failure {
    code: &'static str,
    message: &'static str,
    vendor: Option<String>,
    request: Option<String>,
}
fn fail(code: &'static str, message: &'static str) -> Failure {
    Failure {
        code,
        message,
        vendor: None,
        request: None,
    }
}
fn malformed() -> Failure {
    fail(
        "UPSTREAM_ERROR",
        "ComfyUI returned an unexpected structured response",
    )
}
fn text<'a>(v: &'a Value, key: &str) -> Outcome<&'a str> {
    v.get(key).and_then(Value::as_str).ok_or_else(malformed)
}
fn number(v: &Value, key: &str) -> Outcome<u64> {
    v.get(key).and_then(Value::as_u64).ok_or_else(malformed)
}
fn policy(_name: &str) -> u64 {
    1_048_576
} // protocol/schema-policy.json limits.maxBufferedHttpBytes
fn port(h: &mut dyn Host, method: &str, args: Value) -> Outcome<Value> {
    host::call(h, method, &args).map_err(|e| {
        let v = serde_json::to_value(&e).expect("public host error");
        let code = match v["code"].as_str() {
            Some("TIMEOUT") => "TIMEOUT",
            Some("INVALID_INPUT") => "INVALID_INPUT",
            Some("PERMISSION_DENIED") => "PERMISSION_DENIED",
            _ => "RESOURCE_UNAVAILABLE",
        };
        fail(
            code,
            "A managed host operation failed; no retry was attempted",
        )
    })
}
fn schema(id: &str, source: &str) -> Value {
    let digest: String = Sha256::digest(source.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    json!({"id":id,"digest":digest,"schemaJson":source})
}
fn base(config: &Value) -> Outcome<String> {
    let b = text(config, "endpointBaseUrl")
        .map_err(|_| fail("INVALID_INPUT", "configuration.endpointBaseUrl is required"))?;
    if !(b.starts_with("http://") || b.starts_with("https://")) || b.ends_with('/') {
        return Err(fail(
            "INVALID_INPUT",
            "endpointBaseUrl must be an absolute http(s) origin without trailing slash",
        ));
    }
    Ok(b.to_string())
}
fn http(
    h: &mut dyn Host,
    method: &str,
    url: String,
    body: Option<&Value>,
    sink: Value,
    budget: u64,
) -> Outcome<Value> {
    let (body, headers) = match body {
        Some(v) => (
            json!({"kind":"bytes","bytes":serde_json::to_vec(v).map_err(|_| malformed())?}),
            vec![json!({"name":"Content-Type","value":"application/json"})],
        ),
        None => (json!({"kind":"none"}), vec![]),
    };
    port(
        h,
        "host-http.execute",
        json!({"plan":{"method":method,"url":url,"headers":headers,"generatedHeaders":[],"body":body,"sink":sink,"timeoutMs":budget},"credential":null}),
    )
}
fn buffered_json(response: &Value) -> Option<Value> {
    let bytes: Vec<u8> = serde_json::from_value(response["payload"]["bytes"].clone()).ok()?;
    serde_json::from_slice(&bytes).ok()
}
fn get_json(h: &mut dyn Host, url: String, budget: u64) -> Outcome<Value> {
    let r = http(
        h,
        "GET",
        url,
        None,
        json!({"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")}),
        budget,
    )?;
    let status = number(&r, "status")?;
    let v = buffered_json(&r).ok_or_else(malformed)?;
    if status != 200 {
        return Err(Failure {
            code: "UPSTREAM_ERROR",
            message: "ComfyUI rejected the read request",
            vendor: Some(format!("HTTP_{status}")),
            request: None,
        });
    }
    Ok(v)
}
fn material(input: &Value) -> Value {
    json!({"inputDigest":format!("{:x}",Sha256::digest(input.to_string().as_bytes()))})
}
fn preflight(p: &Value) -> Value {
    let digest = &p["requestDigest"];
    if p["environment"]["ready"] == true {
        if let Ok(plan) = profiles::normalized(&p["selection"], &p["input"]) {
            if Plan::parse(&plan).is_ok_and(|v| v.valid_metadata(&p["mediaMetadata"])) {
                return json!({"kind":"operation_input_preflight","requestDigest":digest,"status":"ready","material":material(&p["input"])});
            }
        }
    }
    json!({"kind":"operation_input_preflight","requestDigest":digest,"status":"rejected","diagnostics":[{"code":"local.bgx.echov3-flash/invalid_input","fieldPointer":"","message":"请核对提示词、一张原图和一条驱动音频。"}]})
}
// A queue deletion can target exactly one pending prompt. Never call the global interrupt API.
fn owned_pending(queue: &Value, p: &Value) -> bool {
    let Some(client) = p["resumeToken"]["requestId"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Some(id) = p["vendorTaskId"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    if queue["queue_running"]
        .as_array()
        .is_none_or(|rows| rows.iter().any(|row| row[1] == id))
    {
        return false;
    }
    queue["queue_pending"].as_array().is_some_and(|rows| {
        let mut matching = rows.iter().filter(|row| row[1] == id);
        matching
            .next()
            .is_some_and(|row| row[3]["client_id"] == client)
            && matching.next().is_none()
    })
}
fn cancel(h: &mut dyn Host, p: &Value, budget: u64) -> Outcome<Value> {
    resolve(p)?;
    if text(p, "vendorTaskId")?.is_empty() {
        return Err(fail("INVALID_INPUT", "Missing EchoV3 task"));
    }
    let url = format!("{}/queue", base(&p["configuration"])?);
    if !owned_pending(&get_json(h, url.clone(), budget)?, p) {
        return Err(fail(
            "UNSUPPORTED_FEATURE",
            "未找到属于本任务的唯一等待项，未发送取消请求。",
        ));
    }
    let response = http(
        h,
        "POST",
        url,
        Some(&json!({"delete":[p["vendorTaskId"]]})),
        json!({"kind":"buffer","maxBytes":4096}),
        budget,
    )?;
    if number(&response, "status")? != 200 {
        return Err(malformed());
    }
    Ok(json!({"outcome":"remote_requested"}))
}
fn probe(h: &mut dyn Host, p: &Value, budget: u64) -> Outcome<Value> {
    match text(p, "kind")? {
        "operation_input_preflight" => Ok(preflight(p)),
        "operation_preflight" => {
            resolve(p)?;
            if p["operationId"] == profiles::SPEECH {
                return profiles::preflight(p);
            }
            Plan::parse(&profiles::normalized(p, &p["input"])?)?;
            Ok(
                json!({"kind":"operation_preflight","status":"ready","requestDigest":p["requestDigest"]}),
            )
        }
        "package_validation" => Ok(
            json!({"packageValid":true,"connection":"not_checked","authentication":"not_checked","resources":"not_checked","issues":[]}),
        ),
        "connectivity" => {
            let stats = get_json(
                h,
                format!("{}/system_stats", base(&p["configuration"])?),
                budget,
            )?;
            if !stats["system"]["comfyui_version"].is_string() {
                return Err(malformed());
            }
            let root = base(&p["configuration"])?;
            let graph: Value = serde_json::from_str(include_str!("graph.json")).unwrap();
            for node in graph.as_object().unwrap().values() {
                let name = text(node, "class_type")?;
                let info = get_json(h, format!("{root}/object_info/{name}"), budget)?;
                if !info[name].is_object() {
                    return Err(fail(
                        "RESOURCE_UNAVAILABLE",
                        "请检查 ComfyUI 的 EchoMimic 和视频节点。",
                    ));
                }
                for field in ["clip_name", "vae"] {
                    if let Some(model) = node["inputs"].get(field) {
                        let required = &info[name]["input"]["required"][field];
                        let spec = if required.is_null() {
                            &info[name]["input"]["optional"][field]
                        } else {
                            required
                        };
                        let list = spec[0].as_array().or_else(|| spec[1]["options"].as_array());
                        if !list.is_some_and(|values| values.contains(model)) {
                            return Err(fail(
                                "RESOURCE_UNAVAILABLE",
                                "请检查 EchoV3 的 CLIP、视觉编码器和 Wan VAE。",
                            ));
                        }
                    }
                }
            }
            Ok(
                json!({"packageValid":true,"connection":"ready","authentication":"ready","resources":"ready","issues":[]}),
            )
        }
        _ => Err(fail("INVALID_INPUT", "Unknown probe kind")),
    }
}

fn upload_reference(
    h: &mut dyn Host,
    p: &Value,
    id: &str,
    kind: &str,
    budget: u64,
) -> Outcome<String> {
    let media = p["media"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["id"] == id && m["kind"] == kind))
        .ok_or_else(|| {
            fail(
                "INVALID_INPUT",
                "The referenced original has no matching media lease",
            )
        })?;
    let body = json!({"kind":"multipart","parts":[
        {"kind":"file","name":"image","fileName":text(media,"fileName")?,"handle":text(media,"handle")?,"mime":text(media,"mime")?},
        {"kind":"field","name":"type","value":"input"}]});
    let args = json!({"plan":{"method":"POST","url":format!("{}/upload/image",base(&p["configuration"])?),
        "headers":[],"generatedHeaders":[],"body":body,"sink":{"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")},"timeoutMs":budget},"credential":null});
    // No prompt has been sent during staging. A denied upload cannot represent an accepted job.
    let response = port(h, "host-http.execute", args).map_err(|err| {
        fail(
            err.code,
            "无法上传原图或驱动音频，请核对 ComfyUI 服务地址和访问权限。",
        )
    })?;
    let value = buffered_json(&response).ok_or_else(malformed)?;
    if number(&response, "status")? != 200 {
        return Err(fail(
            "UPSTREAM_ERROR",
            "ComfyUI rejected the original media upload",
        ));
    }
    let name = text(&value, "name")?;
    if name.is_empty() {
        return Err(malformed());
    }
    Ok(match value.get("subfolder").and_then(Value::as_str) {
        Some(sub) if !sub.is_empty() => format!("{sub}/{name}"),
        _ => name.to_string(),
    })
}
fn persist_accepted(h: &mut dyn Host, request: &Invocation, accepted: &Value) -> Outcome<()> {
    let read = port(
        h,
        "host-checkpoint.read",
        json!({"requestId":request.r#request_id}),
    )?;
    let mut checkpoint: Value =
        serde_json::from_str(text(&read, "valueJson")?).map_err(|_| malformed())?;
    let old = text(&read, "revision")?.to_string();
    let revision = old
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(malformed)?;
    checkpoint["revision"] = json!(revision.to_string());
    checkpoint["state"] = json!("accepted");
    checkpoint["vendorTaskId"] = accepted["vendorTaskId"].clone();
    checkpoint["resumeToken"] = accepted["resumeToken"].clone();
    checkpoint["result"] = accepted.clone();
    port(h, "host-checkpoint.write", json!({"requestId":request.r#request_id,"expectedRevision":old,"valueJson":checkpoint.to_string()})).map_err(|_| Failure {
        code: "ACCEPTANCE_UNKNOWN", message: "ComfyUI accepted the prompt but checkpoint storage failed; do not resubmit",
        vendor: Some("CHECKPOINT_COMMIT_FAILED".into()), request: accepted["vendorTaskId"].as_str().map(str::to_string),
    })?;
    Ok(())
}
fn submit(h: &mut dyn Host, request: &Invocation, p: &Value) -> Outcome<Value> {
    resolve(p)?;
    let speech = p["operationId"] == profiles::SPEECH;
    if p["modelId"] != profiles::identity(p)?.0
        || (!speech && p["preparation"]["material"] != material(&p["input"]))
    {
        return Err(fail("INVALID_INPUT", "EchoV3 预检与提交的输入不一致。"));
    }
    let normalized = profiles::normalized(p, &p["input"])?;
    let plan = Plan::parse_mode(&normalized, speech)?;
    plan.validate_leases(&p["media"])?;
    if speech {
        profiles::verify_audio(h, p)?;
    }
    let mut graph = plan.build(|id, kind| upload_reference(h, p, id, kind, request.r#budget_ms))?;
    if speech {
        graph["23"]["inputs"]["length"] = json!(profiles::timing(&p["input"])?.1);
    }
    let url = format!("{}/prompt", base(&p["configuration"])?);
    let body = json!({"prompt":graph,"client_id":request.r#request_id});
    // Exactly one POST; any transport loss or unreadable reply is ACCEPTANCE_UNKNOWN (never resubmitted).
    let r = http(
        h,
        "POST",
        url,
        Some(&body),
        json!({"kind":"buffer","maxBytes":policy("maxBufferedHttpBytes")}),
        request.r#budget_ms,
    )
    .map_err(|err| {
        if matches!(err.code, "PERMISSION_DENIED" | "INVALID_INPUT") {
            return err;
        }
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response was lost or interrupted; do not resubmit",
        )
    })?;
    let status = number(&r, "status").map_err(|_| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response is incomplete; do not resubmit",
        )
    })?;
    let v = buffered_json(&r).ok_or_else(|| {
        fail(
            "ACCEPTANCE_UNKNOWN",
            "Submit response is not JSON; do not resubmit",
        )
    })?;
    if status != 200 {
        let vendor = v["error"]["type"].as_str().map(str::to_string);
        return Err(Failure {
            code: if (400..500).contains(&status) {
                "INVALID_INPUT"
            } else {
                "UPSTREAM_ERROR"
            },
            message: "ComfyUI rejected the prompt",
            vendor,
            request: None,
        });
    }
    let id = v
        .get("prompt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            fail(
                "ACCEPTANCE_UNKNOWN",
                "Submit reply lacks prompt_id; do not resubmit",
            )
        })?;
    if v.get("node_errors")
        .and_then(Value::as_object)
        .is_some_and(|o| !o.is_empty())
    {
        return Err(malformed());
    }
    let mut accepted = json!({"kind":"accepted","vendorTaskId":id,"appliedParams":null,"resumeToken":{"requestId":request.r#request_id,"width":normalized["width"],"height":normalized["height"]},"usage":null});
    if speech {
        accepted["resumeToken"]["receipt"] = profiles::receipt(&p["input"]);
        accepted["resumeToken"]["promptId"] = json!(id);
    }
    persist_accepted(h, request, &accepted)?;
    Ok(accepted)
}
fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char)
        } else {
            o.push_str(&format!("%{b:02X}"))
        }
    }
    o
}
fn query_result(
    status: &str,
    outputs: Vec<Value>,
    description: String,
    token: Value,
    vendor: Option<String>,
    details: Value,
) -> Value {
    let failure = match status {
        "failed" => {
            json!({"category":"vendorTaskFailed","message":"The ComfyUI prompt failed","vendorCode":vendor,"details":details})
        }
        _ => Value::Null,
    };
    let data = if let Some(receipt) = token.get("receipt") {
        if status == "succeeded" {
            json!({"schemaVersion":1,"video":{"mediaId":outputs[0]["media"]["id"]},"receipt":receipt})
        } else {
            Value::Null
        }
    } else {
        json!({"description":description})
    };
    json!({"status":status,"outputs":outputs,"data":data,"usage":null,
        "progress":if matches!(status,"queued"|"running"){json!({"fraction":null,"message":status})}else{Value::Null},
        "terminalFailure":failure,"resumeToken":token})
}
fn in_queue(list: &Value, id: &str) -> bool {
    list.as_array().is_some_and(|a| {
        a.iter()
            .any(|e| e.get(1).and_then(Value::as_str) == Some(id))
    })
}
fn download(
    h: &mut dyn Host,
    base: &str,
    output: &Value,
    budget: u64,
    width: u64,
    height: u64,
) -> Outcome<Value> {
    if output["type"] != "output" {
        return Err(fail("UPSTREAM_ERROR", "Expected a saved video output"));
    }
    let name = text(output, "filename")?;
    let sub = output["subfolder"].as_str().unwrap_or("");
    let r = http(
        h,
        "GET",
        format!(
            "{base}/view?filename={}&subfolder={}&type=output",
            pct(name),
            pct(sub)
        ),
        None,
        json!({"kind":"media"}),
        budget,
    )?;
    if number(&r, "status")? != 200 {
        return Err(fail(
            "UPSTREAM_ERROR",
            "ComfyUI did not return the generated video",
        ));
    }
    let handle = text(&r["payload"], "handle")?;
    let stat = port(h, "host-media.info", json!({"handle":handle}))?;
    if stat["kind"] != "video" || stat["mime"] != "video/mp4" || stat["byteLength"] == "0" {
        return Err(fail(
            "UPSTREAM_ERROR",
            "Output must be a non-empty MP4 video",
        ));
    }
    if stat["width"].as_u64() != Some(width) || stat["height"].as_u64() != Some(height) {
        return Err(fail(
            "UPSTREAM_ERROR",
            "Video dimensions differ from the declared profile",
        ));
    }
    Ok(
        json!({"kind":"media","role":"video","media":{"id":stat["id"],"kind":"video","handle":handle,"mime":stat["mime"],"fileName":stat["fileName"],"byteLength":stat["byteLength"]}}),
    )
}
fn query(h: &mut dyn Host, request: &Invocation, p: &Value) -> Outcome<Value> {
    resolve(p)?;
    let base = base(&p["configuration"])?;
    let id = text(p, "vendorTaskId")?.to_string();
    let budget = request.r#budget_ms;
    if p["operationId"] == profiles::SPEECH
        && (p["resumeToken"]["promptId"] != id || !p["resumeToken"]["receipt"].is_object())
    {
        return Err(malformed());
    }
    let history = get_json(h, format!("{base}/history/{}", pct(&id)), budget)?;
    let token = p["resumeToken"].clone();
    let Some(entry) = history.get(&id) else {
        let q = get_json(h, format!("{base}/queue"), budget)?;
        let status = if in_queue(&q["queue_running"], &id) {
            "running"
        } else if in_queue(&q["queue_pending"], &id) {
            "queued"
        } else {
            return Err(Failure {
                code: "UPSTREAM_ERROR",
                message: "Prompt is neither in history nor in the queue",
                vendor: Some("PROMPT_NOT_FOUND".into()),
                request: Some(id),
            });
        };
        return Ok(query_result(
            status,
            vec![],
            format!("ComfyUI prompt {id}: {status}"),
            token,
            None,
            json!({"promptId":id}),
        ));
    };
    let st = text(&entry["status"], "status_str")?;
    match st {
        "success" => {
            if entry["status"]["completed"] != true {
                return Err(malformed());
            }
            let images = entry["outputs"][OUTPUT_NODE]["images"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if images.len() != 1 {
                return Err(Failure {
                    code: "UPSTREAM_ERROR",
                    message: "Prompt completed without exactly one video on the frozen output node",
                    vendor: Some("OUTPUT_MISSING".into()),
                    request: Some(id),
                });
            }
            let media = download(
                h,
                &base,
                &images[0],
                budget,
                number(&token, "width")?,
                number(&token, "height")?,
            )?;
            Ok(query_result(
                "succeeded",
                vec![media],
                format!("ComfyUI prompt {id}: success"),
                token,
                None,
                json!({"promptId":id,"outputNode":OUTPUT_NODE}),
            ))
        }
        "error" => {
            let vendor = entry["status"]["messages"]
                .as_array()
                .and_then(|m| {
                    m.iter()
                        .find(|e| e.get(0) == Some(&json!("execution_error")))
                })
                .and_then(|e| e[1]["exception_type"].as_str())
                .map(str::to_string)
                .or(Some("execution_error".to_string()));
            Ok(query_result(
                "failed",
                vec![],
                format!("ComfyUI prompt {id}: error"),
                token,
                vendor,
                json!({"promptId":id}),
            ))
        }
        _ => Err(malformed()),
    }
}
fn finish(request: &Invocation, result: Outcome<Value>) -> Response {
    match result {
        Ok(value) => guest::completed_response(request, &value).expect("standard serializable result"),
        Err(e) => serde_json::from_value(json!({"protocolVersion":2,"operation":request.r#operation,"error":{"code":e.code,"message":e.message,"retryable":false,"vendorCode":e.vendor,"vendorRequestId":e.request}})).expect("public error"),
    }
}
pub struct EchoFlash;
impl Adapter for EchoFlash {
    fn invoke(request: Invocation, h: &mut dyn Host) -> Response {
        let value = serde_json::to_value(&request).expect("typed invocation");
        let result = (|| {
            let p: Value = serde_json::from_str(&request.r#payload_json)
                .map_err(|_| fail("INVALID_INPUT", "Payload is not JSON"))?;
            match text(&value, "operation")? {
                "capabilities" => Ok(capabilities()),
                "probe" => probe(h, &p, request.r#budget_ms),
                "submit" => submit(h, &request, &p),
                "cancel" => cancel(h, &p, request.r#budget_ms),
                "query" => query(h, &request, &p),
                _ => Err(fail("UNSUPPORTED_FEATURE", "Unsupported EchoV3 operation")),
            }
        })();
        finish(&request, result)
    }
}
bgx_adapter_v2_sdk::export_adapter!(EchoFlash);

#[cfg(test)]
mod tests;
