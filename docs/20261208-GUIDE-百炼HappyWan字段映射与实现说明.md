# 百炼 HappyWan 字段映射与实现说明

文档 ID `GUIDE-BAILIAN-HAPPYWAN-IMPL-20261208`。与 [API 摘录](./20261208-REF-阿里百炼HappyWan视频生成API.md)、[开发计划](./20261208-PLAN-百炼HappyWan并入dashscope-media.md) 配套。改 bug 时先对照本文件，再看 `packages/cloud-adapters/dashscope-media/src/video/happywan.rs`。

抓取/实现日期：2026-12-08（Asia/Shanghai）。包：`local.bgx.dashscope-media@1.2.0`。

## 1. 设计取舍

| 取舍 | 决定 | 理由 |
|---|---|---|
| 独立新 pluginId vs 并入现有包 | **并入** `local.bgx.dashscope-media` | 同 Workspace MaaS、同 Bearer、同 video-synthesis/tasks；DEVELOPING「账号中心与多模型」要求同鉴权合包 |
| 展示名 | 1.2.0「百炼-万相」→ 1.2.1「阿里百炼[按量]」（2026-12-08 改名） | 与账号中心「阿里百炼[按量]」卡对齐；非 TokenPlan。HappyWan 用操作 label / modelId 区分 |
| prime 暴露 | `modelIds: ["happywan","happywan-prime"]` 同一组操作 | 与万相 `wan3.0-video`/`wan3.0-video-prime` 一致；用户在能力映射选模型，不另配开关 |
| 凭证 | 复用 `credentialRef` + 信封 `dashscope-wan-key` | 不要求第二套密钥 |
| 提示词改写 / seed | **不暴露** | 官方 HappyWan 参数表无 `prompt_extend`；无 `seed` |
| 参考图上限 | 操作声明 max 50 | 对齐官方；base64 仍受包内嵌总字节上限约束（与万相共用 convert） |

## 2. 官方字段 → 宿主/包映射

### 2.1 传输与鉴权

| 官方 | 我们 |
|---|---|
| `POST https://{WorkspaceId}.{region}.maas.aliyuncs.com/api/v1/services/aigc/video-generation/video-synthesis` | `configuration.endpointBaseUrl` + 路径常量 `SUBMIT` |
| `GET .../api/v1/tasks/{task_id}` | 同上 + `QUERY/{id}` |
| `Authorization: Bearer <DASHSCOPE_API_KEY>` | 宿主 `generatedHeaders` bearer + `credentialRef` |
| `X-DashScope-Async: enable` | submit 固定附加 |
| `X-DashScope-OssResourceResolve: enable` | 仅当 media 含 `oss://` 时附加 |
| 结果 `video_url` / `last_frame_url` HTTPS | `host-http.execute` 无凭证下载 → media 租约输出 |

### 2.2 请求体

| 官方 JSON | 宿主 input / 预检 material | 备注 |
|---|---|---|
| `model` | selection.`modelId` ∈ {happywan, happywan-prime} | |
| `input.prompt` | `input.prompt` | 文生/编辑/延长必填；其余可选；最长 25000 |
| `input.media[].type` | 由操作决定：`first_frame` / `last_frame` / `reference_image` / `reference_video` / `reference_audio` | first/last 与 reference_* 官方互斥，靠分操作保证 |
| `input.media[].url` | 本地图：预检写 `mediaId`，submit 时 convert→`data:{mime};base64,...`；视频/音频：用户填 HTTPS 或 `oss://dashscope-instant/...` 行 | |
| `parameters.reference_task_type` | 操作写死：text/首尾帧=`auto`；参考=`reference`；编辑=`edit`；延长=`extend` | 不让用户手填，避免非法组合 |
| `parameters.duration` | `durationSeconds`：-1 或 2–45；编辑强制 -1；默认 UI 5 | 官方默认 -1，我们默认 5 便于试跑 |
| `parameters.resolution` | `resolution`：480P/720P/1080P，默认 1080P | |
| `parameters.ratio` | `aspectRatio`；编辑/延长强制 `adaptive` | |
| `parameters.audio` | `generateAudio`，默认 true | |
| `parameters.return_last_frame` | `returnLastFrame`，默认 false；成功且有 URL 时多输出 `role=last_frame` 图 | |
| `parameters.output_format` | `outputFormat`：mp4/mov，默认 mp4 | |
| `parameters.watermark` | `watermark`，默认 false | |

### 2.3 异步状态

| 官方 `task_status` | 包 query `status` |
|---|---|
| PENDING | queued |
| RUNNING | running |
| SUCCEEDED | succeeded（下载 video，可选 last_frame） |
| FAILED | failed |
| CANCELED | cancelled |
| UNKNOWN / 其它 | UPSTREAM_ERROR |

任务号：`output.task_id` → `vendorTaskId` + `resumeToken.taskId`；查询有效期约 24h。

### 2.4 操作一览（改 bug 索引）

| operationId | label | mode | task_type | 必填媒体 |
|---|---|---|---|---|
| `.../happywan-text` | HappyWan 文生视频 | text_to_video | auto | 无 |
| `.../happywan-first-frame` | HappyWan 首帧 | image_to_video | auto | firstFrame×1 |
| `.../happywan-last-frame` | HappyWan 尾帧 | last_frame | auto | lastFrame×1 |
| `.../happywan-first-last-frame` | HappyWan 首尾帧 | first_last_frame | auto | first+last |
| `.../happywan-reference` | HappyWan 多模态参考 | reference_to_video | reference | 图≤50 和/或 视频/音频 URL，至少一项 |
| `.../happywan-edit` | HappyWan 视频编辑 | video_edit | edit | 参考视频 URL；ratio=adaptive；duration=-1 |
| `.../happywan-extend` | HappyWan 视频延长 | video_extend | extend | 仅参考视频；ratio=adaptive |

源码：`src/video/happywan.rs`；万相 3.0 仍在 `src/video.rs` + `media_inputs.rs`，路由：`happywan::owns` 优先。

## 3. 刻意未做 / 已知限制

| 项 | 状态 |
|---|---|
| CDN 生产上架 | 本批不做；handoff 标明是否可上架 |
| 独立 pluginId | 不做（见取舍） |
| 提示词改写、seed | 不做（官方未列） |
| 取消任务 API | 与万相包一致：cancellation=unsupported |
| 本地视频/音频租约直传 | 参考类仅 HTTPS/OSS URL 行；本地图走 media 租约 base64 |
| 参考图 50 张全 base64 | 可能触达内嵌总字节上限；超额报错，应改用 URL |
| 付费真实出片 | 需用户账号与配额；本批以单测+wasm check 为主 |

## 4. 验收步骤（开发版）

1. 导入或升级 `artifacts/current/local.bgx.dashscope-media/1.2.0/`（或本机 pack 出的安装树）。
2. 账号中心使用**已有**百炼工作空间账号（API Key + `https://{WorkspaceId}.{region}.maas.aliyuncs.com`）。
3. 能力映射选择模型 `happywan` 或 `happywan-prime`，操作「HappyWan 文生视频」。
4. 自由画布试跑文生；再试「HappyWan 首帧」上传一张图。
5. 失败时对照：HTTP 状态 / `code`+`message`、本文件映射表、官方错误码页。

## 5. 相关链接

- https://help.aliyun.com/zh/model-studio/happywan
- https://help.aliyun.com/zh/model-studio/happywan-video-generation-api-reference
- https://docs.bailian.console.aliyun.com/zh/model-studio/manage-asynchronous-tasks
- https://developer.aliyun.com/article/1795461
