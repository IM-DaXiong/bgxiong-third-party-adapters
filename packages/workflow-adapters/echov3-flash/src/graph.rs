use super::*;

fn invalid() -> Failure {
    fail("INVALID_INPUT", "请核对 EchoV3 提示词、原图和驱动音频。")
}
pub(super) fn resolve(s: &Value) -> Outcome<()> {
    let (model, key) = profiles::identity(s)?;
    if s.get("modelId").is_some_and(|v| v != model)
        || s.get("operationVersion").is_some_and(|v| v != 1)
        || s.get("capabilityKey").is_some_and(|v| v != key)
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn capabilities() -> Value {
    let input = schema("input", INPUT_SCHEMA);
    let output = schema("output", OUTPUT_SCHEMA);
    let resume = schema("resume", RESUME_SCHEMA);
    let config = schema("config", CONFIG_SCHEMA);
    let mut controls = vec![];
    for (key, label, widget, role) in [
        ("prompt", "提示词", "multiline", "prompt"),
        (
            "negativePrompt",
            "负面提示词",
            "multiline",
            "negativePrompt",
        ),
        ("seed", "种子", "integer", "seed"),
        ("fps", "帧率", "integer", "fps"),
        ("durationSeconds", "时长", "integer", "duration"),
        ("width", "宽度", "integer", "width"),
        ("height", "高度", "integer", "height"),
        ("aspectRatio", "画幅", "select", "aspectRatio"),
        ("steps", "步数", "integer", ""),
        ("cfg", "提示词引导强度", "number", ""),
        ("referenceImages", "角色原图", "media", ""),
        ("referenceAudios", "驱动音频并保留原声", "media", ""),
    ] {
        let mut c = json!({"fieldPointer":format!("/{key}"),"label":label,"widget":widget,"description":"","group":"生成"});
        if !role.is_empty() {
            c["displayRole"] = json!(role)
        }
        controls.push(c);
    }
    let mut result = json!({"schemaVersion":2,"pluginId":PLUGIN_ID,"pluginVersion":env!("CARGO_PKG_VERSION"),
 "capabilityContracts":[{"schemaVersion":2,"localId":"driving-audio","capabilityKey":"video.generate","transportSlot":"video","modelIds":[MODEL],
 "configurationSchema":{"id":"config","digest":config["digest"]},
 "operations":[{"id":OPERATION,"version":1,"label":"EchoV3 Flash · 固定规格",
 "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
 "resumeSchema":{"id":"resume","digest":resume["digest"]},"inputProfile":"operation-input-v1",
 "uiSchema":{"controls":controls},
 "mediaSlots":[{"role":"first_frame","mediaKind":"image","inputPointer":"/referenceImages","minCount":1,"maxCount":1},
 {"role":"soundtrack_copy","mediaKind":"audio","inputPointer":"/referenceAudios","minCount":1,"maxCount":1}],
 "execution":{"mode":"asynchronous","streaming":false,"cancellation":"remote","resumable":true,"remoteIdempotency":false},
 "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}]}],
 "schemas":[input,output,config,resume]}]});
    profiles::extend(&mut result);
    result
}
pub(super) struct Plan<'a> {
    input: &'a Value,
    image: &'a str,
    audio: &'a str,
}
impl<'a> Plan<'a> {
    pub fn parse(input: &'a Value) -> Outcome<Self> {
        Self::parse_mode(input, false)
    }
    pub fn parse_mode(input: &'a Value, speech: bool) -> Outcome<Self> {
        let id = |key: &str| {
            input[key]
                .as_array()
                .filter(|v| v.len() == 1)
                .and_then(|v| v[0].as_object())
                .filter(|m| m.len() == 1)
                .and_then(|m| m.get("mediaId"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(invalid)
        };
        let image = id("referenceImages")?;
        let audio = id("referenceAudios")?;
        if image == audio
            || input.as_object().is_none_or(|v| v.len() != 13)
            || input["inputMode"] != "image_to_video"
            || input["fps"] != 25
            || !profiles::valid_dimensions(input)
            || input["prompt"]
                .as_str()
                .is_none_or(|s| !speech && (s.trim().is_empty() || s.chars().count() > MAX_PROMPT))
            || input["negativePrompt"]
                .as_str()
                .is_none_or(|s| s.chars().count() > MAX_PROMPT)
            || input["seed"].as_u64().is_none_or(|v| v > MAX_SEED)
            || input["steps"]
                .as_u64()
                .is_none_or(|v| !(1..=100).contains(&v))
            || input["cfg"]
                .as_f64()
                .is_none_or(|v| !(0.0..=10.0).contains(&v))
        {
            return Err(invalid());
        }
        Ok(Self {
            input,
            image,
            audio,
        })
    }
    fn matched(&self, media: &Value, key: &str) -> bool {
        media.as_array().is_some_and(|rows| {
            rows.len() == 2
                && [(self.image, "image"), (self.audio, "audio")]
                    .iter()
                    .all(|(id, kind)| rows.iter().any(|r| r[key] == *id && r["kind"] == *kind))
        })
    }
    pub fn valid_metadata(&self, m: &Value) -> bool {
        self.matched(m, "mediaId")
    }
    pub fn validate_leases(&self, m: &Value) -> Outcome<()> {
        if !self.matched(m, "id")
            || m.as_array().unwrap().iter().any(|r| {
                ["handle", "fileName", "mime"]
                    .iter()
                    .any(|k| r[*k].as_str().is_none_or(str::is_empty))
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub fn build(&self, mut upload: impl FnMut(&str, &str) -> Outcome<String>) -> Outcome<Value> {
        let mut g: Value = serde_json::from_str(include_str!("graph.json")).expect("EchoV3 graph");
        for k in ["width", "height"] {
            g["23"]["inputs"][k] = self.input[k].clone();
        }
        g["23"]["inputs"]["length"] =
            json!((self.input["durationSeconds"].as_u64().unwrap() * 25 + 1).min(5000));
        g["23"]["inputs"]["prompt"] = self.input["prompt"].clone();
        g["23"]["inputs"]["negative_prompt"] = self.input["negativePrompt"].clone();
        for k in ["cfg", "steps", "seed"] {
            g["21"]["inputs"][k] = self.input[k].clone()
        }
        g["8"]["inputs"]["image"] = json!(upload(self.image, "image")?);
        g["9"]["inputs"]["audio"] = json!(upload(self.audio, "audio")?);
        Ok(g)
    }
}
