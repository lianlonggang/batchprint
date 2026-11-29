# batchprint · Windows 批量打印小工具

参照 WPS 批量打印功能的免费开源替代：**单 exe、免安装、小而精**。Rust + egui 编写，Windows x64。

## 功能

- 多选文件 / 添加文件夹（pdf、doc/docx/wps、xls/xlsx、ppt/pptx、txt、ofd、图片 jpg/jpeg/png/bmp/gif/webp/tif/tiff）
- 文件列表：勾选、类型徽章、页数（PDF 精确）、页面范围（PDF）、份数、状态
- **拖动排序** + 上移/下移按钮
- 选择系统已连接打印机（含网络打印机），一键刷新
- 批次进度条、逐文件状态、失败原因日志
- 总计：N 个文件 / 共 X 页 / 耗纸约 Y 张

## 使用

1. 下载 `batchprint.exe`（Releases），双击运行
2. 添加文件 → 勾选要打的 → 拖动调整顺序
3. 右下角选择打印机 → 开始打印
4. PDF 可设置页面范围（如 `1-3,5`）；其余类型按原样打印（由系统关联程序处理，如 WPS/Office）
5. 图片（jpg/png/gif/webp/bmp/tiff）由内置 GDI 直打，无需关联程序：自动应用 EXIF 方向、等比缩放居中到整页

> 打印 docx 等类型需要系统已安装能打开它们的程序（WPS / Microsoft Office）。

## 构建

```bash
# Windows x64 交叉编译（macOS/Linux）
cargo xwin build --release --target x86_64-pc-windows-msvc
# 产物: target/x86_64-pc-windows-msvc/release/batchprint.exe
```

## 架构

见 `docs/`（需求分析 / 功能设计 / 架构设计 / 开发进度）。

## License

MIT
