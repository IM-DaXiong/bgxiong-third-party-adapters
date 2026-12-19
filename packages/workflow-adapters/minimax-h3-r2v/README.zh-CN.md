# MiniMax H3 本地视频

候选包 0.2.1，在已经安装相应节点和模型的 ComfyUI 服务上运行。安装信封采用 `serviceOnly`，调用经宿主 SDK 的网络和媒体端口完成。包内没有模型权重。当前已验证离线安装和模拟服务，不代表真实 GPU 已出片。

插件 ID 为 `local.bgx.minimax-h3-r2v`。模型、操作和输入由 `src/catalog.rs` 统一声明，操作 ID 为插件 ID 加下表后缀，版本均为 1。保留原有 `minimax-h3-r2v-turbo` 的操作身份。每个操作独立声明输入，宿主使用 `operation-input-v1` 和 `h3@1` 投影。

| 操作 | 标准版 | Turbo | 素材 |
| --- | --- | --- | --- |
| 文生视频 | `/t2v` | `/t2v-turbo` | 无 |
| 首帧生视频 | `/i2v` | `/i2v-turbo` | 1 张首帧 |
| 尾帧生视频 | `/l2va` | `/l2va-turbo` | 1 张尾帧 |
| 首尾帧生视频 | `/fl2va` | `/fl2va-turbo` | 首尾各 1 张 |
| 参考生视频 | `/r2v` | `/turbo` | 1–9 张有序参考图，0–3 条音色参考 |
| 参考生视频原声 | `/r2v-soundtrack` | `/r2v-soundtrack-turbo` | 1–9 张有序参考图，1 条原音 |
| FastVideo FastH3 首帧 | `/fastvideo-i2v` | — | 1 张首帧，使用专用权重 |

参考生视频与原声操作分开。前者把样音送入 `ref_audios`，成片音轨取自 `VAEDecodeAudio`。后者同时把用户明确选定的原音接入条件和成片。角色身份和授权由宿主核实。上传只读取已声明的媒体租约。标准版默认 20 步，Turbo 6 步，FastVideo 8 步。24 fps，1–15 秒，按 17k+5 向上对齐。画幅和分辨率组合见 `schemas/input.json`。仅取消归属匹配的待运行任务，不向运行中的服务发送全局中断，受理不明时不自动重投。

## 依赖

- 常规版和 Turbo 共享 `minimax_h3_video_vae_fp16.safetensors`。参考模式用 `minimax_h3_ref2va_pruned_int8_convrot.safetensors`，其余模式用 `minimax_h3_fl2va_pruned_int8_convrot.safetensors`。Turbo 还需 `minimax_h3_turbo_v4_step600_ema.safetensors`。
- FastVideo 使用 `fastvideo_fasth3_8step_v2_pruned_int8_convrot.safetensors` 和 `minimax_h3_video_vae_int8_convrot.safetensors`。须由实际服务加载对应模型目录。
- 共享 `qwen3vl_32b_minimax_h3_nvfp4_awq.safetensors` 和 `minimax_h3_audio_vae_fp32.safetensors`。实际使用的图见 `src/graph.rs` 和 `src/turbo.json`。

## 定向检查

在本目录执行定向验证。SDK 与本仓平级，使用同一批已验证的 SDK 源码、CLI 和 worker。输出目录使用新建前的绝对路径。

```powershell
cargo test --offline --locked
./build.ps1 -SdkRoot $SdkSource -SdkCli $SdkCli -OutputDirectory $NewDirectory
& $SdkCli check --sdk (Split-Path $Worker) --worker $Worker --project (Get-Location).Path
```

打包和离线校验不会发布。实际用户安装、重启、取消、恢复、真实生成及样音 A/B 听辨仍需从软件实测。

## 隔离安装核对

在 PowerShell 7 运行以下命令。使用已经编译的主程序 Rust 测试二进制和配套运行时目录。测试脚本将实包、信封、测试程序和运行时复制到独立临时目录，重定向子进程环境，仅执行离线安装测试，不提交生成。

```powershell
./check-install.ps1 -PackedDirectory $NewDirectory -TestExecutable $HostTestExe -RuntimeDirectory $RuntimeDirectory
```

## SDK 本地传输回归

需要 Python 3.11+、FFmpeg 和 ffprobe。传入完整信封目录以及包含 SDK CLI 和 `adapter-sdk-v2` 的运行时目录。输出目录必须全新。脚本生成测试素材，然后用 SDK CLI 和 worker 运行实包，HTTP 仅访问测试进程自建的临时回环服务，不连接用户服务。

```powershell
python -X utf8 verify_local.py --runtime $RuntimeDirectory --bundle $BundleDirectory --output $FreshOutputDirectory
```

`operations.json` 来自实包能力声明。逐操作校验预检、上传原始字节和顺序、提交图、首尾帧位置、采样路径、音色条件与原音接线、查询和 MP4 取件。输出视频为 FFmpeg 合成，仅用于核查传输和视频尺寸。SDK 经代理测得 WAV 类型为 `audio/x-wav`，与主程序按文件内容检测的结果相同。

0.2.0 在 2026-12-20 通过 8 项 Rust 测试、SDK WASM 校验、1 项隔离安装和 13 项模拟传输。对照本机服务节点声明，12 项常规及 Turbo 操作的权重文件名均可见。FastVideo 两个专用权重存在于单独的模型目录，本次核对的服务尚未列出。未验实际推理、样音相似度、真实服务取消或重启恢复。

取消使用 SDK 远端取消操作。仅删除与本次请求和远端任务编号都匹配的唯一排队项。服务接收删除请求后返回 remote_requested，不能据此断言任务已停止。运行中的任务不调用全局中断。
