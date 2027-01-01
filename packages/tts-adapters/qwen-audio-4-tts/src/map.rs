use crate::{options::*, MODEL};
use alloc::{format, string::String};
use serde_json::{json, Value};

pub fn origin(payload: &Value) -> Result<&str, Failure> {
    let url = text(&payload["configuration"], "endpointBaseUrl")?;
    let url = url.strip_suffix('/').unwrap_or(url);
    let (workspace, zone) = url
        .strip_prefix("https://")
        .and_then(|url| url.split_once('.'))
        .ok_or(INVALID)?;
    require(
        zone == "cn-beijing.maas.aliyuncs.com"
            && !workspace.is_empty()
            && workspace.len() <= 63
            && !workspace.starts_with('-')
            && !workspace.ends_with('-')
            && !workspace.eq_ignore_ascii_case("token-plan")
            && workspace
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
    )?;
    Ok(url)
}
fn clone_id(id: &str) -> bool {
    id.strip_prefix("qwen-audio-4-tts-").is_some_and(|s| {
        !s.trim().is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}
fn instruction_size(s: &str) -> usize {
    s.chars()
        .map(|c| match c as u32 {
            0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xf900..=0xfaff
            | 0x20000..=0x2ebef
            | 0x2f800..=0x2fa1f
            | 0x30000..=0x3347f => 2,
            _ => 1,
        })
        .sum()
}
/// Official language_hints codes for qwen-audio-4-tts (voice list, checked 2027-01-01).
pub(crate) const LANGUAGES: &[&str] = &[
    "en", "zh", "zh-ha", "zh-qd", "zh-nj", "zh-tj", "zh-nan", "zh-yue",
    "zh-wz", "zh-hn", "zh-sc", "zh-sz", "zh-jn", "zh-shan", "zh-ne", "zh-yn",
    "zh-ah", "zh-cq", "zh-hz", "zh-sh", "zh-hb", "zh-jx", "zh-sx", "zh-he",
    "zh-gs", "zh-nx", "zh-cmn-tw", "zh-cmn-abc", "zh-cmn-hk", "zh-cmn-gx", "zh-yue-hk", "en-us",
    "en-gb", "es-mx", "hi", "ca", "nl", "he", "uk", "ka",
    "az", "si", "te", "ceb", "be", "my", "sq", "km",
    "iu", "ml", "af", "pt-br", "id", "fil", "kk", "pt",
    "sr", "ru", "tr", "mn", "ta", "la", "mg", "gn",
    "it", "hy", "ig", "mt", "crh", "min", "kg", "de",
    "ltg", "bug", "ht", "ilo", "pag", "ja", "ak", "ban",
    "es", "ny", "nso", "bem", "fuv", "ss", "kab", "bjn",
    "ki", "st", "sw", "dyu", "ace", "azj", "eu", "als",
    "uzn", "rw", "lus", "prs", "pes", "gl", "so", "arz",
    "sd", "fr", "ba", "am", "ckb", "azb", "pbt", "ar",
    "ky", "mai", "hne", "awa", "mag", "or", "ug", "ti",
    "gu", "kn", "bn", "pa", "ks", "as", "khk", "bho",
    "ne", "mni", "mr", "sn", "kok", "sat", "vi", "kam",
    "ko", "jv", "ha", "ln", "mi", "yo", "ast", "wo",
    "cy", "ms", "ur", "lg", "oc", "th", "tg", "dz",
    "lv", "sl", "is", "lt", "bg", "sk", "fi", "cs",
    "et", "hu", "sv", "bs", "no", "hr", "pl", "lb",
    "el", "da", "zu", "su", "ga", "mk", "lo", "fa",
    "ro", "crs",
];

pub fn synthesize(input: &Value) -> Result<Synthesis, Failure> {
    let (body_text, captions) = basic(input)?;
    let e = extensions(
        input,
        &[
            "volume",
            "bit_rate",
            "custom_voice",
            "duration",
            "pitch",
            "speaker_timbre",
            "speaker_prosody",
            "speech_mode",
            "enable_ssml",
            "hot_fix",
            "enable_llm_tn",
            "enable_markdown_filter",
            "aigc_propagator",
            "aigc_propagate_id",
            "stream",
        ],
    )?;
    let id = if input.get("voiceId").is_some() {
        text(input, "voiceId")?
    } else {
        "longanhuan_v4"
    };
    let custom = flag(&e, "custom_voice", false)?;
    require(if custom { clone_id(id) } else { preset(id) })?;
    let pref = &input["outputPreference"];
    let (fmt, mime) = match pref["mime"].as_str().unwrap_or("audio/wav") {
        "audio/mpeg" => ("mp3", "audio/mpeg"),
        "audio/wav" => ("wav", "audio/wav"),
        "audio/opus" => ("opus", "audio/opus"),
        "audio/pcm" => ("pcm", "audio/pcm"),
        _ => return Err(INVALID),
    };
    let rate = pref["sampleRateHz"].as_u64().unwrap_or(24000);
    require(
        matches!(rate, 8000 | 12000 | 16000 | 24000 | 48000)
            || (fmt != "opus" && matches!(rate, 22050 | 44100)),
    )?;
    let mut body = json!({"text":body_text,"voice":id,"format":fmt,"sample_rate":rate});
    if input.get("language").is_some() {
        let code = language(input, "")?;
        if !LANGUAGES.contains(&code.as_str()) {
            return Err((
                "INVALID_INPUT",
                "语言代码不在千问 Qwen-Audio-4-TTS 支持的语言、方言和口音列表中，请从语言列表中选择".into(),
            ));
        }
        body["language_hints"] = json!([code])
    }
    for k in ["speaker_timbre", "speaker_prosody"] {
        if e.get(k).is_some() {
            require(custom && clone_id(text(&e, k)?))?;
            body[k] = e[k].clone()
        }
    }
    if e.get("speech_mode").is_some() {
        require(e["speech_mode"] == "prosody" || (custom && e["speech_mode"] == "similarity"))?;
        body["speech_mode"] = e["speech_mode"].clone();
    }
    if let Some(n) = e.get("duration") {
        if number(n, 0., 60.)? > 0. {
            body["duration"] = n.clone()
        }
    }
    if let Some(n) = e.get("volume") {
        body["volume"] = json!(integer(n, 0, 100)?)
    }
    if let Some(n) = e.get("pitch") {
        body["pitch"] = json!(number(n, 0.5, 2.)?)
    }
    if let Some(n) = e.get("bit_rate") {
        require(fmt == "opus")?;
        body["bit_rate"] = json!(integer(n, 6, 510)?)
    }
    if let Some(r) = input.get("rate") {
        body["rate"] = json!(speed(r)?)
    }
    if input.get("seed").is_some() {
        body["seed"] = json!(text(input, "seed")?.parse::<u16>().map_err(|_| INVALID)?)
    }
    if input.get("instruction").is_some() {
        let s = text(input, "instruction")?;
        if instruction_size(s) > 100 {
            return Err(("INVALID_INPUT", "语音指令最多 100 个计费字符".into()));
        }
        body["instruction"] = json!(s)
    }
    if let Some(fix) = e.get("hot_fix") {
        let fields = fix.as_object().ok_or(INVALID)?;
        for (k, values) in fields {
            require(matches!(k.as_str(), "pronunciation" | "replace"))?;
            for item in values.as_array().ok_or(INVALID)? {
                let obj = item.as_object().ok_or(INVALID)?;
                require(
                    !obj.is_empty() && obj.iter().all(|(k, v)| !k.is_empty() && v.is_string()),
                )?;
            }
        }
        body["hot_fix"] = fix.clone()
    }
    copy_flags(
        &e,
        &mut body,
        &["enable_ssml", "enable_llm_tn", "enable_markdown_filter"],
    )?;
    let watermark = flag(input, "watermark", false)?;
    require(!watermark || fmt != "pcm")?;
    if fmt != "pcm" && input.get("watermark").is_some() {
        body["enable_aigc_tag"] = json!(watermark)
    }
    for k in ["aigc_propagator", "aigc_propagate_id"] {
        if e.get(k).is_some() {
            require(watermark)?;
            body[k] = json!(text(&e, k)?)
        }
    }
    let stream = flag(&e, "stream", false)? || !captions.is_empty();
    if !captions.is_empty() {
        body["word_timestamp_enabled"] = json!(true)
    }
    Ok(Synthesis {
        path: String::from("/api/v1/services/audio/tts/SpeechSynthesizer"),
        body: json!({"model":MODEL,"input":body}),
        mime,
        rate: rate as u32,
        stream,
        captions,
    })
}
pub fn voice(
    input: &Value,
    query: bool,
    media: Option<(&str, String)>,
) -> Result<(&'static str, Value), Failure> {
    let data = if query {
        let id = text(input, "voiceId")?;
        require(clone_id(id))?;
        json!({"action":"query_voice","voice_id":id})
    } else {
        let prefix = text(input, "displayName")?;
        require(prefix.len() <= 10 && prefix.bytes().all(|b| b.is_ascii_alphanumeric()))?;
        require(input.as_object().ok_or(INVALID)?.keys().all(|k| {
            matches!(
                k.as_str(),
                "schemaVersion" | "displayName" | "sampleAudio" | "sourceUrl"
            )
        }))?;
        let audio = if let Some((mime, encoded)) = media {
            require(input.get("sourceUrl").is_none())?;
            let kind = match mime {
                "audio/wav" | "audio/x-wav" => "audio/wav",
                "audio/mpeg" => "audio/mpeg",
                "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "audio/mp4",
                _ => return Err(INVALID),
            };
            format!("data:{kind};base64,{encoded}")
        } else {
            let url = text(input, "sourceUrl")?;
            require(url.starts_with("https://"))?;
            String::from(url)
        };
        json!({"action":"create_voice","target_model":MODEL,"prefix":prefix,"audio":audio})
    };
    Ok((
        "/api/v1/services/audio/tts/customization",
        json!({"model":"voice-enrollment","input":data}),
    ))
}
pub fn asset<'a>(
    reply: &'a Value,
    input: &Value,
    query: bool,
) -> Result<(Value, Option<&'a str>), Failure> {
    let out = &reply["output"];
    let id = if query {
        text(input, "voiceId")?
    } else {
        text(out, "voice_id").map_err(|_| REPLY)?
    };
    if !clone_id(id)
        || out.get("target_model").is_some_and(|m| m != MODEL)
        || out.get("voice_id").is_some_and(|m| m != id)
    {
        return Err(REPLY);
    }
    let state = match out["status"].as_str() {
        Some("OK") => "active",
        Some("DEPLOYING") => "processing",
        None if !query => "processing",
        Some(_) => "failed",
        None => return Err(REPLY),
    };
    Ok((
        status_asset(id, state, &format!("qwen-tts://{state}/{id}")),
        None,
    ))
}
