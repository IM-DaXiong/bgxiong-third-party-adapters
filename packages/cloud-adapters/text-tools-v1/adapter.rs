use alloc::string::{String, ToString};
use serde_json::{json, Value};
#[path = "text_tools.rs"]
mod text_tools;
pub use text_tools::{decode_turn, resolve_media, Wire};

pub fn data_url_source(url: &str) -> Result<Value, String> {
    let (mime, data) = url
        .strip_prefix("data:")
        .and_then(|s| s.split_once(";base64,"))
        .ok_or("invalid leased image data")?;
    Ok(json!({"type":"base64","media_type":mime,"data":data}))
}

pub fn check_media(
    turn: &Value,
    images: (usize, usize),
    videos: (usize, usize),
) -> Result<(), String> {
    let mut counts = [0usize; 2];
    let mut inspect = |block: &Value| -> Result<(), String> {
        let (index, limits) = match block["type"].as_str() {
            Some("image") => (0, images),
            Some("video") => (1, videos),
            _ => return Ok(()),
        };
        counts[index] += 1;
        if counts[index] > limits.0 {
            return Err("Model attachment count exceeded".into());
        }
        let source = &block["source"];
        match source["type"].as_str() {
            Some("media") => Ok(()),
            Some("url")
                if source["url"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("https://")) =>
            {
                Ok(())
            }
            Some("base64")
                if source["data"]
                    .as_str()
                    .is_some_and(|data| data.len() <= 4 * limits.1.div_ceil(3)) =>
            {
                Ok(())
            }
            _ => Err("Invalid or oversized agent attachment".into()),
        }
    };
    for message in turn["messages"].as_array().into_iter().flatten() {
        for block in message["content"].as_array().into_iter().flatten() {
            inspect(block)?;
            if block["type"] == "tool_result" {
                for part in block["content"].as_array().into_iter().flatten() {
                    inspect(part)?;
                }
            }
        }
    }
    Ok(())
}

pub fn request(wire: Wire, model: &str, turn: &Value, maximum: u64) -> Result<Value, String> {
    if turn["maxTokens"].as_u64().is_some_and(|n| n > maximum) {
        return Err("Requested output exceeds model maximum".into());
    }
    let mut body = text_tools::request(wire, model, turn)?;
    if wire == Wire::Anthropic && turn.get("maxTokens").is_none() {
        body["max_tokens"] = json!(32768);
    }
    Ok(body)
}

fn completed(data: Value) -> Value {
    json!({"kind":"completed","vendorTaskId":null,"appliedParams":null,
        "outputs":[{"kind":"text","role":"answer","text":"OK"}],"data":data,"usage":null})
}

pub fn measured(body: &Value) -> Value {
    use alloc::format;
    use sha2::{Digest, Sha256};
    let bytes = body.to_string();
    let digest: String = Sha256::digest(bytes.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    completed(json!({"requestBytes":bytes.len(),"requestSha256":digest}))
}

pub fn prepared(body: &Value) -> Value {
    completed(json!({"requestBody":body.to_string()}))
}

pub fn completed_turn(wire: Wire, response: &Value, status: u64) -> Result<Value, String> {
    Ok(completed(
        json!({"agentTurnJson":text_tools::reply(wire,response)?.to_string(),"httpStatus":status}),
    ))
}

pub fn input_schema(
    original: &str,
    tokens: u64,
    max_images: usize,
    max_image_bytes: usize,
) -> String {
    let mut input: Value = serde_json::from_str(original).expect("authored text input");
    let turn: Value =
        serde_json::from_str(include_str!("agent-turn.schema.json")).expect("SDK tool profile");
    input["properties"]["agentTurn"] = turn;
    let ordinary = input
        .as_object_mut()
        .unwrap()
        .remove("required")
        .expect("ordinary required fields");
    input["oneOf"] = json!([
        {"required":ordinary,"not":{"required":["agentTurn"]}},
        {"required":["agentTurn"],"not":{"anyOf":[{"required":["messages"]},{"required":["parameters"]}]}}
    ]);
    input["$defs"]["agentLimits"] = json!({"properties":{
        "maxOutputTokens":{"const":tokens},"defaultOutputTokens":{"const":32768},"contextWindowTokens":{"const":1000000}, "maxImageBytes":{"const":max_image_bytes},"maxImages":{"const":max_images}
    }});
    input.to_string()
}

pub fn output_schema(original: &str) -> String {
    let ordinary: Value = serde_json::from_str(original).expect("authored text response");
    json!({"oneOf":[ordinary,
        {"type":"object","required":["requestBytes","requestSha256"],"properties":{"requestBytes":{"type":"integer"},"requestSha256":{"type":"string","pattern":"^[a-f0-9]{64}$"}},"additionalProperties":false},
        {"type":"object","required":["requestBody"],"properties":{"requestBody":{"type":"string"}},"additionalProperties":false},
        {"type":"object","required":["httpStatus","agentTurnJson"],"properties":{
            "httpStatus":{"type":"integer","minimum":100,"maximum":599},
            "agentTurnJson":{"type":"string"},"retryAfterSecs":{"type":"integer","minimum":0},
            "errorMessage":{"type":"string"}},"additionalProperties":false}
    ]}).to_string()
}

pub fn http_error(status: u64, headers: &Value, message: &str) -> Value {
    let mut data = json!({"agentTurnJson":"{}","httpStatus":status,"errorMessage":message});
    if let Some(delay) = headers
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| {
            h["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case("retry-after"))
        })
        .and_then(|h| h["value"].as_str()?.trim().parse::<u64>().ok())
    {
        data["retryAfterSecs"] = json!(delay);
    }
    completed(data)
}
