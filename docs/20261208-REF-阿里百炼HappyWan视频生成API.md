# 阿里百炼 HappyWan 视频生成 API 研究摘录

文档 ID `REF-BAILIAN-HAPPYWAN-API-20261208`。抓取时间 2026-12-08（Asia/Shanghai）。来源：

- 模型页：https://help.aliyun.com/zh/model-studio/happywan
- API 参考：https://help.aliyun.com/zh/model-studio/happywan-video-generation-api-reference
- 异步任务：https://docs.bailian.console.aliyun.com/zh/model-studio/manage-asynchronous-tasks
- 发布介绍：https://developer.aliyun.com/article/1795461

本文件只记录适配器实现所需的已核实合同；不复制密钥或用户媒体。

## 1. 结论

| 项 | 结论 |
|---|---|
| 是否有正式 API | 有。异步 create → poll。 |
| 模型 ID | `happywan`（标准）、`happywan-prime`（优速，能力对齐、更快） |
| 鉴权 | 百炼 API Key，`Authorization: Bearer <key>`；环境变量名 `DASHSCOPE_API_KEY` |
| Endpoint | `POST https://{WorkspaceId}.{region}.maas.aliyuncs.com/api/v1/services/aigc/video-generation/video-synthesis` |
| 查询 | `GET https://{WorkspaceId}.{region}.maas.aliyuncs.com/api/v1/tasks/{task_id}`，有效期约 24h |
| 必填头 | `Content-Type: application/json`、`Authorization`、`X-DashScope-Async: enable` |
| 与现有包关系 | 与仓内 `local.bgx.dashscope-media`（1.2.0 展示名「百炼-万相」，1.2.1 起「阿里百炼[按量]」/ Wan 3.0）同工作空间域名、同鉴权、同异步路径；按 DEVELOPING「账号中心与多模型」并入该包，不新建 pluginId |

## 2. 能力与素材

- 文生视频：仅 `input.prompt`，不传 `media`；`reference_task_type=auto`
- 图生视频：`first_frame` / `last_frame` / 两者；与 reference_* 互斥；`reference_task_type=auto`
- 参考生视频：`reference_image`≤50、`reference_video`≤10（总时长≤45s）、`reference_audio`≤10（总时长≤45s）可组合；`reference_task_type=reference`
- 视频编辑：须含 `reference_video`；`reference_task_type=edit`；`ratio=adaptive`；`duration=-1`
- 视频延长：`media.type` 仅 `reference_video`；`reference_task_type=extend`；`ratio=adaptive`
- `prompt` 与 `media` 二选一必填；提示词最长 25000 字符；不支持提示词改写
- 输出：最长约 45s，默认 24fps；分辨率 480P/720P/1080P；画幅 adaptive/21:9/16:9/4:3/1:1/3:4/9:16
- 可选参数：`audio`（默认 true）、`return_last_frame`、`output_format`（mp4/mov）、`watermark`
- 成功回执：`output.video_url`（HTTPS，约 24h）；可选 `last_frame_url`
- 计费（北京原价）：输入/输出视频均按秒；480P 0.3、720P 0.6、1080P 1.2 元/秒（以控制台为准）

## 3. 地域 Endpoint 后缀

| 地域 | Host 形态 |
|---|---|
| 北京 | `{WorkspaceId}.cn-beijing.maas.aliyuncs.com` |
| 新加坡 | `{WorkspaceId}.ap-southeast-1.maas.aliyuncs.com` |
| 东京 | `{WorkspaceId}.ap-northeast-1.maas.aliyuncs.com` |
| 法兰克福 | `{WorkspaceId}.eu-central-1.maas.aliyuncs.com` |
| 弗吉尼亚 | `{WorkspaceId}.us-east-1.maas.aliyuncs.com` |
| 中国香港 | `{WorkspaceId}.cn-hongkong.maas.aliyuncs.com` |

模型、Endpoint、API Key 须同地域。

## 4. 与万相 3.0（已实现）差异

| | Wan 3.0（dashscope-media） | HappyWan |
|---|---|---|
| model | `wan3.0-video` / `wan3.0-video-prime` | `happywan` / `happywan-prime` |
| 时长 | 2–30 或 -1 | 2–45 或 -1 |
| 参考图上限 | 10 | 50 |
| 提示词改写 | 有 `prompt_extend` | 不支持 |
| seed | 有 | 文档参数表未列 |
| reference_task_type | 隐式/操作分流 | 显式 auto/reference/edit/extend |
| return_last_frame | 无 | 有 |
| output_format | 固定 | mp4/mov |

## 5. 原始纯文本摘录（节选）

下列为帮助页去标签后的参数段，便于复核；完整 HTML 缓存于本机 agent-tools，不入库。

```

```

## 6. 改 bug 对照清单

发生问题时按下列顺序核对：

1. **地域一致性**：模型、Workspace Endpoint、API Key 是否同一地域。
2. **异步头**：缺少 `X-DashScope-Async: enable` 会报不支持同步。
3. **素材互斥**：`first_frame`/`last_frame` 不可与 `reference_*` 同请求；本包用分操作隔离。
4. **编辑/延长**：`ratio` 必须 `adaptive`；编辑 `duration` 必须 `-1`。
5. **任务查询**：只用创建返回的 `task_id` 轮询，勿重复创建；24h 后可能 `UNKNOWN`。
6. **成果 URL**：`video_url` 约 24h 有效，须及时下载到媒体租约。
7. **实现映射**：见 [字段映射与实现说明](./20261208-GUIDE-百炼HappyWan字段映射与实现说明.md)。

## 7. 官方限制速查

| 素材 | 限制摘要 |
|---|---|
| 图像 | JPEG/JPG/PNG/BMP/WEBP/HEIC/HEIF/TIFF/GIF；单边 240–8000；≤30MB；比例≤8:1 |
| 视频 | mp4/mov；单段 2–45s；总≤45s；帧率 24–60；单边 240–4096；≤200MB |
| 音频 | wav/mp3；单段 2–45s；总≤45s；≤15MB |
| 提示词 | ≤25000 字符，超长截断 |
| 输出 | 最长约 45s；默认 24fps；480P/720P/1080P |

