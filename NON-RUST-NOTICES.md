# Recorduo 原生组件与素材声明

本文对应 Windows x64 公开发行方案。安装包和便携包包含五个语音推理 DLL、[许可原文](licenses/)及相关源码附件。首次使用时，程序会在用户确认后从上游取得固定版本的 FFmpeg 和 SkiaSharp 原生库。运行组件与按需下载的模型分别管理。历史离线完整版仅供内部使用。

## 图形和界面

- **SkiaSharp.NativeAssets.Win32 3.119.4**。公开包不含图形 DLL。程序直接从 [NuGet 原包](https://www.nuget.org/packages/SkiaSharp.NativeAssets.Win32/3.119.4) 取得 `runtimes/win-x64/native/libSkiaSharp.dll`，SHA-256 为 `7DEC3BA900AB353491E6446F0083739924C6F8DD668832E2F09D38EBFFDBBE1C`。该文件与内部离线版逐字节相同。保留 [SkiaSharp MIT 许可](licenses/SkiaSharp.txt)、[完整原生第三方声明](licenses/SkiaSharp-THIRD-PARTY-NOTICES.txt)及 [Skia BSD 许可](licenses/Skia-BSD.txt)。
- **Adobe DNG SDK**。[Windows 构建配置](https://github.com/mono/SkiaSharp/blob/f568ac94dd768ef9a2f593537cfde2dd0d348ef5/native/windows/build.cake#L65)启用了 DNG。[Skia 依赖清单](https://github.com/mono/skia/blob/7dbfc07dd33181f84e0958afb7ee805c6c769f0b/DEPS)固定了 [DNG SDK 版本及许可](https://android.googlesource.com/platform/external/dng_sdk/+/c8d0c9b1d16bfda56f15165d39e0ffa360a11123/LICENSE)。上述 DLL 内含 `SkDngHost`、`dng_camera_profile` 和 `dng_negative` 等类型信息。即使应用界面没有 DNG 选项，也要考虑该组件的许可。This product includes DNG technology under license by Adobe Systems Incorporated.
- **FreeType**。SkiaSharp 上游声明包含 The FreeType Project 的许可。相关部分由 [FreeType Project](https://freetype.org/) 的贡献者开发，版权和条件见[随附完整声明](licenses/SkiaSharp-THIRD-PARTY-NOTICES.txt)中的 FreeType 一节。
- **界面**。Recorduo 的 Windows 界面与 MacStyle UI Native 使用原生绘制。历史设计来源包括 [MacStyle UI React 1.2.0](https://github.com/HeMinghao508/macstyle-ui)（[MIT](licenses/macstyle-ui-MIT.txt)）。桌面程序使用 Windows 已安装的字体及系统字体回退，未随原生应用附送字体文件。
- **视频编码接口**。[nv-codec-headers n13.0.19.0](https://github.com/FFmpeg/nv-codec-headers/blob/n13.0.19.0/include/ffnvcodec/nvEncodeAPI.h) 中的 `nvEncodeAPI.h` 保留 [NVIDIA 文件头许可](licenses/NVENC.txt)。此项只覆盖该头文件。驱动及硬件功能由本机环境提供。

## 语音与图像模型

- 自动字幕、口播剪辑和配乐避让的模型、随附运行库、下载位置、完整性校验与隐私说明见 [SPEECH.md](SPEECH.md)。[ONNX Runtime 所用 Eigen 源码及补丁](sources/Eigen-5.0.1/README.md)可随本目录离线获取。
- 可选的图像与光标超分辨率功能按需获取 [Anime4K CNN x2 S](https://github.com/bloc97/Anime4K/blob/28535a4aff3deb55707a36c2f2d05009e0cb7fb3/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl) 文件，仅解析其数值权重。文件为 18,638 字节，SHA-256 为 `4C53EC2E287908F7EE7BCB266B0170421626D663576468B7D7DAFC62962649A4`。保留 [bloc97 项目 MIT 许可](licenses/Anime4K-MIT.txt)及 [2019–2021 文件内声明](licenses/Anime4K-CNN-x2-S-MIT.txt)。

## 商业分发时的 DNG 条件

[Adobe DNG SDK 协议](licenses/Adobe-DNG-SDK.txt)第 1、2 条允许免版税使用和分发，须遵守许可条件并保留版权及其他声明。第 6 条限制使用 Adobe 和 DNG 商标为产品背书或推广。若在商业产品中分发该组件，第 5 条要求分发方为 Adobe 抗辩、承担赔偿并使其免受相关损失。公开包不附带或镜像该 DLL，用户从 NuGet 直接获取。此交付方式不能保证免除第 5 条义务。商业推出前，发行方应核实实际交付安排是否触发该条及能否承担相应责任。

## 外部运行组件

- FFmpeg 和 FFprobe 在独立进程中处理媒体。公开包不含这两个程序，也不提供下载镜像。程序从 [Gyan Windows Essentials 9.1](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-essentials_build.zip) 获取 GPLv3 静态构建。见 [Gyan 构建页](https://www.gyan.dev/ffmpeg/builds/)、[FFmpeg 源版本](https://github.com/FFmpeg/FFmpeg/tree/74e4393595cf2b5857f0da925c4e0dd74ea306e5)及[项目许可说明](https://ffmpeg.org/legal.html)。如另行捆绑或镜像二进制，须为实际版本提供符合 [GPLv3 第 1、6 节](https://opensource.org/license/gpl-3.0) 的完整对应源码获取方式，涵盖相关非系统依赖、修改和构建脚本。上游主页或提交链接本身无法满足这项要求。
- Windows 提供 Direct3D、Direct2D、DirectWrite、DirectComposition、Windows Graphics Capture、Media Foundation 和 WASAPI 等接口。公开版使用系统 `System32` 中的 Microsoft Visual C++ x64 运行库，不附送微软运行库或安装器。缺少组件时，请从[微软官方页面](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)获取适用的 x64 版本。另行分发微软组件前须核实[微软许可条款](https://visualstudio.microsoft.com/license-terms/)及[可分发文件清单](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution)。

## 素材边界

Recorduo 应用图标可随项目分发，权利人保留名称和商标权。项目内置光标图元与录制文件里可能保存的实际系统或应用光标分开处理。项目许可不覆盖用户录制的应用界面、录音、第三方图标、字体文件、模型或其他导入媒体。对外发布录屏、示例工程和截图时，应确认相关权利和个人信息处理范围。
