# Windows x64 构建与打包

## 前置条件

从新的源码包解压目录运行命令，路径建议较短，支持空格。生产构建不需要网站、维护者的工程、旧版 .NET 环境、私有注册表或其他代码仓库。源码已包含唯一的 MacStyle UI Native 快照。若从维护者的工作树开发，Cargo 会直接引用并列的 `MacStyle UI Native`。导出脚本仅在生成快照时调整两个路径依赖。

1. 在 x64 Windows 10/11 上使用 [PowerShell 7.2+](https://github.com/PowerShell/PowerShell/releases) 和 [Rust](https://rustup.rs/) 的 GNU 主机工具链。验证版本为 rustc、Cargo 1.101.0，目标 `x86_64-pc-windows-gnu`，需要 `rust-lld.exe`。仅向 MSVC 主机工具链添加目标不够。
2. 安装 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases) x86_64 UCRT。已验证版本 20261215，Clang 23.1.8。将其 `bin` 加到 PATH，或把 `RECORDUO_LLVM_BIN` 指向该目录。需要 `clang.exe`、`llvm-ar.exe` 和 `windres.exe`。工具版本不同应重新验证。
3. 可选的本地工具安装目录为 `.local/rust` 和 `.local/llvm-mingw-20261215-ucrt-x86_64`。保持原工具的 bin、lib 等目录结构。脚本只在当前进程内设置变量。可在源码根目录使用 rustup 按目录切换版本。

```powershell
rustup toolchain install 1.101.0-x86_64-pc-windows-gnu --profile minimal
rustup override set 1.101.0-x86_64-pc-windows-gnu
rustc -vV
Get-Command cargo,clang,llvm-ar,windres
```

## 在新目录构建

```powershell
pwsh -NoProfile -File .\packaging\build.ps1 -Fetch
pwsh -NoProfile -File .\packaging\stage.ps1 -FetchRuntime -Destination .\dist\app
.\dist\app\Recorduo.exe --portable
```

`-Fetch` 先按 `native/desktop/Cargo.lock` 获取依赖，编译用 `--frozen --release`。请先查阅[第三方说明](../../THIRD_PARTY.md)及上游条款。`stage.ps1 -FetchRuntime` 只从 [runtime.json](../../packaging/runtime.json) 标记为 `bundled` 的两个 NuGet 包提取五个语音 DLL。脚本核对包和内部文件的长度与 SHA-256，并检查 [resources.sha256](../../packaging/resources.sha256) 中的图标、壁纸、源码附件与许可。校验失败时停止。每次组装使用新的路径。

首次运行时点击「下载」，从 Gyan 和 NuGet 获取 `first-run` 标记的 FFmpeg 与 SkiaSharp。合计约 197 MB，需额外预留解压和暂存空间。下载完成后核验文件，后续可离线启动。缺少 VC++ x64 时按[微软说明](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)安装或修复，再使用语音功能。模型仍按功能分别下载。

- 使用已准备的离线依赖时，将同版本内部依赖包中的 `.cargo`、`vendor`、`.local` 复制到全新源码根目录。不要覆盖个人配置。执行上述命令时去掉 `-Fetch` 和 `-FetchRuntime`。Rust 和 LLVM-MinGW 仍需单独安装。
- 也可传入 `-Runtime <目录>`。该目录按 `runtime.json` 的 `file` 字段组织，默认 `.local/runtime`。组装需要 `Speech` 下的五个文件。完整离线验包还要准备 `ffmpeg` 下四个文件和 `SceneCompat` 下的图形库。请使用上游原包，切勿把运行过的便携目录作为发布材料。
- 安装包和 ZIP 不含 AI 权重。应用的按需下载逻辑与构建脚本独立。首次使用相应功能需要访问模型来源。上游网络不可用时，已校验的离线依赖仍能用于构建。

## 生成候选件

按[安装器说明](../../packaging/windows/README.md)准备 NSIS 3.13 和完整 7-Zip x64。设置 `NSISDIR` 为 NSIS 解压根目录，`SevenZip` 传入 7z.exe 的实际路径。下例假定工具位于 `.local/tools` 并且已备好离线依赖。在线构建可追加 `-FetchCrates -FetchRuntime`。

```powershell
$env:NSISDIR = (Resolve-Path .\.local\tools\nsis-3.13).Path
pwsh -NoProfile -File .\packaging\release.ps1 -Destination .\dist\candidate -SevenZip .\.local\tools\7zip\7z.exe
```

流程读取 Cargo 版本、检查 PE 版本、按清单组装。`check-payload.ps1` 拒绝清单外文件。安装器静态解包并核对后，再向便携包加入 `portable.flag`。便携包重新解压后也逐文件核对 SHA-256。

`release.ps1 -FetchRuntime` 还会取得两份首次启动组件，仅写入独立的验证缓存。测试脚本向两份解包副本分别放入已验证的缓存，再使用 `--smoke` 检查启动、离线媒体组件加载和首帧绘制。此步骤要求图形桌面，未通过时不生成最终校验清单。测试副本、`.local/packages`、`.local/downloads` 均不可上传。

要独立测试空缓存联网下载，可在配置好工具链的源码目录运行以下命令。此测试会从两个上游实际获取约 197 MB 并使用临时配置验证离线复用。

```powershell
. .\native\env.ps1
cargo test --release --frozen --manifest-path .\native\crates\runtime\Cargo.toml first_run_upstream_and_offline_reopen -- --ignored
```

安装器只针对当前用户，新装路径为 `%LOCALAPPDATA%\Programs\Recorduo`。已有安装目录时会停止。便携版请完整解压。正式签名时先签应用，再打包、签安装器，复核安装及卸载，最后重新生成校验清单。当前脚本不使用证书、不上传文件。

若要验证程序目录和运行组件目录分离后的预览与导出，在同一 PowerShell 中设置 `RECORDUO_TEST_PORTABLE` 为验包生成的临时 `portable\Recorduo` 解包目录。该目录必须有 `portable.flag` 和准备好的 `UserData\Components`，请勿使用个人数据目录。以下测试生成短片，调用 D3D11 预览和 MP4 导出，再检查结果。

```powershell
cargo test --release --frozen --manifest-path .\native\desktop\Cargo.toml portable_cache_preview_and_export -- --ignored
```

## 维护

- `packaging/audit.py` 支持 Python 3.10+。在独立目录执行 `python -I -B packaging/audit.py --release <待审目录>`。压缩文件必须另行解压，匹配项需要人工检查。退出码 0 表示规则未匹配，1 表示发现匹配，2 表示存在未读项。
- 修改资源及许可后请逐项复核差异并更新对应摘要。程序化背景的源文件为 [wallpapers.rs](../../packaging/wallpapers.rs)，以 Rust 2024 优化模式编译后，依次传入新输出目录和 FFmpeg 路径。生成器不读取旧图片，不参与桌面程序运行。
- 迁移期的全量测试依赖本地对照帧、原项目和真实设备，不随源码分发。基本复现使用上述构建和启动检查，不能以未配置这些素材的全量测试结果判定产品通过。
