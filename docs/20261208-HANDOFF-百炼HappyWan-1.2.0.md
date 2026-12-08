# 百炼 HappyWan 1.2.0 交接

文档 ID `HANDOFF-BAILIAN-HAPPYWAN-1.2.0-20261208`。交接时间 2026-12-08 11:16:24（Asia/Shanghai）。

## 结论

- HappyWan **有**正式百炼视频生成 API；已并入既有包 `local.bgx.dashscope-media` **1.2.0**（展示名仍「百炼-万相」），与万相 3.0 共用工作空间账号。
- 本机：`cargo test` 9 通过；`wasm32-wasip2` release 构建；SDK `check` **VALIDATED**。
- **未做 CDN 上架**。安装树已在 `artifacts/current/local.bgx.dashscope-media/1.2.0/`，可开发版导入验收。建议用户验收通过后再发 CDN。

## 文档存档（改 bug 依据）

| 文档 | 用途 |
|---|---|
| [REF API 摘录](./20261208-REF-阿里百炼HappyWan视频生成API.md) | 官方 endpoint/鉴权/参数/限制/计费/互斥规则 |
| [PLAN 开发计划](./20261208-PLAN-百炼HappyWan并入dashscope-media.md) | 为何合包、任务表、验收 |
| [GUIDE 字段映射](./20261208-GUIDE-百炼HappyWan字段映射与实现说明.md) | 官方字段↔宿主/包映射、刻意未做项 |

## 包与产物

| 项 | 值 |
|---|---|
| pluginId | `local.bgx.dashscope-media` |
| version | `1.2.0` |
| 源码 | `packages/cloud-adapters/dashscope-media/`（核心 `src/video/happywan.rs`） |
| 本机安装树 | `artifacts/current/local.bgx.dashscope-media/1.2.0/` |
| wasm SHA256 | `3e3a49f86094b647a2e1a462ebbc57119b90aee8884d386a753f2a3b2fc4f8d5` |
| manifest SHA256 | `e72591a9dae3e45363dbd8d074aec1a6c2299758083d8b2c713d1d8eb5dd1407` |

## 能力清单（HappyWan）

- 模型：`happywan`（标准）、`happywan-prime`（优速）——能力映射选模型
- 操作：文生、首帧、尾帧、首尾帧、多模态参考、视频编辑、视频延长
- 异步 submit + query；可选 `returnLastFrame`；分辨率 480P/720P/1080P；时长 2–45 或 -1

## 开发版配置与试跑

1. 「设置 → 第三方适配器」导入目录：`L:\00Dev\bgxiong-third-party-adapters\artifacts\current\local.bgx.dashscope-media\1.2.0`
2. 绑定账号中心**已有**百炼工作空间账号（API Key + `https://{WorkspaceId}.{region}.maas.aliyuncs.com`）；凭证引用沿用 `dashscope-wan-key` 形态，无需第二套密钥。
3. 能力映射选 `happywan` 或 `happywan-prime`，操作「HappyWan 文生视频」→ 自由画布试跑；再试「HappyWan 首帧」。
4. 失败对照 GUIDE 映射表与官方 `code`/`message`。

## 未做项

- CDN / 在线索引上架
- 取消任务、seed、提示词改写
- 本地视频/音频租约直传（参考类仅 HTTPS/OSS URL）
- 付费真实出片（需用户配额）

## 是否建议立刻 CDN 上架

**暂不建议。** 等开发版导入 + 文生/首帧真人验收通过后，再按 BAS-3 签索引上架。代码与文档已可 push。
