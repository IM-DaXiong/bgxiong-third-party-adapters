# Seedance

0.1.11 新增 2.5 标准版[样片模式](https://docs.volcengine.com/docs/ark/seedance-2-5-and-2-6?lang=zh)。在 480P 下选择 1080P 或 4K 作为正片规格，生成有效的 Draft 样片。选择 none 保持普通生成。选中同账号的样片后选择「样片转正」，只读显示样片 ID、目标规格与实际时长，提交新任务时由方舟自动复用原始内容。两个阶段独立计费。普通 480P、2.5 Flash 和 2.6 系列无该能力。

0.1.10 按所选型号声明图片、音频槽并预检素材数量。2.5 Flash 最多 10 张图片、5 个视频和 5 个音频，2.5 标准版为 30、10、10。保留已保存的操作标识。

0.1.8 修复 2.6 和 2.6 Flash 单型号操作缺少型号前缀的问题。未绑定时请在适配器设置中选择已有火山方舟账号并保存。

0.1.7 新增 [Seedance 2.6](https://ark.volcengine.com/region:cn-beijing/model/detail?name=doubao-seedance-2-6)（doubao-seedance-2-6-261215）和 [2.6 Flash](https://ark.volcengine.com/region:cn-beijing/model/detail?name=doubao-seedance-2-6-flash)（doubao-seedance-2-6-flash-261215）。两款复用方舟账号和下列六种操作，支持 720p、1080p 和 4–30 秒，标准版另支持 4K。编辑沿用原片时长。独立重绘仍只使用 2.5 标准版。

## Seedance 2.5

视频生成的六种操作支持标准版和 Flash（doubao-seedance-2-5-flash-261115），按所选模型提交。独立视频重绘仍使用标准版。

标准版使用火山方舟 `doubao-seedance-2-5-260628`。安装时绑定方舟 API Key。提交、原任务查询和取消使用方舟 API 来源，成片及尾帧通过 SDK 授权的成果来源下载。

- 文生视频、首帧和首尾帧各有独立操作。首尾帧分别接收原图。
- 全模态参考接收图片、音频以及视频地址。编辑和延长至少需要一条参考视频地址。
- 在「参考视频地址或素材 ID」中逐行填写公开 HTTPS 视频地址或 `asset://` 素材 ID。私有视频先通过有权限的渠道登记为方舟素材。内嵌 Base64 视频无法通过方舟的请求校验，适配包在提交前校验此字段。
- 启用「返回尾帧」后，SDK 保留方舟返回的可用尾帧原件和视频原件。

[火山方舟创建视频生成任务](https://docs.volcengine.com/docs/ark/create-video-generation-task-api?lang=zh)

## 0.1.4 视频重绘（离线候选）

独立的 `video.edit` 操作 `local.bgx.seedance-video/repaint` 使用当前已裁剪的 4–30 秒视频，支持背景图和服装图各一张。宿主核实同一账号、选区、素材版本与授权后，提交时通过 `repaintBinding` 文件租约传入对应的方舟视频素材 ID。没有有效绑定时会在生成前停止。重绘界面不接收视频网址。原有 `video.generate` 操作及其输入保持独立。

重绘请求固定使用 edit、adaptive 和 -1，默认 720p，可选 1080p。云端不生成新声音，保留原声由宿主合成。图片按背景、服装顺序附加，提示词模板位于 `src/repaint-prompt.txt`。当前只验证离线请求与模拟回包，尚未验证真人授权、云端出片和账单。
