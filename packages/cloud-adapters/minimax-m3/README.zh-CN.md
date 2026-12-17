1.2.6 为 M4 和 M3.1-Flash 的 agentTurn 声明可选 effort，与普通消息共用档位校验和 output_config.effort。工具与档位可同时发送。M3 仍按开关语义执行。2026-12-17 经公开 SDK 的 CLI、worker 和本机 HTTP 完成 13 项回归，未向厂商付费下单。

1.2.4 读参考图和写入大请求体改走宿主二进制媒体口，避免多图请求在本机耗尽 Guest 指令预算。

1.2.3 在流式 Managed HTTP 失败时保留宿主 code 与 diagnostic（超时/残流/权限分类），不再吞成空壳 ACCEPTANCE_UNKNOWN；wallMs 与宿主 submit 预算对齐为 900000。

# MiniMax

1.2.2 在工具/agent 路径的非 2xx 回执中保留厂商错误体摘要（type / message / request_id），写入 `errorMessage` 供日志与任务证据定责；用户界面仍用人话。

1.2.1 为 MiniMax-M3 的普通文本生成声明「思考」开关。既有调用省略参数时沿用开启。

1.2.0 使用 SDK 公共文本流接收器。在支持流式文本的宿主中可提前读取正文，完整结束后按厂商回执记录用量。

使用项目公开 SDK v2 2.0.0，SDK 源码/合同/CLI/worker 不作厂商修改。厂商 HTTP 协议只在本包。本包 pluginId 仍为 `local.bgx.minimax-m3`，在同一适配器中提供 `MiniMax-M3`、`MiniMax-M4`、`MiniMax-M3.1-Flash`。包标题和默认账号名为 MiniMax；能力映射中的产品名为 M3、M4、M3.1-Flash。

## 当前范围

三个模型均开放多轮文本、图片和视频输入，以及缓冲文本答复、独立思考内容、finish reason 与厂商报告的 token 用量。没有自动换模型、自动重试或异步恢复。工具循环和 UI 逐字流式未在本包开放。

本包改用官方推荐的 Anthropic Messages 兼容协议：默认服务 origin 为 `https://api.minimax.cn`，`endpointBaseUrl` 配 `https://api.minimax.cn/anthropic`，精确请求路径为 `/v1/messages`。国际区应按该账户官方 Anthropic 兼容地址显式配置，不自动轮换地区。OpenAI 兼容路径不再由本包发送。

普通操作的显式 `maxTokens` 映射官方 `max_tokens`。省略时及工具调用均取对应模型的最大输出能力。思考 token 计入该上限。M3 普通文本操作的 `thinking` 为布尔值，`true` 或省略时发送 `thinking.type=adaptive`，`false` 时发送 `thinking.type=disabled`。M3 的工具调用沿用关闭思考。`MiniMax-M4` 与 `MiniMax-M3.1-Flash` 始终开启思考，可通过 `effort` 映射 `output_config.effort`（`low`、`medium`、`high`、`xhigh`、`max`），省略时使用官方默认值 `max`。温度固定为 1。M3 收到 `effort`、M4 或 M3.1-Flash 收到 `thinking`、或任一模型收到其他未声明参数时，适配器会在本地拒绝请求。

图片与视频按 Anthropic Messages 合同转换为 `image` / `video` 内容块。本地附件经 SDK 素材租约读取后以 base64 发送；外部地址使用 `url`。本包实际支持：图片 JPEG/PNG/GIF/WEBP，单张最大 10 MB，累计最多 200 张；视频 MP4/AVI/MOV/MKV，单个最大 50 MB，累计最多 20 个，时长不超过 30 分钟，fps 为 0.2～5。不实现 Files API，因此不接受超过 50 MB 的本地或 URL 视频。

结果 outputs 为一项 answer 文本；data 保留完整 assistant 内容 JSON、模型、响应 ID、finishReason 和 reasoningContent；usage 为 reported measurements，缺失就 null，不估算。

官方核对日期 2026-12-04：[模型调用](https://platform.minimaxi.com/docs/guides/text-generation)、[Anthropic API 兼容](https://platform.minimax.cn/docs/api-reference/text-anthropic-api)、[国内按量计费](https://platform.minimax.cn/docs/pricing/overview)、[国际 Token Plan](https://platform.minimax.io/subscribe/token-plan?tab=api-enterprise)。资费与限制已写入安装信封 `modelPresentation`，验收入口为「设置 → 能力映射」。

## 构建和接入

本工程仅依赖公开 SDK Rust 包及锁定 registry 依赖。使用固定 CLI 依次 `build --sdk <SDK> --project <本工程>`、`check --sdk <runtime-sdk> --worker <worker> --project <本工程>`、`pack --sdk <SDK> --project <本工程> --out <不存在的输出目录>`，再对打包目录执行同样的 check。

从 capabilities 读取真实 schema 摘要和操作身份。host-config 显式配置 `endpointBaseUrl`（Anthropic 兼容 base，含 `/anthropic`、不含 `/v1`）、`credentialRef`。凭证由 host.credentials 受控提供，guest 只获得引用；不得在本包放 API Key。构建/包检查只证明包合法，不证明厂商连接或计费请求成功。

离线行为测试使用本包 Rust 单元测试，以及同目录 `verify_http.py`（本地夹具 HTTP，不访问厂商）。真实厂商调用必须显式另行指定，默认不执行。

提交 input 示例：

```json
{"messages":[{"role":"user","content":"你好"}],"parameters":{"maxTokens":32,"effort":"low"}}
```

`effort` 仅用于 M4 与 M3.1-Flash 操作。外层使用 SDK 公开 submit 信封，capabilityKey 为 `text.generate`，operationVersion 为 1，inputSchemaDigest 取当前 capabilities 原值。每次调用使用独立 requestId。

## 1.0.6 安装信封

当前已发行宿主 0.6.1205（源码 `e338735288`）的安装信封解析使用 `deny_unknown_fields`，尚不认识 `modelPresentation`。1.0.5 公网包因此在线安装三次均报 `ONLINE_PACKAGE_IDENTITY_MISMATCH`。1.0.6 去掉该字段以便当前宿主可升级安装；能力映射厂牌/简介待宿主侧支持后再随新版本恢复。多模态合同拆分与 Anthropic 路径不变。

## 全局智能助手

支持 text-tools-v1 的桌面宿主可在 F1 选择此包中已声明工具能力的模型。普通聊天继续使用原有消息入口。模型介绍、资费及输入限制保存在安装包根的 model-presentation.json。
