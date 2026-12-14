use serde_json::{json, Value};

pub const CAPABILITY_VERSION: u64 = 2;

pub fn capability_manifest() -> Value {
    json!({
        "pluginId": "local.singing.yingmusic-plus",
        "capabilityVersion": CAPABILITY_VERSION,
        "operations": ["std/singing.align", "std/singing.relyrics"],
        "requiresReferenceTranscript": true,
        "supportsMultilineTiming": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn yingmusic_adapter_declares_align_and_relyrics_v2() {
        let m = capability_manifest();
        assert_eq!(m["capabilityVersion"], 2);
        assert_eq!(m["requiresReferenceTranscript"], true);
        assert_eq!(m["supportsMultilineTiming"], true);
    }
}
