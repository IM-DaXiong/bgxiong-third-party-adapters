#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

mod map;

#[cfg(feature = "guest")]
#[path = "../../seed-audio-common/pcm.rs"]
mod pcm;

#[cfg(feature = "guest")]
mod guest;
