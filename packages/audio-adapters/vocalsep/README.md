# 本地干声分离适配器

`local.audio.vocalsep` 0.1.1 是开发候选。可构建本机受管安装信封和离线资源，尚未正式发布。不会从仓库读取开发者的模型、账号或工程。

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

## Windows 受管开发包

开发机先准备上文的 SDK 目录、模型目录以及符合 companion/requirements-win-cu128.lock 的 Python 3.12 Windows x64 wheels。模型目录须包含两份 ckpt、同名 YAML、download_checks.json、mdx_model_data.json 和 vr_model_data.json。仅将已有分发许可的文件用于分发。构建不会上传文件。

```powershell
python -B build_managed.py --sdk $runtime --models $models --wheels $mlWheels $webWheels --offline $offlineRoot
```

构建器核对 WASM 和三处版本，创建本地 artifacts/current/local.audio.vocalsep/0.1.1 目录。已有版本禁止覆盖。adapter-install.json 指向 adapter-pack。provisioning.json 记录三份独立 ZIP 的相对路径、大小、SHA-256 和必需文件。ZIP 在指定的离线资源根下。受管安装还需要宿主提供的 Python 3.12.13 和 FFmpeg。通过受管安装流程加载 provisioning.json 和 prepare-resources.ps1。普通导入 WASM 无法独立准备伴随环境。开发候选不写入正式发布锁。

准备程序检查各自回执和必需文件，按需验证、解压 ZIP，在该版本的 runtime/.venv 里离线安装固定依赖。通过 pip check 和导入检查后记录依赖摘要。重新安装可以复用已完整准备的环境。受管启动读取 BGX_TTS_STORE_ROOT 下的 models，健康检查返回宿主注入的 instanceId。模型在推理时加载。

已准备好环境时用下列命令验证同一进程连续处理八种组合。测试解释器另需 psutil 和上文的 Web 依赖。第二个参数是含 start-sidecar.ps1 和 .venv 的目录，第三个参数是含 models 的目录。

```powershell
python -B managed_smoke.py $runtime $runtimeRoot $storeRoot
```

开发包未进入正式目录、生产签名或在线索引。长音频、取消与恢复、画布落盘及真实人声效果需另验。
