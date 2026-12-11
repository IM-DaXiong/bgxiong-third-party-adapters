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

fn analysis_operation(model: &str, name: &str, label: &str, resume: &Value) -> (Value, Value, Value) {
    let operation = format!("local.music.acestep/music.{name}");
    let formatting = name == "format-text";
    let example = name == "random-example";
    let mut properties = json!({"schemaVersion":{"const":1}});
    let mut controls = Vec::new();
    if formatting {
        for (key, label) in [("prompt", "曲风描述"), ("lyrics", "歌词")] {
            properties[key] = json!({"type":"string","minLength":1,"maxLength":16000});
            controls.push(json!({"fieldPointer":format!("/{key}"),"widget":"multiline",
                "label":label,"description":"","group":"创作内容"}));
        }
        properties["rewriteLyrics"] = json!({"type":"boolean","default":false});
        controls.push(json!({"fieldPointer":"/rewriteLyrics","widget":"toggle",
            "label":"改写歌词","description":"","group":"创作内容"}));
    } else if example {
        properties["sampleMode"] = json!({"type":"string","enum":["简易","自定义"],"default":"简易"});
        controls.push(json!({"fieldPointer":"/sampleMode","widget":"select","label":"示例方式",
            "description":"","group":"创作内容"}));
    } else {
        properties["sourceAudio"] = json!({"type":"string","minLength":1});
    }
    if !example && name != "audio-codes" {
        let planner = quality::fields(model, "generate").find(|field| field["key"] == "plannerModel")
            .expect("composition model selector");
        properties["quality"] = json!({"type":"object","additionalProperties":false,
            "properties":{"plannerModel":planner["schema"]}});
        controls.push(json!({"fieldPointer":"/quality/plannerModel","widget":"select",
            "label":planner["label"],"description":"","group":planner["group"]}));
    }
    let mut input_document = json!({
        "$id":format!("https://bgxiong.local/ace-step/{model}/{name}.input.schema.json"),
        "type":"object","required":if formatting || example {json!(["schemaVersion"])}
            else {json!(["schemaVersion","sourceAudio"])},
        "properties":properties,
        "additionalProperties":false,"$defs":{"bgx-workbench-operation":{"const":operation}}
    });
    if formatting {
        input_document["anyOf"] = json!([{"required":["prompt"]},{"required":["lyrics"]}]);
    }
    let input = schema(input_document.to_string());
    let kind = match name { "audio-analysis" => "analysis", "audio-codes" => "codes",
                            "random-example" => "example", _ => "format" };
    let mut result_properties = json!({"schemaVersion":{"const":1},"kind":{"const":kind},
        "audioCodes":{"type":"string","minLength":1,"maxLength":200000}});
    if name == "audio-analysis" {
        for key in ["caption","lyrics","key","timeSignature","language"] {
            result_properties[key] = json!({"type":"string"});
        }
        for key in ["bpm","durationSec"] {
            result_properties[key] = json!({"type":["number","null"],"exclusiveMinimum":0});
        }
    }
    if formatting || example {
        result_properties = json!({"schemaVersion":{"const":1},"kind":{"const":kind},
            "caption":{"type":"string"},"lyrics":{"type":"string"}});
    }
    let output = schema(json!({
        "$id":format!("https://bgxiong.local/ace-step/{name}.output.schema.json"),"type":"object",
        "properties":result_properties,"required":if formatting || example {json!(["schemaVersion","kind","caption","lyrics"])}
            else {json!(["schemaVersion","kind","audioCodes"])},
        "additionalProperties":false
    }).to_string());
    let mut declaration = json!({"id":format!("{operation}.{model}"),"version":1,"label":label,
        "inputSchema":reference(&input),"outputSchema":reference(&output),"resumeSchema":reference(resume),
        "uiSchema":{"controls":controls},
        "mediaSlots":if formatting || example {json!([])} else {json!([{"role":"source","inputPointer":"/sourceAudio","mediaKind":"audio",
            "minCount":1,"maxCount":1}])},"outputSlots":[],
        "execution":{"mode":if example {"synchronous"} else {"asynchronous"},"streaming":false,"cancellation":"unsupported",
            "resumable":!example,"remoteIdempotency":false}});
    if example {
        declaration["resumeSchema"] = Value::Null;
    }
    (declaration, input, output)
}

fn main() {
    println!("cargo:rerun-if-changed=../companion/quality-fields.json");
    println!("cargo:rerun-if-changed=../companion/generation-models.json");
    println!("cargo:rerun-if-changed=src/quality.rs");
    println!("cargo:rerun-if-env-changed=BGX_ACE_STEP_SDK_SOURCE");
    let sdk = env::var_os("BGX_ACE_STEP_SDK_SOURCE").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../../../../bgxiong-adapter-sdk")
    });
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
    let mut candidate_output: Value = serde_json::from_str(resources["output"]["schemaJson"].as_str().unwrap()).unwrap();
    candidate_output["$id"] = json!("https://bgxiong.local/ace-step/candidates.output.schema.json");
    candidate_output["properties"]["candidates"] = json!({"type":"array","maxItems":16,"items":{
        "type":"object","additionalProperties":false,"required":["outputId"],"properties":{
            "outputId":{"type":"string","minLength":1},"audioCodes":{"type":"string"},
            "lyricsLrc":{"type":"string"},"alignmentUnavailable":{"type":"boolean"},
            "qualityScore":{"type":"object","additionalProperties":false,"required":["overall","conditions"],
                "properties":{"overall":{"type":"number","minimum":0,"maximum":1},
                    "conditions":{"type":"object","additionalProperties":{"type":"number","minimum":0,"maximum":1}}}},
            "alignmentScores":{"type":"object","additionalProperties":false,"properties":{
                "planner":{"type":"number"},"diffusion":{"type":"number"}}}
        }
    }});
    resources.insert("candidateOutput".into(), schema(candidate_output.to_string()));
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
            let mut old_quality = if name == "generate" {
                json!({"planning":false,"planMetadata":false,"planStyle":false,"planLanguage":false})
            } else { json!({}) };
            for (digest, historical_quality) in previous_quality.get(&operation_id).into_iter().flatten() {
                document["$defs"][format!("bgx-compatible-input-{digest}")] =
                    compatible_quality(historical_quality);
            }
            if supported.iter().any(|field| field["key"] == "inferenceSteps") {
                old_quality["inferenceSteps"] = json!(quality::TURBO_STEPS);
            }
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
            "inputSchema":reference(&input),"outputSchema":reference(&resources[if advanced { "candidateOutput" } else { "output" }]),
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
    let contracts = quality::models()
        .into_iter()
        .map(|profile| {
            let model = profile["variant"].as_str().expect("declared DiT variant");
            let (mut operations, mut inputs): (Vec<_>, Vec<_>) = standard
                .iter()
                .chain(track.iter().filter(|_| profile["trackOperations"] == true))
                .flat_map(|(name, label)| [false,true].into_iter()
                    .map(|advanced| (*name, *label, advanced)))
                .map(|(name, label, advanced)| operation(model, name, label, &resources[name], advanced))
                .unzip();
            for (name, label) in [("audio-analysis", "音频分析"), ("audio-codes", "提取语义码"),
                                  ("format-text", "整理词曲"), ("random-example", "随机示例")] {
                let (declaration, input, output) = analysis_operation(model, name, label, &resources["resume"]);
                operations.push(declaration);
                inputs.extend([input, output]);
            }
            json!({"schemaVersion":2,"localId":model,"capabilityKey":"music.generate",
            "transportSlot":"generic","modelIds":[format!("acestep-v15-{model}")],
            "configurationSchema":reference(&resources["harness"]),"operations":operations,
              "schemas":inputs.iter().chain([&resources["output"], &resources["candidateOutput"], &resources["resume"], &resources["harness"]]).collect::<Vec<_>>()})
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
