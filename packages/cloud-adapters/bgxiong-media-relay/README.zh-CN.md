# 比格熊媒体生成

版本 0.1.6，要求宿主提供 dynamic-model-catalog-v1 和短期授权。包内不包含访问凭据、模型清单或厂商密钥。可用模型以服务端返回的目录为准。

使用同级 SDK 命令行执行 build、check 检查 WASM，再运行 python build_package.py。安装时选择含 adapter-install.json 的完整目录。未获得授权时不提供云端模型。

0.1.6 保留中转排队的拒绝原因。图片和视频沿用原任务号查询。
