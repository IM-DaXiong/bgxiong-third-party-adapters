use crate::{
    contracts::schema,
    media::{append_base64, write_media_bytes},
    *,
};
const OP: &str = "local.thirdparty.kling4-omni/driving-audio";
const PATH: &str = "/v1/videos/avatar/image2video";
const MODEL: &str = "kling-avatar";
fn input_schema() -> Value {
    schema("input", include_str!("../schemas/speech.input.json"))
}
pub(crate) fn contract() -> Value {
    let i = input_schema();
    let o = schema("output", include_str!("../schemas/speech.output.json"));
    let c = schema(
        "configuration",
        include_str!("../schemas/configuration.json"),
    );
    let r = schema("resume", include_str!("../schemas/speech.resume.json"));
    json!({"schemaVersion":2,"localId":"driving-audio","capabilityKey":"video.speech","transportSlot":"video",
 "modelIds":[MODEL],"configurationSchema":{"id":"configuration","digest":c["digest"]},
 "operations":[{"id":OP,"version":1,"label":"语音驱动视频",
 "inputSchema":{"id":"input","digest":i["digest"]},"outputSchema":{"id":"output","digest":o["digest"]},
 "resumeSchema":{"id":"resume","digest":r["digest"]},
 "mediaSlots":[{"role":"portrait","inputPointer":"/portrait","mediaKind":"image","minCount":1,"maxCount":1},
 {"role":"driving_audio","inputPointer":"/drivingAudio","mediaKind":"audio","minCount":1,"maxCount":1}],
 "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}],
 "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported","resumable":true,"remoteIdempotency":false},
 "uiSchema":{"controls":[
 {"fieldPointer":"/instruction","widget":"multiline","label":"动作要求","description":"","group":"输入"},
 {"fieldPointer":"/parameters/mode","widget":"select","label":"视频模式","description":"","group":"规格"}]}}],
 "schemas":[i,o,c,r]})
}

fn check(p: &Value, query: bool) -> Result<()> {
    if p["capabilityKey"] != "video.speech"
        || p["operationId"] != OP
        || p["operationVersion"] != 1
        || p["modelId"] != MODEL
        || (!query && p["inputSchemaDigest"] != input_schema()["digest"])
    {
        return Err(invalid("语音驱动视频操作身份不匹配"));
    }
    Ok(())
}
fn receipt(input: &Value) -> Result<Value> {
    let duration = input["audio"]["durationMs"]
        .as_u64()
        .filter(|t| (2000..=300000).contains(t))
        .ok_or_else(|| invalid("请选用 2–300 秒的录音"))?;
    if input["instruction"]
        .as_str()
        .is_none_or(|s| s.chars().count() > 2500)
        || !matches!(
            input["parameters"]["mode"].as_str().unwrap_or("std"),
            "std" | "pro"
        )
    {
        return Err(invalid("请检查视频模式和动作要求（最多 2500 字）"));
    }
    Ok(
        json!({"portraitMediaId":input["portrait"][0]["mediaId"],"drivingAudioMediaId":input["drivingAudio"][0]["mediaId"],
 "drivingAudioSha256":input["audio"]["sha256"],"drivingAudioDurationMs":duration,"audioPolicy":"preserve_driving_audio"}),
    )
}
pub(crate) fn preflight(p: &Value) -> Result<Value> {
    check(p, false)?;
    if p["environmentReady"] != true {
        return Ok(
            json!({"kind":"operation_preflight","status":"blocked","requestDigest":p["requestDigest"],
 "reasons":[{"code":"RESOURCE_UNAVAILABLE","message":"请先配置可灵账号"}]}),
        );
    }
    let receipt = receipt(&p["input"])?;
    let ms = &receipt["drivingAudioDurationMs"];
    Ok(
        json!({"kind":"operation_preflight","status":"ready","requestDigest":p["requestDigest"],"specification":{
 "videoSpecMode":"measured","audioDurationMs":ms,"videoDurationMs":ms,"maxTailDifferenceMs":750,"audioPolicy":"preserve_driving_audio"}}),
    )
}
fn body(h: &mut dyn Host, p: &Value, receipt: &Value) -> Result<Value> {
    let portrait = receipt["portraitMediaId"].as_str().ok_or_else(malformed)?;
    let (photo, size) = media::measured_image(h, p, portrait, media::CLASSIC_IMAGE_MAX_BYTES)?;
    let audio = p["media"]
        .as_array()
        .filter(|a| a.len() == 2)
        .and_then(|a| {
            a.iter()
                .find(|m| m["id"] == receipt["drivingAudioMediaId"] && m["kind"] == "audio")
        })
        .ok_or_else(|| invalid("缺少录音租约"))?;
    let source = audio["handle"].as_str().ok_or_else(malformed)?;
    let info = port(h, "host-media.info", json!({"handle":source}))?;
    if info["id"] != audio["id"]
        || info["kind"] != "audio"
        || info["sha256"] != receipt["drivingAudioSha256"]
        || info["durationMs"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            != receipt["drivingAudioDurationMs"].as_u64()
        || info["byteLength"] != audio["byteLength"]
        || info["mime"] != audio["mime"]
    {
        return Err(invalid("录音与提交时不一致，请重新选择"));
    }
    if !matches!(
        info["mime"].as_str(),
        Some(
            "audio/mpeg"
                | "audio/mp3"
                | "audio/wav"
                | "audio/x-wav"
                | "audio/mp4"
                | "audio/aac"
                | "audio/x-m4a"
        )
    ) {
        return Err(invalid("请使用 MP3、WAV、M4A 或 AAC 录音"));
    }
    let length = info["byteLength"]
        .as_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|v| (1..=5_000_000).contains(v))
        .ok_or_else(|| invalid("录音须不超过 5 MB"))?;
    let handle = port(
        h,
        "host-media.create",
        json!({"kind":"file","mimeHint":"application/octet-stream"}),
    )?
    .as_str()
    .ok_or_else(malformed)?
    .to_string();
    let result = (|| {
        let mode = p["input"]["parameters"]["mode"].as_str().unwrap_or("std");
        let prompt = &p["input"]["instruction"];
        write_media_bytes(
            h,
            &handle,
            format!(r#"{{"mode":"{mode}","prompt":{prompt},"image":""#).as_bytes(),
        )?;
        append_base64(h, &handle, photo, size)?;
        write_media_bytes(h, &handle, br#"","sound_file":""#)?;
        append_base64(h, &handle, source, length)?;
        write_media_bytes(h, &handle, br#""}"#)?;
        port(h, "host-media.finish", json!({"handle":handle}))?;
        Ok(json!({"kind":"media","handle":handle}))
    })();
    if result.is_err() {
        let _ = port(h, "host-media.release", json!({"handle":handle}));
    }
    result
}
pub(crate) fn submit(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value> {
    let prep = (|| {
        check(p, false)?;
        let receipt = receipt(&p["input"])?;
        let auth = authorization(h, p)?;
        let data = body(h, p, &receipt)?;
        Ok((receipt, auth, data))
    })();
    match prep {
        Ok((receipt, auth, data)) => video::send(h, r, p, PATH, auth, data, Some(receipt)),
        Err(e) => {
            reject_before_submit(h, r, &e)?;
            Err(e)
        }
    }
}
pub(crate) fn query(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value> {
    check(p, true)?;
    let token = &p["resumeToken"];
    let id = p["vendorTaskId"]
        .as_str()
        .filter(|s| !s.is_empty() && token["taskId"] == *s && token["receipt"].is_object())
        .ok_or_else(|| invalid("语音驱动视频续查身份不一致"))?;
    let auth = authorization(h, p)?;
    let res = http(
        h,
        r,
        "GET",
        format!("{}{PATH}/{}", auth.base_url, video::encode_query_id(id)),
        json!({"kind":"none"}),
        Some(auth.authorization),
    )?;
    let status = res["status"].as_u64().ok_or_else(malformed)?;
    let value = response_json(&res)?;
    let code = value["code"].as_i64().ok_or_else(malformed)?;
    if code != 0 || !(200..300).contains(&status) {
        return Err(api_failure(status, Some(code)));
    }
    let row = &value["data"];
    if row["task_id"] != id {
        return Err(malformed());
    }
    let mut outputs = Vec::new();
    let mut data = Value::Null;
    let state = match row["task_status"].as_str() {
        Some("submitted") => "queued",
        Some("processing") => "running",
        Some("failed") => "failed",
        Some("succeed") => {
            let videos = row["task_result"]["videos"]
                .as_array()
                .filter(|a| a.len() == 1)
                .ok_or_else(malformed)?;
            let (output, _) =
                media::download_video(h, r, &json!({"outputs":[{"video":videos[0]}]})).map_err(
                    |mut e| {
                        e.retryable = true;
                        e
                    },
                )?;
            data = json!({"schemaVersion":1,"video":{"mediaId":output["media"]["id"]},"receipt":token["receipt"]});
            outputs.push(output);
            "succeeded"
        }
        _ => return Err(malformed()),
    };
    let usage=parse_decimal(&row["final_unit_deduction"]).map(|amount|json!({"measurements":[{"metric":"credits","unit":"credits","amount":amount,"source":"reported"}]}));
    Ok(
        json!({"status":state,"outputs":outputs,"data":data,"usage":usage,"progress":null,"resumeToken":token,
 "terminalFailure":if state=="failed"{json!({"category":"vendorTaskFailed","message":"可灵语音驱动任务失败","vendorCode":null,"details":{"taskId":id}})}else{Value::Null}}),
    )
}
