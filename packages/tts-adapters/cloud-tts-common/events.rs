//! Frame bytes before decoding UTF-8. Only completed, non-empty streams can be committed.
use crate::options::{Failure, REPLY, STORAGE};
use alloc::{format, string::String, vec::Vec};
use base64::{engine::general_purpose::STANDARD, Engine};
use core::fmt::Write;
use serde_json::{json, Value};

#[derive(Default)]
pub struct ResultAudio {
    pub data: Vec<u8>,
    pub words: Vec<(u64, u64, String)>,
    pub characters: Option<u64>,
    pub request_id: Option<String>,
}
pub fn usage(count: Option<u64>) -> Value {
    count.map_or(Value::Null,|c|json!({"measurements":[{"metric":"characters","unit":"characters","source":"reported","amount":format!("{c}")}]}))
}
fn stamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        (ms / 60000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}
impl ResultAudio {
    pub fn caption(&self, role: &str) -> Result<String, Failure> {
        if self.words.is_empty() {
            return Err(REPLY);
        }
        let mut s = String::new();
        for (i, (start, end, text)) in self.words.iter().enumerate() {
            if role == "subtitle_srt" {
                writeln!(
                    s,
                    "{}\n{} --> {}\n{text}\n",
                    i + 1,
                    stamp(*start),
                    stamp(*end)
                )
                .map_err(|_| STORAGE)?;
            } else {
                writeln!(s, "{}", json!({"startMs":start,"endMs":end,"text":text}))
                    .map_err(|_| STORAGE)?;
            }
        }
        Ok(s)
    }
    fn audio(&mut self, encoded: &Value) -> Result<(), Failure> {
        let block = encoded.as_str().filter(|s| !s.is_empty()).ok_or(REPLY)?;
        self.data.try_reserve(block.len()).map_err(|_| STORAGE)?;
        STANDARD
            .decode_vec(block, &mut self.data)
            .map_err(|_| REPLY)
    }
    fn timestamps(&mut self, arr: &Value, qwen: bool) -> Result<(), Failure> {
        if arr.is_null() {
            return Ok(());
        }
        for w in arr.as_array().ok_or(REPLY)? {
            let ms = |k: &str| -> Result<u64, Failure> {
                let val = w[k].as_f64().filter(|n| *n >= 0.).ok_or(REPLY)?;
                Ok((val * if qwen { 1. } else { 1000. } + 0.5) as u64)
            };
            let row = if qwen {
                (ms("begin_time")?, ms("end_time")?, &w["text"])
            } else {
                (ms("startTime")?, ms("endTime")?, &w["word"])
            };
            if row.1 < row.0 {
                return Err(REPLY);
            }
            let value = (row.0, row.1, String::from(row.2.as_str().ok_or(REPLY)?));
            if self.words.last() != Some(&value) {
                self.words.push(value)
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Events {
    pending: Vec<u8>,
    message: Vec<u8>,
    qwen: bool,
    ready: bool,
    closed: bool,
    result: ResultAudio,
}
impl Events {
    pub fn new(qwen: bool) -> Self {
        Self {
            qwen,
            ..Self::default()
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            self.pending.try_reserve(part.len()).map_err(|_| STORAGE)?;
            self.pending.extend_from_slice(part);
            if self.pending.last() == Some(&b'\n') {
                self.line()?
            }
        }
        Ok(())
    }
    fn line(&mut self) -> Result<(), Failure> {
        let mut line = core::mem::take(&mut self.pending);
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        if !self.qwen {
            return if line.is_empty() {
                Ok(())
            } else {
                self.event(&line)
            };
        }
        if let Some(rest) = line.strip_prefix(b"data:") {
            if !self.message.is_empty() {
                self.message.push(b'\n')
            }
            self.message
                .extend_from_slice(rest.strip_prefix(b" ").unwrap_or(rest));
        } else if line.is_empty() && !self.message.is_empty() {
            let bytes = core::mem::take(&mut self.message);
            self.event(&bytes)?;
        } else if line.starts_with(b"event:") && line[6..].trim_ascii() == b"error" {
            return Err(REPLY);
        }
        Ok(())
    }
    fn event(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if self.closed {
            return Err(REPLY);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| REPLY)?;
        if self.qwen {
            let out = &value["output"];
            if !out.is_object() || !value["code"].is_null() {
                return Err(REPLY);
            }
            if let Some(usage) = value.get("usage").filter(|v| v.is_object()) {
                self.result.characters = usage["characters"].as_u64();
            }
            if let Some(id) = value["request_id"].as_str() {
                if self.result.request_id.as_deref().is_some_and(|s| s != id) {
                    return Err(REPLY);
                }
                self.result.request_id = Some(String::from(id))
            }
            if out["type"] == "sentence-synthesis" {
                self.result.audio(&out["audio"]["data"])?;
            }
            self.result.timestamps(&out["sentence"]["words"], true)?;
            match out["finish_reason"].as_str() {
                Some("stop") => self.closed = true,
                None | Some("null") => (),
                _ => return Err(REPLY),
            }
        } else {
            match value["event"].as_str() {
                Some("ready") if !self.ready => self.ready = true,
                Some("audio") if self.ready => self.result.audio(&value["audio"])?,
                Some("alignment") if self.ready => {
                    self.result.timestamps(&value["words"], false)?
                }
                Some("final")
                    if self.ready
                        && value["reason"] == "TTS_STREAM_FINAL_REASON_CLOSED"
                        && value["is_final"] != false =>
                {
                    self.closed = true
                }
                _ => return Err(REPLY),
            }
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<ResultAudio, Failure> {
        self.line()?;
        if !self.message.is_empty() {
            self.line()?
        }
        if !self.closed || self.result.data.is_empty() {
            return Err(REPLY);
        }
        Ok(self.result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jsonl_boundary() {
        let body="{\"event\":\"ready\"}\r\n{\"event\":\"alignment\",\"words\":[{\"word\":\"好\",\"startTime\":0.5,\"endTime\":1.12}]}\n{\"event\":\"audio\",\"audio\":\"MTI=\"}\n{\"event\":\"final\",\"reason\":\"TTS_STREAM_FINAL_REASON_CLOSED\"}";
        for split in 0..=body.len() {
            let mut ev = Events::new(false);
            ev.feed(&body.as_bytes()[..split]).unwrap();
            ev.feed(&body.as_bytes()[split..]).unwrap();
            let result = ev.finish().unwrap();
            assert_eq!(result.data, b"12");
            assert_eq!(result.words[0].0, 500);
            assert!(result
                .caption("subtitle_srt")
                .unwrap()
                .contains("00:00:01,120"));
        }
    }
    #[test]
    fn sse_boundary() {
        let body=": comment\r\ndata: {\"output\":\ndata: {\"type\":\"sentence-synthesis\",\"audio\":{\"data\":\"MQ==\"}}}\n\ndata:{\"output\":{\"type\":\"sentence-end\",\"sentence\":{\"words\":[{\"text\":\"好\",\"begin_time\":50,\"end_time\":60}]}},\"usage\":{\"characters\":2}}\n\ndata: {\"output\":{\"type\":\"sentence-synthesis\",\"audio\":{\"data\":\"Mg==\"}}}\n\ndata:{\"output\":{\"type\":\"sentence-end\"},\"usage\":{\"characters\":4}}\r\n\r\ndata:{\"output\":{\"finish_reason\":\"stop\",\"audio\":{\"url\":\"https://invalid/ignore\"}},\"usage\":{\"characters\":5}}";
        let mut ev = Events::new(true);
        for block in body.as_bytes().chunks(1) {
            ev.feed(block).unwrap()
        }
        let result = ev.finish().unwrap();
        assert_eq!(result.data, b"12");
        assert_eq!(result.words[0].0, 50);
        assert_eq!(usage(result.characters)["measurements"][0]["amount"], "5");
        assert!(usage(None).is_null());
        assert_eq!(usage(Some(0))["measurements"][0]["amount"], "0");
    }
    #[test]
    fn reject_incomplete() {
        for (q, s) in [
            (
                false,
                "{\"event\":\"ready\"}\n{\"event\":\"audio\",\"audio\":\"MQ==\"}",
            ),
            (false, "{\"event\":\"error\"}"),
            (
                false,
                "{\"event\":\"ready\"}\n{\"event\":\"audio\",\"audio\":\"??\"}",
            ),
            (true, "data:{\"output\":{\"type\":\"sentence-end\"}}\n\n"),
            (true, "data:{\"output\":{\"finish_reason\":\"stop\"}}"),
            (true, "data: {\"code\":\"bad\"}"),
        ] {
            let mut ev = Events::new(q);
            assert!(ev.feed(s.as_bytes()).and_then(|_| ev.finish()).is_err());
        }
    }
}
