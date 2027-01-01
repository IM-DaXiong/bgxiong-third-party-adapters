use super::*;

const CHAT_INPUT: &str = include_str!(
    "../../../../../bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe-policy.input.schema.json"
);
const CHAT_OUTPUT: &str = include_str!(
    "../../../../../bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe-policy.output.schema.json"
);
const DICTATION_INPUT: &str = include_str!(
    "../../../../../bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe-policy-v2.input.schema.json"
);
const DICTATION_OUTPUT: &str = include_str!(
    "../../../../../bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe-policy-v2.output.schema.json"
);
const CONFIGURATION: &str = include_str!(
    "../../../../../bgxiong-adapter-sdk/profiles/speech-analysis-v1/transcribe-policy.configuration.schema.json"
);
pub(super) const CAPABILITY: &str = "speech.transcribe.policy";
pub(super) const OPERATION: &str = "std/speech.transcribe.policy";

pub(super) fn max_samples(model: Model) -> usize {
    match model {
        Model::Paraformer | Model::Fun => 4_800_000,
        Model::Qwen => 3_520_000,
    }
}

fn operation(version: u8, input: &Value, output: &Value) -> Value {
    json!({
        "id": OPERATION, "version": version,
        "label": "语音转写策略", "inputSchema": reference(input),
        "outputSchema": reference(output), "resumeSchema": null,
        "uiSchema": {"controls": []}, "mediaSlots": [], "outputSlots": [],
        "execution": {"mode": "synchronous", "streaming": false,
            "cancellation": "unsupported", "resumable": false, "remoteIdempotency": false}
    })
}

pub(super) fn attach_contract(root: &mut Value, model: Model) {
    let (chat_in, chat_out) = (schema(CHAT_INPUT), schema(CHAT_OUTPUT));
    let (dictation_in, dictation_out) = (schema(DICTATION_INPUT), schema(DICTATION_OUTPUT));
    let configuration = schema(CONFIGURATION);
    let contract = json!({
        "schemaVersion": 2, "localId": "transcription-policy",
        "capabilityKey": CAPABILITY, "transportSlot": "generic",
        "modelIds": [model.id()], "configurationSchema": reference(&configuration),
        "operations": [operation(1, &chat_in, &chat_out), operation(2, &dictation_in, &dictation_out)],
        "schemas": [chat_in, chat_out, configuration, dictation_in, dictation_out]
    });
    root["capabilityContracts"]
        .as_array_mut()
        .expect("ASR contracts")
        .push(contract);
}

// Policy negotiation is local. The recorder owns the pause threshold and segment
// limit. Never shorten a requested segment silently or fall back to timed flushes.
pub(super) fn submit(model: Model, payload: &Value) -> Result<Value, Failure> {
    let invalid = || Failure::new("INVALID_INPUT", "百炼识别策略请求不符");
    let input = &payload["input"];
    if payload["schemaVersion"] != 2
        || payload["modelId"] != model.id()
        || payload["configuration"] != json!({})
        || payload["uploads"] != json!([])
        || payload["media"] != json!([])
        || input["schemaVersion"] != payload["operationVersion"]
    {
        return Err(invalid());
    }
    let limit = max_samples(model) as u64;
    let (input_schema, strategy, samples) = match (
        payload["operationVersion"].as_u64(),
        input["usage"].as_str(),
    ) {
        (Some(1), Some("chatMessage")) if input.as_object().is_some_and(|o| o.len() == 2) => {
            (CHAT_INPUT, "wholeFile", limit)
        }
        (Some(2), Some("continuousDictation"))
            if input.as_object().is_some_and(|o| o.len() == 3) =>
        {
            let samples = input["segmentMaxSamples"]
                .as_u64()
                .filter(|n| (1..=limit).contains(n))
                .ok_or_else(invalid)?;
            (DICTATION_INPUT, "pauseBoundedFile", samples)
        }
        _ => return Err(invalid()),
    };
    if payload["inputSchemaDigest"] != schema(input_schema)["digest"] {
        return Err(invalid());
    }
    let data = json!({"schemaVersion":input["schemaVersion"], "usage":input["usage"],
                      "strategy":strategy, "maxBatchSamples":samples});
    Ok(
        json!({"kind":"completed","vendorTaskId":null,"data":data,"outputs":[],"appliedParams":null,"usage":null}),
    )
}
