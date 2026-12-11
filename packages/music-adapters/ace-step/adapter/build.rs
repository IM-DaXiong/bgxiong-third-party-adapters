use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

#[path = "src/quality.rs"]
#[allow(dead_code)]
mod quality;

fn schema(source: String) -> Value {
    let document: Value = serde_json::from_str(&source).expect("operation schema");
    json!({"id":document["$id"],"digest":format!("{:x}", Sha256::digest(source.as_bytes())),
        "schemaJson":source})
}

fn read_schema(profile: &Path, name: &str) -> Value {
    let path = profile.join(format!("{name}.schema.json"));
    println!("cargo:rerun-if-changed={}", path.display());
    schema(fs::read_to_string(path).expect("sibling SDK operation schema"))
}

fn reference(resource: &Value) -> Value {
    json!({"id":resource["id"],"digest":resource["digest"]})
}

fn compatible_quality(quality: &Value) -> Value {
    json!({
        "type":"object","additionalProperties":false,
        "properties":{"quality":{"type":"object","additionalProperties":false,"properties":{
            "inferenceSteps":{"type":"integer"},"planning":{"type":"boolean"},"plannerModel":{"type":"string"},"planStyle":{"type":"boolean"},
            "planLanguage":{"type":"boolean"},"planMetadata":{"type":"boolean"}
        }}},
        "default":{"quality":quality}
    })
}

fn main() {
    println!("cargo:rerun-if-changed=../companion/quality-fields.json");
    println!("cargo:rerun-if-changed=src/quality.rs");
    let sdk = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../../../../bgxiong-adapter-sdk");
    println!("cargo:rerun-if-changed=previous-quality-digests.json");
    let previous_quality: BTreeMap<String, BTreeMap<String, Value>> = serde_json::from_str(include_str!("previous-quality-digests.json"))
        .expect("released music quality schema identities");
    let profile = sdk.join("profiles/music-v1");
    let mut resources = BTreeMap::new();
    for operation in [
        "generate", "cover", "repaint", "extract", "lego", "complete",
    ] {
        resources.insert(
            operation.to_owned(),
            read_schema(&profile, &format!("{operation}.input")),
        );
    }
    resources.insert("output".into(), read_schema(&profile, "output"));
    resources.insert("resume".into(), read_schema(&profile, "resume"));
    resources.insert(
        "harness".into(),
        schema(
            json!({
                "$schema":"https://json-schema.org/draft/2020-12/schema",
                "$id":"https://bgxiong.local/ace-step/configuration.schema.json",
                "type":"object","additionalProperties":false,
                "properties":{"schemaVersion":{"const":1},"origin":{"type":"string","minLength":1},
                    "instanceId":{"type":"string","minLength":1},"credentialSlot":{"const":"none"}},
                "required":["schemaVersion","origin","instanceId","credentialSlot"]
            })
            .to_string(),
        ),
    );

    let operation = |model: &str,
                     name: &str,
                     label: &str,
                     original_input: &Value,
                     advanced: bool| {
        let mut document: Value =
            serde_json::from_str(original_input["schemaJson"].as_str().unwrap()).unwrap();
        let supported = quality::fields(model, name)
            .filter(|_| advanced)
            .collect::<Vec<_>>();
        let standard_id = format!("std/music.{name}");
        let (id, input) = if advanced {
            document["$id"] = json!(format!(
                "https://bgxiong.local/ace-step/{model}/{name}.input.schema.json"
            ));
            document["properties"]["quality"] = json!({"type":"object","additionalProperties":false,
          "properties":supported.iter().map(|field| (field["key"].as_str().unwrap().to_owned(), field["schema"].clone())).collect::<serde_json::Map<_, _>>()});
            let previous = format!(
                "bgx-compatible-input-{}",
                original_input["digest"].as_str().unwrap()
            );
            let operation_id = format!("local.music.acestep/music.{name}.{model}");
            let mut old_quality = if matches!(name, "generate" | "lego" | "complete") {
                json!({"planning":false,"planMetadata":false,"planStyle":false,"planLanguage":false})
            } else { json!({}) };
            for (digest, historical_quality) in previous_quality.get(&operation_id).into_iter().flatten() {
                document["$defs"][format!("bgx-compatible-input-{digest}")] =
                    compatible_quality(historical_quality);
            }
            old_quality["inferenceSteps"] = json!(quality::TURBO_STEPS);
            document["$defs"][previous] = compatible_quality(&old_quality);
            document["$defs"]["bgx-workbench-operation"] = json!({"const":standard_id});
            (
                format!("local.music.acestep/music.{name}.{model}"),
                schema(document.to_string()),
            )
        } else {
            (standard_id, original_input.clone())
        };
        let mut controls = [
            ("prompt", "multiline", "风格描述"),
            ("lyrics", "multiline", "歌词"),
            ("instrumental", "toggle", "纯音乐"),
            ("durationSec", "number", "时长（秒）"),
            ("bpm", "integer", "BPM"),
            ("key", "text", "调性"),
            ("timeSignature", "text", "拍号"),
            ("language", "text", "语言"),
            ("outputFormat", "select", "音频格式"),
            ("startSec", "number", "起点（秒）"),
            ("endSec", "number", "终点（秒）"),
            ("tracks", "repeat", "轨道"),
        ]
        .into_iter()
        .filter(|(key, _, _)| {
            document["properties"].get(key).is_some()
                && (!matches!(name, "lego" | "complete")
                    || !matches!(*key, "lyrics" | "instrumental"))
        })
        .map(|(key, widget, label)| {
            json!({"fieldPointer":format!("/{key}"),"widget":widget,
              "label":label,"description":"","group":"音乐"})
        })
        .collect::<Vec<_>>();
        controls.extend(supported.iter().map(|field| {
            json!({
              "fieldPointer":format!("/quality/{}",field["key"].as_str().unwrap()),"widget":field["widget"],
              "label":field["label"],"description":"","group":field["group"]
            })
        }));
        let mut slots = Vec::new();
        for (key, role) in [("sourceAudio", "source"), ("referenceAudio", "reference")] {
            if document["properties"].get(key).is_some() {
                slots.push(
                    json!({"role":role,"inputPointer":format!("/{key}"),"mediaKind":"audio",
                    "minCount":usize::from(key == "sourceAudio"),"maxCount":1}),
                );
            }
        }
        let declaration = json!({"id":id,"version":1,"label":label,
            "inputSchema":reference(&input),"outputSchema":reference(&resources["output"]),
            "resumeSchema":reference(&resources["resume"]),"uiSchema":{"controls":controls},
            "mediaSlots":slots,"outputSlots":[{"role":"audio","kind":"audio","minCount":1,"maxCount":16}],
            "execution":{"mode":"asynchronous","streaming":false,"cancellation":"unsupported",
            "resumable":true,"remoteIdempotency":false}});
        (declaration, input)
    };
    let standard = [
        ("generate", "生成"),
        ("cover", "翻唱"),
        ("repaint", "局部重绘"),
    ];
    let track = [
        ("extract", "提取指定轨"),
        ("lego", "续配指定轨"),
        ("complete", "多轨补全"),
    ];
    let contracts = ["turbo", "base", "xl-sft"]
        .into_iter()
        .map(|model| {
            let (operations, inputs): (Vec<_>, Vec<_>) = standard
                .iter()
                .chain(track.iter().filter(|_| model == "base"))
                .flat_map(|(name, label)| [false,true].into_iter()
                    .map(|advanced| (*name, *label, advanced)))
                .map(|(name, label, advanced)| operation(model, name, label, &resources[name], advanced))
                .unzip();
            json!({"schemaVersion":2,"localId":model,"capabilityKey":"music.generate",
            "transportSlot":"generic","modelIds":[format!("acestep-v15-{model}")],
            "configurationSchema":reference(&resources["harness"]),"operations":operations,
              "schemas":inputs.iter().chain([&resources["output"], &resources["resume"], &resources["harness"]]).collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    let declaration = json!({"schemaVersion":2,"pluginId":"local.music.acestep",
        "pluginVersion":env!("CARGO_PKG_VERSION"),"capabilityContracts":contracts});
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("capabilities.json"),
        serde_json::to_vec(&declaration).unwrap(),
    )
    .unwrap();
}
