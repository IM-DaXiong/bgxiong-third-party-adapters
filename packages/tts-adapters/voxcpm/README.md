# VoxCPM2

`local.tts.voxcpm` 的语音合成操作为 `std/speech.synthesize@3`。构建和离线验收步骤见[本地语音适配器](../local-tts-common/README.md)。

包内保留普通朗读、声音设计和参考克隆三种模式。指定参考文本时同时传入提示音和提示文本，指定风格时将它写入合成文本前缀。原运行时的 `cfgValue`、`inferenceTimesteps` 和 `denoiseReference` 由本包命名空间声明。加载器沿用原版的 `load_denoiser=False`。降噪参数传给推理库，实际降噪取决于模型侧是否具备降噪器。

此包需要预先准备好的 Python 3.12 环境与 `checkpoints`。启动及合成不安装依赖、不下载权重。请在资源管理入口按需准备 `resources.json` 所列内容。
