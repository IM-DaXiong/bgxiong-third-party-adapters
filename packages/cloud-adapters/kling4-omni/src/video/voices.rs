use super::*;
use alloc::vec;

pub(super) fn declare(map: &mut serde_json::Map<String, Value>) {
    for n in 1..=MAX_VOICES {
        map.insert(
            format!("useVoice{n}"),
            json!({"type":"boolean","default":false}),
        );
        map.insert(
            format!("voiceChoice{n}"),
            json!({"type":"string","maxLength":256}),
        );
    }
}

pub(super) fn controls(ui: &mut Value) {
    let mut dynamic = Vec::new();
    let controls = ui["controls"].as_array_mut().unwrap();
    for n in 1..=MAX_VOICES {
        let toggle = format!("/useVoice{n}");
        let choice = format!("/voiceChoice{n}");
        controls.push(crate::contracts::control(
            &toggle,
            "toggle",
            &format!("使用音色 {n}"),
            None,
        ));
        controls.push(crate::contracts::control(
            &choice,
            "select",
            &format!("音色 @voice_{n}"),
            None,
        ));
        dynamic.push(json!({"fieldPointer":choice,"enabledBy":toggle}));
    }
    ui["dynamicOptions"] = json!(dynamic);
}

fn valid_id(id: &str) -> bool {
    valid_vendor_id(id)
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn parse_page(value: &Value, group: &str, out: &mut BTreeSet<String>) -> Result<usize> {
    if value["code"] != 0 {
        return Err(malformed());
    }
    let rows = value["data"].as_array().ok_or_else(malformed)?;
    for row in rows {
        if let Some(voices) = row["task_result"]["voices"].as_array() {
            for v in voices {
                let Some(id) = v["voice_id"].as_str().filter(|s| valid_id(s)) else {
                    continue;
                };
                let name: String = v["voice_name"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(64)
                    .collect();
                out.insert(format!("{group} · {name} · {id}"));
            }
        }
    }
    Ok(rows.len())
}

fn list(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for (endpoint, group) in [("custom-voices", "自定义"), ("presets-voices", "预置")] {
        for page in 1..=1000 {
            let auth = authorization(h, p)?;
            let res = http(
                h,
                r,
                "GET",
                format!(
                    "{}/v1/general/{endpoint}?pageNum={page}&pageSize=100",
                    auth.base_url
                ),
                json!({"kind":"none"}),
                Some(auth.authorization),
            );
            let Ok(res) = res else { break };
            if res["status"] != 200 {
                break;
            }
            let Ok(data) = response_json(&res) else { break };
            if !matches!(parse_page(&data, group, &mut out), Ok(100)) {
                break;
            }
        }
    }
    Ok(out)
}

pub(crate) fn options(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<Value> {
    let (mode, _) = selected_mode(p, true).ok_or_else(malformed)?;
    if p["modelId"] != modes::STANDARD
        || !mode.supports_multimodal_extras()
        || p["capabilityKey"] != "video.generate"
    {
        return Err(malformed());
    }
    let choices = list(h, r, p)?;
    let fields: Vec<_> = (1..=MAX_VOICES)
        .map(|n| {
            let mut field = json!({"fieldPointer":format!("/voiceChoice{n}"),"choices":choices});
            if choices.is_empty() {
                field["reason"] = json!("未读取到音色，请检查账号并刷新")
            }
            field
        })
        .collect();
    Ok(json!({"kind":"operation_form_options","fields":fields}))
}

pub(super) fn selected(
    input: &Value,
) -> core::result::Result<Vec<(String, String)>, (&'static str, &'static str)> {
    let mut out = vec![];
    for n in 1..=MAX_VOICES {
        if input[format!("useVoice{n}")] != true {
            continue;
        }
        let id = input[format!("voiceChoice{n}")]
            .as_str()
            .and_then(|s| s.rsplit_once(" · "))
            .map(|(_, id)| id)
            .filter(|s| valid_id(s))
            .ok_or(("/voiceIds", "请选择已启用的音色"))?;
        out.push((format!("voice_{n}"), id.to_string()));
    }
    Ok(out)
}

pub(super) fn verify(h: &mut dyn Host, r: &Invocation, p: &Value) -> Result<()> {
    let input = &p["input"];
    if !(1..=MAX_VOICES).any(|n| input[format!("useVoice{n}")] == true) {
        return Ok(());
    }
    let choices = list(h, r, p)?;
    for n in 1..=MAX_VOICES {
        if input[format!("useVoice{n}")] == true
            && !choices.contains(input[format!("voiceChoice{n}")].as_str().unwrap_or(""))
        {
            return Err(invalid("音色已变化，请刷新后重新选择"));
        }
    }
    Ok(())
}

#[test]
fn voice_choices_use_server_ids_and_keep_slot_numbers() {
    let mut rows = BTreeSet::new();
    let value = json!({"code":0,"data":[{"task_result":{"voices":[{"voice_name":"甲 · 乙","voice_id":"v1"},{"voice_name":"甲 · 乙","voice_id":"v2"},{"voice_id":"bad id"}]}}]});
    assert_eq!(parse_page(&value, "预置", &mut rows).ok(), Some(1));
    assert_eq!(rows.len(), 2);
    assert_eq!(
        selected(&json!({"voiceChoice1":"stale","useVoice2":true,"voiceChoice2":rows.first()}))
            .unwrap(),
        vec![("voice_2".into(), "v1".into())]
    );
    assert!(selected(&json!({"useVoice1":true})).is_err());
}
