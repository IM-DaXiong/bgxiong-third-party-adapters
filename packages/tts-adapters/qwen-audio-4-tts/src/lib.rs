#![cfg_attr(target_arch = "wasm32", no_std)]
extern crate alloc;

const PLUGIN: &str = "local.bgx.qwen-audio-4-tts";
const CREDENTIAL: &str = "qwen-audio-4-tts-key";
const MODEL: &str = "qwen-audio-4-tts";
const SEED: bool = false;
const PRESETS: &str = include_str!("voices.json");
const CAPABILITIES: &str = include_str!("capabilities.json");
#[path = "../../cloud-tts-common/events.rs"]
mod events;
#[path = "../../cloud-tts-common/guest.rs"]
mod guest;
mod map;
#[path = "../../cloud-tts-common/options.rs"]
mod options;
#[cfg(feature = "guest")]
bgx_adapter_v2_sdk::export_adapter!(guest::Speech);

#[cfg(test)]
#[path = "../../cloud-tts-common/tests.rs"]
mod guest_tests;
#[cfg(test)]
mod tests;
