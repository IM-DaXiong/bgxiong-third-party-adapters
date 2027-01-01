fn validate_contract(input: &OperationSubmitV2) -> Outcome<()> {
    let contract = &capabilities()["capabilityContracts"][0];
    if input.r#operation_version != 3
        || contract["operations"][0]["inputSchema"]["digest"] != input.r#input_schema_digest
        || contract["modelIds"][0] != input.r#model_id
    {
        return Err(fail("INVALID_INPUT", "Invalid speech contract identity"));
    }
    if [
        "referenceImage",
        "referenceVideoUrl",
        "contentAttribution",
        "outputs",
        "watermark",
        "referenceItems",
        "loudness",
    ]
    .iter()
    .any(|name| input.r#input.contains_key(*name))
    {
        return Err(fail("UNSUPPORTED_FEATURE", "Unsupported speech parameter"));
    }
    let port = input
        .r#configuration
        .get("origin")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix("http://127.0.0.1:"))
        .and_then(|s| s.parse::<u16>().ok());
    if port.unwrap_or_default() == 0 {
        return Err(fail("INVALID_INPUT", "Invalid managed speech endpoint"));
    }

    Ok(())
}

#[cfg(test)]
mod upgrade_contract_tests {
    use super::*;

    #[test]
    fn validates_operation_and_loopback_before_dispatch() {
        let schema = capabilities()["capabilityContracts"][0]["operations"][0]["inputSchema"]
            ["digest"]
            .clone();
        let request = json!({
            "schemaVersion":2,"modelId":MODEL_ID,"capabilityKey":"audio.synthesize",
            "operationId":"std/speech.synthesize","operationVersion":3,"inputSchemaDigest":schema,
            "configuration":{"schemaVersion":1,"origin":"http://127.0.0.1:26117","instanceId":"example","credentialSlot":"none"},
            "input":{"schemaVersion":1,"mode":"plain","text":"Hello"},"media":[],"uploads":[]
        });
        let check =
            |payload: Value| validate_contract(&serde_json::from_value(payload).unwrap()).is_ok();
        assert!(check(request.clone()));
        for (pointer, value) in [
            ("/modelId", json!("different")),
            ("/operationVersion", json!(1)),
            ("/inputSchemaDigest", json!("a".repeat(64))),
            ("/configuration/origin", json!("http://127.0.0.1:70/path")),
            ("/configuration/origin", json!("http://example.test")),
        ] {
            let mut bad = request.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(!check(bad));
        }
        let mut bad = request;
        bad["input"]["referenceImage"] = json!({"mediaId":"image"});
        assert!(!check(bad));
    }

    #[test]
    fn seed_boundaries_are_unchanged() {
        for value in [0u64, 4294967295] {
            assert_eq!(
                optional_seed(&json!({"seed":value.to_string()})).ok(),
                Some(Some(value))
            );
        }
        assert!(optional_seed(&json!({"seed":"4294967296"})).is_err());
        assert!(optional_seed(&json!({"seed":null})).is_err());
    }
}
