# ComfyUI 千问 Image 2.1 图生图 1.1.0

安装后在 ComfyUI 中选择「千问 Image 2.1 BF16 · 图生图」或「千问 Image 2.1 INT8 · 图生图」。
每次提供 1–16 张图片。按输入顺序在提示词中指明各图用途，例如“保留图1的场景，只把衣服换成图2的款式”。
提示词直达 TextEncodeQwenImage21。包内不运行提示词增强模型。输出尺寸使用工作台设置。
两个操作仅切换 Qwen3-VL 8B 编码器，分别需要 qwen3vl_8b_bf16.safetensors 和 qwen3vl_8b_int8_convrot.safetensors。
共同使用 qwen_image_2.1_int8_convrot.safetensors 与 qwen_image_2.1_vae_bf16.safetensors。
需要支持 TextEncodeQwenImage21 多图输入的 ComfyUI。默认连接 http://127.0.0.1:8188。
沿用原 BF16 插件 ID，升级前等旧任务结束。包不含权重。
Built with Qwen. 使用模型时请遵守对应模型许可。

插件标识 local.bgx.comfy-qwen-image-21-i2i-bf16
