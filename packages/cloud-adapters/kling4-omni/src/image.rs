use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use bgx_adapter_v2_sdk::{submission_rejection, Host, Invocation};
use serde_json::{json, Value};

use crate::{
    api_failure,
    authentication::is_allowed_download_url,
    authorization, checkpoint,
    contracts::{digest, parse_named_lines, valid_vendor_id},
    failure, http, invalid, malformed,
    media::{media_id_from_value, stream_kling4_contents_body},
    parse_decimal, port, reject_before_submit,
    video::encode_query_id,
    write_checkpoint, Result, PLUGIN,
};

mod modes;
mod references;

pub(crate) use modes::capabilities;
use modes::{selected_mode, ImageMode};

fn material(
    selection: &Value,
    input: &Value,
) -> core::result::Result<Value, (&'static str, &'static str)> {
    let mode = selected_mode(selection, true).ok_or(("", "可灵图像操作身份已改变"))?;
    match mode {
        ImageMode::Kling4Text | ImageMode::Kling4Reference => kling4_image_material(mode, input),
        ImageMode::Kling4Long => kling4_long_material(input),
        ImageMode::ClassicText
        | ImageMode::ClassicReference
        | ImageMode::OmniText
        | ImageMode::OmniReference => classic_image_material(mode, selection, input),
    }
}

// Integer arithmetic avoids rounding at the mixed-language boundary, including on wasm32.
fn fits_prompt(prompt: &str, ascii_limit: u64, other_limit: u64) -> bool {
    let ascii = prompt.chars().filter(|c| c.is_ascii()).count() as u64;
    let other = prompt.chars().count() as u64 - ascii;
    ascii * other_limit + other * ascii_limit <= ascii_limit * other_limit
}

fn kling4_image_material(
    mode: ImageMode,
    input: &Value,
) -> core::result::Result<Value, (&'static str, &'static str)> {
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .ok_or(("/prompt", "请输入可灵 4.0 提示词"))?;
    let size = input["size"].as_str().unwrap_or("2k");
    if !matches!(size, "2k" | "4k" | "8k") {
        return Err(("/size", "可灵 4.0 图像清晰度须为 2k、4k 或 8k"));
    }
    let ratio = input["aspectRatio"].as_str().unwrap_or("auto");
    if !matches!(
        ratio,
        "auto" | "1:1" | "16:9" | "9:16" | "4:3" | "3:4" | "3:2" | "2:3" | "21:9"
    ) {
        return Err(("/aspectRatio", "可灵 4.0 图像不支持该画幅"));
    }
    let result_type = input["resultType"].as_str().unwrap_or("single");
    if !matches!(result_type, "single" | "series") {
        return Err(("/resultType", "生成形态须为 single 或 series"));
    }
    let count = input["imageCount"].as_i64().unwrap_or(1);
    let mut settings = json!({
        "result_type": result_type,
        "resolution": size,
        "aspect_ratio": ratio
    });
    if result_type == "single" {
        if !(1..=9).contains(&count) {
            return Err(("/imageCount", "单图模式张数须在 1–9 之间"));
        }
        settings["n"] = json!(count);
    } else if count == -1 {
        settings["series_amount"] = json!("auto");
    } else if (2..=10).contains(&count) {
        settings["series_amount"] = json!(count);
    } else {
        return Err(("/imageCount", "组图模式张数须在 2–10 之间，或填 -1（自动）"));
    }

    let (min_ref, max_ref) = mode.reference_bounds();
    let refs = input["referenceImages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !(min_ref..=max_ref).contains(&refs.len()) {
        return Err(("/referenceImages", "参考图数量不符合所选可灵 4.0 操作"));
    }
    let mut seen_ids = BTreeSet::new();
    let mut images = Vec::with_capacity(refs.len());
    for item in refs {
        let media_id =
            media_id_from_value(item).ok_or(("/referenceImages", "参考图素材引用无效"))?;
        let alias = format!("image_{}", images.len() + 1);
        seen_ids.insert(alias.clone());
        images.push(json!({"type": "refer_image", "id": alias, "mediaId": media_id}));
    }

    let mut static_items = Vec::new();
    if mode == ImageMode::Kling4Reference {
        let elements = parse_named_lines(
            input["elementIds"].as_str(),
            "/elementIds",
            "element",
            1,
            10,
            valid_vendor_id,
            "可灵主体 ID 格式无效",
            &mut seen_ids,
        )?;
        if images.len() + elements.len() > 10 {
            return Err(("/elementIds", "可灵 4.0 参考图与已有主体合计最多 10 个"));
        }
        for (alias, element_id) in elements {
            static_items.push(json!({"type": "element", "id": alias, "element_id": element_id}));
        }
    }

    let (latin, other) = if images.len() + static_items.len() <= 7 {
        (50000, 21000)
    } else {
        (10000, 4200)
    };
    if !fits_prompt(prompt, latin, other) {
        return Err(("/prompt", "提示词超出当前参考图和主体数量允许的长度，请缩短提示词或减少参考素材"));
    }
    let watermark = input["watermarkEnabled"].as_bool().unwrap_or(false);
    Ok(json!({
        "kling4": true,
        "endpoint": mode.path(),
        "prompt": prompt,
        "images": images,
        "staticItems": static_items,
        "settings": settings,
        "watermarkEnabled": watermark
    }))
}

fn kling4_long_material(input: &Value) -> core::result::Result<Value, (&'static str, &'static str)> {
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty() && fits_prompt(p, 166000, 71000))
        .ok_or(("/prompt", "请输入有效的长图提示词（纯中文最多 71000 字，纯英文最多 166000 字）"))?;
    let skill = input["skill"].as_str().unwrap_or("ecommerce");
    if !matches!(skill, "ecommerce" | "webpage") {
        return Err(("/skill", "长图场景须为 ecommerce 或 webpage"));
    }
    let size = input["size"].as_str().unwrap_or("1k");
    if !matches!(size, "1k" | "2k") {
        return Err(("/size", "可灵 4.0 长图清晰度须为 1k 或 2k"));
    }
    let refs = input["referenceImages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if refs.len() > 3 || (skill == "ecommerce" && refs.is_empty()) {
        return Err((
            "/referenceImages",
            "电商详情长图须提供 1–3 张参考图，网页长图支持 0–3 张参考图",
        ));
    }
    let mut images = Vec::with_capacity(refs.len());
    for item in refs {
        let media_id =
            media_id_from_value(item).ok_or(("/referenceImages", "参考图素材引用无效"))?;
        let alias = format!("image_{}", images.len() + 1);
        images.push(json!({"type": "refer_image", "id": alias, "mediaId": media_id}));
    }
    let watermark = input["watermarkEnabled"].as_bool().unwrap_or(false);
    let mut settings = json!({"skill":skill,"resolution":size});
    if skill == "ecommerce" {
        let length = input["length"].as_str().unwrap_or("medium");
        if !matches!(length, "short" | "medium" | "long") {
            return Err(("/length", "请选择有效的电商详情页长度"));
        }
        settings["length"] = json!(length);
    }
    Ok(json!({
        "kling4": true,
        "endpoint": ImageMode::Kling4Long.path(),
        "prompt": prompt,
        "images": images,
        "staticItems": [],
        "settings": settings,
        "watermarkEnabled": watermark
    }))
}

fn classic_image_material(
    mode: ImageMode,
    selection: &Value,
    input: &Value,
) -> core::result::Result<Value, (&'static str, &'static str)> {
    let prompt = input["prompt"]
        .as_str()
        .filter(|p| !p.trim().is_empty() && p.chars().count() <= 2500)
        .ok_or(("/prompt", "请输入 1–2500 个字符的可灵提示词"))?;
    let prompt = if mode.is_omni_v3() {
        prompt.trim()
    } else {
        prompt
    };
    let count = input["referenceImages"].as_array().map_or(0, Vec::len);
    let limit = mode.reference_limit();
    if (limit == 0 && count != 0) || (limit > 0 && !(1..=limit).contains(&count)) {
        return Err(("/referenceImages", "参考图数量不符合所选可灵操作"));
    }
    let mut body = json!({"model_name":selection["modelId"],"prompt":prompt,"n":1});
    if let Some(negative) = input["negativePrompt"].as_str() {
        if mode != ImageMode::ClassicText {
            return Err(("/negativePrompt", "所选操作通过提示词表达具体要求"));
        }
        if negative.chars().count() > 2500 {
            return Err(("/negativePrompt", "可灵反向提示词最多 2500 字符"));
        }
        if !negative.trim().is_empty() {
            body["negative_prompt"] = json!(negative.trim());
        }
    }
    if let Some(size) = input["size"].as_str() {
        if !matches!(size, "1k" | "2k") {
            return Err(("/size", "可灵图像清晰度须为 1K 或 2K"));
        }
        body["resolution"] = json!(size);
    }
    if let Some(ratio) = input["aspectRatio"].as_str() {
        if !(mode.is_omni_v3() && ratio == "auto")
            && !matches!(
                ratio,
                "16:9" | "9:16" | "1:1" | "4:3" | "3:4" | "3:2" | "2:3" | "21:9"
            )
        {
            return Err(("/aspectRatio", "可灵图像不支持该画幅"));
        }
        body["aspect_ratio"] = json!(ratio);
    }
    Ok(body)
}

pub(crate) fn preflight(payload: &Value) -> Value {
    let value = if payload["environment"]["ready"] != true {
        Err(("", "可灵图像账号尚未就绪"))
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
                "code": format!("{PLUGIN}/invalid_image_input"),
                "fieldPointer": field,
                "message": message
            }]
        }),
    }
}

fn original_handle(host: &mut dyn Host, bytes: &[u8]) -> Result<String> {
    let result = port(
        host,
        "host-media.create",
        json!({"kind":"file","mimeHint":"application/json"}),
    )?;
    let handle = result.as_str().ok_or_else(malformed)?;
    for block in bytes.chunks(16 * 1024) {
        host.write_media(handle, block).map_err(|error| {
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
        })?;
    }
    port(host, "host-media.finish", json!({"handle":handle}))?;
    Ok(handle.to_string())
}

fn output(host: &mut dyn Host, handle: &str, kind: &str, role: &str) -> Result<Value> {
    let info = port(host, "host-media.info", json!({"handle":handle}))?;
    if info["kind"] != kind
        || info["byteLength"]
            .as_str()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0)
            == 0
    {
        return Err(malformed());
    }
    Ok(json!({"kind":"media","role":role,"media":{
        "id":info["id"],"kind":info["kind"],"mime":info["mime"],"handle":handle,
        "fileName":info["fileName"],"byteLength":info["byteLength"]
    }}))
}

fn result_urls_classic(value: &Value) -> Vec<&str> {
    let rows = [
        value.get("data"),
        value.pointer("/data/images"),
        value.pointer("/data/task_result/images"),
        value.pointer("/data/task_result/image_list"),
        value.pointer("/result/images"),
        value.get("images"),
    ];
    let mut urls = Vec::new();
    for rows in rows.into_iter().flatten().filter_map(Value::as_array) {
        for item in rows {
            let url = item["url"]
                .as_str()
                .or_else(|| item["image_url"].as_str())
                .or_else(|| item["image"].as_str())
                .or_else(|| item.as_str());
            if let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
    }
    urls
}

fn result_urls_kling4(row: &Value) -> Vec<&str> {
    let mut urls = Vec::new();
    if let Some(outputs) = row["outputs"].as_array() {
        for item in outputs {
            if item.get("type").is_some_and(|t| t != "image") {
                continue;
            }
            let url = item["url"]
                .as_str()
                .or_else(|| item["image"]["url"].as_str())
                .or_else(|| item["image_url"].as_str());
            if let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
    }
    urls
}

fn download_images(
    host: &mut dyn Host,
    request: &Invocation,
    urls: Vec<&str>,
    original: &[u8],
) -> Result<(Vec<Value>, usize)> {
    if urls.is_empty() {
        return Err(malformed());
    }
    let count = urls.len();
    let mut outputs = Vec::with_capacity(count + 1);
    for url in urls {
        if !is_allowed_download_url(url) {
            return Err(failure(
                "PERMISSION_DENIED",
                "云端图像已完成，原图地址超出已核定的可灵下载域名",
            ));
        }
        let response = http(
            host,
            request,
            "GET",
            url.into(),
            json!({"kind":"none"}),
            None,
        )?;
        let handle = response["payload"]["handle"]
            .as_str()
            .filter(|_| response["status"] == 200)
            .ok_or_else(|| failure("UPSTREAM_ERROR", "可灵原图下载失败"))?;
        outputs.push(output(host, handle, "image", "images")?);
    }
    let receipt = original_handle(host, original)?;
    outputs.push(output(host, &receipt, "file", "provider-response")?);
    Ok((outputs, count))
}

fn usage_classic(value: &Value) -> Value {
    let amount = parse_decimal(&value["data"]["final_unit_deduction"]);
    amount.map_or(Value::Null, |amount| {
        json!({"measurements":[{"metric":"credits","unit":"credits","amount":amount,"source":"reported"}]})
    })
}

fn usage_kling4(row: &Value) -> Value {
    let mut measurements = Vec::new();
    if let Some(billing) = row["billing"].as_array() {
        for item in billing {
            if let Some(amount) = parse_decimal(&item["amount"]) {
                let unit = item["currency"]
                    .as_str()
                    .or_else(|| item["package_type"].as_str())
                    .unwrap_or("unit");
                measurements.push(json!({
                    "metric": format!("{PLUGIN}/billing"),
                    "unit": unit,
                    "amount": amount,
                    "source": "reported"
                }));
            }
        }
    }
    if measurements.is_empty() {
        Value::Null
    } else {
        json!({"measurements": measurements})
    }
}

fn reply(response: &Value) -> Result<(u64, Vec<u8>, Value)> {
    let status = response["status"].as_u64().ok_or_else(malformed)?;
    let bytes: Vec<u8> =
        serde_json::from_value(response["payload"]["bytes"].clone()).map_err(|_| malformed())?;
    let value = serde_json::from_slice(&bytes).map_err(|_| malformed())?;
    Ok((status, bytes, value))
}

fn business_code(value: &Value) -> Option<i64> {
    if let Some(code) = value.get("code") {
        if code == "success" || code == "0" {
            return Some(0);
        }
        return code
            .as_i64()
            .or_else(|| code.as_str().and_then(|code| code.parse().ok()));
    }
    None
}

fn task_id_classic(value: &Value) -> Option<&str> {
    value
        .pointer("/data/task_id")
        .or_else(|| value.get("task_id"))
        .and_then(Value::as_str)
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

fn unknown() -> crate::Failure {
    failure("ACCEPTANCE_UNKNOWN", "可灵图像提交受理状态未确认")
}

pub(crate) fn submit(host: &mut dyn Host, request: &Invocation, payload: &Value) -> Result<Value> {
    let mode = selected_mode(payload, true).ok_or_else(|| invalid("可灵图像操作身份已改变"))?;
    let mat = material(payload, &payload["input"]).map_err(|(_, message)| invalid(message))?;
    if payload["preparation"]["material"] != mat {
        return Err(invalid("可灵图像请求与冻结预检不一致"));
    }
    let auth = match authorization(host, payload) {
        Ok(auth) => auth,
        Err(error) => {
            reject_before_submit(host, request, &error)?;
            return Err(error);
        }
    };
    if mode.is_kling4() {
        submit_kling4(host, request, payload, mode, &mat, auth)
    } else {
        submit_classic(host, request, payload, mode, &mat, auth)
    }
}

fn submit_kling4(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
    mode: ImageMode,
    mat: &Value,
    auth: crate::authentication::AuthContext<'_>,
) -> Result<Value> {
    let external_id = digest(request.r#request_id.as_bytes());
    let options = json!({
        "external_task_id": &external_id[..32],
        "watermark_info": {"enabled": mat["watermarkEnabled"].as_bool().unwrap_or(false)}
    });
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
        host,
        payload,
        prompt_text,
        &image_tuples,
        static_items,
        &mat["settings"],
        &options,
    )?;
    let response = http(
        host,
        request,
        "POST",
        format!("{}{}", auth.base_url, mode.path()),
        body.clone(),
        Some(auth.authorization),
    );
    if let Some(handle) = body["handle"].as_str() {
        let _ = port(host, "host-media.release", json!({"handle":handle}));
    }
    let response = response.map_err(|_| unknown())?;
    let (status, _bytes, value) = reply(&response).map_err(|_| unknown())?;
    let code = business_code(&value).ok_or_else(unknown)?;
    if code != 0 || !(200..300).contains(&status) {
        let explicitly_rejected = matches!(
            (status, code),
            (401, 1000..=1004)
                | (403, 1103)
                | (429, 1100..=1102 | 1302..=1304)
                | (400, 1200..=1201 | 1300..=1301)
                | (404, 1202..=1203)
        );
        if explicitly_rejected && value["data"]["id"].is_null() {
            let error = api_failure(status, Some(code));
            let old = checkpoint(host, request).map_err(|_| unknown())?;
            let next = submission_rejection::checkpoint_candidate(
                &old,
                "service_rejected",
                error.message,
                &json!({"httpStatus":status,"vendorCode":code}),
            )
            .map_err(|_| unknown())?;
            write_checkpoint(host, request, &old, &next).map_err(|_| unknown())?;
            return Err(error);
        }
        return Err(unknown());
    }
    let id = value["data"]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unknown)?;
    let resume_token = mode.resume_token(&payload["modelId"], id);
    let result = json!({
        "kind": "accepted",
        "vendorTaskId": id,
        "appliedParams": null,
        "resumeToken": resume_token,
        "usage": null
    });
    let old = checkpoint(host, request).map_err(|_| unknown())?;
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
    write_checkpoint(host, request, &old, &next).map_err(|_| unknown())?;
    Ok(result)
}

fn submit_classic(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
    mode: ImageMode,
    mat: &Value,
    auth: crate::authentication::AuthContext<'_>,
) -> Result<Value> {
    let body = references::request_body(host, mode, payload, mat)?;
    let response = http(
        host,
        request,
        "POST",
        format!("{}{}", auth.base_url, mode.path()),
        body.clone(),
        Some(auth.authorization),
    );
    if let Some(handle) = body["handle"].as_str() {
        let _ = port(host, "host-media.release", json!({"handle":handle}));
    }
    let response = response.map_err(|_| unknown())?;
    let (status, bytes, value) = reply(&response).map_err(|_| unknown())?;
    let code = business_code(&value);
    if !(200..300).contains(&status) || code.is_some_and(|code| code != 0) {
        return Err(if status >= 500 || task_id_classic(&value).is_some() {
            unknown()
        } else {
            api_failure(status, code)
        });
    }
    if let Some(id) = task_id_classic(&value) {
        return Ok(json!({
            "kind": "accepted",
            "vendorTaskId": id,
            "appliedParams": null,
            "resumeToken": mode.resume_token(&payload["modelId"], id),
            "usage": usage_classic(&value)
        }));
    }
    let urls = result_urls_classic(&value);
    if urls.is_empty() {
        return Err(unknown());
    }
    let (outputs, count) = download_images(host, request, urls, &bytes)?;
    Ok(json!({
        "kind": "completed",
        "vendorTaskId": null,
        "appliedParams": null,
        "outputs": outputs,
        "data": {"remoteTaskId": null, "imageCount": count},
        "usage": usage_classic(&value)
    }))
}

pub(crate) fn query(host: &mut dyn Host, request: &Invocation, payload: &Value) -> Result<Value> {
    let id = payload["vendorTaskId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid("可灵原图任务号缺失"))?;
    let mode = selected_mode(payload, false).ok_or_else(|| invalid("可灵图像续查身份不匹配"))?;
    if payload["resumeToken"] != mode.resume_token(&payload["modelId"], id) {
        return Err(invalid("可灵图像续查身份不匹配"));
    }
    let auth = authorization(host, payload)?;
    if mode.is_kling4() {
        query_kling4(host, request, payload, id, auth)
    } else {
        query_classic(host, request, payload, mode, id, auth)
    }
}

fn query_kling4(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
    id: &str,
    auth: crate::authentication::AuthContext<'_>,
) -> Result<Value> {
    let encoded = encode_query_id(id);
    let response = http(
        host,
        request,
        "GET",
        format!("{}/tasks?task_ids={encoded}", auth.base_url),
        json!({"kind":"none"}),
        Some(auth.authorization),
    )?;
    let (status, bytes, value) = reply(&response)?;
    let code = business_code(&value);
    if !(200..300).contains(&status) || code.is_some_and(|code| code != 0) {
        return Err(api_failure(status, code));
    }
    let rows = value["data"]
        .as_array()
        .filter(|a| a.len() == 1)
        .ok_or_else(malformed)?;
    let row = &rows[0];
    if row["id"] != id {
        return Err(malformed());
    }
    let mut result = json!({
        "status": null,
        "outputs": [],
        "data": null,
        "usage": usage_kling4(row),
        "progress": null,
        "terminalFailure": null,
        "resumeToken": payload["resumeToken"]
    });
    match row["status"].as_str() {
        Some("submitted") => result["status"] = json!("queued"),
        Some("processing") => result["status"] = json!("running"),
        Some("succeeded") => {
            let urls = result_urls_kling4(row);
            let (outputs, count) =
                download_images(host, request, urls, &bytes).map_err(|mut error| {
                    error.retryable = true;
                    error
                })?;
            result["status"] = json!("succeeded");
            result["outputs"] = json!(outputs);
            result["data"] = json!({"remoteTaskId": id, "imageCount": count});
        }
        Some("failed") => {
            result["status"] = json!("failed");
            result["terminalFailure"] = json!({
                "category": "vendorTaskFailed",
                "message": "可灵 4.0 图像任务失败，请核对原任务记录",
                "vendorCode": null,
                "details": {"taskId": id}
            });
        }
        _ => return Err(malformed()),
    }
    Ok(result)
}

fn query_classic(
    host: &mut dyn Host,
    request: &Invocation,
    payload: &Value,
    mode: ImageMode,
    id: &str,
    auth: crate::authentication::AuthContext<'_>,
) -> Result<Value> {
    if task_id_classic(&json!({"task_id": id})) != Some(id) {
        return Err(invalid("可灵图像续查身份不匹配"));
    }
    let response = http(
        host,
        request,
        "GET",
        format!("{}{}/{id}", auth.base_url, mode.path()),
        json!({"kind":"none"}),
        Some(auth.authorization),
    )?;
    let (status, bytes, value) = reply(&response)?;
    let code = business_code(&value);
    if !(200..300).contains(&status) || code.is_some_and(|code| code != 0) {
        return Err(api_failure(status, code));
    }
    if task_id_classic(&value) != Some(id) {
        return Err(malformed());
    }
    let status = value
        .pointer("/data/task_status")
        .or_else(|| value.get("task_status"))
        .or_else(|| value.pointer("/data/status"))
        .and_then(Value::as_str);
    let mut result = json!({
        "status": null,
        "outputs": [],
        "data": null,
        "usage": usage_classic(&value),
        "progress": null,
        "terminalFailure": null,
        "resumeToken": payload["resumeToken"]
    });
    match status {
        Some("submitted") => result["status"] = json!("queued"),
        Some("processing") => result["status"] = json!("running"),
        Some("succeed") => {
            let urls = result_urls_classic(&value);
            let (outputs, count) =
                download_images(host, request, urls, &bytes).map_err(|mut error| {
                    error.retryable = true;
                    error
                })?;
            result["status"] = json!("succeeded");
            result["outputs"] = json!(outputs);
            result["data"] = json!({"remoteTaskId": id, "imageCount": count});
        }
        Some("failed") => {
            result["status"] = json!("failed");
            result["terminalFailure"] = json!({
                "category": "vendorTaskFailed",
                "message": "可灵图像任务失败，请核对原任务记录",
                "vendorCode": null,
                "details": {"taskId": id}
            });
        }
        _ => return Err(malformed()),
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
