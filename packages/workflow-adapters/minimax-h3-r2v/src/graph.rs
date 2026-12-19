use super::*;
const GRAPH: &str = include_str!("turbo.json");
pub(super) struct Plan<'a> {
    images: Vec<&'a str>,
    voices: Vec<&'a str>,
    prompt: String,
    steps: u64,
    seed: u64,
    seconds: u64,
    pub width: u64,
    pub height: u64,
}
fn invalid() -> Failure {
    fail(
        "INVALID_INPUT",
        "H3 Turbo input does not match its operation declaration",
    )
}
fn ids<'a>(value: &'a Value, min: usize, max: usize) -> Outcome<Vec<&'a str>> {
    let items = value
        .as_array()
        .filter(|a| (min..=max).contains(&a.len()))
        .ok_or_else(invalid)?;
    items
        .iter()
        .map(|o| {
            if o.as_object().is_none_or(|x| x.len() != 1) {
                return Err(invalid());
            }
            o["mediaId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)
        })
        .collect()
}
impl<'a> Plan<'a> {
    pub fn parse(v: &'a Value) -> Outcome<Self> {
        let schema: Value = serde_json::from_str(INPUT_SCHEMA).expect("input schema");
        let props = &schema["properties"];
        if v.as_object()
            .is_none_or(|o| o.keys().any(|k| props.get(k).is_none()))
            || v["inputMode"] != "multi_image_to_video"
        {
            return Err(invalid());
        }
        let images = ids(&v["referenceImages"], 1, 9)?;
        let voices = match v.get("referenceAudios") {
            Some(a) => ids(a, 0, 3)?,
            None => vec![],
        };
        let mut prompt = text(v, "prompt")?.trim().to_string();
        if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT {
            return Err(invalid());
        }
        for i in 1..=voices.len() {
            let tag = format!("<Audio {i}>");
            if !prompt.contains(&tag) {
                prompt.push_str(&format!(
                    "\n{tag} is a voice timbre reference and is not the finished soundtrack."
                ));
            }
        }
        let res = text(v, "resolution")?;
        if !props["resolution"]["enum"]
            .as_array()
            .unwrap()
            .contains(&v["resolution"])
        {
            return Err(invalid());
        }
        let (w, h) = res.split_once('x').ok_or_else(invalid)?;
        let width = w.parse::<u64>().map_err(|_| invalid())?;
        let height = h.parse::<u64>().map_err(|_| invalid())?;
        if !schema["allOf"].as_array().unwrap().iter().any(|rule| {
            rule["if"]["properties"]["aspectRatio"]["const"] == v["aspectRatio"]
                && rule["then"]["properties"]["resolution"]["enum"]
                    .as_array()
                    .is_some_and(|options| options.contains(&v["resolution"]))
        }) {
            return Err(invalid());
        }
        let steps = number(v, "steps")?;
        let seconds = number(v, "durationSeconds")?;
        let seed = number(v, "seed")?;
        if !(1..=50).contains(&steps)
            || !(1..=15).contains(&seconds)
            || seed > MAX_SEED
            || v["fps"] != 24
        {
            return Err(invalid());
        }
        Ok(Self {
            images,
            voices,
            prompt,
            width,
            height,
            steps,
            seed,
            seconds,
        })
    }
    pub fn valid_metadata(&self, metadata: &Value) -> bool {
        let Some(rows) = metadata.as_array() else {
            return false;
        };
        [(&self.images, "image"), (&self.voices, "audio")]
            .iter()
            .all(|(ids, kind)| {
                ids.iter().all(|id| {
                    rows.iter()
                        .any(|r| r["mediaId"] == *id && r["kind"] == *kind)
                })
            })
    }
    pub fn validate_leases(&self, media: &Value) -> Outcome<()> {
        let leases = media.as_array().ok_or_else(invalid)?;
        for (items, kind) in [(&self.images, "image"), (&self.voices, "audio")] {
            for id in items {
                let mut found = leases.iter().filter(|m| m["id"] == *id);
                let m = found.next().ok_or_else(invalid)?;
                if found.next().is_some()
                    || m["kind"] != kind
                    || ["handle", "fileName", "mime"]
                        .iter()
                        .any(|k| m[*k].as_str().is_none_or(str::is_empty))
                {
                    return Err(invalid());
                }
            }
        }
        if leases.iter().any(|m| {
            m["id"]
                .as_str()
                .is_none_or(|id| !self.images.contains(&id) && !self.voices.contains(&id))
        }) {
            return Err(invalid());
        }
        Ok(())
    }
    pub fn build(&self, mut upload: impl FnMut(&str, &str) -> Outcome<String>) -> Outcome<Value> {
        let mut g: Value = serde_json::from_str(GRAPH).expect("Turbo template");
        g["138"]["inputs"]["value"] = json!(self.prompt);
        g["129"]["inputs"]["noise_seed"] = json!(self.seed);
        g["132"]["inputs"]["value"] = json!(self.seconds);
        g["124"]["inputs"]["steps"] = json!(self.steps);
        g["136"]["inputs"]["width"] = json!(self.width);
        g["136"]["inputs"]["height"] = json!(self.height);
        let mut names = alloc::collections::BTreeMap::new();
        for (items, kind, class, base) in [
            (&self.images, "image", "LoadImage", 200),
            (&self.voices, "audio", "LoadAudio", 300),
        ] {
            for (index, id) in items.iter().enumerate() {
                let name = match names.get(id) {
                    Some(n) => n,
                    None => {
                        let name = upload(id, kind)?;
                        names.entry(id).or_insert(name)
                    }
                };
                let node = (base + index).to_string();
                g[&node] = json!({"class_type":class,"inputs":{(kind):name}});
                g["136"]["inputs"][format!("ref_{kind}s.ref_{kind}_{index}")] = json!([node, 0]);
            }
        }
        Ok(g)
    }
}
