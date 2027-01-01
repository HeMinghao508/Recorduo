# 内置光标图元

图元源于 0.7.70 的自有矢量路径。权利人已确认此版本的 120 个内置图元按仓库根目录 [MIT](../../../../LICENSE) 授权。此授权不包含用户录制的系统光标、导入图片或第三方商标。生产构建直接读取下列图集，无需 .NET。

历史生成器 在独立临时目录调用原有矢量路径及 CursorAtlas(8)，六种家族含旧 blue，十种形态，有阴影和无阴影分别保留。在 SkiaSharp 3.119.4 的 x64 原版 BGRA8888 预乘画布中取得 120 个固定密度图元，每项单独使用 Deflate 无损存储。JSON 为构建清单，逐项记录矩形、热点、压缩偏移、存储长度、宽高和解压后 SHA-256，并含两个源文件的原始 SHA-256 和完整压缩包 SHA-256。Rust 的 `include_str!` 和 `include_bytes!` 明确引用两个文件，不读取外部可替换路径。解压时按该项的像素字节数加一限长，逐项检查摘要。

| 文件 | 字节或用途 | SHA-256 |
| --- | --- | --- |
| [cursor-atlas.json](cursor-atlas.json) | 图元索引 | 8D72308613F3C3D70C1FB3708D36BEDF9FF17E30B044B14C48F52D666DDC915D |
| [cursor-atlas.deflate](cursor-atlas.deflate) | 935810 | CC717F1A2C90FDF35014E3B039812688C27986BC26D7034BD27B342BF373BD38 |
