<p align="center">
  <img src="docs/release/recorduo.png" width="96" height="96" alt="Recorduo">
</p>
<h1 align="center">Recorduo</h1>
<p align="center"><strong>Create polished videos in no time.</strong></p>
<p align="center">Recorduo is a high-performance native screen recorder for Windows, built with Rust, Skia, and Direct3D 11.</p>
<p align="center">
  English · <a href="README.zh-CN.md">简体中文</a>
</p>
<p align="center">
  <a href="https://recorduo.pages.dev/">Website</a> ·
  <a href="https://github.com/HeMinghao508/Recorduo/releases">Download for Windows x64</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="CONTRIBUTING.md">Contribute</a> ·
  <a href="LICENSE">MIT</a>
</p>

Record a walkthrough, then decide where viewers should look. Recorduo keeps cursor motion, zooms and annotations editable on the timeline. You can change the framing of a click or shorten a pause without recording the whole take again.

[![Recorduo canvas demo with controls for background, padding, corner radius and shadow](docs/release/website-canvas.png)](https://recorduo.pages.dev/#canvas)

<p align="center"><sub><a href="https://recorduo.pages.dev/#canvas">Try the interactive canvas</a> · The Windows app does not include the <a href="website/notices/credits.txt">macOS wallpapers by Apple</a> shown in this demo.</sub></p>

## From capture to export

| Step | What you can do |
| --- | --- |
| Record | Capture a display, a window or a region with optional webcam, microphone and system audio. |
| Direct attention | Add automatic zooms, tune cursor and click effects, position the webcam overlay and annotate the frame. |
| Edit speech | Generate captions locally, preview pauses before cutting them and lower music while a speaker is talking. |
| Export | Preview the edit and export to MP4. Hardware encoding and RTX enhancement depend on your GPU and driver. |

## Install on Windows

Use Windows 10 or 11 x64 with a graphical desktop. Windows N editions need the Media Feature Pack.

1. Open [Releases](https://github.com/HeMinghao508/Recorduo/releases) and choose one **FirstRun** package for **v0.1.0**. The installer and application are **unsigned**. Compare the file's SHA-256 with the matching entry in `SHA256SUMS.txt` before opening it.
2. Run the file ending in **Setup.exe** to install for the current user, or extract the file ending in **Portable.zip** to a writable folder and run `Recorduo.exe`. Keep `portable.flag` beside it. Back up `UserData` before upgrading a portable copy.
3. On first launch, confirm a download of **about 197 MB** for FFmpeg and FFprobe from Gyan and the native SkiaSharp library from NuGet. You can cancel and try again later. Recorduo verifies the downloads and caches them for offline use.

```powershell
Get-FileHash .\Recorduo-0.1.0-windows-x64-FirstRun-Setup.exe -Algorithm SHA256
```

Speech and upscaling models download on demand. If speech features report a missing runtime, install or repair the [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170). See [speech processing](SPEECH.md), [GPU support](NVIDIA.md) and [data and network use](docs/release/PRIVACY.md).

## How it works

The Rust desktop app draws its interface with MacStyle UI Native, Skia and DirectWrite. DirectComposition presents the result. Preview and export read the same scene description at a given point on the timeline, and Direct3D 11 composites the layers.

[Architecture](docs/release/ARCHITECTURE.md) · [Scene code](native/crates/scene) · [GPU compositor](native/crates/gpu) · [First-run components](packaging/runtime.json)

## Build from source

Use PowerShell 7.2+, the [Rust GNU host toolchain](https://rustup.rs/) for Windows x64 and [LLVM-MinGW UCRT x86_64](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261215). Put LLVM-MinGW's `bin` directory on `PATH` or set `RECORDUO_LLVM_BIN` to that directory. Run these commands at the repository root after reviewing the [third-party terms](THIRD_PARTY.md).

```powershell
rustup toolchain install 1.101.0-x86_64-pc-windows-gnu --profile minimal
rustup override set 1.101.0-x86_64-pc-windows-gnu
pwsh -NoProfile -File .\packaging\build.ps1 -Fetch
pwsh -NoProfile -File .\packaging\stage.ps1 -FetchRuntime -Destination .\dist\dev
.\dist\dev\Recorduo.exe --portable
```

The build fetches locked dependencies and compiles with `--frozen`. Staging downloads the speech libraries and requires a **new** destination directory. The first launch still needs the component download above.

[Build and packaging guide](docs/release/BUILD.md) · [Windows CI](https://github.com/HeMinghao508/Recorduo/actions/workflows/windows.yml) · [Report a problem](https://github.com/HeMinghao508/Recorduo/issues/new/choose)

## License and distribution

Recorduo's own code is available under the [MIT License](LICENSE). The double-ring logo may accompany this project. The rights holder reserves the Recorduo name and trademark rights. Third-party components and imported media have separate terms. The only bundled wallpaper is the original [Midnight](assets/wallpapers/Midnight.jpg). The 512 Pixels link opens an independent site.

Keep the [notices](NON-RUST-NOTICES.md), [licenses](licenses/) and [required sources](sources/) together. Before commercial distribution, review the open questions about Adobe DNG section 5, NVIDIA's private RTX extension and codec patents in the [release review](docs/release/REVIEW.md).
