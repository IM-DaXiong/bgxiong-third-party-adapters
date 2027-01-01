# 百炼 Qwen3-ASR-Flash

使用北京 OpenAI 兼容识别接口，发送已裁剪的单段 WAV。

使用「设置」中已配置的北京业务空间百炼账号。支持纯文本识别。

聊天使用 `std/speech.transcribe.policy@1` 整条提交。持续听写使用 `std/speech.transcribe.policy@2`，按录音端确认的停顿、样本上限或停止信号提交。查询策略无需账号、音频或网络。
