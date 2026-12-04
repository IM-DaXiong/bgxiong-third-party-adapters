//! Ark Seed Audio 1.5 request mapping. No host or network calls.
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
    let audios = count(input, "referenceAudios");
    let image = input["referenceImage"]["mediaId"].as_str().is_some()
        || input.get("referenceImageUrl").and_then(|v| v.as_str()).is_some();
    let video = input["referenceVideoUrl"].as_str().map(str::trim).filter(|s| !s.is_empty());
    if image && (audios > 0 || video.is_some()) {
        return Err("参考图片不能和音频或视频同时使用");
    }
    if audios > 6 {
        return Err("参考音频最多 6 条");
    }
    let mut content = vec![json!({"type": "text", "text": text})];
    if let Some(items) = input["referenceAudios"].as_array() {
        for (index, item) in items.iter().enumerate() {
            let url = item["url"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                return Err("参考音频缺少可访问地址");
            }
            content.push(json!({"type": "audio_url", "role": "reference_audio", "audio_url": {"url": url}}));
            let _ = index;
        }
    }
    if let Some(url) = video {
        content.push(json!({"type": "video_url", "role": "reference_video", "video_url": {"url": url}}));
    }
    if image {
        let url = input["referenceImageUrl"].as_str().unwrap_or("").trim();
        if url.is_empty() {
            return Err("参考图片缺少可访问地址");
        }
        content.push(json!({"type": "image_url", "role": "reference_image", "image_url": {"url": url}}));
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
    if input.get("audio_config").is_some() || input.get("rate").is_some() {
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
    if allow_audio_config {
        let mut audio = json!({});
        if let Some(value) = input["rate"]["value"].as_f64() {
            audio["speech_rate"] = json!(speed_to_rate(value)?);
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
        if audio.as_object().is_some_and(|o| !o.is_empty()) {
            body["audio_config"] = audio;
        }
    }
    if input["watermark"] == true {
        body["watermark"] = json!(true);
    }
    if let Some(include) = input["include"].as_array() {
        body["include"] = json!(include);
    }
    Ok(body)
}

fn count(input: &Value, key: &str) -> usize {
    input[key].as_array().map(|items| items.len()).unwrap_or(0)
}

fn speed_to_rate(ratio: f64) -> Result<i64, &'static str> {
    if !(0.5..=2.0).contains(&ratio) {
        return Err("语速需要在 0.5 到 2 之间");
    }
    Ok(((ratio - 1.0) * 100.0).round() as i64)
}

#[cfg(test)]
mod tests {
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
