use alloc::{string::ToString, vec::Vec};
use bgx_adapter_v2_sdk::Host;
use serde_json::{json, Value};

use crate::{
    invalid, malformed,
    media::{
        append_base64, measured_image, media_id_from_value, write_media_bytes,
        CLASSIC_IMAGE_MAX_BYTES,
    },
    port, Result,
};

use super::ImageMode;

pub(super) fn request_body(
    host: &mut dyn Host,
    mode: ImageMode,
    payload: &Value,
    body: &Value,
) -> Result<Value> {
    if mode.reference_limit() == 0 {
        return Ok(json!({"kind":"bytes","bytes":body.to_string().into_bytes()}));
    }
    let slots = payload["input"]["referenceImages"]
        .as_array()
        .ok_or_else(|| invalid("可灵参考图槽缺失"))?;
    let mut references = Vec::with_capacity(slots.len());
    for reference in slots {
        let id = media_id_from_value(reference).ok_or_else(|| invalid("可灵参考图身份无效"))?;
        references.push(measured_image(host, payload, id, CLASSIC_IMAGE_MAX_BYTES)?);
    }
    let raw = port(
        host,
        "host-media.create",
        json!({"kind":"file","mimeHint":"application/octet-stream"}),
    )?;
    let handle = raw.as_str().ok_or_else(malformed)?;
    let result = (|| {
        let json = body.to_string();
        let prefix = json.strip_suffix('}').ok_or_else(malformed)?;
        write_media_bytes(host, handle, prefix.as_bytes())?;
        if mode.is_omni_v3() {
            write_media_bytes(host, handle, b",\"image_list\":[")?;
            for (index, (source, length)) in references.into_iter().enumerate() {
                if index > 0 {
                    write_media_bytes(host, handle, b",")?;
                }
                write_media_bytes(host, handle, b"{\"image\":\"")?;
                append_base64(host, handle, source, length)?;
                write_media_bytes(host, handle, b"\"}")?;
            }
            write_media_bytes(host, handle, b"]}")?;
        } else {
            let (source, length) = references.first().ok_or_else(malformed)?;
            write_media_bytes(host, handle, b",\"image\":\"")?;
            append_base64(host, handle, source, *length)?;
            write_media_bytes(host, handle, b"\"}")?;
        }
        port(host, "host-media.finish", json!({"handle":handle}))?;
        Ok(json!({"kind":"media","handle":handle}))
    })();
    if result.is_err() {
        let _ = port(host, "host-media.release", json!({"handle":handle}));
    }
    result
}
