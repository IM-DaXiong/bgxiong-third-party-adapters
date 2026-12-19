# MiniMax 图像与视频适配包

`image-text` 提供文生图，`image-character` 接收一张 JPEG 或 PNG 人物参考图。两项操作按包声明提供 `image-01` 和 `image-01-live`。提示词、画幅、种子和结果格式归适配包，主程序只传入选定操作与冻结素材。

绑定 MiniMax 图片账号后，SDK 把凭据限定在所配置的 API 来源。Base64 是默认结果格式。选择 URL 时，下载来源也须在安装时授权。生成后保留图片原件和 MiniMax 响应。

[MiniMax 文生图](https://platform.minimaxi.com/docs/api-reference/image-generation-t2i.md) · [MiniMax 图生图](https://platform.minimaxi.com/docs/api-reference/image-generation-i2i.md)

## MiniMax-H3

文生视频、单首帧、单尾帧、首尾帧和多模态参考五项操作支持 4 到 15 秒的 768P 或 2K 成片。多模态参考至少需要一张图片或一段视频，最多可同时选 9 张图片、3 段视频和 3 段 WAV 或 MP3 参考音频。角色参考音使用同一个音色槽，由适配器提交到 MiniMax 的参考音频字段。首尾帧操作与多模态参考互斥。原件使用数据 URI，包含编码开销的请求总大小上限为 64 MB。

“768P 再生成 2K”使用专用再生成接口。选中原始 768P 视频后，请使用原提示词和原参考素材。该操作不会从文字重新创建一段独立视频，也不支持另改时长或画幅。

视频操作与图片操作使用同一 MiniMax 账号。成果从已授权的 HTTPS 来源匿名下载。费用参考[按量计费](https://platform.minimaxi.com/docs/guides/pricing-paygo)。
