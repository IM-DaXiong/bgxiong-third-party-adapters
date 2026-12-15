use serde_json::{json, Value};
use std::path::Path;

pub const PLUGIN_ID: &str = "local.singing.seed-vc";
pub const PLUGIN_VERSION: &str = "1.0.0";
pub const OP_CONVERT: &str = "std/singing.convert";
pub const SINGING_CONFIG_FILE: &str = "config_dit_mel_seed_uvit_whisper_base_f0_44k.yml";
pub const SINGING_WEIGHTS_FILE: &str = "DiT_seed_v2_uvit_whisper_base_f0_44k_bigvgan_pruned_ft_ema_v2.pth";

pub fn capability_manifest() -> Value {
    json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operations": [OP_CONVERT],
        "sampleRateHz": 44100,
        "requiresF0Condition": true,
        "allowsSpeechFallback": false,
        "requiredFiles": [SINGING_CONFIG_FILE, SINGING_WEIGHTS_FILE]
    })
}

pub fn validate_singing_weights(weights_dir: &Path) -> Result<Vec<String>, String> {
    let mut resolved = Vec::with_capacity(2);
    for name in [SINGING_CONFIG_FILE, SINGING_WEIGHTS_FILE] {
        let p = weights_dir.join(name);
        if !p.is_file() {
            return Err(format!("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK:{name}"));
        }
        resolved.push(p.to_string_lossy().into_owned());
    }
    Ok(resolved)
}

pub fn build_singing_vc_request(input: &Value, singing_weights_present: bool) -> Result<Value, &'static str> {
    if !singing_weights_present {
        return Err("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK");
    }
    let shift = input["pitchShiftSemitones"].as_i64().unwrap_or(0);
    let diffusion_steps = input["diffusionSteps"].as_u64().unwrap_or(25).clamp(4, 100);
    let cfg_rate = input["inferenceCfgRate"].as_f64().unwrap_or(0.7).clamp(0.0, 2.0);
    Ok(json!({
        "pluginId": PLUGIN_ID,
        "pluginVersion": PLUGIN_VERSION,
        "operationId": OP_CONVERT,
        "sample_rate": 44100,
        "f0_condition": true,
        "auto_f0_adjust": false,
        "semi_tone_shift": shift,
        "diffusion_steps": diffusion_steps,
        "inference_cfg_rate": cfg_rate,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_vc_requires_singing_weights_and_uses_44100_f0_condition() {
        assert_eq!(
            build_singing_vc_request(&json!({}), false),
            Err("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK")
        );
        let ok = build_singing_vc_request(&json!({"pitchShiftSemitones": 0}), true).unwrap();
        assert_eq!(ok["sample_rate"], 44100);
        assert_eq!(ok["f0_condition"], true);
        assert_eq!(ok["auto_f0_adjust"], false);
        assert_eq!(ok["semi_tone_shift"], 0);
        assert_eq!(ok["pluginId"], PLUGIN_ID);
    }

    #[test]
    fn seed_vc_rejects_missing_44k_singing_files() {
        let dir = std::env::temp_dir().join(format!("seedvc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SINGING_CONFIG_FILE), b"cfg").unwrap();
        assert!(validate_singing_weights(&dir)
            .unwrap_err()
            .contains("SINGING_WEIGHTS_MISSING_NO_SPEECH_FALLBACK"));
        std::fs::write(dir.join(SINGING_WEIGHTS_FILE), b"weights").unwrap();
        assert_eq!(validate_singing_weights(&dir).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
