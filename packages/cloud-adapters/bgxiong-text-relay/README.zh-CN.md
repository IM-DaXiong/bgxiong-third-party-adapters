# 比格熊文本推理（local.bgx.text-relay）

版本 0.1.6，要求宿主提供 dynamic-model-catalog-v1 和短期授权。包内不包含访问凭据、模型清单或厂商密钥。可用模型以服务端返回的目录为准。

使用同级 SDK 命令行执行 build、check 检查 WASM，再运行 python build_package.py。安装时选择含 adapter-install.json 的完整目录。未获得授权时不提供云端模型。

0.1.5 增加创作助手的工具请求。complete 操作接收普通 messages 或 SDK text-tools-v1 的 agentTurn，二者互斥。依目录版本分别使用 v1 或 v2 短票提交 invoke，禁止失败后跨版本重试，保持原请求号和 turnJson。工具结果由已登录的宿主查原单读取，包不读取本地业务数据。真实路由启用前仍需云端能力校验与宿主联合验收。

0.1.6 保留中转排队的拒绝原因。收到异步受理回执时，先核对原请求号，再交给宿主继续查询。
