# 官方合同取证（2026-11-12 初核；2026-12-06 复核补全）

状态：2026-11-12 通过公开 HTTPS 读取可灵 4.0 Markdown；2026-12-06 经公开索引复核补全 `kling-4.0-flash`、4K / 10-bit HDR（`dynamic_range: "hdr"`）、可灵图像 4.0（`/image-generation/kling-4.0`）、长图生成（`/long-image-generation/kling-4.0`）以及全模型统一 API Key Bearer 鉴权规则。以下为摘要归纳，尚无真实账号云端计费实测。

## 2026-11-12 公开文档 SHA-256 锚点
- omni: `https://klingai.com/document-api/api/video/4-0/video-omni.md` (`df1ad42167cdf35471794372b869aaeb77517d1bcdbc81d8b6faf8c0c3b9add8`)
- guide: `https://klingai.com/document-api/api/usage-guide/kling-4-0.md` (`c19092e941c2506d383e2132737e358713030cc89ab69bb1596591867961ec6c`)
- auth: `https://klingai.com/document-api/api/get-started/authentication.md` (`f442a831be5732c15ca028926c48c2db12e5e29099a938ce8e36c74252c05974`)
- index: `https://klingai.com/document-api/llms.txt` (`c57e2ac35f1d31f45371ae246ac04075a83aa6527fb25db5578fd74bd25373b8`)
- errors: `https://klingai.com/document-api/api/get-started/error-codes.md` (`751ffe8f6603b7b0069b3dbdd66b03e59a214bdfc47656084d857cd97d6349ef`)
- concurrency: `https://klingai.com/document-api/api/get-started/concurrency-rules.md` (`fa976bf8a9fa7ee0d6aa6a73e9234524ba61075c97bbc38dafd788088cc10d1e`)
- elements: `https://klingai.com/document-api/api/video/4-0/elements.md` (`f4fdb9435e7e64f39f3d92a3c752f0b88c0aa81b0a73250a9cb873d7de2e9cad`)
- voice: `https://klingai.com/document-api/api/video/4-0/voice-customization.md` (`22afbd52ddf1ec04e141c2437ba46b366819742cbb30df21db341a01767597aa`)

## 2026-12-06 核定事实汇总

1. **域名与鉴权**：
   - 中国区主域名 `https://api-beijing.klingai.com`，海外区 `https://api-singapore.klingai.com`。
   - 官方推荐全模型统一使用 **API Key Bearer 鉴权**（`Authorization: Bearer <API_KEY>`）；旧版 AK/SK HS256 JWT 仅兼容旧标准，本包默认安装采用 `bearer` 并保留 `jwt-hs256` 源码支持。
2. **可灵 4.0 & 4.0 Flash 视频（`POST /omni-video/kling-4.0` 与 `/omni-video/kling-4.0-flash`）**：
   - `contents` 数组支持 `prompt`、`first_frame`、`middle_frame`、`last_frame`、`refer_image`、`feature_video`、`base_video`、`element`（`element_id`）、`voice`（`voice_id`）；每项可带任务内唯一 `id` 供提示词 `@id` 引用。
   - `settings` 支持 `duration`（3–30 整数，省略由上游自动推断）、`resolution`（`720p` / `1080p` / `4k`）、`dynamic_range`（`hdr`，仅 `1080p`/`4k` 可用）、`aspect_ratio`（`21:9` / `16:9` / `9:16` / `1:1` / `adaptive`）、`audio`（`native` / `original`，`original` 须有视频且与 `voice` 互斥）。
   - 上限：图片 ≤10 张（JPEG/PNG ≤30 MB，≥300px，2:5–5:2），视频对象 ≤5（`base_video` ≤1，仅 HTTPS URL），主体 ≤7，音色 ≤3，全部参考素材合计 ≤15。
   - 查询：`GET /tasks?task_ids=...`，状态 `submitted` / `processing` / `succeeded` / `failed`。
3. **可灵图像 4.0（`POST /image-generation/kling-4.0` 与 `/long-image-generation/kling-4.0`）**：
   - 标准单图/组图：`contents` 支持 `prompt`、`refer_image`、`element`（合计 ≤10）；`settings` 支持 `result_type`（`single` 配 `n` 1–9；`series` 配 `series_amount` 2–10 或 `"auto"`）、`resolution`（`2k` / `4k` / `8k`）、`aspect_ratio`（`auto` 及 8 种比例）。
   - 长图生成：`settings.skill`（`ecommerce` / `webpage`）、`settings.resolution`（`1k` / `2k`），电商模式需 1–3 张参考图。
   - 查询统一走 `GET /tasks?task_ids=...`。
4. **经典与 V3 图像（`/v1/images/generations`、`/v1/images/omni-image`）**：
   - 保留 `kling-v3`、`kling-image-o1`、`kling-v3-omni`，查询走原任务路径。
5. **未开放的外部/协议边界**：
   - 可灵无公开通用本地视频上传接口（视频参考/编辑在 1.0.0 使用 HTTPS URL）；`middle_frame`、本地视频受管托管、云主体/音色 CRUD、独立音效、两阶段对口型与合包 TTS 已纳入 SDK 协议扩充计划。
