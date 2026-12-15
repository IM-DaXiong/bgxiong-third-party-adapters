# 图像和视频 API 参考价（2026-12-16）

本批 5 个包使用宿主的 modelPresentation.pricing。Seedance 在安装信封里声明，其余四包随安装信封携带 model-presentation.json。更改价格也要升包版本。对每个包执行 SDK build、check、pack、check 和 caps，检查所有 capabilityContracts 的 modelIds 并集与资料键完全相等，核对 pluginId、pluginVersion 以及每个 pricing 的计费单位。价格仅用于显示，不参与执行、报价或结算。

| 包 | 模型数 | 定价来源 |
| --- | ---: | --- |
| Seedream 1.0.9 | 2 | [方舟图片生成](https://www.volcengine.com/docs/82379/1544106)的输入图及输出像素档位 |
| Seedance 0.1.6 | 2 | [方舟视频生成](https://www.volcengine.com/docs/82379/1544106#video-generation-price-examples)的无视频输入、横屏 5 秒示例 |
| 百炼媒体 1.3.2 | 10 | [北京区图像与视频单价](https://help.aliyun.com/zh/model-studio/model-pricing)，HappyWan Prime 区分输入和输出，Z-Image Turbo 区分提示词改写 |
| 可灵 1.2.3 | 9 | [图片](https://klingai.com/document-api/pricing/base/image.md)及[视频](https://klingai.com/document-api/pricing/base/video.md)人民币刊例价，4.5 不固化临时折扣 |
| MiniMax 媒体 1.1.2 | 3 | [国内按量计费](https://platform.minimaxi.com/docs/guides/pricing-paygo.md)，历史图片模型与 H3 文生视频 |

本批安装包通过 SDK 602e1cd 的离线校验和 61 项单测。未使用真实账号产生费用，桌面首装及升级待验。升级来源和目标包摘要见[发行记录](../release/evidence/20261216-media-pricing-online.json)。
