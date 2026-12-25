# 比格熊文本推理（local.bgx.text-relay）

版本 0.1.9，要求宿主提供 dynamic-model-catalog-v1 和短期授权。包内不包含访问凭据、模型清单或厂商密钥。可用模型以服务端返回的目录为准。

构建前用 Python 3.11+ 运行 `python build_package.py --sync-schema`，检查清单、Cargo、能力版本并从 `schemas/input.schema.json` 生成内嵌合同。执行 `cargo test --locked`，使用同级 SDK 命令行执行 build、check 检查 WASM，再运行 `python build_package.py`。安装时选择含 adapter-install.json 的完整目录。未获得授权时不提供云端模型。

0.1.8 按型号和执行修订保留目录中的 `parameters.visionInputCaps`，缺失表示未确认，`supportsVision: false` 表示不支持。该声明不是生成参数。宿主按本次授权、工具和思考组合核对限制并完成临时资产上传；云端核实引用归属和报价。包不读取图片文件，也不代为上传。0.1.7 安装归档已存在，本次升版避免同版本覆盖。

普通 `user.content` 可沿用文本字符串，或按顺序提供非空数组，例如 `[{"type":"image","assetId":"example_asset_1"},{"type":"text","text":"描述图片"}]`。`text-tools-v1` 的 `turnJson` 使用同样的用户图块，`tool_result.content` 中的图片保留在对应 `tool_use_id` 下。只接受由宿主取得的资产标识，不接受文件路径、链接或内嵌图片。系统和助手消息不能带图。两种订单均不改变图块顺序、重复位置或原始 `turnJson`。

0.1.5 增加创作助手的工具请求。complete 操作接收普通 messages 或 SDK text-tools-v1 的 agentTurn，二者互斥。依目录版本分别使用 v1 或 v2 短票提交 invoke，禁止失败后跨版本重试，保持原请求号和 turnJson。工具结果由已登录的宿主查原单读取，包不读取本地业务数据。真实路由启用前仍需云端能力校验与宿主联合验收。

0.1.6 保留中转排队的拒绝原因。收到异步受理回执时，先核对原请求号，再交给宿主继续查询。

0.1.9 在 SDK 合法错误类型中保留云端业务码，支持识别余额、预算、排队和维护拒绝。
