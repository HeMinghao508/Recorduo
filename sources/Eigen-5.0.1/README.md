# Eigen 5.0.1 源码与 ONNX Runtime 补丁

本目录向 Microsoft.ML.OnnxRuntime 1.32.0 的接收者提供 [MPL 2.0](Eigen-MPL-2.0.txt) 涵盖的 Eigen 源文件和相关改动。可直接离线读取、修改、重新构建这些源文件。请保留归档内各文件的原有许可及版权声明。源码归档包含多种许可的文件，不宜给整个归档统一改标。

- [Eigen.zip](Eigen.zip) 是 [eigen-mirror/eigen 的固定提交](https://github.com/eigen-mirror/eigen/tree/bc3b39870ecb690a623a3f49149a358b95c5781d) 原始 GitHub ZIP，未改动。其 SHA-1 为 `18eca78e961ac5e9123ccdff5035ab340dcc5e11`，与 [Microsoft 依赖清单](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/cmake/deps.txt#L17-L20) 一致。
- Microsoft 的[构建配置](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/cmake/external/eigen.cmake) 指定按顺序应用 [ZVector 补丁](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/cmake/patches/eigen/s390x-build-werror.patch) 和 [SSE2 补丁](https://github.com/microsoft/onnxruntime/blob/fab30a46491a40f5e4c968b80e8a59acbbb91b53/cmake/patches/eigen/sse2-pcmp-lt-int64-sign.patch)。本目录附原始补丁和清单副本 `ort-eigen.cmake`、`ort-deps.txt`，以及 [ONNX Runtime 许可](ONNXRuntime.txt)。
- 只修改 Eigen 的两个 `PacketMath.h`。第一处注释掉 ZVector 未使用变量，第二处更正 SSE2 的 64 位整数比较。补丁均可用于本归档。未宣称独立复现 NuGet 发布方的整个二进制构建。

## 还原方法

在本目录把 ZIP 解压到一个新目录。以解压出的 `eigen-bc3b39870ecb690a623a3f49149a358b95c5781d` 为工作目录，把补丁保留在上一级目录。用支持输入重定向的 shell 和 GNU patch 执行下列命令。

```sh
patch --binary --ignore-whitespace -p1 < ../s390x-build-werror.patch
patch --binary --ignore-whitespace -p1 < ../sse2-pcmp-lt-int64-sign.patch
```

校验文件的 SHA-256 如下。

```text
851549D5C28971BA2ED322E764F3C05929235D37187CAA252F0019E9755C6B89  Eigen.zip
A1A7B0CA8382CB00542587B6BC725F59ABD59AD5BB491825F7876AD6E344EF0B  s390x-build-werror.patch
94F013964D001680BD8253FBEE01173FA69F831288C7435A3B44B7C6B1A5A382  sse2-pcmp-lt-int64-sign.patch
```

