# 阿里百炼[TokenPlan]

1.2.4 重新编译客端，能力身份与清单版本一致。

1.2.0 使用 SDK 公共文本流接收器。正文分段返回，用量按最终回执记录。

1.2.2 读参考图、视频和写入大请求体改走宿主二进制媒体口，避免多图请求在本机耗尽 Guest 指令预算。

1.2.1 支持选择思考深度。通义千问 4 Max 提供 `low`、`high`、`xhigh`，推荐 `high`。通义千问 3.8 Max 和 3.8 Flash 提供 `low`、`medium`、`xhigh`，推荐 `medium`。具名模型的普通聊天请求通过 `reasoning_effort` 发送明确选择的档位。[Token Plan 思考参数](https://help.aliyun.com/zh/model-studio/token-plan-faq)

在账号中心录入个人订阅的 Token Plan 专属 API Key，在适配包中绑定一次即可使用通义千问 3.8 Flash、3.8 Max、4 Max 和 Auto 自动选模。三个具名模型接收文本、图片和视频，Auto 接收文本。计费按套餐 Credits 抵扣。

本包通过北京订阅源站 `https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1/chat/completions` 提交，使用 OpenAI 兼容消息格式。请在兼容工具中交互使用，具体套餐范围见[百炼 Token Plan 说明](https://help.aliyun.com/zh/model-studio/token-plan-personal-overview)。
