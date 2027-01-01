# MOSS-TTS 本地语音适配器

Windows x64 CPU 开发候选。两个模型共用同一份适配器、原生会话程序和 audio.cpp 运行库。每个模型各自引用一个 GGUF 文件。模型没有打进 ZIP，构建脚本不会下载它们。

| 模型 | 需要的权重字节数 | 语音功能 |
| --- | ---: | --- |
| MOSS-TTS v1.5 Q8_0 | 13,184,125,376 | 普通合成、WAV 参考克隆、中文或英文、种子 |
| MOSS-TTS Local v1.5 Q8_0 | 7,512,224,256 | 普通合成、WAV 参考克隆、种子 |

在使用时或组件管理页选择模型。查看组合时只读取已经签名的目录和摘要绑定的小清单。用户确认后由宿主下载包、准备缺失资源并验证内容。切换到另一款模型会重新预览，已核验的模型内容可复用。服务只读取本次激活的模型，缺件或模型不匹配时直接失败。

## 离线构建

使用同级 SDK 仓、预先准备好的 Cargo 缓存和 wasm32-wasip2 目标。Python 需要 jsonschema 和 referencing。向 --archive 传入 [audio.cpp v0.9.9](https://github.com/0xShug0/audio.cpp/releases/tag/v0.9.9) 的 audio-v0.9.9-bin-windows-x64-cpu-portable.zip。脚本固定校验这个运行库的 SHA-256。模型身份、来源、大小和摘要见 plugin.json。

在本目录执行，$out 指向空的开发候选目录，$cli 和 $worker 来自同一次 SDK 构建。

~~~powershell
cargo test --locked --offline --release --manifest-path companion/Cargo.toml
python build_moss.py --archive $archive --out $out --cli $cli --worker $worker
cargo run --locked --offline --manifest-path ../local-tts-common/check-plan/Cargo.toml -- "$out/local.tts.moss/1.0.0/provisioning.json"
~~~

仅在变更能力声明时执行 python build_moss.py --generate 并检查差异。构建结果包含 ZIP、包内外字节一致的 provisioning.json 和待签名索引使用的 dependencies.json。整个 ZIP 与外部清单都通过签名目录绑定。开发产物不包含正式签名。

## 尚未验证

两个真实模型的成功合成、克隆成品、GPU 运行、纠音、停顿与时长控制仍需实测。请在真实模型验收及许可复核前保持候选状态。
