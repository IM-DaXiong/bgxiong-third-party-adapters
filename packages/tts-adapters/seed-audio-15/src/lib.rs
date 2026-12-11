#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

mod map;

#[cfg(feature = "guest")]
mod guest;
