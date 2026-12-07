# Z-Image-Turbo 独立作者源码

当前 `author/manifest.json` / Cargo 版本目标是 **1.1.0**：去重本机 Z-Image-Turbo 多份文生图工作流（turbo / 1080 / 4K / guagua / image_z_image_4k），统一为一个文生图操作；输入仍声明 width/height，但 uiSchema 不再暴露裸宽高数字框，由宿主按 Flux 同款提供画幅+清晰度。官方尚无多图参考与固定提示词写法，故不做多参考槽，也不做左侧 skill。

# Z-Image零外部技术提示独立作者源码归档

当前 `author/manifest.json` 版本是 **1.0.2**（`14c9d89` 从归档叙述中的 1.0.1 抬高）。这是 0.6.1028 验收过的 `local.zeroauthor.comfy-zimage-turbo` 作者源码；2026-10-24 归入时的文字仍按 1.0.1 描述，不以那一句覆盖 manifest。没有在本说明里把 1.0.2 写成一次新的 GPU 验收。

宿主验收报告由产品仓维护。原 OPERATIONS 中的作者机器路径只供追溯。准确原件在 `author/workflow/source.json`。

重建时把完整author/复制到无隐式Cargo配置的可写仓外目录，并从当前安装资料取得完整vendor-adapter-v2 SDK。用其bin内CLI/worker执行AUTHORING.zh-CN.md的build/check/pack步骤，显式指定SDK与新作者目录；先准备Rust1.95.0、wasm32-wasip2与MSVC，首次显式联网取得锁定依赖，输出父目录先存在。构建后从原始workflow/source.json记录的摘要关联包身份、版本与操作。不要复制旧adapter.wasm冒充独立编译；本归档不提交构建缓存或运行包。

输入为prompt、width、height、seed、advanced.steps；输出为一张SaveImage 9原始PNG。原验收完成软件安装关联、一次真实出图、回收与原图另存，三项行为测试通过；该新目标重启续办及新视频盲验未验。公开SDK完整治理仍未完成。

`Invoke-ZImage.ps1` 的每次调用都需通过 `-Sdk` 指定本批 SDK 的完整发布目录。用 `-Action caps` 验证构建出的包，其他操作使用同一 SDK、包和工作区。

```powershell
./Invoke-ZImage.ps1 -Action caps -Sdk $sdk -Runtime $package -Workspace $workspace -Endpoint $comfyOrigin
```
