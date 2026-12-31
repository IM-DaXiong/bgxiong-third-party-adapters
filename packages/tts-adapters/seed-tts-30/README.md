# 豆包 Seed TTS 3.0

- [合成](https://docs.volcengine.com/docs/zh/doubao-voice/seed-tts-3-0-http-streaming.md)、[音色](https://docs.volcengine.com/docs/zh/doubao-voice/seed-tts-3-0-voice-list.md)、[语言](https://docs.volcengine.com/docs/zh/doubao-voice/seed-tts-3-0-language-support.md)及[标签](https://docs.volcengine.com/docs/zh/doubao-voice/audio-emotion-tag-inline-best-practices.md)。
- 快照含 543 个预置音色、119 个语种和方言，质量优先 36 个标签，速度优先 82 个。
- 仅绑定 voice.cn-beijing.volces.com 的授权语音账号。注册或设计后先查状态，首次使用后付费复刻音色会产生槽位费。请先核实[计费标准](https://docs.volcengine.com/docs/zh/doubao-voice/billing-instructions.md)。
- 旧版 Seed Audio 包的配置与音色不能直接代用。新包提供 JSONL 单向流、字幕、音色创建及查询。

## 资料快照

2026-12-31 整理。文件为 UTF-8，以下 SHA-256 按 LF 换行计算。

- `src/voices.json`　`aee057cc0b8c227fa9d5c0364e9e12d14c901ebdf3a5b9bc13b14bb3c9df0889`
- `src/languages.json`　`4a96cfbc5f2b71b20e4e526dd3fe9f4336abd94739d79a7f3e7b46e80738f27b`
- `src/tags.json`　`7850d6e871b2530241f7b10fb123bf31221dcd193c3b07358a578eed3d92165f`
- 音色原始文档　`9a129f6078163472a17cde9cb491967532fb61313c6e13244a77eaa11dd541a7`
- 语言原始文档　`77289bf501d626f3135de0ac93c68fbf41b3bc076408bcfb3c1e27be2988e757`
- 标签原始文档　`981faa49066932448afe40346714f84dee060662fc0f8aff67e149b8c37707dd`

## 开发验证

2026-12-31 核对资料。SDK 与适配器仓同级。使用 SDK 公开模板和对应运行时。在 packages/tts-adapters 目录执行下列命令。移除 --check-only 后才会写出未占用版本的本机安装归档。

```powershell
cargo test --locked --manifest-path seed-tts-30/Cargo.toml
python build-seed-audio.py --sdk $sdk --cli $cli --worker $worker --model seed-tts-30 --check-only
```

包内不包含密钥或用户音频。仅通过宿主受管媒体和 HTTP 接口执行。发生传输错误时先核对原任务，避免重复创建音色或重复计费。
