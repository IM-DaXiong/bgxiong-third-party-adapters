#![cfg_attr(target_arch = "wasm32", no_std)]
const CAPS: &str = include_str!("capabilities.json");
include!("../../../local-tts-common/guest.rs");
