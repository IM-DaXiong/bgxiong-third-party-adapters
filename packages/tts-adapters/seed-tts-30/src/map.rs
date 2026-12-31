use crate::{options::*, MODEL};
use alloc::{format, string::String};
use core::fmt::Write;
use serde_json::{json, Value};

const TAGS: &str = include_str!("tags.json");
const LANGUAGES: &str = include_str!("languages.json");
pub fn origin(payload: &Value) -> Result<&'static str, Failure> {
    const BASE: &str = "https://voice.cn-beijing.volces.com";
    require(
        payload["configuration"]["endpointBaseUrl"]
            .as_str()
            .is_none_or(|s| s.trim_end_matches('/') == BASE),
    )?;
    Ok(BASE)
}
fn segment(voice: &str) -> Result<String, Failure> {
    require(!matches!(voice, "." | "..") && !voice.chars().any(char::is_control))?;
    let mut s = String::new();
    for b in voice.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            s.push(b as char)
        } else {
            write!(s, "%{b:02X}").map_err(|_| INVALID)?
        }
    }
    Ok(s)
}
fn validate_tags(body: &str, quality: bool) -> Result<(), Failure> {
    let tags: Value = serde_json::from_str(TAGS).expect("tag snapshot");
    let allowed = tags[if quality { "quality" } else { "fast" }]
        .as_array()
        .ok_or(INVALID)?;
    // Only known inline controls have a mode. Preserve ordinary brackets, escaped
    // labels and Markdown links, including adjacent controls such as [happy][bored].
    let recognized = |label: &str| {
        ["fast", "quality"].iter().any(|mode| {
            tags[*mode]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == label))
        })
    };
    for (pos, _) in body.match_indices('[') {
        if body[..pos].ends_with('\\') {
            continue;
        }
        let Some((label, tail)) = body[pos + 1..].split_once(']') else {
            break;
        };
        if tail.starts_with('(') || !recognized(label) || allowed.iter().any(|v| v == label) {
            continue;
        }
        let index = body[..pos].chars().count() + 1;
        return Err((
            "INVALID_INPUT",
            alloc::format!(
                "当前合成模式不支持第 {index} 个字符处的音频标签，请切换模式或关闭标签解析"
            )
            .into(),
        ));
    }
    Ok(())
}

pub fn synthesize(input: &Value) -> Result<Synthesis, Failure> {
    let (body_text, captions) = basic(input)?;
    let e = extensions(
        input,
        &[
            "volume",
            "bit_rate",
            "instructions",
            "custom_voice",
            "similarity_boost",
            "fidelity_boost",
            "dialect_boost",
            "pronunciation_dictionary",
            "session_id",
            "silence_duration",
            "enable_inline_tag",
            "enable_markdown_filter",
            "text_normalization",
            "max_length_to_filter_parenthesis",
            "enable_ssml",
        ],
    )?;
    let id = text(input, "voiceId")?;
    let custom = flag(&e, "custom_voice", false)?;
    require(custom != preset(id))?;
    let pref = &input["outputPreference"];
    let (format, mime, default_rate) = match pref["mime"].as_str().unwrap_or("audio/mpeg") {
        "audio/mpeg" => ("mp3", "audio/mpeg", 24000),
        "audio/ogg" => ("ogg_opus", "audio/ogg", 48000),
        "audio/pcm" => ("pcm", "audio/pcm", 24000),
        _ => return Err(INVALID),
    };
    let rate = pref["sampleRateHz"].as_u64().unwrap_or(default_rate);
    require(
        matches!(rate, 8000 | 16000 | 22050 | 24000 | 32000 | 44100 | 48000)
            && (format != "ogg_opus" || rate == 48000),
    )?;
    let mut output = json!({"format":format,"sample_rate":rate});
    if let Some(bit) = e.get("bit_rate") {
        require(format != "pcm" && (bit == 64000 || (bit == 160000 && rate != 8000)))?;
        output["bit_rate"] = bit.clone()
    }
    let lang = language(input, "auto")?;
    let languages: Value = serde_json::from_str(LANGUAGES).expect("language snapshot");
    if lang != "auto" {
        require(
            languages.get(&lang).is_some()
                && (captions.is_empty() || languages[&lang]["subtitle"] == true),
        )?
    }
    let mut voice = json!({});
    if let Some(r) = input.get("rate") {
        voice["speed"] = json!(speed(r)?)
    }
    if let Some(vol) = e.get("volume") {
        voice["volume"] = json!(number(vol, 0.5, 2.)?)
    }
    if let Some(p) = input.get("pitchSemitones") {
        require(p.as_i64().is_some_and(|n| (-12..=12).contains(&n)))?;
        voice["pitch"] = p.clone()
    }
    if let Some(instructions) = e.get("instructions") {
        require(
            input.get("instruction").is_none()
                && instructions.as_array().is_some_and(|arr| {
                    arr.iter()
                        .all(|s| s.as_str().is_some_and(|s| !s.trim().is_empty()))
                }),
        )?;
        voice["instructions"] = instructions.clone();
    } else if input.get("instruction").is_some() {
        voice["instructions"] = json!([text(input, "instruction")?])
    }
    require(!flag(&e, "dialect_boost", false)? || voice["instructions"][0].is_string())?;
    require(custom || !flag(&e, "similarity_boost", false)?)?;
    copy_flags(&e, &mut voice, &["fidelity_boost", "dialect_boost"])?;
    if custom {
        copy_flags(&e, &mut voice, &["similarity_boost"])?
    }
    let mut body = json!({"model_id":MODEL,"language_code":lang,"output_format":output,"voice_settings":voice,"enable_subtitle":!captions.is_empty()});
    if flag(&e, "enable_ssml", false)? {
        require(
            body_text.trim_start().starts_with("<speak")
                && body_text.trim_end().ends_with("</speak>"),
        )?;
        body["ssml"] = json!(body_text)
    } else {
        require(body_text.chars().count() <= 10000)?;
        if flag(&e, "enable_inline_tag", true)? {
            validate_tags(body_text, flag(&e, "fidelity_boost", true)?)?
        }
        body["text"] = json!(body_text)
    }
    copy_flags(
        &e,
        &mut body,
        &[
            "enable_inline_tag",
            "enable_markdown_filter",
            "text_normalization",
        ],
    )?;
    if let Some(d) = e.get("pronunciation_dictionary") {
        require(
            d.as_object().is_some_and(|obj| obj.len() == 1)
                && d["tone"].as_array().is_some_and(|a| {
                    a.iter().all(|v| {
                        v.as_str().is_some_and(|s| {
                            s.split_once('/')
                                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
                        })
                    })
                }),
        )?;
        body["pronunciation_dictionary"] = d.clone();
    }
    if e.get("session_id").is_some() {
        body["session_id"] = json!(text(&e, "session_id")?)
    }
    for (field, max) in [
        ("silence_duration", 30000),
        ("max_length_to_filter_parenthesis", u64::MAX),
    ] {
        if let Some(n) = e.get(field) {
            body[field] = json!(integer(n, 0, max)?)
        }
    }
    let mut watermark = json!({});
    if input.get("watermark").is_some() {
        watermark["aigc_watermark"] = json!(flag(input, "watermark", false)?)
    }
    if let Some(meta) = input.get("contentAttribution") {
        let mut out = json!({"enable":flag(meta,"enabled",false)?});
        for (key, dest) in [
            ("producer", "content_producer"),
            ("productionId", "produce_id"),
            ("propagator", "content_propagator"),
            ("propagationId", "propagate_id"),
        ] {
            if meta.get(key).is_some() {
                out[dest] = json!(text(meta, key)?)
            }
        }
        watermark["aigc_metadata"] = out
    }
    if watermark != json!({}) {
        body["watermark"] = watermark
    }
    Ok(Synthesis {
        path: format!("/api/v3/text-to-speech/{}/streaming", segment(id)?),
        body,
        mime,
        rate: rate as u32,
        stream: true,
        captions,
    })
}
fn valid_custom(id: &str) -> bool {
    let b = id.as_bytes();
    let lower = id.to_ascii_lowercase();
    (8..=256).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !(b[0].is_ascii_lowercase() && b[1].is_ascii_lowercase() && b[2] == b'_')
        && !lower.starts_with("bv")
        && !matches!(
            lower.split_once('_').map(|p| p.0),
            Some(
                "s" | "icl"
                    | "mix"
                    | "dit"
                    | "wvae"
                    | "moon"
                    | "mercury"
                    | "venus"
                    | "earth"
                    | "mars"
                    | "jupiter"
                    | "saturn"
                    | "uranus"
                    | "neptune"
                    | "pluto"
                    | "umm"
            )
        )
        && !["_bigtts", "_bigtts_cc", "_tob", "_cs_tob", "_streaming"]
            .iter()
            .any(|s| lower.ends_with(s))
        && !preset(id)
}
pub fn voice(
    input: &Value,
    query: bool,
    media: Option<(&str, String)>,
) -> Result<(&'static str, Value), Failure> {
    if query {
        let id = text(input, "voiceId")?;
        require(!preset(id))?;
        return Ok((
            "/api/v3/tts/get_voice",
            if valid_custom(id) {
                json!({"speaker_id":"custom_speaker_id","custom_speaker_id":id})
            } else {
                json!({"speaker_id":id})
            },
        ));
    }
    require(input.get("sourceUrl").is_none())?;
    if let Some(design) = input.get("design") {
        let speaker = text(design, "voiceId")?;
        let preview = text(design, "previewText")?;
        require(
            speaker.starts_with("S_")
                && speaker.len() > 2
                && preview.chars().count() <= 300
                && input.get("sampleAudio").is_none(),
        )?;
        let mut prompt = json!({});
        if input.get("description").is_some() {
            let desc = text(input, "description")?;
            require(desc.chars().count() <= 200)?;
            prompt["text_prompt"] = json!(desc)
        }
        if let Some((mime, bytes)) = media {
            require(matches!(mime, "image/png" | "image/jpeg" | "image/webp"))?;
            prompt["image_prompt"] = json!({"image_bytes":bytes})
        } else if let Some(url) = design["imageUrl"].as_str() {
            require(url.starts_with("https://"))?;
            prompt["image_prompt"] = json!({"image_url":url})
        }
        require(prompt != json!({}))?;
        let language = match language(input, "zh")?.as_str() {
            "zh" => 0,
            "en" => 1,
            _ => return Err(INVALID),
        };
        return Ok((
            "/api/v3/tts/voice_design",
            json!({"speaker_id":speaker,"prompt":prompt,"text":preview,"language":language}),
        ));
    }
    let (mime, bytes) = media.ok_or(INVALID)?;
    let fmt = match mime {
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" => "mp3",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/pcm" => "pcm",
        _ => return Err(INVALID),
    };
    let lang = language(input, "auto")?;
    let rules: Value = serde_json::from_str(LANGUAGES).expect("language snapshot");
    let dialect = lang.starts_with("zh-") || lang == "yue";
    require(lang == "auto" || rules.get(&lang).is_some())?;
    let mut extra = json!({});
    if input.get("prompt").is_some() {
        extra["prompt_text"] = json!(text(input, "prompt")?)
    }
    require(rules[&lang]["transcript"] != true || extra["prompt_text"].is_string())?;
    if input.get("demoText").is_some() {
        let demo = text(input, "demoText")?;
        require((4..=300).contains(&demo.chars().count()))?;
        extra["demo_text"] = json!(demo)
    }
    for (key, dst) in [
        ("prosodyBoost", "prosody_boost"),
        ("enableAudioDenoise", "enable_audio_denoise"),
        ("disableVolumeNormalization", "disable_volume_normalization"),
    ] {
        if input.get(key).is_some() {
            extra[dst] = json!(flag(input, key, false)?)
        }
    }
    require(extra["prosody_boost"] != true || rules[&lang]["prosody"] == true)?;
    let mut body = json!({"audio":{"data":bytes,"format":fmt},"language_code":if dialect{"zh"}else{&lang},"extra_params":extra});
    if input.get("speakerId").is_some() {
        let id = text(input, "speakerId")?;
        require(id != "custom_speaker_id" && !preset(id))?;
        body["speaker_id"] = json!(id)
    } else {
        let id = text(input, "displayName")?;
        require(valid_custom(id))?;
        body["speaker_id"] = json!("custom_speaker_id");
        body["custom_speaker_id"] = json!(id)
    }
    Ok(("/api/v3/tts/voice_clone", body))
}
pub fn asset<'a>(
    response: &'a Value,
    input: &Value,
    query: bool,
) -> Result<(Value, Option<&'a str>), Failure> {
    let id = text(response, "speaker_id").map_err(|_| REPLY)?;
    let expected = if query {
        &input["voiceId"]
    } else if input["design"].is_object() {
        &input["design"]["voiceId"]
    } else {
        input.get("speakerId").unwrap_or(&input["displayName"])
    };
    if expected != id {
        return Err(REPLY);
    }
    let (state, scope) = match response["status"].as_u64() {
        Some(0) => ("unavailable", "unavailable"),
        Some(2) => ("active", "trained"),
        Some(4) => ("active", "active"),
        _ => return Err(REPLY),
    };
    let scope = if state == "active" && input["design"].is_object() && !query {
        "prepaid"
    } else {
        scope
    };
    let mut out = status_asset(id, state, &format!("seed-tts://{scope}/{id}"));
    if let Some(n) = response["available_training_times"].as_u64() {
        out["remainingUses"] = json!(n)
    }
    if let Some(n) = response["create_time"].as_u64() {
        out["createdAt"] = json!(n / 1000)
    }
    let url = if input["design"].is_object() {
        response["demo_audio"].as_str()
    } else {
        let m = response["speaker_status"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["model_type"] == 5));
        if state == "active" && m.is_none() {
            return Err(REPLY);
        }
        m.and_then(|v| v["demo_audio"].as_str())
    };
    Ok((out, url))
}
