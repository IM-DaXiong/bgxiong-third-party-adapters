# 可灵 4.0 全能力第三方适配器接入记录（2026-12-06）

- 包标识：`local.thirdparty.kling4-omni`
- 版本：`0.1.3`（历史未发布候选）→ **`1.0.0`**（首次正式生产在线索引发行）
- SDK 基线：`bgxiong-adapter-sdk` `2.5.0`（commit `9ecf78cadcbfbef003d5c083b248dce8f603cb0a`，协议 2 / WIT `bgxiong:vendor-adapter@2.0.0`）
- 目标宿主兼容范围：`>=0.6.1208`（当前主仓版本 `0.6.1209`）

---

## 1. 接入前状态诊断（2026-12-06）

1. 历史源码停留在 2026-11-16 的 `0.1.3`（commit `57194a9`），仅包含：
   - 2 项旧版视频操作（`kling-4.0.text`、`kling-4.0.reference-images`，未接入 `operation-input-v1` 预检，不支持首帧/首尾帧/全能参考/视频编辑/4K/HDR/智能时长/4.0 Flash）。
   - 4 项经典/Omni V3 图像操作（`kling-v3`、`kling-image-o1`、`kling-v3-omni`）。
2. `0.1.3` 从未进入 `release/current.json`、`release/online-releases.json`、`artifacts/current/` 或生产 CDN（最新索引为 sequence 39）。
3. `0.1.3` 的默认安装声明将 `credentialMode` 写为 `jwt-hs256`（旧版 AK/SK），而可灵 4.0 新接口官方采用 **Bearer API Key**（且 Bearer API Key 通用于全部模型）；同时原 `networkHosts` 仅列了 `api-beijing.klingai.com` 与 `p2-kling.klingai.com`，存在其他可灵 CDN 结果域名（`p1`/`p3`/`p4`/`v1`/`v2`/`v15`/`v21`/`s2`/`s16`/`cdn`/`kcdn`）下载被拒风险。

---

## 2. 本次全能力接入明细（7 模型 · 13 操作）

### 2.1 SDK 镜像与工具链同步
- 使用 SDK `2.5.0` 的 `bgx-adapter-v2 init --sdk L:\00Dev\bgxiong-adapter-sdk` 刷新 `vendor-sdk/` 与 `template-lock.json`（含 `generated.rs`、`host.rs`、`lib.rs`、`vendor-adapter.wit`、`text_stream.rs`、`text_tools.rs`）。
- 升级 `Cargo.toml` 版本至 `1.0.0`，调整 `manifest.json` 资源配额至 `memoryBytes: 268435456`（256 MiB）、`fuel: 30000000000` 以稳定承载最多 10 张高分参考图与 8K/4K 结果。

### 2.2 视频生成（`video.generate`，6 操作 × 2 模型 = 12 入口）
支持模型：`kling-4.0`（`POST /omni-video/kling-4.0`）、`kling-4.0-flash`（`POST /omni-video/kling-4.0-flash`），全部接入 `inputProfile: "operation-input-v1"`：
1. `kling4-video-text`（`text_to_video`）：可灵 4.0 文生视频
2. `kling4-video-first-frame`（`image_to_video`）：可灵 4.0 首帧生视频（`first_frame` 槽）
3. `kling4-video-first-last-frame`（`first_last_frame`）：可灵 4.0 首尾帧生视频（`first_frame` + `last_frame` 双槽）
4. `kling4-video-multi-image`（`multi_image_to_video`）：可灵 4.0 多图参考生视频（`reference_image` 1–10 张有序参考图）
5. `kling4-video-omni`（`reference_to_video`）：可灵 4.0 全能参考生视频
   - 图片槽：`first_frame`（0–1）、`reference_image`（0–10）、`last_frame`（0–1），按官方顺序确定性编排（首帧在前、尾帧在后），总图数 ≤10。
   - 多模态扩展：`featureVideoSources`（0–5 条 HTTPS 特征视频，支持 `别名=URL`）、`elementIds`（0–7 个已有主体 ID，支持 `别名=ID`）、`voiceIds`（0–3 个已有音色 ID，支持 `别名=ID`）、`audioMode`（`native` / `original`，严格校验 `original` 必须有视频且与音色互斥），全部素材合计 ≤15。
6. `kling4-video-edit`（`video_edit`）：可灵 4.0 视频编辑
   - 必填 `baseVideoSource`（1 条 HTTPS 源视频），可选 `referenceImages`（0–10）、`featureVideoSources`（0–4，视频总数 ≤5）、`elementIds`（0–7）、`voiceIds`（0–3）、`audioMode`。

**通用视频合同与安全保证**：
- 时长：`3–30` 秒或 `-1`（智能时长，出站省略 `duration` 由上游自动推断）。
- 清晰度与动态范围：`720p` / `1080p` / `4k`；`sdr` / `hdr`（预检严格拒绝 `720p + hdr`）。
- 大图分块编码：通过 `host-media.create` + 48 KiB 分块读取 + Base64 写入受管请求正文（支持单图 ≤30 MB JPEG/PNG、最小 300px、比例 2:5–5:2）。
- 任务续查与防重提：提交前校验预检摘要；拒绝写 `before_submission` / `service_rejected` 检查点；受理写 `accepted` 检查点；响应丢失保持 `ACCEPTANCE_UNKNOWN` 不自动重提；查询走 `GET /tasks?task_ids={encoded}`，兼容 `outputs[].url` 与 `outputs[].video.url`，上报 `input_duration` / `output_duration` 用量。

### 2.3 图像生成（`image.generate`，7 操作 · 5 模型）
1. **可灵图像 4.0（`kling-image-4.0`，`/image-generation/kling-4.0`，查询 `/tasks?task_ids=...`）**：
   - `kling4-image-text`（可灵 4.0 文生图）：`2k` / `4k` / `8k`，`single`（1–9 张）或 `series`（2–10 张或 `-1` 自动），9 种画幅含 `auto`，水印开关。
   - `kling4-image-reference`（可灵 4.0 多参考图生图）：1–10 张有序参考图（≤30 MB）+ 可选 `elementIds`（合计 ≤10），同上全部 4.0 图像参数。
2. **可灵图像 4.0 长图（`kling-image-4.0-long`，`/long-image-generation/kling-4.0`，查询 `/tasks?task_ids=...`）**：
   - `kling4-long-image`（可灵 4.0 长图生成）：`ecommerce`（须 1–3 张参考图）与 `webpage`（0–3 张参考图），`1k` / `2k`。
3. **保留兼容 V3 / Omni 经典图像**：
   - `kling-v3`：`kling-v3-image-text`、`kling-v3-image-reference`（`/v1/images/generations`）
   - `kling-image-o1`、`kling-v3-omni`：`kling-omni-image-text`、`kling-omni-image-reference`（`/v1/images/omni-image`）

### 2.4 鉴权、网络与模型资料
- `installation-template.json` 默认改为官方推荐的 `credentialMode: "bearer"`（`可灵 API Key`，源站 `https://api-beijing.klingai.com`），源码继续兼容 `https://api-singapore.klingai.com` 与 `jwt-hs256`（AK/SK）。
- 放行全部已知可灵结果 CDN 域名（`p1`–`p4`/`v1`/`v2`/`v15`/`v21`/`s2`/`s16`/`cdn`/`kcdn`），下载请求不携带凭据且自动附加 `Referer: https://www.klingai.com/` 防止热链 403。
- 新增 `model-presentation.json`（覆盖全部 7 个模型 ID，用于宿主「设置 → 能力映射」展示）。

---

## 3. SDK 协议边界与扩充计划

经逐项核对 SDK `2.5.0` 合同与主仓 `adapter_host/v2` 消费者，确认以下 5 项能力需要中立扩充 SDK 协议（不得在宿主写可灵特判），已单独成文并登记于 `bgxiong-adapter-sdk/docs/20261206-PLAN-SDK协议扩充-多关键帧受管托管云资产与音效对口型.md`（并更新 `bgxiong-adapter-sdk/docs/INDEX.md`）：
1. `managed-media-staging-v1`：本地视频/音频受管临时私有对象存储上传、短时预签名 GET 传递、审计脱敏与终态回收。
2. `ordered-keyframes-and-ref-bindings-v1`：`middle_frame` 中间帧、`refer_font` 字体参考槽及跨槽 `@id` 可视化别名绑定。
3. `remote-asset-catalog-v1`：云端主体（Elements）与自定义音色（Custom Voices）的列表、异步创建与删除管理。
4. `audio-sfx-v1` & `video-lipsync-v1`：独立音效能力族（`/v1/audio/text-to-audio`、`/v1/audio/video-to-audio`）与两阶段人脸识别对口型（`/v1/videos/identify-face` + `/v1/videos/advanced-lip-sync`）。
5. `cloud-speech-inline-v1`：云端多能力合包免拆 `tts-bundle.json` 直接暴露 `audio.synthesize`（`/v1/audio/tts`）。

---

## 4. 本次实测验证与产物摘要

### 4.1 离线单元测试与 SDK 校验
- `cargo test --locked --offline --lib`：**14 passed, 0 failed, 0 ignored**（覆盖 13 操作声明、4K/HDR、智能时长、Flash 路由、新加坡域名、Bearer 与 JWT、首尾帧、全能参考、视频编辑、互斥校验、>1 MiB 分块 Base64、未知受理保护、图像 4.0 单图/组图/参考/长图、经典 V3/Omni 回归）。
- `Build.ps1`（SDK `2.5.0`）：`build` → 源包 `check` → `pack` → 运行包 `check` 全部 `VALIDATED`（`inventory`, `schema`, `signature-policy`, `wasm-capabilities`, `wasm-package-validation`）。
- 实机 WASM `caps` + `probe`（SDK `2.5.0` CLI + worker）：13 项操作能力读回、全部 schema LF 摘要一致、`model-presentation.json` 7 模型键逐一匹配、4 项真实 WASM 预检（4K HDR 自动时长通过、720p+HDR 拒绝、8K 组图通过、电商长图 0 图拒绝）全部通过。

### 4.2 产物清单与 SHA-256（`artifacts/current/local.thirdparty.kling4-omni/1.0.0/`）
- `package/adapter.wasm`：`5603a6ac87234c2163c5b3205eb7c9f6090e3fe2426ad8809da050f2e24afacb`（1,226,395 bytes）
- `package/manifest.json`：`0ab96420f412b62429ae2a42175fbf82fd2a4d8b9c5aab163296bf44e435cba1`（1,370 bytes）
- `package/manifest.sha256`：`b4a1453b08aae963a92a933951c9e207a6db7fc6ba8747105e304aadc4030c7b`（157 bytes）
- `adapter-install.json`：`4589f55359c2e536a696415509b0f1a818595dae70793598ac96fee4f35b445c`（5,266 bytes）
- `model-presentation.json`：`8cc7f9235b1b0c5b061b4b0730baf1b29412ca1f824ab53214697c7c02c732ca`（3,967 bytes）
- `LICENSE`：`167618679a782bcde34af87d1f7c45afa2d11677d8c5d9f3ff540d4e5935a504`（1,506 bytes）
- `README.md`：`463019cfa820a3572a8989b534c94b5e011b54e64afc634ed472d870c54678e8`（4,275 bytes）

### 4.3 未验层（交由用户在线更新后人工验证）
- 真实可灵开放平台账号的线上计费生视频、生图、4K/HDR、8K 组图、长图、V3/Omni 图像与 CDN 成果回写。
- 桌面应用「设置 → 第三方适配器」在线安装、账号中心 API Key 绑定与「设置 → 能力映射」7 模型资料显示核对。
