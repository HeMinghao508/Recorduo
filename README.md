# Recorduo

适用于 Windows x64 的本地录屏和视频编辑器。录制屏幕、单个窗口或自定义区域，组合摄像头、麦克风和系统声音。录完可继续剪辑、自动运镜、处理光标、添加标注、生成字幕和导出视频。

界面使用 Rust、MacStyle UI Native、Skia、DirectWrite 和 DirectComposition。预览和导出共用场景描述，Direct3D 11 负责 GPU 合成。生产程序无需 .NET、WPF 或浏览器运行时。

## 首次使用公开版

在图形桌面上启动，首次准备需联网。点击「下载」后从 Gyan 和 NuGet 获取已固定版本的 FFmpeg、FFprobe 与 SkiaSharp，合计最多约 197 MB。用户也可以取消。工具通过校验后会保留在本机，以后不必重复下载。内置语音和超分模型按需获取。

语音库需要 Windows 的 Microsoft Visual C++ x64 运行库。若缺失或版本过旧，可从[微软官网](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)安装或修复后重新启动。录制、剪辑和导出不要求先安装语音模型。

## 从源码开始

要求 Windows 10/11 x64、PowerShell 7.2+、Rust Windows GNU 工具链和带 windres 的 LLVM-MinGW。使用源码包根目录，不需要旧版工程。详见[构建与验包](docs/release/BUILD.md)。

```powershell
# 仅首次获取锁文件中的 Rust 依赖，随后使用 --frozen 编译
pwsh -NoProfile -File .\packaging\build.ps1 -Fetch
# 阅读第三方许可后，获取固定版本运行组件并组装到新目录
pwsh -NoProfile -File .\packaging\stage.ps1 -FetchRuntime -Destination .\dist\dev
.\dist\dev\Recorduo.exe --portable
```

开发机已有离线依赖时，按构建说明准备本地缓存，可省略 `-Fetch` 和 `-FetchRuntime`。机器必须有可用的图形桌面。Windows N 版需要安装 Media Feature Pack。硬件编码、RTX 增强及采集能力视驱动与设备而定，4K60 是高性能设备优化目标。

## 使用与数据

- 安装版从开始菜单运行。便携版完整解压到可写目录，保留 `portable.flag`。便携版的 `UserData` 存放配置、工程和模型，升级时不要覆盖。
- 公开版仅内置原创壁纸「夜幕」。旧工程中其他内置壁纸在本版回退到夜幕，读取时不改写存档。可从画布面板点击 [512 Pixels ↗](https://512pixels.net/projects/default-mac-wallpapers-in-5k/) 浏览独立站点的 macOS 壁纸合集，再用「＋」导入有权使用的图片。
- [语音识别和口播](SPEECH.md)在本机推理。Whisper 和 Silero VAD 按需获取，预先下载模型并非启动要求。[超分与 NVIDIA](NVIDIA.md)列明驱动路径和通用模型来源。联网下载和 ONNX Runtime 诊断行为见[隐私说明](docs/release/PRIVACY.md)。

![程序化壁纸预览](assets/wallpapers/Midnight.jpg)

## 开发与分发

[模块结构](docs/release/ARCHITECTURE.md) · [构建、打包与检查](docs/release/BUILD.md) · [依赖和素材声明](THIRD_PARTY.md) · [发布检查](docs/release/REVIEW.md)

当前自有代码按 [MIT](LICENSE) 授权。应用图标允许随项目分发，名称和商标权保留。第三方组件与素材分别适用各自许可。本地构建产物未经签名，分发前须完成发布检查。
