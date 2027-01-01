use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    V15,
    Local,
}

pub const INLINE_LIMIT: u64 = 5 * 1024 * 1024;

fn keys(value: &Value, allowed: &[&str]) -> Result<(), &'static str> {
    let obj = value.as_object().ok_or("expected an object")?;
    if obj
        .iter()
        .any(|(key, v)| !allowed.contains(&key.as_str()) || v.is_null())
    {
        return Err("unsupported input field");
    }
    Ok(())
}

fn wav_spec<R: Read + Seek>(reader: R) -> Result<hound::WavSpec, &'static str> {
    let mut wav = hound::WavReader::new(reader).map_err(|_| "invalid WAV")?;
    let spec = wav.spec();
    if wav.duration() == 0 || spec.channels == 0 || spec.sample_rate == 0 {
        return Err("empty WAV");
    }
    // A header alone cannot prove the final audio frame is present.
    wav.seek(wav.duration() - 1)
        .map_err(|_| "invalid WAV length")?;
    for _ in 0..spec.channels {
        match spec.sample_format {
            hound::SampleFormat::Int => {
                wav.samples::<i32>()
                    .next()
                    .ok_or("missing PCM")?
                    .map_err(|_| "truncated PCM")?;
            }
            hound::SampleFormat::Float => {
                let sample = wav
                    .samples::<f32>()
                    .next()
                    .ok_or("missing PCM")?
                    .map_err(|_| "truncated PCM")?;
                if !sample.is_finite() {
                    return Err("invalid PCM");
                }
            }
        }
    }
    Ok(spec)
}

pub fn validate_reference(path: &Path) -> Result<(), &'static str> {
    let file = std::fs::File::open(path).map_err(|_| "unreadable reference")?;
    wav_spec(BufReader::new(file)).map(|_| ())
}

fn voice_ref(path: &Path) -> Result<Value, &'static str> {
    let size = path.metadata().map_err(|_| "missing reference")?.len();
    if size <= INLINE_LIMIT {
        let bytes = std::fs::read(path).map_err(|_| "unreadable reference")?;
        Ok(json!({"type":"base64","data":STANDARD.encode(bytes)}))
    } else {
        Ok(json!({"type":"path","path":path.to_str().ok_or("invalid temporary location")?}))
    }
}

impl Model {
    pub fn parse(id: &str) -> Result<Self, &'static str> {
        match id {
            "moss_tts_v15" => Ok(Self::V15),
            "moss_tts_local" => Ok(Self::Local),
            _ => Err("unsupported MOSS model"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::V15 => "moss_tts_v15",
            Self::Local => "moss_tts_local",
        }
    }
    fn format(self) -> (u32, u16) {
        match self {
            Self::V15 => (24000, 1),
            Self::Local => (48000, 2),
        }
    }
    pub fn verify(self, bytes: &[u8]) -> Result<(), &'static str> {
        let spec = wav_spec(Cursor::new(bytes))?;
        if (spec.sample_rate, spec.channels) != self.format() {
            return Err("unexpected output sample rate or channels");
        }
        Ok(())
    }

    pub fn payload(self, input: &Value, speaker: Option<&Path>) -> Result<Value, &'static str> {
        keys(
            input,
            &[
                "schemaVersion",
                "text",
                "mode",
                "seed",
                "language",
                "reference",
                "execution",
                "outputPreference",
            ],
        )?;
        let text = input["text"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
            .ok_or("text required")?;
        if input["schemaVersion"] != 1 {
            return Err("invalid input version");
        }
        if let Some(v) = input.get("execution") {
            keys(v, &["delivery", "runtimeProfile"])?;
            if v.get("delivery").is_some_and(|x| x != "complete")
                || v.get("runtimeProfile").is_some_and(|x| x != "cpu")
            {
                return Err("requires complete delivery on CPU");
            }
        }
        if let Some(v) = input.get("outputPreference") {
            keys(v, &["mime", "sampleRateHz", "channels"])?;
            let (hz, channels) = self.format();
            if v.get("mime").is_some_and(|x| x != "audio/wav")
                || v.get("sampleRateHz")
                    .is_some_and(|x| x.as_u64() != Some(hz.into()))
                || v.get("channels")
                    .is_some_and(|x| x.as_u64() != Some(channels.into()))
            {
                return Err("unsupported output format");
            }
        }
        let mut options = json!({});
        if let Some(seed) = input.get("seed") {
            let raw = seed.as_str().ok_or("seed must be a decimal string")?;
            let number = raw.parse::<u32>().map_err(|_| "invalid seed")?;
            if raw != number.to_string() || (self == Self::V15 && number > i32::MAX as u32) {
                return Err("seed exceeds model range");
            }
            options["seed"] = json!(number);
        }
        if let Some(language) = input.get("language") {
            if self != Self::V15 {
                return Err("model does not declare a language option");
            }
            match language.as_str() {
                Some("zh") => options["language"] = json!("Chinese"),
                Some("en") => options["language"] = json!("English"),
                Some("auto") => {}
                _ => return Err("unsupported language"),
            }
        }
        let mut request =
            json!({"model":self.id(),"input":text,"response_format":"wav","options":options});
        let mode = match input.get("mode") {
            Some(v) => v.as_str().ok_or("invalid mode")?,
            None => "plain",
        };
        match (mode, speaker, input.get("reference")) {
            ("plain", None, None) => {}
            ("reference_clone", Some(path), Some(reference)) => {
                keys(reference, &["audio"])?;
                keys(&reference["audio"], &["mediaId"])?;
                if reference["audio"]["mediaId"]
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    return Err("reference audio is missing");
                }
                request["voice_ref"] = voice_ref(path)?;
            }
            _ => return Err("mode does not match uploaded reference"),
        }
        Ok(request)
    }
}
