# Seedream 第三方适配器

包 ID 为 `local.bgx.seedream-55-image`，包含 Seedream 5.5（`doubao-seedream-5-5-261028`）和 Seedream 5.0 Pro（`doubao-seedream-5-0-pro-260628`）。在比格熊的第三方适配器设置中选择含 `adapter-install.json` 的版本目录。点账号配置，选择已有北京方舟 API Key 卡，或填写 `https://ark.cn-beijing.volces.com/api/v3` 与 API Key，由账号中心建卡或匹配已有卡。

安装并绑定后，图片工作台可为两个模型分别选择文生图或参考图生图。参考图生图按素材栏顺序发送 1–10 张原图。单图最多 30,000,000 字节、两边各至少 15 像素、总像素最多 3600 万、宽高比在 1:16 至 16:1 内。接受宿主可测量的方舟参考图格式。当前宿主的 HEIC/HEIF 原图解码尚未通过集成验证。

1.0.6 需要支持 `synchronous-http-wait-v1` 的宿主。工作台后台保留原同步生图请求，方舟连接正常时可跨小时等待。连接中断后保留原任务记录，已验证的成果沿原检查点回收。

5.0 Pro 提供自动、1:1、16:9、9:16 画幅，分别发送 2K、2048x2048、2720x1530、1530x2720。默认关闭水印，支持 URL 与 b64_json。

5.5 默认 2K、PNG、自动背景、开启水印、URL 响应。清晰度可选 1K、1.5K、2K，画幅支持自动与横竖比例；自定义尺寸填写宽x高并选择自动画幅。透明背景须选 PNG。URL 模式在任务中立即下载原件，允许火山官方列出的 Seedream 下载源。b64_json 模式直接保存返回字节。输出图片预算为 32 MiB，响应 JSON 预算为 48 MiB。

收到原始响应后先保全响应和厂商用量，再验证并保存图像。若方舟受理状态未知或下载失败，先核对原回执与已存成果。URL 有效期为 24 小时。

厂商合同参见 [图片生成 API](https://docs.volcengine.com/docs/ark/image-generation-api?lang=zh)。结果源参见[火山引擎生成内容下载说明](https://docs.volcengine.com/docs/station-wide-acceleration/accelerate-large-model-generated-content-download?lang=en)。

尺寸表由适配器仓根目录执行 `python scripts/image-size-presets.py packages/cloud-adapters/seedream-55-image/size-presets.json packages/cloud-adapters/seedream-55-image/image-sizes.json --check` 核验。修改预算、画幅或厂商参考值后，去掉 --check 重新生成并核对此包的两个输入 schema。
