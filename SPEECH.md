# Recorduo 语音识别与一键剪口播

Windows x64 公开版随附五个 CPU 推理 DLL。Whisper Tiny、Whisper Small 和 Silero VAD 均由用户按需从上游下载。开发者无需将模型上传到自己的服务器。各组件适用各自许可，Recorduo 自有代码的 MIT 声明不改变第三方条款。

## 三项功能使用什么

| 功能 | 本地处理 | 首次使用 |
| --- | --- | --- |
| 自动字幕 | whisper.cpp 识别项目混音并生成带时间的文本。默认使用多语言 Tiny，也可选择多语言 Small 或自行选择本地 GGML `.bin`。 | 选用内置模型时，按提示下载并验证对应文件。 |
| 一键剪口播、预览停顿 | 通过 ONNX Runtime 运行 16 kHz Silero VAD，优先分析独立麦克风轨，否则读取带音频的源视频。按时间线和停顿阈值、保留间隔生成剪切方案。 | 没有可用的已验证缓存时，请求确认下载 Silero VAD。无需下载 Whisper。 |
| 配乐自动避让 | 用同一 Silero VAD 检测原始时间中的语音区段，供混音时调节配乐。 | 与口播剪辑共享缓存。 |

口播功能检测的是人声和停顿，不判别句意、口误或重复观点。环境声、背景说话声和轻声都可能影响结果，剪辑前可先预览。自动字幕也需校对。

## 模型和下载来源

默认发行清单不捆绑以下三个权重。内置模型按需保存到应用配置目录下的 `Models`，通过长度和 SHA-256 校验。每个下载链接都指向固定的上游提交。自行选择的文件不经过这套固定摘要验证，其权利、安全性和适用范围依文件来源而定。

| 模型原文件 | 字节数 | SHA-256 |
| --- | ---: | --- |
| [Whisper Tiny，多语言 GGML](https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.bin) | 77,691,713 | `be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21` |
| [Whisper Small，多语言 GGML](https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.bin) | 487,601,967 | `1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b` |
| [Silero VAD v6.3，16 kHz、opset 15](https://raw.githubusercontent.com/snakers4/silero-vad/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/src/silero_vad/data/silero_vad_16k_op15.onnx) | 1,250,932 | `59892301a48e373121ff29ef512598b4e5ff7ebba1a461e05d490fb3c21b354b` |

**Whisper**　[OpenAI 原始说明](https://github.com/openai/whisper/blob/86098128c0b4f24f0e2aa2994de830614b474227/README.md#license)明确代码和模型权重采用 MIT。[GGML 转换仓库的固定版本](https://huggingface.co/ggerganov/whisper.cpp/blob/5359861c739e955e79d9a303bcbc70fb988958b1/README.md)也标注 MIT。以上两项大小和 SHA-256 与[该版本的 LFS 元数据](https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/5359861c739e955e79d9a303bcbc70fb988958b1?recursive=true&expand=true)一致。核查使用文件元数据，未重新获取大型权重。MIT 允许商业使用、修改和再分发，分发副本或实质性部分时须保留版权及许可声明。请保留 [OpenAI 许可](licenses/OpenAI-Whisper.txt)及相关 [whisper.cpp 许可](licenses/whisper.cpp.txt)。

**Silero VAD**　[发布版 v6.3](https://github.com/snakers4/silero-vad/releases/tag/v6.3) 对应 `63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01`。[上游 LICENSE](https://github.com/snakers4/silero-vad/blob/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/LICENSE) 和 [README 正文](https://github.com/snakers4/silero-vad/blob/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/README.md)均为 MIT。依据[该提交的文件列表](https://api.github.com/repos/snakers4/silero-vad/contents/src/silero_vad/data?ref=63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01)获取对应的 [Git 文件对象](https://api.github.com/repos/snakers4/silero-vad/git/blobs/5c410bd6007678b51ae10154497ee4ad553864c2)，实测字节数和 SHA-256 均与上表及程序内置值一致。

**标注差异**　该版本 [README 源文件](https://raw.githubusercontent.com/snakers4/silero-vad/63d4a2a7bfce8cd9bb39ed8fa0afcb5236d73e01/README.md) 的徽章替代文本仍写有 `CC BY-NC 4.0`，徽章图像、链接、正文和正式许可均指向 MIT。[维护者在讨论 #817 中答复 MIT](https://github.com/snakers4/silero-vad/discussions/817)，该答复针对 v6.2.3 的另一份模型。当前交付依据固定版本的正式许可，支持商业使用与按条款再分发，并保留 [Silero Team 版权和许可](licenses/Silero-VAD.txt)。如合同要求对特定文件另行书面确认，应向 Silero Team 提供上述版本、文件名和摘要。此判断不延伸到其他 Silero 产品。

## 随附的 Windows x64 推理库

| 组件 | 文件与来源 | 许可和随附内容 |
| --- | --- | --- |
| Whisper.net.Runtime 1.9.1 | [NuGet 原包](https://www.nuget.org/packages/Whisper.net.Runtime/1.9.1) 的 `build/win-x64/` 中四个 DLL。Rust 直接调用原生 CPU 接口。 | [Whisper.net MIT](licenses/Whisper.net.txt)、[whisper.cpp 与 ggml MIT](licenses/whisper.cpp.txt)、[YaRN MIT](licenses/YaRN.txt)。[上游版本说明](https://github.com/sandrohanea/whisper.net/releases/tag/1.9.1)和[子模块记录](https://github.com/sandrohanea/whisper.net/tree/98278acc38ae23590cdfa9859f78f089abae52a7)指向 [whisper.cpp 1.8.5](https://github.com/ggml-org/whisper.cpp/blob/f24588a272ae8e23280d9c220536437164e6ed28/CMakeLists.txt#L3)。ggml CPU 的[相关上游说明](https://github.com/ggml-org/whisper.cpp/blob/f24588a272ae8e23280d9c220536437164e6ed28/ggml/src/ggml-cpu/ops.cpp#L5654)引用 YaRN。 |
| Microsoft.ML.OnnxRuntime 1.32.0 | [NuGet 原包](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.32.0) 中的 `runtimes/win-x64/native/onnxruntime.dll`。代码请求 C API 表版本 20，DLL 版本为 [1.32.0](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/VERSION_NUMBER)。 | [微软 MIT](licenses/ONNXRuntime.txt)、[完整第三方声明](licenses/ONNXRuntime-THIRD-PARTY-NOTICES.txt)、[隐私说明](licenses/ONNXRuntime-Privacy.md)。[Eigen 5.0.1 源码与两份补丁](sources/Eigen-5.0.1/README.md)另附，见 [MPL 2.0 第 3 节](https://www.mozilla.org/en-US/MPL/2.0/#responsibilities)。 |

以下 SHA-256 已与 NuGet 原包中的文件逐项核对。原包本身的 SHA-512 也已与 NuGet 官方目录中的 [Whisper.net.Runtime](https://api.nuget.org/v3/catalog0/data/2026.06.01.15.10.13/whisper.net.runtime.1.9.1.json) 和 [Microsoft.ML.OnnxRuntime](https://api.nuget.org/v3/catalog0/data/2026.11.13.10.13.14/microsoft.ml.onnxruntime.1.32.0.json) 校验信息比对。

```text
07EC2FAC4946005BA7380F2C2E9CCFA3AD23007592D074AA698ED5DF6BFB4938  Speech/whisper.dll
2E0AC238C2BC178A5C1F09B3BDE2421904B191BCE1CC1C13DC64309CA3B9CB36  Speech/ggml-whisper.dll
480A23AFC6DEEA301C5CDA66CF462FA2F2EB7FF9BCA63B8F4F933A0E8DC5D4DD  Speech/ggml-cpu-whisper.dll
E6C362421B6D5A5C1B52341F88D3D72764DE29F05141748CC3FAAD2F6348063F  Speech/ggml-base-whisper.dll
348C3D29D6995EEE37E3451825EADDB7EA7400BE3AFDA6CA2286B12BC775F042  Speech/onnxruntime.dll
```

**再分发范围**　上述五个 DLL 的主体项目均采用 MIT，允许商业使用和再分发，须保留相应版权及许可。ONNX Runtime 另含多种许可的依赖。公开版保留微软完整第三方声明，并在 `sources/Eigen-5.0.1/` 中提供 [Eigen 对应源码、两份补丁和还原说明](sources/Eigen-5.0.1/README.md)。转发这些组件时，请一并提供所需声明、MPL 覆盖文件的源码和改动，保留接收者依原条款使用这些文件的权利。源码版本依据微软发布的依赖配置核对，未独立复现微软的全部编译步骤。

## 数据处理与其他条件

字幕和停顿检测在本机执行。语音模块的模型下载请求访问上表来源及其重定向站点，可能暴露 IP 地址、请求时间及选取的模型文件名。所查处理流程未把用户音视频或识别文本作为模型下载请求的内容发送。自定义模型应来自可信来源。

[ONNX Runtime 官方隐私说明](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/docs/Privacy.md#disabling-telemetry)区分 1DS 与 Windows ETW。Recorduo 创建推理环境后调用 `DisableTelemetryEvents` 抑制非必要事件。此 API 无法排除更早发生的初始化事件。上游提供的 `ORT_DISABLE_TELEMETRY=1` 启动前选项适用于 1DS，传统 Windows ETW 不使用这一变量。本说明依据代码和上游资料，未通过网络抓包判定某次运行中是否发生遥测。详见 [Microsoft 隐私声明](https://privacy.microsoft.com/privacystatement)。

语音处理用到本机 FFmpeg 及 Microsoft Visual C++ x64 运行库。公开包不附带这两项，首次准备方式及其再分发条件见[外部运行组件](NON-RUST-NOTICES.md)。模型或代码的许可不授予他人录音、声音、音乐、文本或个人信息的使用权。
