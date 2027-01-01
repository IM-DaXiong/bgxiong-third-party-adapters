# 阿里百炼 · 千问音频 3.0 与 CosyVoice

此包是本地验证候选，尚未替换原有引擎。使用已绑定的阿里百炼按量账号。普通合成需选择系统音色或已登记的专属音色。CosyVoice v3.5 系列只有专属音色，需使用与登记时一致的型号。登记新音色暂未接通。

## 原有能力核对

基准来自主程序已存在的 speech/adapters/dashscope.rs、speech/dashscope_voice_design/{client,service}.rs、db/migrations/app_user_settings/vendors/dashscope_speech_models.rs 以及界面的 domain/local-tts/dashscopeSystemVoices.catalog.ts 和 VoiceDesignEnrollPanel.tsx。

| 原有能力 | 当前包及边界 |
| --- | --- |
| 3 个官方默认型号，另可配置模型 | 保留前三个默认型号的顺序，并纳入原界面有精确音色记录的型号和 CosyVoice v3.5 Flash。共 7 个固定型号。未登记的自定义型号不在当前静态模型合同内。 |
| 系统音色 | 198 条记录，保留中英文标签、特征、适用型号、顺序和试听语种。千问 3.0 Plus / Flash 各 2 / 4 条，CosyVoice v2 有 105 条，v3 Flash / Plus 各 87 / 2 条，其中两条跨型号。v3.5 Plus / Flash 均为零。voices.list@2 只列本地系统音色。 |
| 普通合成 | synthesize@3 同步提交。原样发送正文，音色和可选 instruction 去首尾空白，MP3、24000 Hz。校验专属音色与登记型号。合成不接受直接设计或参考克隆。旧界面只在千问展示 instruction，旧后端对全部型号透传。 |
| 回包 | 优先内嵌 Base64，再取对象或字符串结果链接。凭证只用于 POST。结果 GET 最多三次，保留签名参数。记录 usage.characters 和请求编号。 |
| 已登记音色管理 | voice.get@1 和 voice.delete@1 经 customization 接口查询和删除匹配型号的专属 ID。OK、DEPLOYING、UNDEPLOYED 分别映射为 active、processing、failed。不会将远端删除失败报告为成功。 |
| 新建专属音色 | 旧版调用 voice-enrollment 的 create_voice，服务端分配 voice_id。界面将当前时间转为 36 进制并取末 6 位，加 v 前缀。服务层允许空 prefix，非空限 1 至 10 个 ASCII 字母或数字。voice_prompt、preview_text 去空白后分别为 1 至 500、1 至 200 个字符，默认 zh、cosyvoice-v3.5-plus、WAV 24000 Hz。回包有预览音频、请求编号和 usage.count。SDK 的 enroll@3 和 @4 都要求 design.voiceId 是预留 ID，不含 prefix。@4 的 demoText 仅用于样本登记。当前包不声明创建操作，也不把 prefix 冒充 voiceId。 |

## 尚未对等的部分

- 只准绑定显式的百炼公共或北京、新加坡工作空间 HTTPS 源站。原生入口的空地址默认北京、自定义源站和未列明地域均未验证。主程序应从当前账号提取源站。
- 当前 SDK 只给对象形式 output.audio.url 的北京、新加坡 OSS HTTP 返回值签发等价 HTTPS 授权。字符串形式仅 HTTPS 可用。该候选只接受这两个地域的 OSS 结果，不绕过宿主授权。GET 失败后无旧版 300 和 600 毫秒等待，SDK 未提供通用定时等待端口。POST 不重复提交。
- 语音资产只支持与所选型号一致的 -vd- 或 -vc- 专属 ID。原系统按本地记录操作任意非空 ID。SDK 的标准资产结果不保留原始审核状态、预览文本、创建和修改时间字符串。旧版删除失败后仍清本地记录的策略、录入前提示词审计、FFmpeg 预览入库、历史音色归属和界面预填由宿主负责，未进行切换或联调。
- 在宿主支持无预留 ID 的设计、无默认音色的目录及专属音色管理之前，不能整体替换旧入口。离线验证未连接收费服务，不能证明远端提交成功或成品音质。

## 开发验证

传入同批 SDK 目录，其中包含 source 和 runtime。只在本包的 target 生成未签名候选，无需密钥。

~~~powershell
cargo test --locked --offline --lib
python test_contract.py --batch $batch --host-source $hostSource
python build.py --batch $batch --candidate
~~~

更新 SDK 或音色数据后，显式运行 python build.py --batch $batch --write-contracts --contracts-only，再执行以上验证。
