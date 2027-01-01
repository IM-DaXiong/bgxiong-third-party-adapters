# 本地语音合成适配器

IndexTTS-2.5、VoxCPM2 和 Piper 分别拥有独立的插件 ID、Cargo 工程、能力声明、资源身份和伴随程序。共同使用的源文件在编译时嵌入各自的 WASM 或复制进各自的运行目录。安装后没有共享进程或对其他包的运行依赖。

## 构建和验证

从适配器仓库根目录执行。需要同级 SDK 源码、已编译的 CLI 和 Worker、已有的 Cargo 依赖缓存和 wasm32-wasip2 目标。构建脚本使用 Python 3.11 以上版本和 jsonschema，端点测试还需要 FastAPI、uvicorn 和 httpx。

```powershell
$d = "packages/tts-adapters/local-tts-common"
python "$d/test_local.py"
cargo test --offline --locked --release --manifest-path "$d/../piper/companion/Cargo.toml" --target-dir "$d/target"
$out = "$d/target/check-$([guid]::NewGuid())"
python "$d/build.py" all --out $out
python "$d/smoke.py" piper --out $out --fixture
$plans = Get-ChildItem $out -Recurse -Filter provisioning.json | Select-Object -ExpandProperty FullName
cargo run --locked --offline --manifest-path "$d/check-plan/Cargo.toml" --target-dir "$d/target/validator" -- $plans
```

每次可将 `all` 换成 `indextts`、`voxcpm` 或 `piper` 单独构建。修改 SDK 合同、插件声明或版本后先运行 `python "$d/build.py" all --generate`，审查能力差异后重建。每次构建使用新目录，校验 SDK 目录、文件摘要、能力和离线探测。产物用于开发验证，签名、正式分发和受管资源准备由外层流程负责。

## 按需准备

IndexTTS 和 VoxCPM2 的构建从主仓 `resources/model-sources/model-sources.v1.json` 读取已登记来源。若主仓使用独立工作树，构建时用 `--model-sources` 指向同批登记表。输出根目录的 `provisioning.json` 与外层 `<pluginId>-<version>.provisioning.json` 字节相同。SDK 校验器验证资源组合、全部已缓存、全缺失、部分命中和拒绝旧解释器字段。

宿主仅在确认准备后，按已验归档摘要复用资源。每条 `bundle.resources[].id` 对应私有存储根下的同名目录，保留归档内布局。Python 和 wheelhouse 属于运行时，模型和辅助权重属于所选模型。安装器通过本版本的独立解释器从本地 wheelhouse 准备依赖。打包不取大件，运行时不执行安装脚本。旧环境可用于独立回归测试，历史下载标记或历史解释器文件均不能充当归档验签依据。

Piper 缺少经授权的可分发 CLI 和声库归档。其开发构建有可测的伴随程序和适配器，但无法生成完整的受管安装描述，不能以此上线。

## 真实合成

`smoke.py` 为一次测试启动当前包的伴随程序，向 SDK Worker 提交并检查音频对象、WAV 帧数和实际参数。Python 测试仅使用 CPU 和已有离线环境。下列变量分别指向已准备好的解释器和模型仓目录。

```powershell
$ref = "$d/../indextts/companion/assets/default_spk_zh.wav"
python "$d/smoke.py" indextts --out $out --python $indexPython --store $indexStore --reference $ref
python "$d/smoke.py" voxcpm --out $out --python $voxPython --store $voxStore --reference $ref
python "$d/smoke.py" piper --out $out --store $piperStore
```

省略 `--reference` 即可测试普通朗读。IndexTTS 带参考音时会将同一个测试 WAV 分别绑定为说话人和情绪两份媒体。模型从 `checkpoints` 读取。IndexTTS 辅助模型支持已有的 `checkpoints/hf_cache` 和 `hf_home/hub/.../snapshots/local` 布局，伴随程序不会复制权重、修改已装资源或发起下载。

## 宿主约定

宿主验证代码清单和资源，向所选包传入 `BGX_MANAGED_INSTANCE_ID`、`BGX_TTS_SIDECAR_PORT` 和 `BGX_TTS_STORE_ROOT`。Python 包使用各自已验的解释器执行 `companion/server.py`。Piper 直接启动 `companion/piper-session.exe`。运行实例只监听宿主分配的本机回环端口。健康检查为 `GET /health`，宿主应核对返回的实例标识。合成请求使用该实例标识，参考音按媒体句柄传输。

Piper 的存储目录中需要用户已授权的 `piper.exe`、配套依赖、声库以及受管的 `voices.json`。示例中的键为授权后的音色标识。只有受管映射表能指定文件，业务请求只传音色标识。历史绝对路径可由升级工具作为映射值保留。

```json
{
  "modelPath": "voices/default.onnx",
  "voices": {"speaker-01": "voices/role-01.onnx"}
}
```

每次有效合成请求仅启动一次 Piper 子进程。它收到文本输入后将 WAV 输出到标准输出，桥接程序返回结果后退出。未收到请求的实例在 60 秒后退出。没有经核验的可分发声库和 CLI，因此 Piper 不声明自动下载资源。`--fixture` 只验证真实 SDK、单次桥接、子进程参数和音频传输，不计作 Piper 真实推理。
