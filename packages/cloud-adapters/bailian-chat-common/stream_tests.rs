use super::*;
use bgx_adapter_v2_sdk::HostPortCallV2;

#[derive(Default)]
struct RecordedStream {
    model: String,
    reasoning_effort: Option<String>,
    partial: String,
    reads: usize,
    opens: usize,
    closed: bool,
}

impl Host for RecordedStream {
    fn call(&mut self, call: HostPortCallV2) -> Result<Value, host::HostError> {
        let call = serde_json::to_value(call).unwrap();
        let args = &call["args"];
        match call["method"].as_str().unwrap() {
            "host-http-stream.open" => {
                self.opens += 1;
                let bytes: Vec<u8> = serde_json::from_value(args["plan"]["body"]["bytes"].clone()).unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body["stream"], true);
                assert_eq!(body["stream_options"]["include_usage"], true);
                self.model = body["model"].as_str().unwrap().to_owned();
                self.reasoning_effort = body["reasoning_effort"].as_str().map(str::to_owned);
                assert!(body.get("thinking_budget").is_none());
                if self.model == "auto" {
                    assert!(body.get("enable_thinking").is_none());
                    self.model = "qwen4-max".into();
                }
                Ok(json!({"streamId":"fixture","status":200,"headers":[]}))
            }
            "host-http-stream.read" => {
                self.reads += 1;
                let wire = match self.reads {
                    1 => format!("data: {}\n\n", json!({"id":"r","model":self.model,"choices":[
                        {"index":0,"delta":{"role":"assistant","content":"第一段"},"finish_reason":null}]})),
                    2 => {
                        assert_eq!(self.partial, "第一段");
                        format!("data: {}\n\ndata: [DONE]\n\n", json!({"id":"r","model":self.model,
                            "choices":[{"index":0,"delta":{"content":"第二段"},"finish_reason":"stop"}],
                            "usage":{"prompt_tokens":3,"completion_tokens":6,"total_tokens":9}}))
                    }
                    _ => panic!("read after EOF"),
                };
                Ok(json!({"bytes":wire.into_bytes(),"eof":self.reads == 2}))
            }
            "host-stream.emit-event" => {
                let payload = &args["event"]["payload"];
                assert_eq!(payload["channel"], "answer");
                self.partial.push_str(payload["text"].as_str().unwrap());
                Ok(Value::Null)
            }
            "host-http-stream.close" => {
                self.closed = true;
                Ok(Value::Null)
            }
            other => panic!("unexpected host call {other}"),
        }
    }
}

#[test]
fn declared_thinking_levels_are_sent_to_the_managed_http_port() {
    let origin = if valid_origin(PLAN_ORIGIN) { PLAN_ORIGIN } else { "https://dashscope.aliyuncs.com" };
    for model in MODELS {
        let capability = contract(model);
        let operation = &capability["operations"][0];
        let input_schema: Value = serde_json::from_str(capability["schemas"][0]["schemaJson"].as_str().unwrap()).unwrap();
        let effort = input_schema.pointer("/properties/parameters/properties/effort");
        let expected = match model.id {
            "qwen4-max" => json!(["low", "high", "xhigh"]),
            "qwen3.8-max" | "qwen3.8-flash" => json!(["low", "medium", "xhigh"]),
            "auto" => {
                assert!(effort.is_none());
                assert_eq!(operation["uiSchema"]["controls"], json!([]));
                continue;
            }
            _ => unreachable!(),
        };
        let effort = effort.unwrap();
        assert_eq!(effort["enum"], expected);
        assert_eq!(effort["default"], expected[1]);
        assert!(operation["uiSchema"]["controls"].as_array().unwrap().iter().any(|control|
            control["fieldPointer"] == "/parameters/effort" && control["widget"] == "select"));
        let mut payload = json!({"modelId":model.id,"operationId":model.operation,"media":[],
            "configuration":{"endpointBaseUrl":origin,"credentialRef":"fixture"},
            "input":{"messages":[{"role":"user","content":"测试"}],"parameters":{"thinking":true}}});
        for level in effort["enum"].as_array().unwrap() {
            payload["input"]["parameters"]["effort"] = level.clone();
            let request: Invocation = serde_json::from_value(json!({"protocolVersion":2,"operation":"submit",
                "profileId":"fixture","bindingId":"fixture","capabilitySlot":"text","requestId":"one","budgetMs":60000,
                "payloadJson":payload.to_string(),"negotiatedVersion":2,"enabledFeatures":["stream-events-v1"]})).unwrap();
            let mut stream = RecordedStream::default();
            let response = Qwen::invoke(request, &mut stream);
            assert!(serde_json::to_value(response).unwrap()["error"].is_null());
            assert_eq!(stream.opens, 1);
            assert_eq!(stream.reasoning_effort.as_deref(), level.as_str());
        }
        payload["input"]["parameters"]["effort"] = json!("max");
        assert!(request_body(&payload, |_,_| unreachable!()).is_err());
        payload["input"]["parameters"]["effort"] = expected[1].clone();
        payload["input"]["parameters"]["thinking"] = json!(false);
        assert!(request_body(&payload, |_,_| unreachable!()).is_err());
    }
}

#[test]
fn every_declared_model_delivers_text_before_final_usage() {
    let origin = if valid_origin(PLAN_ORIGIN) { PLAN_ORIGIN } else { "https://dashscope.aliyuncs.com" };
    let request: Invocation = serde_json::from_value(json!({"protocolVersion":2,"operation":"submit",
        "profileId":"fixture","bindingId":"fixture","capabilitySlot":"text","requestId":"one","budgetMs":60000,
        "payloadJson":"{}","negotiatedVersion":2,"enabledFeatures":["stream-events-v1"]})).unwrap();
    for model in MODELS {
        let payload = json!({"modelId":model.id,"operationId":model.operation,"media":[],
            "configuration":{"endpointBaseUrl":origin,"credentialRef":"fixture"},
            "input":{"messages":[{"role":"user","content":"测试"}],"parameters":{}}});
        let mut stream = RecordedStream::default();
        let result = submit(&mut stream, &request, &payload).unwrap();
        assert_eq!(result["outputs"][0]["text"], "第一段第二段");
        assert_eq!(result["data"]["finishReason"], "stop");
        assert_eq!(result["usage"]["measurements"][1]["amount"], "6");
        assert_eq!(stream.opens, 1);
        assert!(stream.closed);
    }
}
