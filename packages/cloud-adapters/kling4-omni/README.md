# 可灵（Kling 4.5 Preview 与 4.0 适配器）

本适配器在同一包内完整接入可灵 4.0 全系列视频与图像能力，并保留兼容可灵 V3 / Omni 经典图像能力，全部操作复用账号中心同一个可灵账号。

1.2.4 新增对可灵原图下载地址 `https://p2-fdl.klingai.com` 的支持。下载请求不携带账号凭据。

## 已接入能力清单（9 模型 · 26 操作）

### 4.5 Preview 视频生成

使用同一模型 `kling-4.5-preview`，按操作选择以下入口。任务通过 `GET /tasks?task_ids=...` 查询，按 `usage.output_duration` 记录目标计费时长，区分下载视频的实际时长。

- [文生视频](https://klingai.com/document-api/api/video/4-5-preview/text-to-video/create-text-to-video.md)支持自适应与六种指定画幅。
- [图生视频](https://klingai.com/document-api/api/video/4-5-preview/image-to-video/create-image-to-video.md)支持首帧、首尾帧。首帧必填，尾帧可选，每张 JPEG/PNG 不超过 30 MB，宽高各至少 300 px，宽高比 2:5 至 5:2。提示词用 @image_1、@image_2 按顺序引用。
- 文生和图生均支持 480p 样片或 1080p 正片。时长可选 3–45 整数秒，默认 30 秒，选 -1 由服务按提示词决定。默认 director，precision 需企业白名单。英文和非英文字符的数量分别除以 52000 和 22000 后相加不得大于 1。
- [样片生正片](https://klingai.com/document-api/api/video/4-5-preview/draft-to-video/create-draft-to-video.md)在原节点选中同账号生成的样片，选择「样片转正」，宿主从样片结果 `outputs[].id` 绑定只读样片 ID，校验有效期和归属后再提交。按样片截止时间（通常成功后 14 天）提交。正片沿用原时长与画幅，只生成 1080p。样片与每次转正片均单独计费，不自动转正或重发。

### 人物图与录音生成视频（video.speech）

独立语音驱动操作只接受一张人物图和一段原录音，支持 std / pro，采用 /v1/videos/avatar/image2video 接口，独立核对账号权益。支持 2–300 秒、至多 5 MB 的 MP3/WAV/M4A/AAC，实际上传时按编码后字节核对。只支持单段，成片尺寸、帧率和帧数由宿主实测，要求支持 measured 预检的宿主。音色引用和人物图驱动为不同操作。

### 视频重绘（`video.edit`，1.1.0）

可灵 4.0 标准版使用独立操作 `local.thirdparty.kling4-omni/repaint`，接收 3–30 秒源视频、提示词及可选背景图和服装图。清晰度可选 720p、1080p，画幅跟随源片，按最接近的整数秒提交。原声模式发送 `original`，静音模式由宿主移除生成音轨。提示词绑定模板位于 `schemas/repaint.prompt.json`，随适配器编译。

宿主须准备与所选片段对应的受管 HTTPS 源地址，并以 `repaintBinding` 文件租约传入 UTF-8 JSON（仅 `url`，最多 4096 字节）。请勿将地址放进表单。缺失租约时在生成请求发送前终止。该操作只做了离线验证，未验证真实托管、付费生成和人物一致性。

### 视频生成（`video.generate`，支持 `kling-4.0` 与 `kling-4.0-flash`）
1. **可灵 4.0 文生视频**（`text_to_video`）
2. **可灵 4.0 首帧生视频**（`image_to_video`，`first_frame`）
3. **可灵 4.0 首尾帧生视频**（`first_last_frame`，`first_frame` + `last_frame`）
4. **可灵 4.0 多图参考生视频**（`multi_image_to_video`，1–10 张有序参考图）
5. **可灵 4.0 全能参考生视频**（`reference_to_video`，支持首帧、尾帧、最多 10 张参考图、最多 5 条 HTTPS 特征参考视频、最多 7 个已有主体 ID、最多 3 个已有音色 ID，全部参考素材合计 ≤15 个；支持 `native` 原生音频 / `original` 保留视频原声）
6. **可灵 4.0 视频编辑**（`video_edit`，`base_video` HTTPS 源视频 + 可选参考图/特征视频/主体/音色 + 音轨模式）

- **可灵 4.0**支持上述六种操作以及尾帧生视频（last_frame_only）和多关键帧生视频（按 first_frame、middle_frame、last_frame 排列，最多 10 张，至少一张中间帧），3–30 秒或智能时长，720p / 1080p / 4K，HDR 可用于 1080p 和 4K。
- **可灵 4.0 Flash**支持文生、首帧、多图参考、全能参考和视频编辑，3–20 秒或智能时长，720p SDR。全能参考接受首帧、参考图、参考视频和主体。
- 两种型号的 Omni 接口均支持 `adaptive` / `21:9` / `16:9` / `9:16` / `1:1` / `4:3` / `3:4` 和水印。智能时长按接口约定省略 `settings.duration`。[可灵 4.0 API](https://kling.ai/document-api/api/video/4-0) · [Flash API](https://kling.ai/document-api/api/video/4-0-flash)
- **接口路径**：`kling-4.0` 走 `/omni-video/kling-4.0`，`kling-4.0-flash` 走 `/omni-video/kling-4.0-flash`，统一通过 `GET /tasks?task_ids=...` 续查并回收原片与用量。

### 图像生成（`image.generate`）
7. **可灵 4.0 文生图**（`kling-image-4.0`，`/image-generation/kling-4.0`）：2K / 4K / 8K、单图（1–9 张）或连贯组图（2–10 张或 `-1` 自动）、9 种画幅含 `auto`、水印开关。
8. **可灵 4.0 多参考图生图**（`kling-image-4.0`，`/image-generation/kling-4.0`）：1–10 张有序参考图（JPEG/PNG ≤30 MB）+ 可选已有主体 ID（合计 ≤10 个）、2K / 4K / 8K、单图/组图。
9. **可灵 4.0 长图生成**（`kling-image-4.0-long`，`/long-image-generation/kling-4.0`）：电商详情页（`ecommerce`，1–3 张参考图，short / medium / long 三种长度）与网页视觉（`webpage`，0–3 张参考图），1K / 2K。
10. **可灵 V3 文生图 / 图生图**（`kling-v3`，`/v1/images/generations`）：保留经典文生图（含反向提示词）与单图图生图。
11. **可灵 Omni 文生图 / 参考图生图**（`kling-image-o1`、`kling-v3-omni`，`/v1/images/omni-image`）：保留文生图与 1–9 张有序参考图生图。

## 账号与鉴权

1.2.2 将可灵 4.5 的四个视频操作排在 4.0 前面，操作名标明版本。

1.2.1 补齐实测返回的原图与原片下载域名。若生成已经完成而下载受阻，保留任务号并续查原单，避免再次付费。

- 默认安装声明采用官方推荐的 **API Key（`credentialMode: "bearer"`）**，绑定北京 API `https://api-beijing.klingai.com`（代码同时支持新加坡域名 `https://api-singapore.klingai.com` 及旧版 AK/SK `jwt-hs256` 签名模式）。
- 凭据租约严格限定于 API 源站；成片与原图下载走独立无凭据请求（仅附带防盗链 `Referer` 头），绝不向 CDN 泄露 API Key。
- 适配器完整保存原任务号与检查点供续查和成果回收，云端受理不明时禁止自动重提。

## 尚待 SDK 协议扩充的能力边界

以下能力因上游无公开本地文件上传接口或现有 SDK 2.5.0 协议/宿主能力槽边界，已在独立 SDK 仓形成协议扩充计划（`bgxiong-adapter-sdk/docs/20261206-PLAN-SDK协议扩充-多关键帧受管托管云资产与音效对口型.md`）：
- 本地视频/音频文件受管临时对象托管直传（当前视频参考与视频编辑支持直接填 HTTPS 视频 URL）。
- 字体参考槽（`refer_font`）及跨槽 `@id` 可视化绑定。
- 云端主体（Elements）与自定义音色（Custom Voices）的创建/列表/删除管理（当前支持直接引用已有 ID）。
- 独立音效能力族（`/v1/audio/text-to-audio`、`/v1/audio/video-to-audio`）、两阶段人脸识别对口型（`/v1/videos/identify-face` + `/v1/videos/advanced-lip-sync`）与云端多能力合包 TTS（`/v1/audio/tts`）。

## 开发构建与验收

- 原生单元测试：`cargo test --locked --offline --lib`
- SDK 2.5.0 构建、校验与封包：`Build.ps1`
- 详细接入与验收记录见 `docs/INTEGRATION-RECORD-20261206.zh-CN.md`。

## 1.2.5 账号音色

标准版全能参考和视频编辑可按需启用三个音色位，在提示词中按 @voice_1、@voice_2、@voice_3 指定。使用已绑定的 API Key 读取可灵预置和自定义音色，提交前重新确认所选音色仍然可用。保留视频原声与音色互斥。已有编号和音色位合计最多三个，别名不能重复。旧 JWT 配置的只读列表受宿主签名权限限制。此版本不自动创建或删除账号音色。
