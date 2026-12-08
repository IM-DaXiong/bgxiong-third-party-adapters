# 百炼 HappyWan 并入 dashscope-media 开发计划

文档 ID `PLAN-BAILIAN-HAPPYWAN-DASHSCOPE-MEDIA-20261208`。创建于 2026-12-08（Asia/Shanghai）。用户授权：有正式 API 则做第三方适配器；本机实现、提交推送；默认不上 CDN。

## 1. 交付约定

| 项 | 约定 |
|---|---|
| 包身份 | 升级既有 `local.bgx.dashscope-media`（1.2.0 展示名「百炼-万相」，1.2.1 起改为「阿里百炼[按量]」），版本 `1.1.0` → `1.2.0` |
| 为何不新建 pluginId | 与万相 3.0 同 Workspace MaaS 域名、同 Bearer 百炼 Key、同 video-synthesis/tasks 路径；DEVELOPING「账号中心与多模型」要求同鉴权合包 |
| 凭证 | 继续 `credentialRef` + 安装信封 `dashscope-wan-key` / 账号中心百炼工作空间账号；`endpointBaseUrl` 为 `https://{WorkspaceId}.{region}.maas.aliyuncs.com` |
| prime 暴露 | 同一组 HappyWan 操作上声明 `modelIds: ["happywan","happywan-prime"]`，用户在能力映射选模型；不做第二套配置开关 |
| 首发能力 | 文生、首帧、尾帧、首尾帧、多模态参考、视频编辑、视频延长；异步 submit+query；可选回传尾帧图 |
| 不做 | CDN 上架（除非本批回报标明可上架且父代理另批）；不改主仓；不关开发版 EXE；不碰其他会话 WIP |

## 2. 文件级任务

| ID | 工作 | 路径 |
|---|---|---|
| D01 | API 研究摘录 | `docs/20261208-REF-阿里百炼HappyWan视频生成API.md` |
| D03 | 字段映射与实现说明（改 bug 依据） | `docs/20261208-GUIDE-百炼HappyWan字段映射与实现说明.md` |
| D02 | 本计划 | 本文件 |
| I01 | HappyWan 操作/物料/提交查询模块 | `packages/cloud-adapters/dashscope-media/src/video/happywan.rs` |
| I02 | video 路由并入 capabilities/material/submit/query | `.../src/video.rs` |
| I03 | 版本与说明 | `Cargo.toml`、`manifest.json`、`README.md` |
| I04 | 单测：物料互斥、时长、reference_task_type | `happywan.rs` cfg(test) |
| V01 | `cargo test`（host）+ SDK `build/check`（wasm） | 包目录 |
| V02 | 组装 `artifacts/current/local.bgx.dashscope-media/1.2.0/` 安装树 | artifacts |
| G01 | commit + push 仅本主题文件 | 适配器仓 |
| H01 | handoff | `docs/20261208-HANDOFF-百炼HappyWan-1.2.0.md` |

## 3. 操作合同（HappyWan）

操作 ID 前缀 `local.bgx.dashscope-media/happywan-*`；`capabilityKey=video.generate`；transportSlot=video。

| localId | label | mode | task_type | 媒体 |
|---|---|---|---|---|
| happywan-text | HappyWan 文生视频 | text_to_video | auto | 无 |
| happywan-first-frame | HappyWan 首帧 | image_to_video | auto | first_frame×1 |
| happywan-last-frame | HappyWan 尾帧 | last_frame | auto | last_frame×1 |
| happywan-first-last-frame | HappyWan 首尾帧 | first_last_frame | auto | first+last |
| happywan-reference | HappyWan 多模态参考 | reference_to_video | reference | 图≤50 + 视频/音频 URL |
| happywan-edit | HappyWan 视频编辑 | video_edit | edit | 参考视频 URL 必填；ratio=adaptive；duration=-1 |
| happywan-extend | HappyWan 视频延长 | video_extend | extend | 仅参考视频；ratio=adaptive |

公共输入：`durationSeconds`（-1 或 2–45，默认 5）、`resolution`、`aspectRatio`、`generateAudio`、`returnLastFrame`、`outputFormat`、`watermark`。不暴露 `promptExtend`/`seed`。

## 4. 验收

1. 预检：文生缺提示词拒绝；edit/extend 非 adaptive 拒绝。
2. 冻结 material 含正确 `model` 与 `parameters.reference_task_type`。
3. wasm `check` 通过；安装树可被开发版导入。
4. 人工试跑：账号中心选既有百炼工作空间账号 → 映射 `happywan` 或 `happywan-prime` → 自由画布文生/首帧各一次。

## 5. 宿主缺口

当前未见阻断宿主契约缺口。参考图大量 base64 可能触达包内嵌字节上限——超额明确报错；大图/多图用 HTTPS 或 OSS 临时地址。

## 6. 状态

- 2026-12-08：计划写入并开始实施 I01–I04。
- 2026-12-08：按用户要求补 D03 字段映射存档，与代码同步交付。

- 2026-12-08 11:16:24：I01–I04 已完成；V01 cargo test + wasip2 + SDK check VALIDATED；V02 安装树已落 artifacts/current；文档含 REF/PLAN/GUIDE/HANDOFF；待 G01 commit/push。CDN 不上架。
