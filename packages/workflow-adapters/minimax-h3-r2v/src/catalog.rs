use super::*;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mode {
    Text,
    First,
    Last,
    Both,
    Reference,
    Soundtrack,
}
use Mode::*;

#[derive(Clone, Copy)]
pub(super) struct Variant {
    pub id: &'static str,
    pub mode: Mode,
    pub turbo: bool,
    label: &'static str,
}
impl Variant {
    const fn new(id: &'static str, mode: Mode, turbo: bool, label: &'static str) -> Self {
        Self {
            id,
            mode,
            turbo,
            label,
        }
    }
    pub fn fast(self) -> bool {
        self.id == "fastvideo-i2v"
    }
    pub fn steps(self) -> u64 {
        if self.fast() {
            8
        } else if self.turbo {
            6
        } else {
            20
        }
    }
    pub fn operation_id(self) -> String {
        format!("{PLUGIN_ID}/{}", self.id)
    }
    pub fn model_id(self) -> String {
        format!(
            "minimax-h3-{}",
            if self.id == "turbo" {
                "r2v-turbo"
            } else {
                self.id
            }
        )
    }
    pub fn resolve(p: &Value) -> Outcome<Self> {
        let id = text(p, "operationId")?;
        ALL.iter()
            .copied()
            .find(|v| v.operation_id() == id && p.get("modelId").is_none_or(|m| *m == v.model_id()))
            .ok_or_else(|| fail("INVALID_INPUT", "Unknown local H3 operation or model"))
    }
    pub fn reference(self) -> bool {
        matches!(self.mode, Reference | Soundtrack)
    }
    pub fn input_mode(self) -> &'static str {
        match self.mode {
            Text => "text_to_video",
            First => "image_to_video",
            Last => "last_frame_only",
            Both => "first_last_frame",
            Reference | Soundtrack => "multi_image_to_video",
        }
    }
    fn slots(
        self,
    ) -> Vec<(
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        usize,
        usize,
    )> {
        let first = ("firstFrame", "first_frame", "image", "首帧", 1, 1);
        let last = ("lastFrame", "last_frame", "image", "尾帧", 1, 1);
        let images = (
            "referenceImages",
            "reference_image",
            "image",
            "参考图",
            1,
            9,
        );
        match self.mode {
            Text => vec![],
            First => vec![first],
            Last => vec![last],
            Both => vec![first, last],
            Reference => vec![
                images,
                ("referenceAudios", "voice_timbre", "audio", "音色参考", 0, 3),
            ],
            Soundtrack => vec![
                images,
                (
                    "referenceAudios",
                    "soundtrack_copy",
                    "audio",
                    "原声音轨",
                    1,
                    1,
                ),
            ],
        }
    }
    pub fn input(self) -> Value {
        let mut s: Value = serde_json::from_str(INPUT_SCHEMA).expect("input template");
        // Hosts through 0.7.105 require an integer when migrating from a
        // bounded prompt. No UTF-8 string in wasm32 can exceed its address space.
        s["properties"]["prompt"]["maxLength"] = json!(u32::MAX);
        let template = s["properties"]["referenceImages"].clone();
        let p = s["properties"].as_object_mut().unwrap();
        p.remove("referenceImages");
        p.remove("referenceAudios");
        s["required"]
            .as_array_mut()
            .unwrap()
            .retain(|x| x != "referenceImages");
        s["properties"]["inputMode"]["const"] = json!(self.input_mode());
        s["properties"]["steps"]["default"] = json!(self.steps());
        for (key, _, _, _, min, max) in self.slots() {
            let mut field = template.clone();
            field["minItems"] = json!(min);
            field["maxItems"] = json!(max);
            s["properties"][key] = field;
            if min != 0 {
                s["required"].as_array_mut().unwrap().push(json!(key));
            }
        }
        if matches!(self.mode, Mode::First | Mode::Last | Mode::Both) && !self.fast() {
            s["properties"]["aspectRatio"]["default"] = json!("1:1");
            s["properties"]["resolution"]["default"] = json!("640x640");
        }
        if self.fast() {
            s["properties"]["followFirstFrame"] = json!({"type":"boolean","default":true});
            s["properties"]["upscaleMethod"] = json!({"type":"string","enum":["nearest-exact","bilinear","area","bicubic","lanczos"],"default":"nearest-exact"});
        }
        s["properties"]["scheduler"] = json!({"type":"string","default":"simple","enum":["simple","sgm_uniform","karras","exponential","ddim_uniform","beta","normal","linear_quadratic","kl_optimal"]});
        s["properties"]["denoise"] =
            json!({"type":"number","minimum":0,"maximum":1,"multipleOf":0.01,"default":1});
        if self.turbo {
            s["properties"]["strength"] =
                json!({"type":"number","minimum":-10,"maximum":10,"multipleOf":0.01,"default":1});
            s["properties"]["lowVram"] = json!({"type":"boolean","default":false});
        }
        if self.reference() {
            s["properties"]["refImageSize"] =
                json!({"type":"string","enum":["match","max"],"default":"match"});
        }
        s
    }
}
pub(super) const ALL: &[Variant] = &[
    Variant::new("turbo", Reference, true, "MiniMax H3 · 参考生 Turbo"),
    Variant::new("r2v", Reference, false, "MiniMax H3 · 参考生"),
    Variant::new(
        "r2v-soundtrack-turbo",
        Soundtrack,
        true,
        "MiniMax H3 · 参考生 · 原声 Turbo",
    ),
    Variant::new(
        "r2v-soundtrack",
        Soundtrack,
        false,
        "MiniMax H3 · 参考生 · 原声",
    ),
    Variant::new("t2v-turbo", Text, true, "MiniMax H3 · 文生视频 Turbo"),
    Variant::new("t2v", Text, false, "MiniMax H3 · 文生视频"),
    Variant::new("i2v-turbo", First, true, "MiniMax H3 · 首帧生视频 Turbo"),
    Variant::new("i2v", First, false, "MiniMax H3 · 首帧生视频"),
    Variant::new("l2va-turbo", Last, true, "MiniMax H3 · 尾帧生视频 Turbo"),
    Variant::new("l2va", Last, false, "MiniMax H3 · 尾帧生视频"),
    Variant::new("fl2va-turbo", Both, true, "MiniMax H3 · 首尾帧生视频 Turbo"),
    Variant::new("fl2va", Both, false, "MiniMax H3 · 首尾帧生视频"),
    Variant::new(
        "fastvideo-i2v",
        First,
        false,
        "FastVideo FastH3 · 首帧生视频",
    ),
];
pub(super) fn capabilities() -> Value {
    let output = schema("output", OUTPUT_SCHEMA);
    let config = schema("config", CONFIG_SCHEMA);
    let resume = schema("resume", RESUME_SCHEMA);
    let contracts:Vec<Value>=ALL.iter().map(|v|{
 let input=schema("input",&v.input().to_string());
 let mut slots=Vec::new();
 let mut controls=vec![];
 for (key,role,kind,label,min,max) in v.slots(){
  let pointer=format!("/{key}");
  slots.push(json!({"role":role,"inputPointer":pointer,"mediaKind":kind,"minCount":min,"maxCount":max}));
  controls.push(json!({"fieldPointer":pointer,"widget":"media","label":label,"description":"","group":"生成"}));
 }
 controls.extend(json!([    {"fieldPointer": "/prompt", "widget": "multiline", "label": "提示词", "description": "", "group": "生成", "displayRole": "prompt"},
    {"fieldPointer": "/seed", "widget": "integer", "label": "种子", "description": "", "group": "生成", "displayRole": "seed"},
    {"fieldPointer": "/durationSeconds", "widget": "integer", "label": "时长", "description": "", "group": "生成", "displayRole": "duration"},
    {"fieldPointer": "/fps", "widget": "integer", "label": "帧率", "description": "", "group": "生成", "displayRole": "fps"},
    {"fieldPointer": "/steps", "widget": "integer", "label": "步数", "description": "", "group": "生成"},
    {"fieldPointer": "/aspectRatio", "widget": "select", "label": "画幅", "description": "", "group": "生成", "displayRole": "aspectRatio"},
    {"fieldPointer": "/resolution", "widget": "select", "label": "分辨率", "description": "", "group": "生成", "displayRole": "resolution"}]).as_array().unwrap().iter().cloned());
 controls.push(json!({"fieldPointer":"/customMegapixels","widget":"number","label":"自定义 MP（0 用预设）","description":"","group":"生成"}));
 controls.push(json!({"fieldPointer":"/scheduler","widget":"select","label":"调度器","description":"","group":"采样"}));
 controls.push(json!({"fieldPointer":"/denoise","widget":"number","label":"降噪强度","description":"","group":"采样"}));
 if v.fast() {
    controls.push(json!({"fieldPointer":"/followFirstFrame","widget":"toggle","label":"跟随首帧画幅","description":"","group":"生成"}));
    controls.push(json!({"fieldPointer":"/upscaleMethod","widget":"select","label":"缩放算法","description":"","group":"生成"}));
 }
 if v.turbo {
    controls.push(json!({"fieldPointer":"/strength","widget":"number","label":"Turbo 强度","description":"","group":"采样"}));
    controls.push(json!({"fieldPointer":"/lowVram","widget":"toggle","label":"低显存","description":"","group":"采样"}));
 }
 if v.reference() {
    controls.push(json!({"fieldPointer":"/refImageSize","widget":"select","label":"参考图尺寸","description":"","group":"生成"}));
 }
 json!({"schemaVersion":2,"localId":v.id,"capabilityKey":"video.generate","transportSlot":"video","modelIds":[v.model_id()],
            "configurationSchema":{"id":"config","digest":config["digest"]},
            "operations":[{"id":v.operation_id(),"version":1,"label":v.label,
                "inputSchema":{"id":"input","digest":input["digest"]},"outputSchema":{"id":"output","digest":output["digest"]},
                "resumeSchema":{"id":"resume","digest":resume["digest"]},
                "inputProfile":"operation-input-v1","promptProjection":{"profileId":"h3","version":1},

 "uiSchema":{"controls":controls},"mediaSlots":slots,
    "execution":{"mode":"asynchronous","streaming":false,"cancellation":"remote","resumable":true,"remoteIdempotency":false},
                "outputSlots":[{"role":"video","kind":"video","minCount":1,"maxCount":1}]}],
            "schemas":[input,output,config,resume]
})
 }).collect();
    json!({"schemaVersion":2,"pluginId":PLUGIN_ID,"pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":contracts})
}
