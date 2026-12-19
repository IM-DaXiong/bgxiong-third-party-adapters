# EchoV3 Flash 0.1.2

使用已配置 EchoMimic V3 Flash、Wan VAE、CLIP 及 CLIP Vision 的 ComfyUI 服务。安装时关联服务。本包不含模型和自定义节点。

在工作台选择图生视频，提供一张角色原图和一条驱动音频。原音同时进入 Echo_Predata 和 CreateVideo，角色音色不能替代驱动音频。支持提示词、负面提示词、种子、步数（1 至 100，默认 8）和 CFG（0 至 10，默认 6）。原工作流固定 512×768、25 fps、251 帧上限，实际长度还受音频和节点采样限制。

操作为 local.bgx.echov3-flash/driving-audio。按 ComfyUI_EchoMimic 示例 echov3_falsh_Workflow.json 的 9 个节点实现，源文件 SHA256 为 c62d4dc2d4c94e6d048d3a19bf0d6d8ada7a199d5e1c7115a22da042f5af367b。仅用宿主 SDK 访问媒体、服务和检查点。仅取消本次提交且仍在队列中等待的任务。

取消使用 SDK 远端取消操作。仅删除与本次请求和远端任务编号都匹配的唯一排队项。服务接收删除请求后返回 remote_requested，不能据此断言任务已停止。运行中的任务不调用全局中断。
