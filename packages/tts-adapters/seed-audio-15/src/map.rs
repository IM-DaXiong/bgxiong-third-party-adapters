//! Ark Seed Audio 1.5 request mapping. No host or network calls.
use alloc::{borrow::ToOwned, format, string::String, vec, vec::Vec};
use serde_json::{json, Value};

const MODEL: &str = "doubao-seed-audio-1-5-261128";

pub fn ark_body(operation: &str, input: &Value) -> Result<Value, &'static str> {
    match operation {
        "std/speech.synthesize" => synthesize(input),
        "std/speech.separate" => separate(input),
        "std/speech.dub" => dub(input),
        _ => Err("不支持的语音操作"),
    }
}

fn synthesize(input: &Value) -> Result<Value, &'static str> {
    let text = input["text"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Err("文生音频必须有台词");
    }
    if text.chars().count() > 10_000 {
        return Err("台词超过 10000 字");
    }
    let mut prompt = text.to_owned();
    if let Some(instruction) = input["instruction"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        prompt = format!("表演要求：{instruction}\n台词：{text}");
    }
    if prompt.chars().count() > 10_000 {
        return Err("合并后的生成指令超过 10000 字");
    }
    let alts = count(input, "referenceItems");
    let voice_id = input["voiceId"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let audios = count(input, "referenceAudios") + alts + usize::from(voice_id.is_some());
    let image = input["referenceImage"]["mediaId"].as_str().is_some()
        || input.get("referenceImageUrl").and_then(|v| v.as_str()).is_some();
    let video = input["referenceVideoUrl"].as_str().map(str::trim).filter(|s| !s.is_empty());
    if image && (audios > 0 || video.is_some()) {
        return Err("参考图片不能和音频或视频同时使用");
    }
    if audios > 6 {
        return Err("参考音频最多 6 条");
    }
    let mut content = vec![json!({"type": "text", "text": prompt})];
    if let Some(id) = voice_id {
        content.push(audio_reference(format!("speaker://{id}")));
    }
    if let Some(items) = input["referenceItems"].as_array() {
        for item in items {
            let url = match item["kind"].as_str() {
                Some("media") => format!("media://{}", value(&item["media"], "mediaId")?),
                Some("preset_voice") => format!("speaker://{}", value(item, "voiceId")?),
                Some("registered_voice") => format!("file://{}", value(item, "voiceId")?),
                Some("url") => value(item, "url")?.to_owned(),
                _ => return Err("参考音类型无效"),
            };
            content.push(audio_reference(url));
        }
    }
    if let Some(items) = input["referenceAudios"].as_array() {
        for item in items {
            let url = item["url"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                return Err("参考音频缺少可访问地址");
            }
            content.push(json!({"type": "audio_url", "role": "reference_audio", "audio_url": {"url": url}}));
        }
    }
    if let Some(url) = video {
        content.push(json!({"type": "video_url", "role": "reference_video", "video_url": {"url": url}}));
    }
    if image {
        let source = input["referenceImage"]["mediaId"].as_str().map(|id| format!("media://{id}"));
        let url = input["referenceImageUrl"].as_str().or(source.as_deref()).unwrap_or("").trim();
        if url.is_empty() {
            return Err("参考图片缺少可访问地址");
        }
        content.push(json!({"type": "image_url", "role": "reference_image", "image_url": {"url": url}}));
    }
    if input["outputs"].as_array().is_some_and(|items| items.iter().any(|item| item == "video"))
        && (video.is_none() || input.get("rate").is_some()) {
        return Err("输出配音视频需要视频参考，且不可同时调节语速");
    }
    if input["outputs"].as_array().is_some_and(|items| items.iter().any(|item| item.as_str().is_some_and(|item| item.starts_with("source_subtitle")))) {
        return Err("源语言字幕仅用于视频翻配");
    }
    finish(content, input, true)
}

fn separate(input: &Value) -> Result<Value, &'static str> {
    let instruction = input["instruction"].as_str().unwrap_or("").trim();
    if instruction.is_empty() {
        return Err("音频分轨需要提示词");
    }
    let source = input["sourceUrl"].as_str().unwrap_or("").trim();
    if source.is_empty() {
        return Err("音频分轨需要音频地址");
    }
    if ["audio_config", "rate", "loudness", "pitchSemitones", "outputs", "include"]
        .iter().any(|key| input.get(key).is_some()) {
        return Err("音频分轨不能设置语速、音量或音调");
    }
    let content = vec![
        json!({"type": "text", "text": instruction}),
        json!({"type": "audio_url", "role": "separate_audio", "audio_url": {"url": source}}),
    ];
    finish(content, input, false)
}

fn dub(input: &Value) -> Result<Value, &'static str> {
    if input["text"].as_str().map(str::trim).is_some_and(|s| !s.is_empty()) {
        return Err("视频翻配不能带台词");
    }
    let video = input["videoUrl"].as_str().unwrap_or("").trim();
    let language = input["targetLanguage"].as_str().unwrap_or("").trim();
    if video.is_empty() || language.is_empty() {
        return Err("视频翻配需要视频地址和目标语种");
    }
    if input.get("rate").is_some() || input.get("loudness").is_some() || input.get("pitchSemitones").is_some() {
        return Err("视频翻配不能设置语速、音量或音调");
    }
    let mut config = json!({"target_language": language});
    if let Some(url) = input["customSubtitleUrl"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if input["glossaries"].as_array().is_some_and(|items| !items.is_empty()) {
            return Err("自定义字幕和术语词不能同时使用");
        }
        config["custom_subtitle"] = json!({"format": "srt", "url": url});
    }
    if let Some(level) = input["dialogueEnhancement"].as_str() {
        if !matches!(level, "off" | "low" | "medium" | "high") {
            return Err("人声增强档位无效");
        }
        config["dialogue_enhancement"] = json!(level);
    }
    if let Some(items) = input["glossaries"].as_array() {
        if items.len() > 20 {
            return Err("术语词最多 20 条");
        }
        config["glossaries"] = json!(items);
    }
    let mut body = finish(
        vec![json!({"type": "video_url", "role": "dubbing_video", "video_url": {"url": video}})],
        input,
        false,
    )?;
    body["dubbing_config"] = config;
    Ok(body)
}

fn finish(content: Vec<Value>, input: &Value, allow_audio_config: bool) -> Result<Value, &'static str> {
    let mut body = json!({"model": MODEL, "content": content});
    let format = match input["outputPreference"]["mime"].as_str() {
        None | Some("audio/wav") => "wav",
        Some("audio/mpeg") => "mp3",
        Some("audio/pcm") => "pcm",
        Some("audio/ogg") => "ogg_opus",
        Some(_) => return Err("不支持的输出格式"),
    };
    if input["outputPreference"].get("mime").is_some() {
        body["output_format"] = json!(format);
    }
    let mut audio = json!({});
    if let Some(sample_rate) = input["outputPreference"]["sampleRateHz"].as_u64() {
        if (format == "ogg_opus" && sample_rate != 48000)
            || !matches!(sample_rate, 8000 | 16000 | 24000 | 32000 | 44100 | 48000)
        {
            return Err("输出格式不支持该采样率");
        }
        audio["sample_rate"] = json!(sample_rate);
    }
    if allow_audio_config {
        if let Some(value) = input["rate"]["value"].as_f64() {
            audio["speech_rate"] = json!(speed_to_rate(&input["rate"], value)?);
        }
        if let Some(loudness) = input["loudness"].as_i64() {
            if !(-50..=100).contains(&loudness) {
                return Err("响度超出 -50 到 100");
            }
            audio["loudness_rate"] = json!(loudness);
        }
        if let Some(pitch) = input["pitchSemitones"].as_i64() {
            if !(-12..=12).contains(&pitch) {
                return Err("音调超出 -12 到 12");
            }
            audio["pitch_rate"] = json!(pitch);
        }
    }
    if audio.as_object().is_some_and(|o| !o.is_empty()) {
        body["audio_config"] = audio;
    }
    if input["watermark"] == true {
        body["watermark"] = json!(true);
    }
    if let Some(outputs) = input["outputs"].as_array() {
        let include = outputs
            .iter()
            .map(|item| match item.as_str() {
                Some("subtitle_srt") => Ok("subtitles.srt"),
                Some("subtitle_jsonl") => Ok("subtitles.jsonl"),
                Some("source_subtitle_srt") => Ok("subtitles_source.srt"),
                Some("source_subtitle_jsonl") => Ok("subtitles_source.jsonl"),
                Some("video") => Ok("video_url"),
                _ => Err("不支持的附加产物"),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !include.is_empty() {
            body["include"] = json!(include);
        }
    }
    Ok(body)
}

fn value<'a>(input: &'a Value, key: &str) -> Result<&'a str, &'static str> {
    input[key].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or("参考音缺少值")
}

fn audio_reference(url: String) -> Value {
    json!({"type":"audio_url","role":"reference_audio","audio_url":{"url":url}})
}

fn count(input: &Value, key: &str) -> usize {
    input[key].as_array().map(|items| items.len()).unwrap_or(0)
}

fn speed_to_rate(rate: &Value, ratio: f64) -> Result<i64, &'static str> {
    let ratio = match rate["unit"].as_str() {
        Some("speed_ratio") => ratio,
        Some("duration_ratio") if ratio > 0.0 => 1.0 / ratio,
        _ => return Err("语速单位无效"),
    };
    if !(0.5..=2.0).contains(&ratio) {
        return Err("语速需要在 0.5 到 2 之间");
    }
    let percentage = (ratio - 1.0) * 100.0;
    Ok((percentage + 0.5f64.copysign(percentage)) as i64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn speed_and_duration_use_explicit_units() {
        assert_eq!(super::speed_to_rate(&serde_json::json!({"unit":"duration_ratio"}), 0.8), Ok(25));
        assert_eq!(super::speed_to_rate(&serde_json::json!({"unit":"speed_ratio"}), 1.25), Ok(25));
        assert!(super::speed_to_rate(&serde_json::json!({"unit":"duration_ratio"}), 0.0).is_err());
        assert!(super::speed_to_rate(&serde_json::json!({}), 1.0).is_err());
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn text_and_video_reference_set_explicit_roles() {
        let body = ark_body("std/speech.synthesize", &json!({
            "text": "你好",
            "referenceVideoUrl": "https://example.com/a.mp4",
            "referenceAudios": [{"url": "https://example.com/a.wav"}]
        }))
        .unwrap();
        assert_eq!(body["model"], "doubao-seed-audio-1-5-261128");
        assert_eq!(body["content"][1]["role"], "reference_audio");
        assert_eq!(body["content"][2]["role"], "reference_video");
    }

    #[test]
    fn mixed_reference_order_and_attachment_format_are_preserved() {
        let body = ark_body("std/speech.synthesize", &json!({
            "text":"你来了。",
            "instruction":"角色甲用 @音频1 的音色，先压住火气。",
            "referenceItems":[{"kind":"preset_voice","voiceId":"voice"},{"kind":"media","media":{"mediaId":"clip"}},
                {"kind":"registered_voice","voiceId":"file-v-sample"}],
            "outputs":["subtitle_srt","subtitle_jsonl"],
            "outputPreference":{"mime":"audio/mpeg","sampleRateHz":44100}
        })).unwrap();
        assert_eq!(body["content"][1]["audio_url"]["url"], "speaker://voice");
        assert_eq!(body["content"][2]["audio_url"]["url"], "media://clip");
        assert_eq!(body["content"][3]["audio_url"]["url"], "file://file-v-sample");
        assert!(body["content"][0]["text"].as_str().unwrap().ends_with("你来了。"));
        assert_eq!(body["include"], json!(["subtitles.srt","subtitles.jsonl"]));
        assert_eq!(body["output_format"], "mp3");
    }

    #[test]
    fn image_rejects_audio_and_dub_rejects_text() {
        assert!(ark_body("std/speech.synthesize", &json!({
            "text": "你好",
            "referenceImageUrl": "https://example.com/a.png",
            "referenceAudios": [{"url": "https://example.com/a.wav"}]
        }))
        .is_err());
        assert_eq!(
            ark_body("std/speech.dub", &json!({"text": "不要台词", "videoUrl": "https://example.com/a.mp4", "targetLanguage": "en"})).unwrap_err(),
            "视频翻配不能带台词"
        );
    }

    #[test]
    fn separate_and_dub_hide_rate_fields() {
        assert!(ark_body("std/speech.separate", &json!({"instruction": "人声和音乐", "sourceUrl": "https://example.com/a.wav", "rate": {"value": 1.0}})).is_err());
        let body = ark_body("std/speech.dub", &json!({
            "videoUrl": "https://example.com/a.mp4",
            "targetLanguage": "ja",
            "customSubtitleUrl": "https://example.com/a.srt",
            "dialogueEnhancement": "low"
        }))
        .unwrap();
        assert_eq!(body["content"][0]["role"], "dubbing_video");
        assert_eq!(body["dubbing_config"]["custom_subtitle"]["format"], "srt");
        assert!(body.get("audio_config").is_none());
    }
}
