# Contributing to Recorduo

Issues and pull requests are welcome in English or Simplified Chinese. 欢迎用中文或英文反馈问题、提交改动。

## Report a problem

Choose a [report template](https://github.com/HeMinghao508/Recorduo/issues/new/choose). Include the Recorduo version, Windows build, install type and the fewest steps needed to reproduce the issue. For capture or rendering problems, include the GPU, driver, display scaling and capture mode.

Reproduce with a blank project or synthetic media. Remove names, local paths, screen contents, keystrokes and tokens from examples. Keep private projects, logs, recordings and portable profiles off GitHub. For a suspected security or privacy issue, use the app's feedback email privately and send only a description at first.

## Submit a change

1. Start a branch from `main`. Keep changes focused and describe the user-visible result.
2. Follow the [existing module boundaries](docs/release/ARCHITECTURE.md). Changes to scene behavior should be checked in preview and export. Keep network and model work off the drawing and scrubbing paths.
3. Follow the [build instructions](README.md#build-from-source) on Windows x64. Run checks relevant to your change. Describe the environment, results and any devices or cases you could not test. Clearly identify measurements and their conditions.
4. Check the staged diff. Include only assets you can redistribute and retain the relevant notices, source attachments and lockfiles. Review changes to [pinned resources](packaging/resources.sha256) before updating hashes.

Windows CI builds the native executable, checks its architecture and version, verifies resource hashes and runs offline component setup tests. Interactive installation, GPU playback, capture and full model inference require separate checks.

## 中文贡献指南

- [提交问题](https://github.com/HeMinghao508/Recorduo/issues/new/choose)时注明版本、Windows 系统版本、安装方式和最少复现步骤。采集或渲染问题请补充显卡、驱动、屏幕缩放和录制模式。
- 请用空白工程或自制测试素材复现。分享前去除姓名、本地路径、画面隐私、按键和令牌。不要上传私人项目、原始日志、录制或便携版数据。安全或隐私问题请通过应用内反馈邮箱私下描述。
- 从 `main` 新建分支，保持改动集中。遵循[模块边界](docs/release/ARCHITECTURE.md)，涉及画面时分别检查预览与导出，避免绘制和拖动时间线时同步联网。
- 按[构建说明](README.zh-CN.md#从源码构建)验证相关改动，说明实测环境、结果和未测范围。保留锁文件、第三方声明及必要源码附件。更新摘要前先核对资源差异。
- 自动构建只覆盖原生编译、架构和版本、资源摘要与组件准备的离线测试。安装、显卡、采集和完整推理仍需单独验证。

See [third-party distribution terms](THIRD_PARTY.md) and [privacy notes](docs/release/PRIVACY.md) before sharing files.
