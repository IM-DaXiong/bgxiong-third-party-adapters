# EchoV3 Flash 0.2.0

使用已配置 EchoMimic V3 Flash、Wan VAE、CLIP 及 CLIP Vision 的 ComfyUI 服务。安装时关联服务。本包不含模型和自定义节点。

在「语音驱动」选择 EchoV3 Flash，提供一张角色图和一条驱动音频。动作要求可留空。按实际录音时长取 4n+1 帧，保留原声，支持 0.52 至 200 秒。画幅与清晰度在同一个下拉框选择。帧率固定为 25 fps 以匹配音频特征。长片段会显著增加显存占用。

图生视频的「图和驱动音频」操作支持 2:3、3:2、1:1、16:9、9:16、4:3、3:4，分辨率随画幅选择。时长为 1 至 200 秒的画面上限，实际帧数还受录音时长影响。默认 512×768、10 秒。原「固定规格」操作保留 512×768、251 帧上限，兼容旧项目。各入口支持种子、步数（1 至 100，默认 8）、CFG（0 至 10，默认 6）和负面提示词。

新操作为 local.bgx.echov3-flash/speech 和 local.bgx.echov3-flash/flexible。原操作为 local.bgx.echov3-flash/driving-audio。按 ComfyUI_EchoMimic 示例 echov3_falsh_Workflow.json 的 9 个节点实现，源文件 SHA256 为 c62d4dc2d4c94e6d048d3a19bf0d6d8ada7a199d5e1c7115a22da042f5af367b。仅用宿主 SDK 访问媒体、服务和检查点。仅取消本次提交且仍在队列中等待的任务。

取消使用 SDK 远端取消操作。仅删除与本次请求和远端任务编号都匹配的唯一排队项。服务接收删除请求后返回 remote_requested，不能据此断言任务已停止。运行中的任务不调用全局中断。
