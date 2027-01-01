//! Offline SDK provisioning check of a generated package. Never downloads content.
use bgx_adapter_v2_validator::provisioning::{plan, Selection};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
};

fn main() {
    let mut args = env::args_os().skip(1).peekable();
    assert!(args.peek().is_some(), "expected paths to provisioning.json");
    for file in args {
        let path = PathBuf::from(file);
        let dir = path.parent().unwrap();
        let raw = fs::read(&path).unwrap();
        let doc: Value = serde_json::from_slice(&raw).unwrap();
        let bundle: &Value = &doc["bundle"];
        assert_eq!(
            &serde_json::from_slice::<Value>(
                &fs::read(dir.join("adapter-pack/tts-bundle.json")).unwrap()
            )
            .unwrap(),
            bundle
        );
        let plugin = bundle["packageId"].as_str().unwrap();
        let version = bundle["version"].as_str().unwrap();
        let name = format!("{plugin}-{version}.provisioning.json");
        let outer = dir.parent().unwrap().parent().unwrap().join(name);
        assert_eq!(
            raw,
            fs::read(outer).expect("external provisioning descriptor")
        );
        for combination in doc["combinations"].as_array().unwrap() {
            let choice = Selection {
                model: combination["modelId"].as_str().unwrap(),
                runtime: combination["runtimeId"].as_str().unwrap(),
                profile: combination["profile"].as_str().unwrap(),
                device: combination["device"].as_str().unwrap(),
                os: "windows",
                arch: "x86_64",
            };
            let fresh = plan(&doc, &choice, |_, _| false).unwrap();
            let cached = plan(&doc, &choice, |_, _| true).unwrap();
            assert_eq!(cached.missing_bytes, 0);
            let runtime = bundle["runtimes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == choice.runtime)
                .unwrap();
            let model = bundle["models"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["modelId"] == choice.model)
                .unwrap();
            let profile = runtime["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["id"] == choice.profile);
            let ids: BTreeSet<&str> = [Some(runtime), Some(model), profile]
                .into_iter()
                .flatten()
                .flat_map(|item| item["resourceIds"].as_array().into_iter().flatten())
                .map(|id| id.as_str().unwrap())
                .collect();
            assert_eq!(
                fresh.resources.keys().copied().collect::<BTreeSet<_>>(),
                ids
            );
            let distinct: BTreeMap<&str, u64> = bundle["resources"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| ids.contains(r["id"].as_str().unwrap()))
                .map(|r| {
                    (
                        r["sha256"].as_str().unwrap(),
                        r["byteLength"].as_str().unwrap().parse().unwrap(),
                    )
                })
                .collect();
            assert_eq!(fresh.missing, distinct);
            assert_eq!(fresh.missing_bytes, distinct.values().sum::<u64>());
            assert!(fresh.missing_bytes > 0);
            for (sha, size) in &fresh.missing {
                let partial = plan(&doc, &choice, |key, n| key != *sha || n != *size).unwrap();
                assert_eq!(partial.missing_bytes, *size);
            }
            let mut bad = doc.clone();
            bad["bundle"]["runtimes"][0]["pythonAbi"] = Value::String("legacy".into());
            assert!(plan(&bad, &choice, |_, _| panic!(
                "invalid graph reached inventory"
            ))
            .is_err());
            println!(
                "{plugin} {version} {} {} resources {} bytes (cached 0)",
                choice.model,
                fresh.resources.len(),
                fresh.missing_bytes
            );
        }
    }
}
