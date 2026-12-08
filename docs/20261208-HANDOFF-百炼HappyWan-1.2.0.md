# 百炼 HappyWan 1.2.0 交接

文档 ID `HANDOFF-BAILIAN-HAPPYWAN-1.2.0-20261208`。交接时间 2026-12-08 11:16:24（Asia/Shanghai）。

## 结论

- HappyWan **有**正式百炼视频生成 API；已并入既有包 `local.bgx.dashscope-media` **1.2.0**（1.2.0 展示名「百炼-万相」；1.2.1 改为「阿里百炼[按量]」，见下文「1.2.1 展示名更正」），与万相 3.0 共用工作空间账号。
- 本机：`cargo test` 9 通过；`wasm32-wasip2` release 构建；SDK `check` **VALIDATED**。
- **已上生产 CDN**（用户 2026-12-08 明确要求推 CDN）：在线索引 **sequence 54**，`local.bgx.dashscope-media` 1.2.0 首次进入在线索引。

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

## CDN 上架记录（2026-12-08 11:27 Asia/Shanghai）

| 项 | 值 |
|---|---|
| 在线索引 sequence | **54**（上一版 53，payloadSha256 `6ed0b8d7…acea305`） |
| 索引 payloadSha256 | `f147afaa40bdfec848cd68f31d939f66eede84a6728742aedc3f6512989c35aa` |
| 索引 publishedAt | 2026-12-08T11:26:55+08:00 |
| 索引 URL | https://r.bgxiong.com/client/ai-story/bgxiong-third-party-adapters/latest.json |
| 包 URL | https://r.bgxiong.com/client/ai-story/bgxiong-third-party-adapters/local.bgx.dashscope-media-1.2.0.zip |
| 包大小 / SHA256 | 256795 字节 / `66dc91023424bfd8a6b5e6938b3cb1c678b47ea04fbf91f4f939753190e279ba`（公网 GET 200，摘要一致） |
| 索引资格 | `newInstall: true`，`hostVersionRange: >=0.6.1125`，`upgradeFrom: []` |
| 授权证据 | `release/evidence/20261208-dashscope-media-1.2.0-online-authorization.json`（ownerAuthorizedWithoutFirstInstall） |
| 官方上传回执 | `../bgxiong-00-release/deploy-bgxiong-cdn-publisher/receipts/adapters/6c55a58da016426ebc188d6bac22751d.json`，status `completed`，四阶段 persist / origin_write / public_verify / commit_receipt 全部完成 |

流程：登记 `release/current.json` + `release/online-releases.json` → `scripts/sign-online-index-interactive.ps1 -Preflight` → 正式签名并归集到 `../bgxiong-00-release/cdn-bgxiong-third-party-adapters` → 主仓 `scripts/upload-cdn.py adapters --mode incremental --apply`。

### 安装信封 network.origins 为空

`adapter-install.json` 的 `hostConfig.network.origins` 为 `[]`，认证字段带 `accountOriginHostSuffix: maas.aliyuncs.com`（运行时由所选账号的工作空间源站补入）。对照已上架同类：百炼 ASR `bailian-paraformer-v2` / `bailian-fun-asr` 1.0.4 另列了 `https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com`，而 `bailian-qwen3-asr-flash` 1.0.4、`qwen-38-max` 1.3.1 同样为空；HappyWan 文档未记录已批准的成果下载域名。因此本次**保持与安装树一致、未擅自补域名**。若开发版试跑出现「成果下载未完成」类错误，再按 `Build-InstallCandidate.ps1 -ResultOrigins <已批准成果源站>` 重建信封、升版本重新上架。

### 开发版在线升级步骤

1. 开发版不用关，打开「设置 → 第三方适配器」或在线更新入口刷新列表。
2. 找到「阿里百炼[按量]」`local.bgx.dashscope-media` 1.2.1（1.2.0 在线列表显示旧名「百炼-万相」），安装/升级。
3. 绑定账号中心已有百炼工作空间账号，能力映射选 `happywan` 或 `happywan-prime`，自由画布试跑文生 / 首帧。

## 1.2.1 展示名更正与 CDN 上架记录（2026-12-08 11:50 Asia/Shanghai）

用户 2026-12-08 指出展示名「百炼-万相」不行，要求改成与账号中心一致的阿里百炼名称。

| 项 | 值 |
|---|---|
| 展示名 | 「百炼-万相」→ **「阿里百炼[按量]」** |
| 凭证字段标签 | 「百炼 API Key」→ 「阿里百炼[按量] API Key」 |
| 命名依据 | 账号中心两张百炼卡来自适配器注册账号「阿里百炼[按量]」（`local.bgx.qwen-38-max`）与「阿里百炼[TokenPlan]」（`local.bgx.bailian-token-plan`）；仓内没有不带后缀的「阿里百炼」先例。本包走工作空间源站 `https://{WorkspaceId}.{region}.maas.aliyuncs.com` + 按量 `sk-` Key（`credentialRef: dashscope-wan-key`，suffix `maas.aliyuncs.com`），与按量一致。TokenPlan 用独立源站 `https://token-plan.cn-beijing.maas.aliyuncs.com` + `sk-sp-` Key，本包不绑定；若要支持 TokenPlan 需另开包/另升能力。 |
| 版本 | `1.2.0` → `1.2.1`（Cargo.toml/Cargo.lock/manifest 同步；wasm 内 pluginVersion 1.2.1） |
| 本机验证 | `cargo test` 9 通过；SDK `check` VALIDATED |
| wasm SHA256 | `3a96ab9f69a9e48b8479a12049d4fe8c2cbaf4418b12166f508cf94860fcc462` |
| manifest SHA256 | `b7fb71ba17e1d02e85a37e96967d8fbce5583da5e3b8cb7e8c518e0dd0ef5634` |
| 在线索引 sequence | **55**（上一版 54，payloadSha256 `f147afaa…c35aa`） |
| 索引 payloadSha256 | `f491e4c643b14eedf0df03d8c63fc4ee579485af0f277d369e6730a065a3263d` |
| 索引 publishedAt | 2026-12-08T11:50:05+08:00 |
| 包 URL | https://r.bgxiong.com/client/ai-story/bgxiong-third-party-adapters/local.bgx.dashscope-media-1.2.1.zip |
| 包大小 / SHA256 | 257293 字节 / `ed22b55b30361463969a93db55088bc27d1dc29b146b3a897bcc7abd2a9309d8`（公网 GET 200，摘要一致） |
| 索引资格 | `newInstall: true`，`hostVersionRange: >=0.6.1125`，`upgradeFrom: [1.2.0 / e72591a9…1407]` |
| 授权证据 | `release/evidence/20261208-dashscope-media-1.2.1-online-authorization.json`（ownerAuthorizedBeforeOnlineAcceptance）+ 源锁 `release/evidence/20261208-dashscope-media-1.2.1-upgrade-sources.json` |
| 官方上传回执 | `../bgxiong-00-release/deploy-bgxiong-cdn-publisher/receipts/adapters/af408831b15d45318dac4154ee9b9005.json`，status `completed`，四阶段 persist / origin_write / public_verify / commit_receipt 全部完成；增量仅上传 1.2.1 zip、SHA256SUMS.txt、latest.json |

## 未做项

- 取消任务、seed、提示词改写
- 本地视频/音频租约直传（参考类仅 HTTPS/OSS URL）
- 付费真实出片（需用户配额）

## 验收状态

已按用户要求上架生产 CDN：1.2.0 在 sequence 54，改名后的 1.2.1「阿里百炼[按量]」在 sequence 55。付费真实出片与 GUI 验收仍未跑，由用户在开发版在线更新后自测。
