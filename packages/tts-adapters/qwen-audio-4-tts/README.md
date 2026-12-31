# 千问 Qwen-Audio-4-TTS

- [合成](https://help.aliyun.com/zh/model-studio/qwen-audio-tts-http-api)、[复刻](https://help.aliyun.com/zh/model-studio/voice-clone-design-http-api)、[音色](https://help.aliyun.com/zh/model-studio/qwen-audio-tts-voice-list)及[价目](https://help.aliyun.com/zh/model-studio/model-pricing)。
- 33 个系统音色，音色原始语言用于筛选。账号必须使用北京或新加坡专属业务空间地址，不支持 Token Plan。只使用当前账号下本型号的复刻音色。
- 默认非流式 WAV 24000 Hz。启用字幕时自动使用 SSE，按服务端最后报告的累计字符数计量。百炼要求复刻音色的名称前缀由 1–10 个英文字母或数字组成。

## 资料快照

2026-12-31 整理。文件为 UTF-8，以下 SHA-256 按 LF 换行计算。

- `src/voices.json`　`e6a2d2aa60d5905e1d508abee0566dfa60e72eef866f4a6ff5a37a7714e7e17c`

## 开发验证

2026-12-31 核对资料。SDK 与适配器仓同级。使用 SDK 公开模板和对应运行时。在 packages/tts-adapters 目录执行下列命令。移除 --check-only 后才会写出未占用版本的本机安装归档。

```powershell
cargo test --locked --manifest-path qwen-audio-4-tts/Cargo.toml
python build-seed-audio.py --sdk $sdk --cli $cli --worker $worker --model qwen-audio-4-tts --check-only
```

包内不包含密钥或用户音频。仅通过宿主受管媒体和 HTTP 接口执行。发生传输错误时先核对原任务，避免重复创建音色或重复计费。
