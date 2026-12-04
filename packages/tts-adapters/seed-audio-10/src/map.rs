//! OpenSpeech Seed Audio 1.0 request mapping. No host or network calls.
use serde_json::{json, Value};

const MODEL: &str = "seed-audio-1.0";
const MAX_CHARS: usize = 3000;
const MAX_AUDIOS: usize = 3;

pub fn openspeech_body(input: &Value) -> Result<Value, &'static str> {
    let text = input["text"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Err("合成文本不能为空");
    }
    if text.chars().count() > MAX_CHARS {
        return Err("合成文本超过 3000 字");
    }
    let audios = input["referenceAudios"].as_array();
    let audio_count = audios.map(|items| items.len()).unwrap_or(0);
    let legacy = input["reference"]["audio"]["mediaId"].as_str().is_some();
    let total_audio = audio_count + usize::from(legacy && audio_count == 0);
    let has_image = input["referenceImage"]["mediaId"].as_str().is_some();
    if total_audio > MAX_AUDIOS {
        return Err("参考音频最多 3 条");
    }
    if has_image && total_audio > 0 {
        return Err("参考图片不能和参考音频同时使用");
    }
    let mode = input["mode"].as_str().unwrap_or("plain");
    let text_prompt = match mode {
        "plain" => text.to_owned(),
        "voice_design" => {
            let design = input["voiceDesign"]["controlPrompt"]
                .as_str()
                .or_else(|| input["voiceDesign"]["description"].as_str())
                .unwrap_or("")
                .trim();
            if design.is_empty() {
                return Err("音色设计需要填写声音描述");
            }
            format!("{design}\n\n请朗读以下文本：\n{text}")
        }
        "reference_clone" => {
            if total_audio == 0 {
                return Err("参考克隆需要参考音频");
            }
            let marks: String = (1..=total_audio).map(|n| format!("@音频{n}")).collect::<Vec<_>>().join("、");
            format!("请用 {marks} 的音色朗读以下文本：\n{text}")
        }
        _ => return Err("不支持的合成模式"),
    };
    let mut references = Vec::new();
    if let Some(items) = audios {
        for item in items {
            let id = item["mediaId"].as_str().unwrap_or("");
            if id.is_empty() {
                return Err("参考音频缺少媒体编号");
            }
            references.push(json!({"audio_url": format!("media://{id}")}));
        }
    } else if legacy {
        let id = input["reference"]["audio"]["mediaId"].as_str().unwrap_or("");
        references.push(json!({"audio_url": format!("media://{id}")}));
    }
    if has_image {
        let id = input["referenceImage"]["mediaId"].as_str().unwrap_or("");
        references.push(json!({"image_url": format!("media://{id}")}));
    }
    let mut audio_config = json!({"format": "wav", "sample_rate": 24000});
    if let Some(mime) = input["outputPreference"]["mime"].as_str() {
        audio_config["format"] = json!(format_from_mime(mime)?);
    }
    if let Some(rate) = input["outputPreference"]["sampleRateHz"].as_u64() {
        audio_config["sample_rate"] = json!(rate);
    }
    if let Some(value) = input["rate"]["value"].as_f64() {
        audio_config["speech_rate"] = json!(speed_to_rate(value)?);
    }
    if let Some(loudness) = input["loudness"].as_i64() {
        if !(-50..=100).contains(&loudness) {
            return Err("响度超出 -50 到 100");
        }
        audio_config["loudness_rate"] = json!(loudness);
    }
    if let Some(pitch) = input["pitchSemitones"].as_i64() {
        if !(-12..=12).contains(&pitch) {
            return Err("音调超出 -12 到 12");
        }
        audio_config["pitch_rate"] = json!(pitch);
    }
    if input["include"].as_array().is_some_and(|items| items.iter().any(|item| item == "subtitle")) {
        audio_config["enable_subtitle"] = json!(true);
    }
    let mut body = json!({
        "model": MODEL,
        "text_prompt": text_prompt,
        "audio_config": audio_config,
    });
    if !references.is_empty() {
        body["references"] = json!(references);
    }
    if let Some(speaker) = input["voiceId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if !references.is_empty() {
            return Err("音色编号不能和参考音频或参考图片同时使用");
        }
        body["speaker"] = json!(speaker);
    }
    if input["watermark"] == true {
        body["watermark"] = json!({"aigc_watermark": true});
    }
    Ok(body)
}

fn format_from_mime(mime: &str) -> Result<&'static str, &'static str> {
    match mime {
        "audio/wav" | "wav" => Ok("wav"),
        "audio/mpeg" | "mp3" => Ok("mp3"),
        "audio/pcm" | "pcm" => Ok("pcm"),
        "audio/ogg" | "ogg_opus" => Ok("ogg_opus"),
        _ => Err("不支持的音频格式"),
    }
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
    fn plain_text_uses_default_wav() {
        let body = openspeech_body(&json!({"schemaVersion": 1, "text": "你好"})).unwrap();
        assert_eq!(body["model"], "seed-audio-1.0");
        assert_eq!(body["text_prompt"], "你好");
        assert_eq!(body["audio_config"]["format"], "wav");
        assert!(body.get("references").is_none());
    }

    #[test]
    fn three_references_are_numbered_and_image_is_rejected() {
        let body = openspeech_body(&json!({
            "text": "你好",
            "mode": "reference_clone",
            "referenceAudios": [{"mediaId": "a"}, {"mediaId": "b"}, {"mediaId": "c"}]
        }))
        .unwrap();
        assert!(body["text_prompt"].as_str().unwrap().contains("@音频1、@音频2、@音频3"));
        assert_eq!(body["references"].as_array().unwrap().len(), 3);
        let mixed = openspeech_body(&json!({
            "text": "你好",
            "referenceAudios": [{"mediaId": "a"}],
            "referenceImage": {"mediaId": "pic"}
        }));
        assert_eq!(mixed.unwrap_err(), "参考图片不能和参考音频同时使用");
    }

    #[test]
    fn watermark_and_subtitle_follow_official_fields() {
        let body = openspeech_body(&json!({
            "text": "你好",
            "watermark": true,
            "include": ["subtitle"],
            "rate": {"unit": "speed_ratio", "value": 2.0}
        }))
        .unwrap();
        assert_eq!(body["watermark"]["aigc_watermark"], true);
        assert_eq!(body["audio_config"]["enable_subtitle"], true);
        assert_eq!(body["audio_config"]["speech_rate"], 100);
    }
}
