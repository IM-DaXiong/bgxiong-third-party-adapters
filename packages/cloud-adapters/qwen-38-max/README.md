# 阿里百炼[按量] · 通义千问 Max

1.3.4 重新编译客端，能力身份与清单版本一致。

1.3.0 使用 SDK 公共文本流接收器。正文分段返回，用量按最终回执记录。

1.3.2 读参考图、视频和写入大请求体改走宿主二进制媒体口，避免多图请求在本机耗尽 Guest 指令预算。

1.3.1 支持选择思考深度。通义千问 4 Max 提供 `low`、`high`、`xhigh`，推荐 `high`。通义千问 3.8 Max 提供 `low`、`medium`、`xhigh`，推荐 `medium`。普通聊天请求通过 `reasoning_effort` 发送明确选择的档位。

从账号中心选择现有阿里云百炼账号。该包从账号地址提取百炼源站，在 `/compatible-mode/v1/chat/completions` 发送已声明的文本、图片和视频。通义千问 3.8 Max 和通义千问 4 Max 共用一个账号，各自默认以模型名称登记。视频输入理解画面，返回文本。

本包一次接受至多 9 张图及 4 段视频。通过 SDK 租约读取本机图片及视频，也接受公网 HTTP(S) 媒体地址。本机图片原文件上限 20 MB，本机视频按兼容接口的 Base64 载荷小于 10 MB 约束执行。输出上限参数为 131,072 tokens。实际用量以百炼响应为准。

2026-12-04 核对 [千问 4 Max](https://help.aliyun.com/zh/model-studio/qwen4-max)、[千问 3.8 Max](https://help.aliyun.com/zh/model-studio/qwen3-8-max)、[OpenAI 兼容 API](https://help.aliyun.com/zh/model-studio/qwen-api-via-openai-chat-completions)和[视觉输入限制](https://help.aliyun.com/zh/model-studio/vision)。资费的适用地区和计量单位写在安装信封的逐模型资料里。

用同批公开 SDK 执行 `build`、`check`、`pack`，在 `adapter-install.template.json` 回填运行包清单摘要，生成发行用 `adapter-install.json`。生成与验收需要既有百炼账号和支持此安装信封的宿主。
