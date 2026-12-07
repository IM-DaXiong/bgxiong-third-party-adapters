# MiniMax-H3 原声数字人

在语音驱动工作台选一张人物图和一段录音。操作 `video.speech` 将同一个 LoadAudio 同时接入 H3 参考条件和 CreateVideo 音轨。

出站提示词以 `Use <Picture 1> as a reference frame and <Audio 1> exactly as it is.` 开头，把这段录音原样当成片声音。用户的动作要求接在中间。句末固定为 `Keep the framing, crop, camera height, and background of <Picture 1>. Do not zoom in or raise the camera.` 动作要求不能再要求推近或抬镜头。

画幅和百万像素写入与视频生成相同的 ResolutionSelector，倍数固定 32。宽高由该节点计算。

本包版本 0.1.2。不覆盖已发行的 0.1.0 与 0.1.1。

使用现有 ComfyUI 的 MiniMax H3 Ref2VA、Qwen3VL 文本编码器、H3 视频和音频 VAE。图源为本仓 H3 R2V 原声工作流的标准 20 步分支。保留一张人物参考，按输入录音计算帧数，并在解码后裁去网格补齐的画面。

原生 24 fps。提供八种画幅和 0.1–16 百万像素，宽高按 32 像素对齐。单次模型输入 length 上限 3600，按 24 fps 最多接收 150 秒录音。节点标注训练范围约 5–15 秒。更长时长和高像素组合对显存要求更高。长口播可在工作台选 10 或 15 秒为每段上限，在停顿处切段并依次生成、合片。

0.1.0 曾以 RTX 4090 验证 2 秒录音，480 × 832、24 fps、48 帧，当时只核对音轨，没有核对景别和口型。150 秒和 16 百万像素是输入合同上限。0.1.1 只改出站提示词。景别和口型仍待同一张图、同一段 5–15 秒原声的人工对比。
