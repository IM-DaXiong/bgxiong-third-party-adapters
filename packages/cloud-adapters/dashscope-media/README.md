# 百炼图像、万相与 HappyWan 适配包

包以独立操作声明百炼图像、万相 3.0 视频和 HappyWan 全能参考视频。图像覆盖千问图像 3.0、千问图像编辑 Plus、Z-Image Turbo。视频使用工作空间端点异步提交与查询：万相 3.0（`wan3.0-video` / `wan3.0-video-prime`）与 HappyWan（`happywan` / `happywan-prime`）共用同一百炼工作空间账号与 `credentialRef`。

使用阿里云百炼以 `https://<WorkspaceId>.<Region>.maas.aliyuncs.com` 为源站的绑定。API Key 的授权范围是工作空间 API 源站。保存成果所需的对象存储源站单独授予只读下载，使用 SDK 的受管网络与媒体租约。

## HappyWan（1.2.0）

- 操作：文生、首帧、尾帧、首尾帧、多模态参考、视频编辑、视频延长
- 时长 2–45 秒，默认智能时长；分辨率 480P/720P/1080P；可选返回尾帧图与 mp4/mov。视频编辑固定智能时长，编辑与延长固定自适应画幅。
- 标准版与优速版通过能力映射选择模型 ID，无需第二套密钥
- 官方文档：[HappyWan API](https://help.aliyun.com/zh/model-studio/happywan-video-generation-api-reference)

## 展示名 1.2.1（2026-12-08）

- 包级展示名由「百炼-万相」改为「阿里百炼[按量]」，安装信封凭证字段标签由「百炼 API Key」改为「阿里百炼[按量] API Key」。
- 依据：账号中心的两张百炼账号卡来自第三方适配器注册账号「阿里百炼[按量]」（`local.bgx.qwen-38-max`）与「阿里百炼[TokenPlan]」（`local.bgx.bailian-token-plan`）。本包走百炼工作空间源站 `https://<WorkspaceId>.<Region>.maas.aliyuncs.com` 与按量 `sk-` API Key（`credentialRef: dashscope-wan-key`，`accountOriginHostSuffix: maas.aliyuncs.com`），与按量账号一致；TokenPlan 使用独立订阅源站 `https://token-plan.cn-beijing.maas.aliyuncs.com` 与 `sk-sp-` 专属 Key，本包不绑定它。
- 仅改展示文案与版本号，操作、参数、鉴权逻辑不变。

## 工作空间安装候选

作者用 `Build-InstallCandidate.ps1` 配合已有 SDK 包、冻结 SDK 和精确 Wasm SHA256 生成完整候选。脚本需要已批准的 HTTPS 结果下载源站。生成的目录含 SDK 包、安装信封、仓库许可证和本说明。

```powershell
./Build-InstallCandidate.ps1 -SdkBuild <SDK-build> -FrozenPackageDirectory <package> `
  -ExpectedArtifactSha256 <verified-sha256> `
  -ResultOrigins <approved-https-result-origin> -OutputDirectory <new-absolute-directory>
```

在「设置 → 第三方适配器」导入目录，选择带工作空间地址和 API Key 的百炼账号。支持账号源站绑定的主程序会使用该账号的 HTTPS 工作空间源站。面向固定工作空间的本机候选可显式传入 `-ApiOrigin`，再选对应账号。结果下载不带 API Key。

[万相 3.0 视频接口](https://help.aliyun.com/zh/model-studio/wan3-video-generation-api-reference) · [HappyWan 视频接口](https://help.aliyun.com/zh/model-studio/happywan-video-generation-api-reference) · [百炼图像接口](https://help.aliyun.com/zh/model-studio/qwen-image-generation-and-editing-api-reference)
