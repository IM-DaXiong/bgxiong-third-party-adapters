use super::*;
use bgx_adapter_v2_sdk::{host::HostError, HostPortCallV2};
use serde_json::{json, Value};

fn sample(seconds: usize) -> Vec<u8> {
    let mut bytes =
        b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data"
            .to_vec();
    bytes.extend(((seconds * 8000) as u32).to_le_bytes());
    bytes.resize(44 + seconds * 8000, 128);
    bytes[4..8].copy_from_slice(&((seconds * 8000 + 36) as u32).to_le_bytes());
    bytes
}
#[test]
fn wav_and_mp3_timing() {
    assert_eq!(duration(&sample(2), true), Some(2000));
    assert_eq!(duration(b"RIFF", true), None);
    let mut frame = vec![0xff, 0xfb, 0x90, 0];
    frame.resize(417, 0);
    assert_eq!(duration(&frame.repeat(100), false), Some(2612));
    assert_eq!(duration(&frame[..20], false), None);
}
#[test]
fn supported_modes_expose_ordered_audio() {
    for c in crate::video::capabilities() {
        let op = &c["operations"][0];
        let slots: Vec<_> = op["mediaSlots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["mediaKind"] == "audio")
            .collect();
        let id = c["localId"].as_str().unwrap();
        let edit = id.ends_with("-edit");
        let extend = id == "wan3-extend";
        if !id.ends_with("-reference") && !edit && !extend {
            assert!(slots.is_empty());
            continue;
        }
        let max = if id.starts_with("wan3-") {
            5
        } else {
            10
        };
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0]["maxCount"], max);
        for model in c["modelIds"].as_array().unwrap() {
            let sel = json!({"capabilityKey":"video.generate","modelId":model,"operationVersion":1,"operationId":op["id"]});
            let mut input = json!({"inputMode":"reference_to_video","referenceAudios":["b","a"]});
            let mut expected = vec![];
            if edit || extend {
                input["inputMode"] = json!(if edit { "video_edit" } else { "video_extend" });
                input["prompt"] = json!("保留场景");
                input["durationSeconds"] = json!(-1);
                input["referenceImages"] = json!(["i"]);
                assert!(crate::video::material(&sel, &input).is_err());
                input["referenceVideoSources"] = json!("https://assets.example/a.mp4");
                expected.push(json!({"type":"reference_image","mediaId":"i"}));
                expected.push(json!({"type":"reference_video","url":"https://assets.example/a.mp4"}));
            }
            expected.push(json!({"type":"reference_audio","mediaId":"b"}));
            expected.push(json!({"type":"reference_audio","mediaId":"a"}));
            let m = crate::video::material(&sel, &input).unwrap();
            assert_eq!(m["input"]["media"], json!(expected));
            input["referenceAudios"] = json!(vec!["a"; max]);
            assert!(crate::video::material(&sel, &input).is_ok());
            input["referenceAudioSources"] = json!("https://example.org/extra.wav");
            assert!(crate::video::material(&sel, &input).is_err());
        }
    }
}
struct Mock {
    seconds: usize,
    uploads: usize,
    status: u16,
    body: Vec<u8>,
}
impl Host for Mock {
    fn call(&mut self, call: HostPortCallV2) -> Result<Value, HostError> {
        let call = serde_json::to_value(call).unwrap();
        let a = &call["args"];
        let policy_read = a["handle"] == "resolve" || a["handle"] == "ready";
        let policy = if a["handle"] == "resolve" && self.status != 208 {
            serde_json::to_vec(&json!({"state":"upload","uploadId":"b".repeat(48)})).unwrap()
        } else {
            serde_json::to_vec(&json!({"state":"ready","url":format!("https://r.bgxiong.com/temp-media/v1/{}/1800000000/{}","a".repeat(64),"b".repeat(64))})).unwrap()
        };
        match call["method"].as_str().unwrap() {
            "host-media.info" => Ok(if policy_read {
                json!({"byteLength":policy.len().to_string()})
            } else {
                json!({"kind":"audio","byteLength":sample(self.seconds).len().to_string(),"mime":"audio/wav"})
            }),
            "host-media.read" => {
                let bytes = if policy_read {
                    policy
                } else {
                    sample(self.seconds)
                };
                let offset = a["offset"]
                    .as_str()
                    .and_then(|x| x.parse().ok())
                    .or_else(|| a["offset"].as_u64().map(|n| n as usize))
                    .unwrap_or(0);
                Ok(json!(&bytes[offset..bytes.len().min(offset + 16384)]))
            }
            "host-media.create" => Ok(json!("body")),
            "host-media.write" => {
                self.body
                    .extend(serde_json::from_value::<Vec<u8>>(a["bytes"].clone()).unwrap());
                Ok(Value::Null)
            }
            "host-media.finish" => Ok(Value::Null),
            "host-http.execute" => {
                assert_eq!(a["credential"], "bgx-temp-media");
                assert_eq!(a["plan"]["generatedHeaders"][0]["kind"], "bearer");
                let url = a["plan"]["url"].as_str().unwrap();
                if a["plan"]["method"] == "POST" {
                    assert_eq!(url, "https://www.bgxiong.com/client/v1/temp-media/resolve");
                    let spec: Value = serde_json::from_slice(&self.body).unwrap();
                    assert_eq!(spec["kind"], "audio");
                    assert_eq!(spec["bytes"], sample(self.seconds).len());
                    self.body.clear();
                    return Ok(json!({"status":200,"payload":{"handle":"resolve"}}));
                }
                assert_eq!(a["plan"]["method"], "PUT");
                assert_eq!(
                    url,
                    format!(
                        "https://www.bgxiong.com/client/v1/temp-media/objects/{}",
                        "b".repeat(48)
                    )
                );
                self.uploads += 1;
                assert_eq!(self.body, sample(self.seconds));
                Ok(json!({"status":self.status,"payload":{"handle":"ready"}}))
            }
            _ => panic!("unexpected call"),
        }
    }
}
#[test]
fn transports_and_limits() {
    for (happy, seconds, count, status, ok) in [
        (true, 2, 1, 200, true),
        (true, 1, 1, 200, false),
        (true, 23, 2, 200, false),
        (false, 1, 1, 200, true),
        (false, 8, 2, 200, false),
        (false, 1, 1, 403, false),
        (false, 1, 1, 208, true), // cache hit
    ] {
        let mut h = Mock {
            seconds,
            uploads: 0,
            status,
            body: vec![],
        };
        let payload = json!({"modelId":"wan3.0-video-prime","media":[{"id":"a","handle":"audio","kind":"audio"}],"configuration":{"endpointBaseUrl":"https://example.org","credentialRef":"workspace"}});
        let mut items = vec![json!({"type":"reference_audio","mediaId":"a"}); count];
        let r = convert(&mut h, &payload, 10000, &mut items, happy, &mut 0);
        assert_eq!(r.is_ok(), ok, "{r:?}");
        assert_eq!(
            h.uploads,
            usize::from(!happy && seconds == 1 && status != 208)
        );
        if ok {
            assert!(items[0]["url"].as_str().unwrap().starts_with(if happy {
                "data:audio/wav;base64,UklG"
            } else {
                "https://r.bgxiong.com/temp-media/v1/"
            }))
        }
    }
}
