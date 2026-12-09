<div align="center">

# batchprint · Windows 批量打印小工具

**单 exe · 免安装 · 小而精的批量打印神器**

参照 WPS 批量打印功能的免费开源替代：多选文件、拖动排序、PDF 页面范围、图片直打、份数、进度与失败日志，一站式搞定。

[![Release](https://img.shields.io/badge/download-Releases-blue)](../../releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-lightgrey)](#-下载使用)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange)](https://www.rust-lang.org/)

</div>

---

## 📖 目录

- [功能一览](#-功能一览)
- [图片打印说明](#-图片打印说明)
- [下载使用](#-下载使用)
- [使用步骤](#-使用步骤)
- [页面范围语法](#-页面范围语法)
- [打印机状态识别](#-打印机状态识别)
- [打印历史](#-打印历史)
- [FAQ](#-faq)
- [从源码构建](#-从源码构建)
- [架构](#-架构)
- [Roadmap](#-roadmap)
- [参与贡献](#-参与贡献)
- [许可证](#-许可证)

## ✨ 功能一览

### 支持的文件类型

| 类型 | 扩展名 | 打印方式 | 页面范围 | 页数统计 |
|---|---|---|---|---|
| PDF | `.pdf` | **内置渲染直打** | ✅ 支持（如 `1-3,5`） | ✅ 精确页数 |
| Word | `.doc` `.docx` `.wps` | 系统关联程序 | ❌ 整份打印 | — |
| Excel | `.xls` `.xlsx` | 系统关联程序 | ❌ 整份打印 | — |
| PPT | `.ppt` `.pptx` | 系统关联程序 | ❌ 整份打印 | — |
| 文本 | `.txt` | 系统关联程序 | ❌ 整份打印 | — |
| OFD | `.ofd` | 系统关联程序 | ❌ 整份打印 | — |
| **图片** | `.jpg` `.jpeg` `.png` `.bmp` `.gif` `.webp` `.tif` `.tiff` | **内置 GDI 直打** | ❌ 单页 | ✅ 按 1 页计 |

> **PDF 和图片完全内置直打，不依赖任何外部程序**；打印 Word/Excel/PPT 等文档类型才需要系统已安装能打开它们的程序（WPS / Microsoft Office），按「文件关联」走。详见[打印方式说明](#-打印方式说明)。

### 主要功能

**文件添加与列表**
- 「添加文件」多选对话框（文档 + 图片两个过滤器）、「添加文件夹」一键扫入目录下全部支持类型
- 同一路径自动去重；文件类型彩色徽章（P / W / X / O / I）
- 逐文件勾选、份数调整（每份独立设置）
- PDF 显示精确页数；PDF 可单独设置页面范围，无效范围会在打印前弹窗提示

**排序**
- 🖱 鼠标拖动调整打印顺序
- ▲▼ 上移 / 下移按钮
- 打印顺序 = 列表顺序，先加的不一定先打

**打印预览**
- 每行操作列的 👁 按钮打开「打印预览」弹窗
- 图片：**真实预览**——白纸页面模拟 + 按打印同款算法（等比缩放居中整页）呈现，纸张大小直接读取所选打印机的默认纸张
- PDF：**页格图示**——总页数格点图，高亮当前页面范围将打印的页、浅色显示跳过的页，设置范围后一眼确认
- 文档类：打印信息卡（类型 / 页数 / 范围 / 份数 / 纸张 / 打印机 / 打印方式）

**打印机**
- 自动枚举系统已连接打印机（含网络打印机），一键刷新
- 实时状态识别：脱机、缺纸、卡纸、仓门打开、无墨粉、暂停等（异常打印机标橙色，可继续选择）
- 快捷跳转系统打印机设置页

**批量打印**
- 一键批量提交，按列表顺序逐个打印
- 批次进度条 + 逐文件状态（待打印 → 打印中 → 已提交 → ✔ 完成 / × 失败 / 已取消）
- 失败自动记录原因（如「文件关联缺失」「脱机」），附实时日志
- 打印过程中可「取消打印」，已提交任务不受影响
- 底部实时汇总：**N 个文件 / 共 X 页 / 耗纸约 Y 张**
- 📂 支持从资源管理器直接**拖放文件/文件夹**到窗口：拖入即清空当前列表并替换为拖入内容

**其他**
- 🌓 深色 / 浅色主题一键切换
- 单文件、免安装、无后台进程、不上传任何数据

## 🖼 打印方式说明

**图片：内置 GDI 直打** —— 图片不走 Windows「文件关联」打印（新版「照片」应用根本不注册打印动词，点了也白点）：

- **零依赖**：不依赖照片查看器、WPS 或任何第三方程序
- **EXIF 方向**：自动读取照片的 EXIF 旋转标记，手机竖拍的照片不会横着打出来
- **整页适配**：按可打印区域等比缩放并居中，不裁切、不变形
- **打印质量**：HALFTONE 半色调抖动，照片输出效果更好
- **多份合并**：份数 N = 同一打印任务的 N 页，队列里只出现一个任务
- **格式支持**：JPEG（含 EXIF）、PNG、BMP、GIF（首帧）、WebP（首帧）、TIFF

**PDF：内置 WinRT 渲染直打** —— 使用 Windows 10/11 自带的 PDF 渲染引擎（Windows.Data.Pdf）把页面渲染为 300 DPI 位图，再直接送入打印机：

- **零依赖**：不依赖 WPS、Adobe、浏览器或任何 PDF 关联程序；打印 PDF 时不会唤起任何其他软件
- **页面范围**：只渲染需要打印的页（如 `1-3,5`），不再生成临时文件
- **多份合并**：份数 N = 同一打印任务的 N 页，队列里只出现一个任务

**文档类（Word/Excel/PPT/OFD/TXT）** —— 取决于 LibreOffice 是否安装：

- 已安装 [LibreOffice](https://www.libreoffice.org/)（免费开源）：**headless 转换为 PDF 后走内置渲染直打**，彻底不碰 WPS；预览同样显示转换后的真实页面
- 未安装 LibreOffice：走系统关联程序（WPS / Office）按「文件关联」打印；预览退化为内置文本提取（docx/xlsx/pptx）

> 安装 LibreOffice 即可让 Office 文档完全脱离 WPS：`winget install TheDocumentFoundation.LibreOffice`

## 🧳 绿色便携部署（拷到任意电脑，不装任何东西）

放出 `batchprint-portable-lite.7z`（**106MB 压缩 / 492MB 解压**：exe + 精简 LibreOffice，保留 Writer/Calc/Impress 转换 + 中文字体，已删除帮助、多语言包、UI 图标、Python、Java 等非必需组件），解压后：

```
portable/
├─ batchprint.exe          ← 双击运行
└─ LibreOffice/            ← 精简 LibreOffice（自动被检测，无需安装）
   └─ program/soffice.exe
```

程序检测顺序：**exe 同目录 `LibreOffice/` → 系统安装的 LibreOffice → PATH**。只要 `LibreOffice` 文件夹和 exe 放在一起，拷到任何 Windows 10/11 电脑都能直接打印 Office 文档，全程不碰 WPS。

> 解压：Windows 11 资源管理器原生支持 7z；Windows 10 需装 [7-Zip](https://www.7-zip.org/) 或用 WinRAR。

排障：`set BATCHPRINT_DIAG=1` 后运行 exe，`%TEMP%\batchprint_diag.txt` 会写明当前 exe 路径和检测到的 soffice 路径（`NOT FOUND` 说明便携目录结构不对）。

> 只打印 PDF/图片的电脑完全不需要这个包——单 exe（12MB）零依赖即可。

## 📥 下载使用

1. 前往 [Releases](../../releases) 下载 `batchprint.exe`
2. 双击运行 —— 无需安装、无需管理员权限、无任何依赖

> 系统要求：Windows 10 / 11（x64）。杀毒软件首次拦截请选择「允许」（未签名开源程序常见提示）。
> 可选：安装 LibreOffice 后 Office 文档也能直接打印（PDF/图片开箱即用，永远不依赖任何外部程序）。

## 🚀 使用步骤

1. 点击左上角 **「+ 添加文件」**（支持多选）或 **「添加文件夹」**（扫入整目录）
2. 勾选要打印的文件，需要的话调整顺序、份数
3. PDF 文件可点开「范围」列设置页面范围（如 `1-3,5`），其余类型整份打印
4. 右下角选择目标打印机（异常状态会标注在旁边），点 **开始打印**
5. 底部查看进度与逐文件状态；完成后可在 **「打印历史」** 页回溯记录

## 📄 页面范围语法

仅对 PDF 生效，语法与常见打印机一致（1 起始页码）：

```
1-3,5        → 第 1、2、3、5 页
8-10         → 第 8、9、10 页
2            → 仅第 2 页
all / 留空   → 全部页
```

规则：
- 多段用英文逗号分隔，区间用 `-`，两端都包含
- 页码超出总页数、`0`、倒序区间（`5-3`）都会被视为无效
- 无效范围在点击打印时弹窗确认：可以「按全部页继续」或「取消修改」

## 🖨 打印机状态识别

列表中每个打印机会按 Windows 打印队列的真实状态标注：

| 状态 | 含义 |
|---|---|
| 脱机 | 打印机离线（含 WORK_OFFLINE 属性判定） |
| 缺纸 / 卡纸 / 纸张问题 | 供纸类故障 |
| 无墨粉 / 墨粉不足 | 耗材类故障 |
| 仓门打开 / 需人工处理 | 硬件类提示 |
| 已暂停 / 正在删除 | 队列控制状态 |

异常打印机仍可选择（橙色标注），方便你「先清队列再补纸」之类的操作。

## 🗂 打印历史

- 每次打印自动记录：时间、文件、类型、页数、份数、打印机、结果状态、失败原因
- 最多保留 **500 条**，超出自动丢弃最旧的
- 按状态筛选（完成 / 失败 / 已取消），支持一键清空
- 存储位置：`%APPDATA%\batchprint\history.json`（纯本地，绝不上传）

## ❓ FAQ

<details>
<summary><b>打印 docx / xlsx / pptx 失败，提示「文件关联缺失」？</b></summary>

这类文件交给系统关联程序打印。batchprint 会先尝试 `printto` 动词（直接指定打印机）；如果系统没注册该动作，会**自动降级**：临时把所选打印机切成系统默认打印机，改用 `print` 动词打印，完成后自动恢复原来的默认打印机。
如果两条路都失败，说明本机既没有 WPS 也没有 Microsoft Office 注册打印动作——请安装其一，或将该类型的默认打开方式设置为 Word/WPS 后重试。
</details>

<details>
<summary><b>图片打印出来方向不对？</b></summary>

本工具会自动应用 EXIF 方向。若图片本身没有 EXIF 信息（如截图、网页图片）而内容是横的，就会按原始方向打印。可先用看图软件旋转后再加入列表。
</details>

<details>
<summary><b>点了开始打印但文件没出来？</b></summary>

依次检查：① 打印机状态列是否标注了脱机/缺纸等异常；② Windows「设置 → 打印机」里查看队列是否堆积了任务（双击打印机图标可打开队列窗口）；③ 日志页里看每个文件的具体失败原因。
</details>

<details>
<summary><b>页数列为什么有的显示「—」？</b></summary>

只有 PDF 能精确统计页数；图片固定按 1 页计；Word/Excel 等交给系统打印，无法在本地得知页数。
</details>

<details>
<summary><b>会联网 / 收集数据吗？</b></summary>

不会。全部功能在本机完成，仅打印历史保存在本机 `%APPDATA%` 目录下。
</details>

## 🛠 从源码构建

### Windows 本机构建

```bash
git clone https://github.com/lianlonggang/batchprint.git
cd batchprint
cargo build --release
# 产物: target/release/batchprint.exe
```

### macOS / Linux 交叉编译

```bash
cargo xwin build --release --target x86_64-pc-windows-msvc
# 产物: target/x86_64-pc-windows-msvc/release/batchprint.exe
```

> 依赖：Rust stable（edition 2021）。交叉编译需要 `cargo-xwin`（`cargo install cargo-xwin`）。

## 🏗 架构

Rust + [gpui-kit](https://crates.io/crates/gpui-kit) 桌面 UI，Windows API 直接 FFI，单进程单窗口。

```
src/
├── main.rs      # 应用入口、窗口与主题初始化
├── ui.rs        # 全部界面：文件列表、打印机栏、日志、历史页
├── model.rs     # 数据模型：PrintFile / FileKind / Status、支持类型判定
├── pdf.rs       # PDF 页数统计（lopdf）+ 页面范围解析 + 拆分
├── imgprint.rs  # 图片直打：image 解码（EXIF 方向）→ GDI StretchDIBits 输出
├── job.rs       # 打印任务编排：逐文件提交、份数、取消、队列监控
├── printer.rs   # winspool FFI：枚举打印机（含状态）、默认打印机、队列任务
├── shell.rs     # ShellExecute：printto 打印关联、打开设置页/文件/文件夹
├── history.rs   # 打印历史：本地 JSON 持久化
└── theme.rs     # 主题色、中文字体注册、状态文案
```

更详细的设计文档见 [`docs/`](docs/)（需求分析 / 功能设计 / 架构设计 / 开发进度）。

### 技术要点

- **打印路径分两条**：PDF/Office 等走 `ShellExecuteEx` 的 `printto` 动词（依赖文件关联）；图片走 GDI 直打（`CreateDCW` → `StartDoc` → `StretchDIBits` → `EndDoc`），因为新版「照片」应用不注册打印动词
- **队列监控**：提交后轮询 `EnumJobs` 跟踪该文档的队列任务，捕获到「任务消失」或错误状态才算完成，超时按已送达处理
- **PDF 拆分**：页面范围通过 lopdf 生成临时 PDF 再打印，打印完自动清理

## 🗺 Roadmap

- [ ] 单文件重打（从列表/历史快速重印）
- [ ] 记住上次选择的打印机
- [ ] 图片旋转/裁剪微调
- [ ] 多语言

欢迎提 Issue / PR。

## 🤝 参与贡献

1. Fork 本仓库并新建分支
2. 提交前 `cargo check` / `cargo clippy` 保持零警告
3. 提交 Pull Request 并描述改动动机

## 📄 许可证

[MIT](LICENSE) © 2025-2026 lianlonggang
