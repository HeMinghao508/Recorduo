# Recorduo 0.1.0 第三方许可与再分发

## 自有内容

权利人 He Mio 确认当前版本的自有 Rust 代码、移植的自有实现、MacStyle UI Native 和 120 个内置光标图元按 [MIT](LICENSE) 提供。此版本的程序化壁纸及其生成器也按 MIT 提供。旧版已经授予的许可继续有效。请保留版权声明和许可全文。

双环应用图标可随本项目分发，名称和商标权由权利人保留。八段自有 PCM 音效获准随项目公开、修改和再分发。该授权不涵盖用户导入的图片、实际录制的光标、字体、工程、录音、示例或网站媒体。应用使用 Windows 系统字体，不附送字体文件。

## 首次运行

公开版安装器和便携包不含 FFmpeg、FFprobe、SkiaSharp DLL、VC++ DLL 或 NVIDIA 运行库。首次打开时，用户可以选择取消或从以下两个来源下载工具。最多约 197 MB，分段传输，校验归档与提取文件的大小和 SHA-256。验证通过后可以离线使用这些工具。

- Gyan 的 [FFmpeg 9.1 Essentials](https://www.gyan.dev/ffmpeg/builds/) 用于音视频处理，程序保留包内的许可和说明文件。
- NuGet 的 [SkiaSharp.NativeAssets.Win32 3.119.4](https://www.nuget.org/packages/SkiaSharp.NativeAssets.Win32/3.119.4) 用于渲染。原生库包含 Adobe DNG。请先阅读[相关许可](licenses/Adobe-DNG-SDK.txt)。

这些组件由终端从上游获取，Recorduo 不提供下载代理或镜像。改变托管方式、自建镜像、转交已初始化的便携目录或重新捆绑组件时，要重新核对随件许可、源代码提供义务和分发资格。语音识别、语音检测和超分模型仍分别按需下载。

## 源码与运行组件

| 项目 | 随附说明与条件 |
| --- | --- |
| Rust | [依赖清单](licenses/cargo-inventory.csv)记录许可证选项和包摘要。[Windows 依赖许可](licenses/Rust-dependencies.txt)包含构建依赖及过程宏，另附[标准库](licenses/Rust-standard-library.html)声明。选择多重许可中的适用条款，保留上游通知。 |
| SkiaSharp 原生库、图形组件 | [原生库与素材清单](NON-RUST-NOTICES.md)。This product includes DNG technology under license by Adobe Systems Incorporated. 公开商业分发前须评估 [Adobe DNG 协议](licenses/Adobe-DNG-SDK.txt)第 5 条。 |
| 超分辨率、编码 | [NVIDIA 驱动、NVENC 独立头文件和 Anime4K](NVIDIA.md)。仅调用本机驱动，不附带 NVIDIA SDK、模型或驱动。附[Chromium BSD 声明](licenses/Chromium-BSD.txt)以记录接口参考。 |
| 字幕和一键剪口播 | [模型、下载、再分发与隐私说明](SPEECH.md)。Whisper、Silero VAD 和通用超分系数均按需获取。用户自备模型另行核权。[ONNX Runtime 隐私说明](licenses/ONNXRuntime-Privacy.md)及 [Eigen 源码和补丁](sources/Eigen-5.0.1/README.md)随包提供。 |
| FFmpeg 及 FFprobe | 独立命令行程序，使用 Gyan Essentials GPLv3 构建，保留其 `ffmpeg/LICENSE`、`ffmpeg/README.txt` 和[来源记录](licenses/FFmpeg-SOURCE.txt)。若分发二进制，须落实[对应源码](https://www.gnu.org/licenses/gpl-3.0.en.html#section6)，涵盖所含非系统库、补丁和构建脚本。仅提供上游主页或一个提交哈希不能代替。 |
| Microsoft VC++ x64 | 语音库使用系统已有运行库，缺失时由用户从[微软官网](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)安装或修复 x64 版。若另行提供安装器或 DLL，须根据实际取得渠道核实[微软再分发许可](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files?view=msvc-170)和可分发文件清单。未随源码附送 DLL。 |
| NSIS | 仅安装程序使用。安装后 `licenses/NSIS-3.13.txt` 提供上游版权和使用条件。便携版不使用 NSIS。 |

## 发布范围

本地离线完整版及开发依赖包仅供内部保留，禁止将其与首次联网版一起上传。根目录的 MIT 许可只涵盖上述自有内容。尚未确认的商业用途、编解码专利、第三方组件或素材权利须独立评估。没有将网站、个人工程、历史示例或旧壁纸纳入发布包。

画布面板的 [512 Pixels](https://512pixels.net/projects/default-mac-wallpapers-in-5k/) 由独立作者运营。仅提供外部浏览入口。站内的 macOS 壁纸没有随包提供，下载和使用第三方图片时需另行核对权利，项目 MIT 许可不适用于这些图片。
