# MiniMax H3 · 参考生 Turbo

本地 ComfyUI 视频操作候选源码。未发布，尚未在真实服务验收成片和音色。模板取自本仓 runninghub-h3-all 的 Turbo 图，移除了固定原图、提示词和分辨率选择节点，所有网络操作只使用已配置的 ComfyUI 服务。所需模型见 src/turbo.json 的加载器。安装信封模板采用 serviceOnly，依赖已准备好 H3 Turbo 模型与节点的服务。

- 插件 local.bgx.minimax-h3-r2v，模型 minimax-h3-r2v-turbo，操作 local.bgx.minimax-h3-r2v/turbo v1。
- operation-input-v1，提示词投影 h3@1。1–9 张有序参考图，0–3 条可选音色。角色身份和授权由宿主核实。包只按 mediaId 租约上传，音色进入 H3 的 ref_audios，成片音轨来自 VAEDecodeAudio。
- 24 fps，1–15 秒。帧数按 H3 图公式向上对齐 17k+5。画幅与分辨率可用组合见 schemas/input.json。
- 仅对归属匹配的待运行任务请求取消。运行中的任务不调用全局中断。不可确认受理时禁止重投。

在本目录执行定向验证。SDK 与本仓平级，使用同一批已验证的 SDK 源码、CLI 和 worker。输出目录使用新建前的绝对路径。

```powershell
cargo test --offline --locked
./build.ps1 -SdkRoot $SdkSource -SdkCli $SdkCli -OutputDirectory $NewDirectory
& $SdkCli check --sdk (Split-Path $Worker) --worker $Worker --project (Get-Location).Path
```

打包和离线校验不会发布。实际用户安装、重启、取消、恢复、真实生成及样音 A/B 听辨仍需从软件实测。

## 0.1.1 隔离安装核对

在 PowerShell 7 运行以下命令。使用已经编译的主程序 Rust 测试二进制和配套运行时目录。测试脚本将实包、信封、测试程序和运行时复制到独立临时目录，重定向子进程环境，仅执行离线安装测试，不提交生成。

```powershell
./check-install.ps1 -PackedDirectory $NewDirectory -TestExecutable $HostTestExe -RuntimeDirectory $RuntimeDirectory
```

2026-12-19 本地验证通过。7 项 Rust 测试、SDK 离线 WASM 校验和隔离安装测试 1 项通过。测试确认模型注册和同版本拒绝。节点元数据中 H3 宽高步长为 32，本版全部分辨率按此对齐。检查服务广告的模型文件名无法证明权重完整或实际生成成功。
