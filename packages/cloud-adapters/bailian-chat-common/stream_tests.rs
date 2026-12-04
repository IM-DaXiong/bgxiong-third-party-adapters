use super::*;
use bgx_adapter_v2_sdk::HostPortCallV2;

#[derive(Default)]
struct RecordedStream {
    model: String,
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
