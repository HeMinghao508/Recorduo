# 项目结构

```text
native/desktop           Windows 窗口、命令、工程、预览与录制会话
shared/macstyle-native   组件、图标、主题、动效及其 Skia 接口
native/crates            按功能边界拆分的 Rust 包
assets/wallpapers        公开版唯一内置壁纸 Midnight.jpg
Program/Recorduo.ico     窗口和程序资源编译所需的图标
packaging                构建、运行时装配、验包和隐私扫描
licenses, sources        许可全文、依赖清单及所需源码附件
```

## 主要调用关系

1. `desktop` 解析启动模式和独立会话，加载配置，检查媒体与渲染组件。若缺少组件，使用 Windows 原生绘制的准备窗口请求用户确认。`runtime` 在后台从上游获取固定版本，校验后替换缓存。录制子进程只读取已准备的组件。原生 UI 经 MacStyle UI Native、Skia 和 DirectWrite 绘制，DirectComposition 负责呈现。
2. `capture` 负责屏幕与窗口采集，`pointer` 记录输入侧车，`audio` 处理音轨，`listener` 负责异步播放，`nvenc` 封装驱动编码接口。`media` 管理独立媒体进程和文件格式。
3. `core` 保存工程、时间线和编辑操作，`scene` 组织背景、运镜、光标、摄像头和标注。`player` 与 `export` 读取对应时刻的场景，`gpu` 负责 D3D11 合成。导出过程不依赖界面控件状态。
4. `transcription` 处理模型文件、识别和语音活动检测，`captions` 管理字幕。`runtime` 和 `request` 负责固定版本组件和网络请求。超分系数由后台任务验证后传给 GPU 路径。
5. `native/desktop/Cargo.lock` 是桌面构建入口的版本依据。库的独立锁文件用于各自开发和验证。源码包导出时只带一份共享组件实现。历史 C# 对照、个人配置、官网及打包输出均与编译分离。

## 修改边界

编辑语义放入核心和场景层。预览交互不得在绘制或时间线拖动时同步下载模型。新增运行组件时记录上游许可、版本和文件校验信息，将必要声明加入发布清单。保留与旧工程兼容的路径、文件扩展名及读取逻辑。
