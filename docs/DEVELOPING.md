# 适配器开发指南

从当前独立 SDK 发布目录的 `README.md` 和 `AUTHORING.zh-CN.md` 开始。通过 `bgx-adapter-v2 init` 建作者目录，按其中的 WIT、协议和 schema 实现能力。

- 厂商报文、工作流节点和状态映射归各适配器。RunningHub H3 的能力声明、参数和构建入口见[源码说明](../packages/cloud-adapters/runninghub-h3-all/README.md#源码入口)。
- 用同一 SDK 的 `build`、`check` 和 `pack` 构建。检查通过后按[安装说明](USAGE.zh-CN.md)导入完整包。
- ComfyUI 作者参考见 [v2 工作流示例](../packages/comfy-workflow-adapter/v2/)。
- 需要密钥的包通过账号绑定取得密钥。最终验收分别记录构建、登记、真实生成和回写。

## 用户可见显示名称

用户安装后看到的包标题、默认账号名、别名和操作展示 label，按本规范取名。适用于以后所有新适配包、示例和模板。

- 只用模型名，或厂商 + 模型 / 工作流，例如 `RunningHub-千问-Image-2.1`、`MiniMax-H3-Continuum`、`Seedream 5.5`。
- 品牌大小写按官方写法：MiniMax、RunningHub、ComfyUI、DeepSeek、FLUX.2、Seedream、Seedance、SeedVR2、Breeze、VoxCPM、Qwen / 千问、LTX。
- 以 H3 开头的名称冠以 MiniMax-H3。RunningHub 上的 H3 包显示为 `RunningHub-MiniMax-H3`，不要附加「经典七工作流」。
- 不得出现内部身份前缀：`local.bgx`、`local.thirdparty`、`local.independent`、`local.example`、`local.zeroauthor`、`local.tts` 等。
- 不得出现 `.sdkv2`、`SDK v2` 或其他内部技术尾标；也不要把 Zero Author、independent、author package、author example 等内部措辞写进显示名。
- 内部 `pluginId`、`operationId`、API `modelId` 和账号 / 路由绑定不随显示名改动。
- 默认账号名和别名应使用上述显示名（通常即 manifest `displayName`）。不要把内部 ID 当作标题。若宿主仍回退到 pluginId，属主程序问题，不在本仓改宿主。

## 账号中心与多模型适配包

### 型号与操作名称验收

包名使用系列名，版本与 Flash 等变体放在型号上。菜单项和收起后的已选项均应能独立识别「完整型号 · 操作」。厂牌分组、图标和顺序不能替代型号。一个包同时有共享操作和单型号操作时，两种声明分别验收。现有客户端会给共享操作补型号，单型号操作直接展示作者标签，因此单型号标签要包含完整型号，如「Seedance 2.6 Flash · 视频延长」。不要重复添加前缀，也不要改操作 ID、版本或用户别名来修显示。

发布前用安装包的实际 WASM 能力和安装信封核对菜单、搜索及逐项点选后的名称。Seedance 0.1.7 曾因只验能力而漏掉单型号的前缀，回归覆盖四款型号各六项操作，以及新装、升级、账号缺失和绑定后刷新。

### 账号复用

同厂商的模型共用接口账号、权限和鉴权时，优先合在一个适配包。DeepSeek Flash 与 DeepSeek V4 Pro 共用一个 DeepSeek 包和一个凭证引用。用户在安装或换绑时直接选择账号中心已配置的 DeepSeek 账号。只有确实需要其他账号且账号中心尚未配置时，才新建账号。

包内为每个模型分别登记模型 ID 和展示资料。输入模态、参数或请求结构有差异时，按各自合同声明操作，仍复用同一凭证引用。凭证来源、可用地区或权限隔离确实无法共用时才拆包，在包说明中写清边界。认证全程使用账号引用，密钥留在账号中心。验收用同一个已有账号选择包内各模型，确认无需重复填密钥且请求使用选中的账号。

## 能力映射的模型资料

将 `model-presentation.json` 与 `adapter-install.json` 平级放进 ZIP。资料文件的根对象以能力声明中的原始模型 ID 为键。旧宿主可跳过整个资料文件，支持资料的宿主读取厂牌、产品名、简介和可选字段。新展示项目用 `details` 提供有序的 `label`、`value` 纯文本，最多 32 项。资料不会传给模型或授予权限。旧包的内嵌形式仍能读取，同一包只选一个来源。

```json
{
    "example-model": {
      "displayName": "Example Model",
      "vendor": "Example",
      "summary": "支持多轮文本对话与摘要",
      "contextWindowTokens": 32768,
      "pricing": "厂商按输入与输出 tokens 分别计费",
      "limits": "单次最多输出 8,192 tokens，仅支持纯文本"
    }
}
```

- `displayName`、`vendor` 和 `summary` 必填。简介用一句话写清适配器实际开放的输入、用途与输出。
- `contextWindowTokens` 用整数标明上下文总窗口。单次最大输出写入 `limits`，图片张数、视频时长和分辨率等按实际能力填写。纯文本适配器应注明纯文本，即使同名厂商模型还有其他模态。
- `pricing` 写清币种、计量单位和适用档位。厂商按套餐、地区或时段收取不同费用时，注明适用范围。在包说明中记录官方来源和核对日期。本地模型区分本机资源开销与云平台费用。
- 资料未公开或无法确认时，省略对应可选字段。制包验收时打开「设置 → 能力映射」，逐个核对厂牌、模型名、简介和限制。多模型包应分别检查每行的资料是否对应正确模型。

### 文本模型的附件输入

同一个 `text.generate` 操作下的模型需要有相同输入模态。输入模态不同的模型分别声明操作。每个操作用正式模型名作为 `label`，登记别名默认从资料文件的 `displayName` 取得。

纯文本仍可使用 `messages[].content` 字符串。支持附件的操作把 `content` 声明为 `oneOf`，允许字符串或有顺序的内容块数组。文本块为 `{"type":"text","text":"描述这段视频"}`。本地图片、视频块使用 `{"type":"image","mediaId":"media-1"}` 和 `{"type":"video","mediaId":"media-2","fps":1}`。对应素材 ID 分别列在 `input.imageMedia`、`input.videoMedia`，并在操作中声明 `/imageMedia`、`/videoMedia` 的可选 `mediaSlots`，`minCount` 为 0，`maxCount` 为该包实际支持的正整数。外部地址使用同类别的 `url` 内容块。图片和视频可以按厂商合同声明 `detail`，视频可以声明 `fps`。

本地素材通过 SDK 的 `media` 租约读取，厂商字段转换由包实现。MiniMax M3 的图片与视频根据 [Anthropic Messages 合同](https://platform.minimax.cn/docs/api-reference/text-anthropic-api)转换为 `image` 和 `video` 内容块。显示资料写明上限、格式、接口资费及实际支持范围。构建使用新版本号，在隔离环境分别核对文本、图片和视频的出站报文与回包。

## 文本适配包接入智能助手

支持工具调用的模型在现有文本操作的输入 schema 内声明 `agentTurn`。该对象由 `profile=text-tools-v1`、`action` 和 `turnJson` 组成。厂牌账号及 HTTP 执行仍由当前包管理。工具执行、结果回传和授权由宿主 F1 负责。[SDK 作者合同](https://github.com/IM-DaXiong/bgxiong-adapter-sdk/tree/1f975e76a5c6787d22d4291e0d3a0fa07a09b234/profiles/text-tools-v1)

包作者复用 `packages/cloud-adapters/text-tools-v1`，选择 OpenAI 或 Anthropic 消息格式，声明各模型的输入数量、字节与输出容量。三个动作使用相同的请求序列化。measure 返回实际字节数及 SHA-256，prepare 返回 UTF-8 请求正文，invoke 才触发厂商请求。收到厂商响应后保留 HTTP 状态、原生工具调用 ID、推理续文、终止原因和计量，便于宿主回传结果。新增同协议模型复用已有实现，以真实工具往返确认上线范围。
