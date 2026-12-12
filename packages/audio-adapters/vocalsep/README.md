# 本地干声分离适配器

`local.audio.vocalsep` 0.1.0 是开发候选。尚未提供安装信封、独立依赖包和正式下载。仅保留源码及校验清单。不会从仓库读取开发者的模型、账号或工程。

## 合同

SDK 提交 `6a75185` 或含这一操作的后续版本。使用现行 V2 生命周期中的 `std/speech.separate` 第 3 版。音频通过本次调用授权的 source 句柄和 host-http 上传到受管回环服务。模型选项为 MelBand Kim、BS Roformer ViperX 1297。标准档沿用 MDXC 模型声明，精细档将加载后的 overlap 乘二，增加重叠计算。实际听感需另用授权人声样本验收。

只要人声时输出 vocals，选择伴奏时另输出 instrumental。输出为 WAV，逐轨检查长度和 SHA-256。取件令牌仅供本次任务分轨领取，过期后删除临时结果。同步操作当前没有可恢复的远端任务号。

## 本地检查

在本目录下用 Python 3.12、Rust wasm32-wasip2 和已准备的 Windows SDK 调试运行目录。SDK 目录包含 bgx-adapter-v2.exe 和 adapter-sdk-v2 子目录。三个源码仓平级。Cargo 缓存需预先就绪。

```powershell
cargo test --manifest-path adapter/Cargo.toml --locked --offline --lib
python check.py --runtime $runtime
python -m unittest discover -s companion -p test_server.py
python smoke.py $runtime
python smoke.py $runtime --python $inferencePython --models $models
```

check.py 按 Cargo.lock 编译，在临时目录检查清单和 WASM 摘要、版本及实际能力。变更源码或工具链后如字节不同，须重新审核摘要和版本，禁止覆盖已发布版本。smoke.py 默认用模拟推理，指定推理解释器和模型目录时按两个模型、两档质量和伴奏开关跑八次真实模型推理。输入由程序生成，测试仅断言协议、角色、时长与文件。验收环境的 HTTP 依赖见 companion/requirements.txt，测试另用 httpx 0.28.1。推理使用 audio-separator 0.47.0、Torch 2.8.0+cu128、FFmpeg 和已备齐的模型、同名 YAML 及索引。两个模型文件名见 companion/inference.py。

受管启动读取 BGX_TTS_STORE_ROOT 下的 models 目录和伴随程序 .venv。测试脚本可分开使用 HTTP 和推理环境。发行前仍须把这些依赖一并纳入受管安装、校验和移除流程，验证启动器、长音频、取消、恢复和两种画布落盘。
