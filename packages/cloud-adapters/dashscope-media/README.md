# 百炼图像、万相与 HappyWan 适配包

包以独立操作声明百炼图像、万相 3.0 视频和 HappyWan 全能参考视频。图像覆盖千问图像 3.5、千问图像 3.0、千问图像 2.1 Pro / Turbo、万相 2.7 Image Pro、Z-Image Turbo。视频使用工作空间端点异步提交与查询：万相 3.0（`wan3.0-video` / `wan3.0-video-prime`）与 HappyWan（`happywan` / `happywan-prime`）共用同一百炼工作空间账号与 `credentialRef`。

使用阿里云百炼以 `https://<WorkspaceId>.<Region>.maas.aliyuncs.com` 为源站的绑定。API Key 的授权范围是工作空间 API 源站。保存成果所需的对象存储源站单独授予只读下载，使用 SDK 的受管网络与媒体租约。

## 1.3.4 · 千问图像 3.5

新增 `qwen-image-3.5` 文生图（`qwen-image-3.5-text`）与图像编辑（`qwen-image-3.5-edit`），复用同一百炼按量工作空间账号。图像编辑最多支持 10 张参考图；不支持反向提示词；文生图与图像编辑均支持 `prompt_extend_mode`（默认 `agent`，可选 `direct` / `agent`）；支持透明背景四通道输出（`force_rgba`），图像编辑支持持续多轮编辑（`consistent_edit`，与 `force_rgba` 互斥）。北京区输出 1K / 2K 约 0.08 / 0.16 元/张，输入另计 0.05 元/张。

## 1.3.1 · 图片规格

全部图片操作支持自动画幅、常用横竖画幅和自定义宽高。千问和 Z-Image 提供 1K、1.5K、2K，万相提供 1K、2K，万相文生图另有 4K。两项自动时沿用原有默认值。只选画幅时千问和 Z-Image 使用 1K 像素预算，万相使用 2K。只选分辨率时千问与 Z-Image 使用正方形，万相由服务决定比例。千问可选 URL 或 Base64 响应、提示词改写和思考，文生图另可选改写方式。万相文生图支持思考开关。

## 1.3.0 · 百炼按量图片

文生图和图生图均可选择 3.0、3.0 Pro、2.1 Pro、2.1 Turbo 和 wan2.7-image-pro。图生图分别最多输入 3、3、10、10、9 张图片。万相单张文生图支持最高 4K，图生图最高 2K。旧版 qwen-image-edit-plus 退出新任务。北京区价格见[百炼模型价格](https://help.aliyun.com/zh/model-studio/model-pricing)。

## 1.2.5 开发候选 · 多模态参考音频

1.3.3 支持在万相 3.0 的参考、编辑、延长和 HappyWan 的参考、编辑中混用参考图片、视频和音频，适用于标准版与优速版。编辑及延长仍需源视频，HappyWan 延长只接收视频。可绑定画布 WAV / MP3，按画布顺序在前、地址逐行在后合并。万相最多 5 段，单段至少 1 秒，合计最多 15 秒。HappyWan 最多 10 段，单段至少 2 秒，合计最多 45 秒。单文件最多 15 MB。外部地址时长由百炼校验。首尾帧不混用参考音频。

HappyWan 使用音频 Data URL。万相本地参考音频改用比格熊临时媒体服务，需要支持文件级授权的桌面端和有效比格熊登录。通过 https://www.bgxiong.com/client/v1/temp-media/ 查重及上传，只向百炼传递 https://r.bgxiong.com/temp-media/v1/ 的短期签名地址。默认同账号保留 24 小时，命中不续期。上传失败停止生成，保留已有 HTTPS 和临时 OSS 地址输入。

上传协议由本包 src/video/audio/upload.rs 和安装信封维护，短票引用 bgx-temp-media 仅限 www 源站。旧版阿里云临时存储不适用于生产，1.2.5 不再申请该上传凭证，也不自动回退。云端开通并联验前不发布。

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
