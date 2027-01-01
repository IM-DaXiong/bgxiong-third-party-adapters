# Breeze 受管升级候选

本目录只构建升级候选。原有线上包、已安装环境、选型和持久任务均保留原位。Breeze 继续关闭在线首装。本地校验结果中的 `suspendNewInstall` 只记录本批约束，实际首装门禁由签名目录和宿主执行。候选不可发布。

## 原能力对照

| 1.0.8 源码和 1.0.3 资源 | 1.1.0 候选 | 验证边界 |
| --- | --- | --- |
| `adapter/src/lib.rs`，SDK V2 合成操作版本 1 | 沿用三模式映射、文字控制、参考音、必需的参考文本、种子 0 至 4294967295、原参数回执，改用合成操作 3 | Rust 对照三模式、边界和拒绝旧合同 |
| `adapter/src/durable.rs` 与 `companion/durable_jobs.py` | 保留提交解疑、幂等、排队取消、执行中等真实终态、按摘要取回音频、迟到提交拦截 | 原任务测试和候选 Rust 测试。历史库仍由原冻结身份处理 |
| `companion/sidecar_server.py` | 编译时保留原 HTTP 业务路由与批处理，替换准备逻辑与可写目录。仅用分配的回环端口和当前实例标识 | 对比路由集合，验证不含下载器或固定端口 |
| `companion/request_map.py`、`breeze_runtime.py` 和上游快照 | 保留原映射、中文和英文、CUDA 要求、运行参数及采样方式 | 静态内容与原清单逐项核验。未做候选 CUDA 推理 |
| `provisioning.json` 中 Python、依赖、SoX、模型四份归档 | 同一 URL、摘要和字节数。代码直接由新包文件清单绑定。旧启动脚本与下载器不随候选分发 | SDK 仅计入四份已选资源，总计 10,843,145,792 字节。已核验缓存全命中时缺件为零 |

生产切换仍须完成签名包和目录验证、确认现有资源的受信来源、核验主仓来源登记与升级工具、验证实际环境依赖和首次推理、冻结任务恢复及卸载保全。既有环境检查只读回执、必需文件和 Python 依赖元数据，不直接把旧路径或历史脚本作为运行授权。候选把写入放在本版本的 `state/jobs-v1` 和 `state/tmp_refs`，不能据此自动接管另一份 storeId 的历史任务。

## 离线构建

在适配器仓库根执行，指定本批实际的 SDK runtime 和新的输出目录。需要本机已有的 Rust 依赖、wasm32-wasip2、Python 3.11 以上及 jsonschema。本过程不会调用安装器、启动模型或下载权重。

```powershell
$b = "packages/tts-adapters/breeze"
$sdkRuntime = (Resolve-Path "../bgxiong-adapter-sdk/artifacts/1753cbd*/mt01-debug/runtime").Path
$out = "$b/v2/target/candidate-$([guid]::NewGuid())"
python "$b/tests/durable_jobs_test.py" -v
python "$b/tests/release_identity_test.py" -v
python "$b/v2/build_candidate.py" --sdk-runtime $sdkRuntime --out $out
python "$b/v2/test_candidate.py" --out $out
cargo run --locked --offline --manifest-path "$b/../local-tts-common/check-plan/Cargo.toml" --target-dir "$b/v2/target/validator" -- "$out/local.tts.breeze/1.1.0/provisioning.json"
```

在已有安装的机器，给 `test_candidate.py` 追加 `--existing` 并传入原受管资源版本目录，可额外核对存储回执、文件和依赖。构建脚本只消费现有 1.0.8 源码，独立生成新版本的 Cargo 工程、能力和受管包，保留旧版目录。
