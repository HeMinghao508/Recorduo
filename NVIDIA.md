# Recorduo 的画面超分、光标超分与 NVIDIA 编码

## 当前桌面版的发布结论

**保留现有 RTX 超分、NVENC 和通用超分回退。** 本次按 Windows 原生代码、运行组件清单和公开条款核查。Recorduo 只调用用户已安装的 NVIDIA 驱动。当前清单不含 NVIDIA 专有二进制、NGX 运行库或模型，现阶段无需申请分发这些文件。应用自有代码的 MIT 许可不覆盖用户的驱动。

| 发布情形 | 处理方式 |
| --- | --- |
| 公开源码、发布本地桌面客户端 | 保留独立 NVENC 头文件和[许可](licenses/NVENC.txt)、[Chromium BSD 声明](licenses/Chromium-BSD.txt)及 [Anime4K 文件许可](licenses/Anime4K-CNN-x2-S-MIT.txt)。打包时拒绝混入 NVIDIA 驱动、SDK 二进制及模型。 |
| 商业桌面版使用 RTX 私有扩展进行离线导出 | 公开驱动条款未一概禁止收费桌面应用，但未专门说明此扩展的商用范围。需要书面确定性时，可使用文末模板向 NVIDIA 核实。不得暗示已获 NVIDIA 认证。 |
| 云端批处理、商业托管或数据中心部署 | 另行核查硬件和部署许可。GeForce 或 Titan 驱动协议限制商业托管，且不授权该软件用于数据中心。 |
| 新增 SDK、运行库或驱动分发 | 先按实际取得版本核对可分发文件、通知和署名要求。既往若接受过其他 SDK 协议或复用其示例，另查该协议。 |

## 1. RTX 超分与本机驱动

`native/crates/gpu/src/device/rtx.rs` 调用 D3D11 的 `VideoProcessorSetStreamExtension`，仅配置当前视频处理流。GUID 为 `d43ce1b3-1f4b-48ac-baee-c3c25375e6f7`，三个 32 位参数分别为版本 1、方法 2 和开关。初始化会比较合成测试块的输出，未检测到增强效果时回退到通用模型。

[微软 API 文档](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11videocontext-videoprocessorsetstreamextension)说明具体参数由驱动定义。[Chromium 实现](https://chromium.googlesource.com/chromium/src/+/7f07e438db09d11ce63bf7a38c7947180588d0e4/ui/gl/swap_chain_presenter.cc#216)提供了接口参考。[NVIDIA RTX Video SDK 产品页](https://developer.nvidia.com/rtx-video-sdk)介绍了创作工具的离线视频处理场景。该技术说明未对当前私有扩展参数承诺长期兼容或单独授权。

[NVIDIA 驱动协议](https://www.nvidia.com/en-us/drivers/geforce-license/)第 1.1、2.1、2.6–2.9 及 6 条涵盖安装、使用、硬件范围、技术限制、托管与其他许可。用户需遵守实际安装版本的条款，使用支持的 NVIDIA 硬件，不得绕过驱动限制。GeForce 或 Titan 软件限相应自有硬件。第 1.1(d) 条的分发许可限于特定开源内核平台，不能用于随包提供 Windows 驱动。

本版未集成 [RTX Video SDK](https://developer.nvidia.com/rtx-video-sdk/getting-started)。未取得其包内协议，也未核实 `nvngx_vsr.dll` 等文件的再分发条件。用户驱动内部的更新行为由其自身管理。

## 2. 通用模型与下载行为

- `native/crates/transcription/src/models.rs` 的 `UPSCALE_X2` 指向 [Anime4K_Upscale_CNN_x2_S.glsl 原件](https://raw.githubusercontent.com/bloc97/Anime4K/28535a4aff3deb55707a36c2f2d05009e0cb7fb3/glsl/Upscale/Anime4K_Upscale_CNN_x2_S.glsl)，提交为 `28535a4aff3deb55707a36c2f2d05009e0cb7fb3`。文件头版权为 `Copyright (c) 2019-2021 bloc97`。[同提交仓库根许可](https://raw.githubusercontent.com/bloc97/Anime4K/28535a4aff3deb55707a36c2f2d05009e0cb7fb3/LICENSE)只标 2019 年，随附声明以具体文件头为准。
- 画面或光标任一开关启用时，`native/desktop/src/ui/super_resolution.rs` 和 `native/desktop/src/sr.rs` 会检查用户配置目录的 `Models/Anime4K_Upscale_CNN_x2_S.glsl`。已启用超分的工程在打开时也会触发检查。缺失或校验不符时经 HTTPS 下载到临时文件，检查长度和 SHA-256 再替换，加载前复验。该文件不在原生打包清单中。运行时的网络访问是对固定公开 URL 的获取，此路径没有向上游提交画面或录音的代码。
- `native/crates/gpu/src/sr.rs` 只解析四层共 1,024 个有限浮点系数。画面通用路径编译项目内的 `upscale.hlsl`，真实光标增强走本地 CPU 实现。下载的 GLSL 不作为可执行着色器编译。
- `native/crates/scene/src/native/mod.rs` 和 `native/crates/gpu/src/device/upscale.rs` 将画面增强用于放大区域的暂停预览和导出。自动模式也先等待通用模型就绪，再按硬件、图块大小和显存条件尝试 RTX。初始化或处理失败时改用通用 CNN，资源仍不满足时保留原画面。模型下载或校验失败时，预览可保持原画面，启用超分的导出会在 `native/desktop/src/movie.rs` 等待模型，超时或失败则提示重试或关闭超分。

## 3. NVENC 与 SDK 条款

`native/crates/nvenc/vendor/nvEncodeAPI.h` 与 [FFmpeg/nv-codec-headers n13.0.19.0 原件](https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/n13.0.19.0/include/ffnvcodec/nvEncodeAPI.h) 一致。文件头的 MIT 型许可允许商业使用和分发该头文件，要求保留版权与许可声明。`native/crates/nvenc/build.rs` 在编译时核对摘要。`native/crates/nvenc/src/abi.c` 只从系统目录加载 `nvEncodeAPI64.dll`，符合 [NVIDIA 编码指南](https://docs.nvidia.com/video-technologies/video-codec-sdk/13.0/nvenc-video-encoder-api-prog-guide/index.html)描述的运行时加载方式。

[Video Codec SDK 官网](https://developer.nvidia.com/video-codec-sdk)分别提供独立接口头和完整 SDK。完整包所链接的 [DesignWorks 协议](https://developer.download.nvidia.com/designworks/DesignWorks_SDKs_Samples_Tools_License_distrib_use_rights_2017_06_13.pdf)第 1.5 条规定了受其约束的软件在商业应用中的通知要求。现有代码只引入独立许可的头文件，未发现仅因使用该头文件而须履行完整 SDK 通知的依据。音视频编码标准、专利和商标权仍需按发行地区及实际用途评估。

## 4. 本次校验值

| 对象 | 字节数 | SHA-256 |
| --- | ---: | --- |
| Anime4K 固定版本上游文件和已缓存副本 | 18,638 | `4c53ec2e287908f7ee7bcb266b0170421626d663576468b7d7dafc62962649a4` |
| 从该文件头提取的 Anime4K-CNN-x2-S-MIT.txt | 1,113 | `c48f866bb7b5b3dbc73bed38d0615a2f91da3af1237ed150e72169d925e4e026` |
| 原版 nvEncodeAPI.h 和仓库内副本 | 311,883 | `4fe4094541ef0f8a13249d97a8692dc5f835a6e9dd42eeadb3e2f7321d54dc7e` |
| NVENC 的 vendor/LICENSE 与发行物 NVENC.txt | 1,225 | `8efcbad819d19f7dee9af7d50e1fcd3544f67d9e5c99b0ee1fe0bf4506647a22` |
| 上述 DesignWorks 协议 PDF | 404,812 | `4ccb6f18c67706c4663a360943809c0576e454f17a7fff4530c66caf930f7e7d` |

校验值用于确认本次审阅的文件版本。驱动版本、SDK 协议以及发布地区的法律要求仍需按实际分发情形确认。

## 5. 可选的许可询问模板

[驱动协议](https://www.nvidia.com/en-us/drivers/geforce-license/)列出的咨询地址为 [driver-licensing@nvidia.com](mailto:driver-licensing@nvidia.com)。以下为草稿，未发送。

> **Subject** — RTX video enhancement in a Windows desktop editor
>
> Hello NVIDIA Licensing Team,
>
> Recorduo is an open-source Windows desktop editor. It calls the user's installed NVIDIA driver through D3D11 VideoProcessorSetStreamExtension (GUID d43ce1b3-1f4b-48ac-baee-c3c25375e6f7, version 1, method 2) for local preview and offline export. We distribute no NVIDIA driver, SDK binaries or models.
>
> Does this use in free and paid desktop builds require a separate agreement, notification or attribution? Please point us to the applicable terms. Thank you.
