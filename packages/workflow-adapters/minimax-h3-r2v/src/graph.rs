use super::*;
use catalog::Mode;
const GRAPH: &str = include_str!("turbo.json");
pub(super) struct Plan<'a> {
    variant: Variant,
    images: Vec<&'a str>,
    voices: Vec<&'a str>,
    prompt: String,
    steps: u64,
    seed: u64,
    seconds: u64,
    fps: u64,
    pub follow: bool,
    upscale: Value,
    target_mp: f64,
    scheduler: Value,
    denoise: Value,
    strength: Value,
    low_vram: Value,
    ref_size: &'a str,
    pub width: u64,
    pub height: u64,
}
fn invalid() -> Failure {
    fail(
        "INVALID_INPUT",
        "Local H3 input does not match its operation declaration",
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
    pub fn parse(variant: Variant, v: &'a Value) -> Outcome<Self> {
        let schema = variant.input();
        let props = &schema["properties"];
        if v.as_object()
            .is_none_or(|o| o.keys().any(|k| props.get(k).is_none()))
            || v["inputMode"] != variant.input_mode()
        {
            return Err(invalid());
        }
        let images = match variant.mode {
            Mode::Text => vec![],
            Mode::First => ids(&v["firstFrame"], 1, 1)?,
            Mode::Last => ids(&v["lastFrame"], 1, 1)?,
            Mode::Both => {
                let mut frames = ids(&v["firstFrame"], 1, 1)?;
                frames.extend(ids(&v["lastFrame"], 1, 1)?);
                frames
            }
            Mode::Reference | Mode::Soundtrack => ids(&v["referenceImages"], 1, 9)?,
        };
        let voices = match variant.mode {
            Mode::Soundtrack => ids(&v["referenceAudios"], 1, 1)?,
            Mode::Reference if v.get("referenceAudios").is_some() => {
                ids(&v["referenceAudios"], 0, 3)?
            }
            _ => vec![],
        };
        let mut prompt = text(v, "prompt")?.trim().to_string();
        if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT {
            return Err(invalid());
        }
        for i in 1..=voices.len() {
            let tag = format!("<Audio {i}>");
            if !prompt.contains(&tag) && variant.mode == Mode::Soundtrack {
                prompt.push_str(&format!("\n{tag} supplies the original soundtrack."));
            } else if !prompt.contains(&tag) {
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
        let mp = v
            .get("customMegapixels")
            .map(Value::as_f64)
            .unwrap_or(Some(0.0))
            .ok_or_else(invalid)?;
        let (width, height) = if mp == 0.0 {
            (width, height)
        } else {
            if !(0.1..=16.0).contains(&mp)
                || (mp * 100.0 - ((mp * 100.0 + 0.5) as u64 as f64)).abs() > 1e-8
            {
                return Err(invalid());
            }
            let (a, b) = text(v, "aspectRatio")?
                .split_once(':')
                .ok_or_else(invalid)?;
            let a = a.parse::<u64>().map_err(|_| invalid())?;
            let b = b.parse::<u64>().map_err(|_| invalid())?;
            // ResolutionSelector rounds each axis independently to 32 pixels.
            // Compare squares to retain ties-to-even in no_std WASM.
            let axis = |n: u64, d: u64| {
                let num = (mp * 100.0 + 0.5) as u64 * 1024 * n;
                let den = 100 * d;
                let base = (num / den).isqrt();
                let midpoint = den * (2 * base + 1).pow(2);
                (base + u64::from(4 * num > midpoint || (4 * num == midpoint && base % 2 == 1)))
                    * 32
            };
            (axis(a, b), axis(b, a))
        };
        let fps = number(v, "fps")?;
        let ref_size = match v.get("refImageSize") {
            None => "match",
            Some(value) => value
                .as_str()
                .filter(|s| matches!(*s, "match" | "max"))
                .ok_or_else(invalid)?,
        };
        let option = |key: &str| v.get(key).unwrap_or(&props[key]["default"]).clone();
        let follow = variant.fast() && option("followFirstFrame").as_bool().ok_or_else(invalid)?;
        let upscale = option("upscaleMethod");
        if variant.fast()
            && !props["upscaleMethod"]["enum"]
                .as_array()
                .unwrap()
                .contains(&upscale)
        {
            return Err(invalid());
        }
        let target_mp = if mp != 0.0 {
            mp
        } else if res == "864x480" {
            0.4
        } else {
            (width * height) as f64 / 1048576.0
        };
        let scheduler = option("scheduler");
        if !props["scheduler"]["enum"]
            .as_array()
            .unwrap()
            .contains(&scheduler)
        {
            return Err(invalid());
        }
        let denoise = option("denoise");
        let strength = option("strength");
        let low_vram = option("lowVram");
        for (key, val) in [("denoise", &denoise), ("strength", &strength)] {
            if key == "strength" && !variant.turbo {
                continue;
            }
            let n = val.as_f64().ok_or_else(invalid)?;
            if n < props[key]["minimum"].as_f64().unwrap()
                || n > props[key]["maximum"].as_f64().unwrap()
                || (n * 100.0 - ((n * 100.0 + if n < 0.0 { -0.5 } else { 0.5 }) as i64 as f64))
                    .abs()
                    > 1e-8
            {
                return Err(invalid());
            }
        }
        if variant.turbo && !low_vram.is_boolean() {
            return Err(invalid());
        }
        let steps = number(v, "steps")?;
        let seconds = number(v, "durationSeconds")?;
        let seed = number(v, "seed")?;
        if !(1..=60).contains(&steps)
            || !(1..=30).contains(&seconds)
            || seed > MAX_SEED
            || !(6..=120).contains(&fps)
        {
            return Err(invalid());
        }
        Ok(Self {
            variant,
            images,
            voices,
            prompt,
            width,
            height,
            steps,
            seed,
            seconds,
            fps,
            ref_size,
            follow,
            upscale,
            target_mp,
            scheduler,
            denoise,
            strength,
            low_vram,
        })
    }
    pub fn resolve_first_frame(&mut self, w: u64, h: u64) -> Outcome<()> {
        if w == 0 || h == 0 || w > 1000000 || h > 1000000 {
            return Err(invalid());
        }
        let axis = |a: u64, b: u64| {
            let squared = self.target_mp * 1024.0 * a as f64 / b as f64;
            let base = (squared as u64).isqrt();
            let midpoint = (base as f64 + 0.5) * (base as f64 + 0.5);
            (base + u64::from(squared > midpoint || (squared == midpoint && base % 2 == 1))) * 32
        };
        (self.width, self.height) = (axis(w, h), axis(h, w));
        if self.width == 0 || self.height == 0 {
            return Err(invalid());
        }
        Ok(())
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
        // Shared H3 graph: standard sampling bypasses the Turbo LoRA entirely.
        if !self.variant.turbo {
            g.as_object_mut().unwrap().remove("141");
            g["142"] =
                json!({"class_type":"KSamplerSelect","inputs":{"sampler_name":"res_multistep"}});
            for id in ["124", "126"] {
                g[id]["inputs"]["model"] = json!(["127", 0]);
            }
        }
        if !self.variant.reference() {
            g["127"]["inputs"]["unet_name"] =
                json!("minimax_h3_fl2va_pruned_int8_convrot.safetensors");
            g["136"]["class_type"] = json!("MiniMaxH3ImageToVideo");
            let inputs = g["136"]["inputs"].as_object_mut().unwrap();
            inputs.remove("audio_vae");
            inputs.remove("ref_image_size");
        }
        if self.variant.fast() {
            g["127"]["inputs"]["unet_name"] =
                json!("fastvideo_fasth3_8step_v2_pruned_int8_convrot.safetensors");
            g["119"]["inputs"]["vae_name"] = json!("minimax_h3_video_vae_int8_convrot.safetensors");
            g["150"] = json!({"class_type":"MiniMaxH3SigmaShift","inputs":{"model":["127",0],"shift_video":10,"shift_audio":3}});
            g["151"] = json!({"class_type":"ModelAttentionBackend","inputs":{"model":["150",0],"attention":"comfy kitchen attention"}});
            g["152"] = json!({"class_type":"BlockSparseAttention","inputs":{"model":["151",0],"selection":"vsa","selection.keep_percent":10,"start_percent":0.2,"end_percent":1,"dense_blocks":"","min_tokens":12288,"extra_tokens":256,"sink_conditioning":"exact_kv_and_rows","verbose":false}});
            for id in ["124", "126"] {
                g[id]["inputs"]["model"] = json!(["152", 0]);
            }
        }
        if self.variant.mode == Mode::Soundtrack {
            g.as_object_mut().unwrap().remove("121");
            g["130"]["inputs"]["audio"] = json!(["300", 0]);
        }
        g["138"]["inputs"]["value"] = json!(self.prompt);
        g["129"]["inputs"]["noise_seed"] = json!(self.seed);
        g["130"]["inputs"]["fps"] = json!(self.fps);
        g["131"]["inputs"]["expression"] = json!(g["131"]["inputs"]["expression"]
            .as_str()
            .unwrap()
            .replace("* 24", &format!("* {}", self.fps)));
        if self.variant.reference() {
            g["136"]["inputs"]["ref_image_size"] = json!(self.ref_size);
        }
        g["132"]["inputs"]["value"] = json!(self.seconds);
        g["124"]["inputs"]["scheduler"] = self.scheduler.clone();
        g["124"]["inputs"]["denoise"] = self.denoise.clone();
        if self.variant.turbo {
            g["141"]["inputs"]["strength"] = self.strength.clone();
            g["141"]["inputs"]["low_vram"] = self.low_vram.clone();
        }
        g["124"]["inputs"]["steps"] = json!(self.steps);
        g["136"]["inputs"]["width"] = json!(self.width);
        g["136"]["inputs"]["height"] = json!(self.height);
        if self.follow {
            g["153"] = json!({"class_type":"ImageScaleToTotalPixels","inputs":{"image":["200",0],"upscale_method":self.upscale,"megapixels":self.target_mp,"resolution_steps":32}});
            g["154"] = json!({"class_type":"GetImageSize","inputs":{"image":["153",0]}});
            g["136"]["inputs"]["width"] = json!(["154", 0]);
            g["136"]["inputs"]["height"] = json!(["154", 1]);
        }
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
                let key = match self.variant.mode {
                    Mode::First => "first_frame".into(),
                    Mode::Both if index == 0 => "first_frame".into(),
                    Mode::Last | Mode::Both => "last_frame".into(),
                    Mode::Reference | Mode::Soundtrack => format!("ref_{kind}s.ref_{kind}_{index}"),
                    Mode::Text => return Err(invalid()),
                };
                g["136"]["inputs"][key] = json!([node, 0]);
            }
        }
        Ok(g)
    }
}
