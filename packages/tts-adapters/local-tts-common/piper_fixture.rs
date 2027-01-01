//! Test-only stand-in for checking the pipe, arguments and WAV transport.
use std::io::{self, Read, Write};

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 4);
    assert_eq!(args[0], "--model");
    assert!(std::path::Path::new(&args[1]).ends_with("测试.onnx"));
    assert_eq!(&args[2..], ["--output_file", "-"]);
    let mut text = String::new();
    io::stdin().read_to_string(&mut text).unwrap();
    assert_eq!(text, "你好，比格熊。");
    io::stdout()
        .write_all(include_bytes!(
            "../indextts/companion/assets/default_spk_zh.wav"
        ))
        .unwrap();
}
