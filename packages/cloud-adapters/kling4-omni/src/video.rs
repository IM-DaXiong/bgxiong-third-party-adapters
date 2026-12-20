use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use bgx_adapter_v2_sdk::{submission_rejection, Host, Invocation};
use serde_json::{json, Value};

use crate::{
    api_failure, authorization, checkpoint,
    contracts::{digest, parse_named_lines, valid_https_url, valid_vendor_id, validate_kling4_prompt},
    failure, http, invalid, malformed,
    media::{download_video, media_id_from_value, stream_kling4_contents_body},
    parse_decimal, port, reject_before_submit, response_json, write_checkpoint, Result, PLUGIN,
};

mod modes;
pub(crate) mod voices;
mod preview;
mod repaint;

pub(crate) use modes::capabilities;
use modes::{output_specs, resume_token, selected_mode, VideoMode, ASPECT_RATIOS, FLASH};

const MAX_TOTAL_IMAGES: usize = 10;
const MAX_TOTAL_VIDEOS: usize = 5;
const MAX_ELEMENTS: usize = 7;
const MAX_VOICES: usize = 3;
const MAX_TOTAL_ASSETS: usize = 15;

pub(crate) fn material(
    selection: &Value,
    input: &Value,
) -> core::result::Result<Value, (&'static str, &'static str)> {
    let (mode, path) =
        selected_mode(selection, true).ok_or(("/inputMode", "可灵视频操作身份已改变"))?;
    if selection["capabilityKey"] == "video.edit" {
        return repaint::material(input);
    }
    if input["inputMode"] != mode.input_mode() {
        return Err(("/inputMode", "所选可灵视频操作与生成方式不一致"));
    }
    if selection["modelId"] == preview::MODEL { return preview::material(path,mode,input); }
    let prompt = input["prompt"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or(("/prompt", "请输入可灵视频提示词"))?;
    if !validate_kling4_prompt(prompt) {
        return Err(("/prompt", "提示词超出可灵 4.0 长度限制"));
    }

    let flash = selection["modelId"] == FLASH;
    let (max_seconds, resolutions, default_resolution) = output_specs(flash);
    let duration = input["durationSeconds"].as_i64().unwrap_or(5);
    if duration != -1 && !(3..=max_seconds).contains(&duration) {
        return Err(("/durationSeconds", "视频时长超出所选可灵型号支持的范围"));
    }
    let resolution = input["resolution"].as_str().unwrap_or(default_resolution);
    if !resolutions.contains(&resolution) {
        return Err(("/resolution", "分辨率超出所选可灵型号支持的范围"));
    }
    let dynamic_range = input["dynamicRange"].as_str().unwrap_or("sdr");
    if !matches!(dynamic_range, "sdr" | "hdr") {
        return Err(("/dynamicRange", "动态范围须为 sdr 或 hdr"));
    }
    if dynamic_range == "hdr" && resolution == "720p" {
        return Err(("/dynamicRange", "可灵 4.0 HDR 仅支持 1080p 或 4k 清晰度"));
    }
    let aspect_ratio = input["aspectRatio"].as_str().unwrap_or("adaptive");
    if !ASPECT_RATIOS.contains(&aspect_ratio) {
        return Err(("/aspectRatio", "可灵 4.0 画幅超出官方声明范围"));
    }
    if flash && ["lastFrame", "voiceIds"].into_iter().any(|field| input.get(field).is_some()) {
        return Err(("/inputMode", "可灵 4.0 Flash 不接收尾帧或音色引用"));
    }
    let watermark = input["watermarkEnabled"].as_bool().unwrap_or(false);

    let mut seen_ids = BTreeSet::new();
    let mut images = Vec::new();
    for slot in mode.image_slots(flash) {
        let items = input
            .pointer(slot.pointer)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if !(slot.min..=slot.max).contains(&items.len()) {
            return Err((slot.pointer, "图片数量不符合所选可灵操作要求"));
        }
        for item in items {
            let media_id =
                media_id_from_value(item).ok_or((slot.pointer, "图片素材引用无效"))?;
            let alias = format!("image_{}", images.len() + 1);
            seen_ids.insert(alias.clone());
            images.push(json!({
                "type": slot.content_type,
                "id": alias,
                "mediaId": media_id
            }));
        }
    }
    if images.len() > MAX_TOTAL_IMAGES {
        return Err(("/referenceImages", "可灵 4.0 单次任务最多支持 10 张图片"));
    }

    let mut static_items = Vec::new();
    let mut video_count = 0usize;

    if mode.requires_base_video() {
        let raw = input["baseVideoSource"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or(("/baseVideoSource", "视频编辑模式须提供源视频 HTTPS 地址"))?;
        let base_videos = parse_named_lines(
            Some(raw),
            "/baseVideoSource",
            "video",
            1,
            1,
            valid_https_url,
            "源视频须为有效的 HTTPS 公网地址",
            &mut seen_ids,
        )?;
        let (alias, url) = base_videos
            .into_iter()
            .next()
            .ok_or(("/baseVideoSource", "视频编辑模式须提供一条源视频地址"))?;
        static_items.push(json!({"type": "base_video", "id": alias, "url": url}));
        video_count += 1;
    }

    let mut audio_mode = "native";
    if mode.supports_multimodal_extras() {
        let remaining_videos = MAX_TOTAL_VIDEOS.saturating_sub(video_count);
        let feature_videos = parse_named_lines(
            input["featureVideoSources"].as_str(),
            "/featureVideoSources",
            "video",
            video_count + 1,
            remaining_videos,
            valid_https_url,
            "特征参考视频须为有效的 HTTPS 公网地址",
            &mut seen_ids,
        )?;
        video_count += feature_videos.len();
        for (alias, url) in feature_videos {
            static_items.push(json!({"type": "feature_video", "id": alias, "url": url}));
        }

        let elements = parse_named_lines(
            input["elementIds"].as_str(),
            "/elementIds",
            "element",
            1,
            MAX_ELEMENTS,
            valid_vendor_id,
            "可灵主体 ID 格式无效",
            &mut seen_ids,
        )?;
        for (alias, element_id) in elements {
            static_items.push(json!({"type": "element", "id": alias, "element_id": element_id}));
        }

        let mut voices = parse_named_lines(
            input["voiceIds"].as_str(),
            "/voiceIds",
            "voice",
            1,
            MAX_VOICES,
            valid_vendor_id,
            "可灵音色 ID 格式无效",
            &mut seen_ids,
        )?;
        for (alias,id) in voices::selected(input)? {
            if flash || voices.len() >= MAX_VOICES || !seen_ids.insert(alias.clone()) {
                return Err(("/voiceIds","音色引用需使用不同别名且总数最多三个"));
            }
            voices.push((alias,id));
        }
        let voice_count = voices.len();
        for (alias, voice_id) in voices {
            static_items.push(json!({"type": "voice", "id": alias, "voice_id": voice_id}));
        }

        audio_mode = input["audioMode"].as_str().unwrap_or("native");
        if !matches!(audio_mode, "native" | "original") {
            return Err(("/audioMode", "可灵 4.0 音轨模式须为 native 或 original"));
        }
        if audio_mode == "original" && video_count == 0 {
            return Err(("/audioMode", "保留视频原声模式（original）必须提供源视频或特征视频"));
        }
        if audio_mode == "original" && voice_count > 0 {
            return Err(("/audioMode", "保留视频原声模式（original）与音色引用互斥"));
        }
    }

    let total_assets = images.len() + static_items.len();
    if total_assets > MAX_TOTAL_ASSETS {
        return Err(("/referenceImages", "可灵 4.0 单次任务所有参考素材合计最多 15 个"));
    }
    if mode == VideoMode::Omni && total_assets == 0 {
        return Err(("/referenceImages", "全能参考模式至少需要提供一项图片、视频、主体或音色素材"));
    }

    let mut settings = json!({
        "resolution": resolution,
        "aspect_ratio": aspect_ratio,
        "audio": audio_mode
    });
    if duration != -1 {
        settings["duration"] = json!(duration);
    }
    if dynamic_range == "hdr" {
        settings["dynamic_range"] = json!("hdr");
    }

    Ok(json!({
        "endpoint": path,
        "modelId": selection["modelId"],
        "prompt": prompt,
        "images": images,
        "staticItems": static_items,
        "settings": settings,
        "watermarkEnabled": watermark
    }))
}

pub(crate) fn preflight(payload: &Value) -> Value {
    let value = if payload["environment"]["ready"] != true {
        Err(("", "可灵视频账号尚未就绪"))
    } else {
        material(&payload["selection"], &payload["input"])
    };
    match value {
        Ok(material) => json!({
            "kind": "operation_input_preflight",
            "status": "ready",
            "requestDigest": payload["requestDigest"],
            "material": material
        }),
        Err((field, message)) => json!({
            "kind": "operation_input_preflight",
            "status": "rejected",
            "requestDigest": payload["requestDigest"],
            "diagnostics": [{
                "code": format!("{PLUGIN}/invalid_video_input"),
                "fieldPointer": field,
                "message": message
            }]
        }),
    }
}

pub(crate) fn submit(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value> {
    let prepare = (|| {
        let (_, path) =
            selected_mode(p, true).ok_or_else(|| invalid("可灵视频模型、操作或参数合同已改变"))?;
        let mut mat = material(p, &p["input"]).map_err(|(_, message)| invalid(message))?;
        if p.get("preparation").is_some_and(|prep| !prep.is_null())
            && p["preparation"]["material"] != mat
        {
            return Err(invalid("可灵视频请求与冻结预检不一致"));
        }
        if p["capabilityKey"] == "video.edit" {
            repaint::bind(h, p, &mut mat)?;
        }
        voices::verify(h,r,p)?;
        let auth = authorization(h, p)?;
        let external_id = digest(r.r#request_id.as_bytes());
        let options = json!({
            "external_task_id": &external_id[..32],
            "watermark_info": {"enabled": mat["watermarkEnabled"].as_bool().unwrap_or(false)}
        });
        if let Some(body) = preview::direct_body(path,&mat,&options) { return Ok((path,auth,body)); }
        let images_array = mat["images"].as_array().ok_or_else(malformed)?;
        let mut image_tuples = Vec::with_capacity(images_array.len());
        for item in images_array {
            let ct = item["type"].as_str().ok_or_else(malformed)?;
            let alias = item["id"].as_str().ok_or_else(malformed)?;
            let media_id = item["mediaId"].as_str().ok_or_else(malformed)?;
            image_tuples.push((ct, alias, media_id));
        }
        let static_items = mat["staticItems"].as_array().ok_or_else(malformed)?;
        let prompt_text = mat["prompt"].as_str().ok_or_else(malformed)?;
        let body = stream_kling4_contents_body(
            h,
            p,
            prompt_text,
            &image_tuples,
            static_items,
            &mat["settings"],
            &options,
        )?;
        Ok((path, auth, body))
    })();
    let (path, auth, body) = match prepare {
        Ok(prepared) => prepared,
        Err(error) => {
            reject_before_submit(h, r, &error)?;
            return Err(error);
        }
    };
    send(h,r,p,path,auth,body,None)
}

pub(crate) fn send(h: &mut dyn Host, r:&Invocation,p:&Value,path:&str,
    auth:crate::authentication::AuthContext<'_>, body:Value, speech_receipt:Option<Value>) -> Result<Value> {
    let id_field = if speech_receipt.is_some() { "task_id" } else { "id" };
    let response = http(
        h,
        r,
        "POST",
        format!("{}{}", auth.base_url, path),
        body.clone(),
        Some(auth.authorization),
    );
    if let Some(handle) = body["handle"].as_str() {
        let _ = port(h, "host-media.release", json!({"handle":handle}));
    }
    let unknown = || {
        failure(
            "ACCEPTANCE_UNKNOWN",
            "可灵受理状态不确定，请核对原任务，勿重复提交",
        )
    };
    let response = response.map_err(|_| unknown())?;
    let status = response["status"].as_u64().ok_or_else(unknown)?;
    let value = response_json(&response).map_err(|_| unknown())?;
    let code = value["code"].as_i64().ok_or_else(unknown)?;
    if code != 0 || !(200..300).contains(&status) {
        let explicitly_rejected = matches!(
            (status, code),
            (401, 1000..=1004)
                | (403, 1103)
                | (429, 1100..=1102 | 1302..=1304)
                | (400, 1200..=1201 | 1300..=1301)
                | (404, 1202..=1203)
        );
        if explicitly_rejected && value["data"][id_field].is_null() {
            let error = api_failure(status, Some(code));
            let old = checkpoint(h, r).map_err(|_| unknown())?;
            let next = submission_rejection::checkpoint_candidate(
                &old,
                "service_rejected",
                error.message,
                &json!({"httpStatus":status,"vendorCode":code}),
            )
            .map_err(|_| unknown())?;
            write_checkpoint(h, r, &old, &next).map_err(|_| unknown())?;
            return Err(error);
        }
        return Err(unknown());
    }
    let id = value["data"][id_field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unknown)?;
    let resume_token = match speech_receipt {
        Some(receipt) => json!({"taskId":id,"receipt":receipt}),
        None => resume_token(p,id),
    };
    let result = json!({
        "kind": "accepted",
        "vendorTaskId": id,
        "appliedParams": null,
        "resumeToken": resume_token,
        "usage": null
    });
    let old = checkpoint(h, r).map_err(|_| unknown())?;
    let rev = old["revision"]
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .and_then(|n| n.checked_add(1))
        .ok_or_else(unknown)?;
    let mut next = old.clone();
    next["revision"] = json!(rev.to_string());
    next["state"] = json!("accepted");
    next["vendorTaskId"] = json!(id);
    next["resumeToken"] = result["resumeToken"].clone();
    next["result"] = result.clone();
    write_checkpoint(h, r, &old, &next).map_err(|_| unknown())?;
    Ok(result)
}

pub(crate) fn encode_query_id(id: &str) -> String {
    id.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub(crate) fn query(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value> {
    selected_mode(p, false).ok_or_else(|| invalid("可灵视频查询操作身份不匹配"))?;
    let id = p["vendorTaskId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(malformed)?;
    if p["resumeToken"] != resume_token(p, id) {
        return Err(invalid("可灵视频续查任务身份不匹配"));
    }
    let encoded = encode_query_id(id);
    let auth = authorization(h, p)?;
    let response = http(
        h,
        r,
        "GET",
        format!("{}/tasks?task_ids={encoded}", auth.base_url),
        json!({"kind":"none"}),
        Some(auth.authorization),
    )?;
    let value = response_json(&response)?;
    let status = response["status"].as_u64().ok_or_else(malformed)?;
    let code = value["code"].as_i64().ok_or_else(malformed)?;
    if code != 0 || !(200..300).contains(&status) {
        return Err(api_failure(status, Some(code)));
    }
    let rows = value["data"]
        .as_array()
        .filter(|a| a.len() == 1)
        .ok_or_else(malformed)?;
    let row = &rows[0];
    if row["id"] != id {
        return Err(malformed());
    }
    let state = match row["status"].as_str() {
        Some("submitted") => "queued",
        Some("processing") => "running",
        Some("succeeded") => "succeeded",
        Some("failed") => "failed",
        _ => return Err(malformed()),
    };
    let mut outputs = Vec::new();
    let mut actual_duration = None;
    if state == "succeeded" {
        let (media_out, duration) = download_video(h, r, row).map_err(|mut error| {
            error.retryable = true;
            error
        })?;
        outputs.push(media_out);
        actual_duration = duration;
    }
    let measurements: Vec<_> = [
        ("input_duration", "input_duration"),
        ("output_duration", "output_duration"),
    ]
    .into_iter()
    .filter_map(|(key, metric)| {
        let amount = parse_decimal(&row["usage"][key])?;
        Some(json!({
            "metric": format!("{PLUGIN}/{metric}"),
            "unit": format!("{PLUGIN}/seconds"),
            "amount": amount,
            "source": "reported"
        }))
    })
    .collect();
    let mut data = json!({"remoteTaskId":id,"downloadedCount":outputs.len(),"actualDuration":actual_duration});
    if state == "succeeded" && p["modelId"] == preview::MODEL && !p["operationId"].as_str().is_some_and(|s| s.ends_with("/kling45-video-draft")) {
        preview::record_draft(row, &mut data);
    }
    Ok(json!({
        "status": state,
        "outputs": outputs,
        "data": data,
        "usage": if measurements.is_empty() { Value::Null } else { json!({"measurements": measurements}) },
        "progress": null,
        "terminalFailure": if state == "failed" {
            json!({
                "category": "vendorTaskFailed",
                "message": "可灵任务失败，请在可灵任务记录核对原因",
                "vendorCode": null,
                "details": {"taskId": id}
            })
        } else {
            Value::Null
        },
        "resumeToken": p["resumeToken"]
    }))
}
