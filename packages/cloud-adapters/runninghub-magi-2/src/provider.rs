use alloc::{format, string::{String, ToString}, vec::Vec};
use bgx_adapter_v2_sdk::Host;
use serde_json::{json, Map, Value};

use crate::error::{Failure, Result};
use crate::parameters::{media_ids, Operation, OPERATIONS, ENDPOINT};
use crate::rh::{configuration, download, http, json_body, unwrap_response, upload, QUERY};

const MIN_CLIP_MS: u64 = 2_000;
const MAX_CLIP_MS: u64 = 30_000;
const MAX_CLASS_MS: u64 = 30_000;

pub(crate) fn validate_input(operation: &Operation, input: &Value) -> Result<()> {
    if input["inputMode"] != operation.mode {
        return Err(Failure::invalid("输入模式与操作身份不一致"));
    }
    let prompt = input["prompt"].as_str().map(str::trim).unwrap_or("");
    if prompt.is_empty() {
        return Err(Failure::invalid("请填写提示词"));
    }
    if prompt.chars().count() > 15000 {
        return Err(Failure::invalid("提示词不能超过 15000 字，未截断"));
    }
    let duration = input["durationSeconds"].as_i64().unwrap_or(0);
    if !(4..=30).contains(&duration) {
        return Err(Failure::invalid("时长须为 4 到 30 秒的整数"));
    }
    match input.get("aspectRatio") {
        None | Some(Value::Null) => {}
        Some(Value::String(value)) if matches!(value.as_str(), "21:9" | "16:9" | "4:3" | "1:1" | "3:4" | "9:16") => {}
        _ => return Err(Failure::invalid("画幅不在 MAGI-2 支持的六种比例之内")),
    }
    if input.get("resolution").is_some() && input["resolution"] != "1080p" {
        return Err(Failure::invalid("分辨率目前只有 1080p"));
    }
    if let Some(seed) = input.get("seed") {
        if !seed.is_null() {
            let value = seed.as_i64().ok_or(Failure::invalid("随机种子无效"))?;
            if value < -1 || value > 4_294_967_295 {
                return Err(Failure::invalid("随机种子须为 -1 或 0 到 4294967295"));
            }
        }
    }
    let mut class_count = 0u32;
    for slot in operation.slots {
        let ids = media_ids(input, slot.field).map_err(Failure::invalid)?;
        let n = ids.len() as u32;
        if n < slot.minimum || n > slot.maximum {
            return Err(Failure::invalid(format!(
                "{} 数量须为 {} 到 {}",
                slot.label, slot.minimum, slot.maximum
            )));
        }
        if n > 0 {
            class_count += 1;
        }
    }
    if operation.require_one_media_class && class_count == 0 {
        return Err(Failure::invalid(
            "参考生视频须至少提供参考图、参考视频或参考音频中的一类",
        ));
    }
    Ok(())
}

fn accepted_mime(kind: &str, mime: &str) -> bool {
    match kind {
        "image" => matches!(mime, "image/jpeg" | "image/jpg" | "image/png" | "image/webp"),
        "video" => matches!(mime, "video/mp4" | "video/quicktime"),
        "audio" => matches!(
            mime,
            "audio/mpeg" | "audio/mp3" | "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave"
        ),
        _ => false,
    }
}

fn parse_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn duration_ms(stat: &Value) -> Result<u64> {
    let raw = parse_u64(&stat["durationMs"]).ok_or(Failure::invalid(
        "参考音视频缺少有效时长，无法在提交前校验 2 到 30 秒限制",
    ))?;
    Ok(raw)
}

fn find_medium<'a>(media: &'a [Value], id: &str) -> Result<&'a Value> {
    media
        .iter()
        .find(|item| item["id"] == id)
        .ok_or(Failure::invalid("操作素材与 SDK 租约不一致"))
}

pub(crate) fn inspect_media(
    host: &mut dyn Host,
    operation: &Operation,
    input: &Value,
    media: &[Value],
) -> Result<()> {
    use crate::rh::port;
    for slot in operation.slots {
        let ids = media_ids(input, slot.field).map_err(Failure::invalid)?;
        let mut total_ms = 0u64;
        for id in &ids {
            let medium = find_medium(media, id)?;
            let handle = medium["handle"]
                .as_str()
                .ok_or(Failure::invalid("素材租约缺失"))?;
            let stat = port(host, "host-media.info", json!({"handle": handle}))?;
            for key in ["kind", "mime", "fileName", "byteLength"] {
                if medium.get(key).is_some() && stat[key] != medium[key] {
                    return Err(Failure::invalid("原件与冻结描述不一致"));
                }
            }
            if stat["kind"] != slot.kind {
                return Err(Failure::invalid(format!(
                    "{} 的媒体分类与引用用途不一致",
                    slot.label
                )));
            }
            let mime = stat["mime"].as_str().unwrap_or("");
            if !accepted_mime(slot.kind, mime) {
                return Err(Failure::invalid(format!(
                    "{} 不支持媒体类型 {mime}。本地上传仅接受图片 JPG/JPEG/PNG/WEBP、视频 MP4/MOV、音频 MP3/WAV",
                    slot.label
                )));
            }
            let bytes = parse_u64(&stat["byteLength"]).filter(|n| *n > 0).ok_or(
                Failure::invalid(format!("{} 文件为空或字节长度无效", slot.label)),
            )?;
            if bytes > slot.max_bytes {
                return Err(Failure::invalid(format!(
                    "{} 超过大小上限（图片 30MB、视频 200MB、音频 15MB）",
                    slot.label
                )));
            }
            if slot.kind == "video" || slot.kind == "audio" {
                let ms = duration_ms(&stat)?;
                if !(MIN_CLIP_MS..=MAX_CLIP_MS).contains(&ms) {
                    return Err(Failure::invalid(format!(
                        "{} 单段须为 2 到 30 秒",
                        slot.label
                    )));
                }
                total_ms = total_ms
                    .checked_add(ms)
                    .ok_or(Failure::invalid(format!("{} 合计时长无效", slot.label)))?;
            }
        }
        if (slot.kind == "video" || slot.kind == "audio") && total_ms > MAX_CLASS_MS {
            return Err(Failure::invalid(format!(
                "{} 合计时长不能超过 30 秒",
                slot.label
            )));
        }
    }
    Ok(())
}

fn upload_slot(
    host: &mut dyn Host,
    budget: u64,
    credential: &str,
    input: &Value,
    media: &[Value],
    slot: &crate::parameters::MediaSlot,
) -> Result<Vec<String>> {
    let ids = media_ids(input, slot.field).map_err(Failure::invalid)?;
    let mut urls = Vec::new();
    for id in ids {
        let medium = find_medium(media, &id)?;
        urls.push(upload(host, budget, credential, medium)?);
    }
    Ok(urls)
}

fn seed_value(input: &Value) -> Option<i64> {
    let seed = input.get("seed")?;
    if seed.is_null() {
        return None;
    }
    let value = seed.as_i64()?;
    if value < 0 {
        None
    } else {
        Some(value)
    }
}

pub(crate) fn build_body(
    operation: &Operation,
    input: &Value,
    uploaded: &Map<String, Value>,
) -> Result<Value> {
    let prompt = input["prompt"].as_str().map(str::trim).unwrap_or("");
    let duration = input["durationSeconds"].as_i64().unwrap_or(0);
    let aspect = input["aspectRatio"].as_str().unwrap_or("16:9");
    let generate_audio = input
        .get("generateAudio")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut body = json!({
        "prompt": prompt,
        "duration": duration,
        "aspectRatio": aspect,
        "resolution": "1080p",
        "generateAudio": generate_audio
    });
    if let Some(seed) = seed_value(input) {
        body["seed"] = json!(seed);
    }
    match operation.mode {
        "text_to_video" => {}
        "image_to_video" => {
            let urls = uploaded["firstFrame"].as_array().cloned().unwrap_or_default();
            let url = urls
                .first()
                .and_then(Value::as_str)
                .ok_or(Failure::invalid("缺少首帧"))?;
            body["imageUrl"] = json!(url);
        }
        "first_last_frame" => {
            let first = uploaded["firstFrame"]
                .as_array()
                .and_then(|items| items.first())
                .and_then(Value::as_str)
                .ok_or(Failure::invalid("缺少首帧"))?;
            let last = uploaded["lastFrame"]
                .as_array()
                .and_then(|items| items.first())
                .and_then(Value::as_str)
                .ok_or(Failure::invalid("缺少尾帧"))?;
            body["imageUrl"] = json!(first);
            body["endImageUrl"] = json!(last);
        }
        "reference_to_video" => {
            body["imageUrls"] = uploaded
                .get("referenceImages")
                .cloned()
                .unwrap_or_else(|| json!([]));
            body["videoUrls"] = uploaded
                .get("referenceVideos")
                .cloned()
                .unwrap_or_else(|| json!([]));
            body["audioUrls"] = uploaded
                .get("referenceAudios")
                .cloned()
                .unwrap_or_else(|| json!([]));
        }
        _ => return Err(Failure::invalid("未知 MAGI-2 操作")),
    }
    Ok(body)
}

pub(crate) fn submit(
    host: &mut dyn Host,
    budget: u64,
    operation: &Operation,
    payload: &Value,
) -> Result<Value> {
    validate_input(operation, &payload["input"])?;
    let (_, credential) = configuration(payload)?;
    let media = payload["media"].as_array().cloned().unwrap_or_default();
    inspect_media(host, operation, &payload["input"], &media)?;
    let mut uploaded = Map::new();
    for slot in operation.slots {
        let urls = upload_slot(host, budget, credential, &payload["input"], &media, slot)?;
        uploaded.insert(slot.field.to_string(), json!(urls));
    }
    let body = build_body(operation, &payload["input"], &uploaded)?;
    let response = unwrap_response(&http(
        host,
        budget,
        credential,
        "POST",
        format!("{ENDPOINT}{}", operation.path),
        json_body(&body)?,
        false,
    )?)?;
    let id = response["taskId"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or(Failure::new(
            "ACCEPTANCE_UNKNOWN",
            "RunningHub 提交回执缺少真实顶层 taskId，禁止自动重提",
        ))?;
    if let Some(status) = response["status"].as_str() {
        if status == "FAILED" {
            let raw = response["errorMessage"]
                .as_str()
                .unwrap_or("RunningHub 任务失败");
            let code = response["errorCode"].as_str().unwrap_or("");
            return Err(Failure {
                code: "UPSTREAM_ERROR",
                message: crate::error::mapped_error(code, raw),
                vendor_code: (!code.is_empty()).then(|| String::from(code)),
            });
        }
    }
    Ok(json!({
        "kind": "accepted",
        "vendorTaskId": id,
        "appliedParams": null,
        "resumeToken": {"taskId": id, "modelId": crate::parameters::MODEL, "operationId": operation.id()},
        "usage": usage(&response)
    }))
}

fn task_id(payload: &Value) -> Result<&str> {
    let id = payload["vendorTaskId"]
        .as_str()
        .or_else(|| payload["resumeToken"]["taskId"].as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or(Failure::invalid("原任务编号无效"))?;
    if payload.get("resumeToken").is_some()
        && payload["resumeToken"]["taskId"] != id
        && payload.get("vendorTaskId").is_some()
        && payload["vendorTaskId"] != id
    {
        return Err(Failure::invalid("原任务编号和恢复凭证不一致"));
    }
    if payload.get("resumeToken").is_some()
        && payload.get("vendorTaskId").is_some()
        && payload["resumeToken"]["taskId"] != payload["vendorTaskId"]
    {
        return Err(Failure::invalid("原任务编号和恢复凭证不一致"));
    }
    Ok(id)
}

// Preserve decimal precision. RunningHub returns both JSON numbers and strings.
fn amount(value: &Value) -> Option<String> {
    let raw = match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let raw = raw.strip_prefix('+').unwrap_or(&raw);
    let (mantissa, exponent) = match raw.split_once(['e', 'E']) {
        Some((digits, power)) => (digits, power.parse::<i32>().ok()?),
        None => (raw, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() && fraction.is_empty() { return None; }
    let digits = format!("{whole}{fraction}");
    if !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
    // Bound exponent expansion independently of the provider's response-size limit.
    if exponent.unsigned_abs() > 1024 { return None; }
    let point = i64::try_from(whole.len()).ok()? + i64::from(exponent);
    let (integer, decimal) = if point <= 0 {
        (String::from("0"), format!("{}{digits}", "0".repeat((-point) as usize)))
    } else if point as usize >= digits.len() {
        (format!("{digits}{}", "0".repeat(point as usize - digits.len())), String::new())
    } else {
        (digits[..point as usize].to_string(), digits[point as usize..].to_string())
    };
    let integer = integer.trim_start_matches('0');
    let integer = if integer.is_empty() { "0" } else { integer };
    Some(if decimal.is_empty() { integer.to_string() } else { format!("{integer}.{decimal}") })
}

fn usage(value: &Value) -> Value {
    let info = &value["usage"];
    // The task list may repeat the summary and may contain separately billed child tasks.
    let detail = value["taskId"].as_str().and_then(|id| {
        value["taskUsageList"].as_array()?.iter().find(|row| {
            let task = &row["taskId"];
            task.as_str() == Some(id) || task.as_u64().is_some_and(|n| n.to_string() == id)
        })
    });
    let mut measurements = Vec::new();
    for (field, metric, unit) in [
        ("taskCostTime", "task_cost_time", "seconds"),
        ("consumeMoney", "consume_money", "currency"),
        ("consumeCoins", "consume_coins", "coins"),
        ("thirdPartyConsumeMoney", "third_party_consume_money", "currency"),
        ("chargedPoint", "charged_point", "points"),
    ] {
        if let Some(amount) = amount(&info[field]).or_else(|| amount(&detail?["usage"][field])) {
            let unit = if unit == "seconds" { unit.to_string() } else { format!("{}/{unit}", crate::parameters::PLUGIN) };
            measurements.push(json!({
                "metric": format!("local.thirdparty.runninghub-magi-2/{metric}"),
                "unit": unit,
                "amount": amount,
                "source": "reported"
            }));
        }
    }
    if measurements.is_empty() {
        Value::Null
    } else {
        json!({"measurements": measurements})
    }
}

fn video_result_url(value: &Value) -> Result<&str> {
    let results = value["results"]
        .as_array()
        .ok_or(Failure::new("UPSTREAM_ERROR", "任务成功但缺少成片列表"))?;
    for item in results {
        let url = item["url"].as_str().map(str::trim).filter(|u| !u.is_empty());
        let kind = item["outputType"].as_str().unwrap_or("").to_ascii_lowercase();
        if let Some(url) = url {
            if kind.is_empty() || kind.contains("mp4") || kind.contains("mov") || kind.contains("video") {
                return Ok(url);
            }
        }
    }
    results
        .iter()
        .find_map(|item| item["url"].as_str().map(str::trim).filter(|u| !u.is_empty()))
        .ok_or(Failure::new("UPSTREAM_ERROR", "任务成功但缺少成片地址"))
}

pub(crate) fn query(host: &mut dyn Host, budget: u64, payload: &Value) -> Result<Value> {
    let id = task_id(payload)?;
    let (_, credential) = configuration(payload)?;
    let response = unwrap_response(&http(
        host,
        budget,
        credential,
        "POST",
        QUERY.into(),
        json_body(&json!({"taskId": id}))?,
        false,
    )?)?;
    if response.get("taskId").is_some_and(|actual| actual != id) {
        return Err(Failure::new("UPSTREAM_ERROR", "RunningHub 任务回执身份不一致"));
    }
    let raw = response["status"].as_str().unwrap_or("");
    let state = match raw {
        "CREATE" | "QUEUED" => "queued",
        "RUNNING" => "running",
        "SUCCESS" => "succeeded",
        "FAILED" => "failed",
        _ => return Err(Failure::new("UPSTREAM_ERROR", "无法识别 RunningHub 任务状态")),
    };
    let mut outputs = Vec::new();
    if state == "succeeded" {
        let url = video_result_url(&response)?;
        outputs.push(download(host, budget, url, "video")?);
    }
    let terminal_failure = if state == "failed" {
        let raw_message = response["errorMessage"]
            .as_str()
            .unwrap_or("RunningHub 任务失败");
        let code = response["errorCode"].as_str().unwrap_or("");
        json!({
            "category": "vendorTaskFailed",
            "message": crate::error::mapped_error(code, raw_message),
            "vendorCode": code,
            "details": {"taskId": id, "remoteStatus": raw, "failedReason": response.get("failedReason").cloned().unwrap_or(Value::Null)}
        })
    } else {
        Value::Null
    };
    Ok(json!({
        "status": state,
        "outputs": outputs,
        "data": {"taskId": id, "remoteStatus": raw},
        "usage": usage(&response),
        "progress": if matches!(state, "queued" | "running") {
            json!({"fraction": null, "message": raw})
        } else {
            Value::Null
        },
        "terminalFailure": terminal_failure,
        "resumeToken": payload["resumeToken"]
    }))
}

#[allow(dead_code)]
pub(crate) fn known_operation(payload: &Value) -> Option<&'static Operation> {
    crate::parameters::operation(payload).or_else(|| {
        OPERATIONS.iter().find(|op| {
            payload["resumeToken"]["operationId"] == op.id()
                || payload["operationId"] == op.id()
        })
    })
}
