<p align="center">
  <img src="docs/release/recorduo.png" width="96" height="96" alt="Recorduo">
</p>
<h1 align="center">Recorduo</h1>
<p align="center"><strong>用 Recorduo，短时间内就能制作出精美的视频。</strong></p>
<p align="center">Recorduo 是一款基于 Rust、Skia 和 Direct3D 11 构建的高性能 Windows 原生录屏软件。</p>
<p align="center">
  <a href="README.md">English</a> · 简体中文
</p>
<p align="center">
  <a href="https://recorduo.pages.dev/">官方网站</a> ·
  <a href="https://github.com/HeMinghao508/Recorduo/releases">下载 Windows x64 版</a> ·
  <a href="#从源码构建">构建</a> ·
  <a href="CONTRIBUTING.md">参与贡献</a> ·
  <a href="LICENSE">MIT 许可</a>
</p>

录完一段操作演示，再决定哪里需要特写。Recorduo 将光标、运镜和标注保留为可编辑的内容。想放大某次点击，或剪短一段停顿，直接在时间线上调整就能完成，无需重录。

[![Recorduo 官网画布演示，可调节背景、内边距、圆角和阴影](docs/release/website-canvas.png)](https://recorduo.pages.dev/#canvas)

<p align="center"><sub><a href="https://recorduo.pages.dev/#canvas">体验交互式画布</a> · 演示中的 <a href="website/notices/credits.txt">macOS 壁纸来自 Apple</a>，未随 Windows 版分发。</sub></p>

## 从录制到导出

| 环节 | 可用功能 |
| --- | --- |
| 录制 | 选择整个屏幕、单个窗口或自定义区域，可同时录制摄像头、麦克风和系统声音。 |
| 突出重点 | 添加自动运镜，调整光标与点击效果，摆放摄像头画中画，给画面添加标注。 |
| 处理口播 | 在本机生成字幕，预览并裁剪停顿，说话时自动降低配乐音量。 |
| 导出 | 预览剪辑结果并导出 MP4。硬件编码和 RTX 增强能力取决于显卡与驱动。 |

## 下载与安装

需要 Windows 10 或 11 x64 和图形桌面。Windows N 版还需安装媒体功能包。

1. 前往 [Releases](https://github.com/HeMinghao508/Recorduo/releases)，在 **v0.1.0** 中选择一个带有 **FirstRun** 的版本。安装器和主程序均**未进行数字签名**。打开前请计算文件的 SHA-256，与同页 `SHA256SUMS.txt` 中对应的摘要比对。
2. **安装版**运行以 `Setup.exe` 结尾的文件，仅为当前用户安装。**便携版**将以 `Portable.zip` 结尾的文件完整解压到可写目录，保留同目录的 `portable.flag`，再运行 `Recorduo.exe`。升级前请备份 `UserData`。
3. 首次启动时，由你确认是否联网下载**约 197 MB** 的必要组件。FFmpeg 和 FFprobe 来自 Gyan，SkiaSharp 原生库来自 NuGet。可以取消并稍后重试。下载并校验通过后，程序会在本机缓存组件，之后可离线使用。

```powershell
Get-FileHash .\Recorduo-0.1.0-windows-x64-FirstRun-Setup.exe -Algorithm SHA256
```

语音和超分模型按需下载。若语音功能提示缺少运行库，请通过[微软官方渠道](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)安装或修复 Visual C++ x64 运行库。详见[语音处理](SPEECH.md)、[显卡支持](NVIDIA.md)及[数据与网络行为](docs/release/PRIVACY.md)。

## 技术架构

Rust 桌面程序通过 MacStyle UI Native、Skia 和 DirectWrite 绘制界面，由 DirectComposition 呈现。预览与导出按时间线位置读取同一份场景描述，再由 Direct3D 11 合成各图层。

[模块结构](docs/release/ARCHITECTURE.md) · [场景代码](native/crates/scene) · [GPU 合成](native/crates/gpu) · [运行组件清单](packaging/runtime.json)

## 从源码构建

准备 PowerShell 7.2+、[Rust Windows x64 GNU 主机工具链](https://rustup.rs/) 和 [LLVM-MinGW UCRT x86_64](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261215)。将 LLVM-MinGW 的 `bin` 目录加入 `PATH`，或将 `RECORDUO_LLVM_BIN` 指向该目录。阅读[第三方许可](THIRD_PARTY.md)后，在仓库根目录运行以下命令。

```powershell
rustup toolchain install 1.101.0-x86_64-pc-windows-gnu --profile minimal
rustup override set 1.101.0-x86_64-pc-windows-gnu
pwsh -NoProfile -File .\packaging\build.ps1 -Fetch
pwsh -NoProfile -File .\packaging\stage.ps1 -FetchRuntime -Destination .\dist\dev
.\dist\dev\Recorduo.exe --portable
```

构建脚本按锁文件获取依赖，再用 `--frozen` 编译。组装脚本会下载语音运行库，每次需指定**尚不存在的输出目录**。首次启动仍需按上文准备必要组件。

[构建与验包](docs/release/BUILD.md) · [Windows 自动构建](https://github.com/HeMinghao508/Recorduo/actions/workflows/windows.yml) · [提交问题](https://github.com/HeMinghao508/Recorduo/issues/new/choose)

## 许可与分发

Recorduo 自有代码采用 [MIT 许可](LICENSE)。双环 Logo 可随本项目分发，权利人保留 Recorduo 名称和商标权。第三方组件及用户导入的素材适用各自条款。公开版仅内置原创壁纸[「夜幕」](assets/wallpapers/Midnight.jpg)，画布面板中的 512 Pixels 链接指向独立站点。

请一并保留[第三方声明](NON-RUST-NOTICES.md)、[许可原文](licenses/)及[必要源码附件](sources/)。商业分发前，仍需核实 Adobe DNG 协议第 5 条、NVIDIA RTX 私有扩展的使用范围和编解码专利。详见[发布审查记录](docs/release/REVIEW.md)。
