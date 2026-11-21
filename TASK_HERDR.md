# batchprint 功能修复任务（交给 herdr coder）

项目：`E:\githubspace\batchprint` — Rust + egui 0.29 / eframe 0.29 的 Windows 批量打印工具。
界面全部中文。**不要 git commit，不要动 `src/ui.rs.bak`。**

## 背景

- 界面代码 `src/ui.rs`（约 1100 行，刚重写过）：顶部标签页（文件 / 打印历史）、TableBuilder 文件表、底部打印机选择栏 + 「🖨 开始打印」按钮。
- 打印机抽象 `src/printer.rs`：`#[cfg(windows)] mod imp`（winspool FFI：EnumPrintersW level 4 / GetDefaultPrinterW / EnumJobsW）+ `#[cfg(not(windows))] mod imp` 空存根，`pub use imp::*`。
- Shell 工具 `src/shell.rs`：print_to / open_printer_settings / open_path / reveal_in_explorer，同样是 windows imp + 非 Windows 存根。
- 构建：`cargo build`（本机 rustc 1.99，target/debug/batchprint.exe）。

## 任务 1：打印机列表显示在线/状态

用户要求：打印机列表要显示打印机是否正常或在线。

方案（按此做，可微调）：
- `src/printer.rs` Windows imp：把 `list_printers()` 改为返回结构体（如 `PrinterInfo { name: String, ok: bool, state: String }`），改用 `EnumPrintersW` **level 2**（`PRINTER_INFO_2W`），其 `Status`/`Attributes` 字段判断状态：
  - 脱机判定：`Status & PRINTER_STATUS_OFFLINE (0x80)` 或 `Attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE (0x400)`
  - 其他错误位（PAPER_JAM/DOOR_OPEN/ERROR/TONER_LOW 等）归为"异常"，取优先级最高的一项作为 state 文本（如「脱机」「缺纸」「卡纸」「错误」「已暂停」），全部正常则 state 为空、ok=true
  - `PRINTER_STATUS_PAUSED (0x1)` 归为「已暂停」
  - 注意 PRINTER_INFO_2W 的 pPrinterName/pPortName/pDriverName 是 LPWSTR 指针，缓冲区布局按 struct 偏移解析
- 非 Windows 存根同步加同结构的空实现（返回空 Vec），保持 Mac 可编译。
- `src/ui.rs` 底部栏：
  - 下拉每一项显示 `名称 · 状态`（脱机/异常的项用 RichText 灰/橙色），正常的不加尾巴或加「· 在线」均可，自定。
  - 选中框 selected_text 也带状态后缀（如 `xxx（脱机）`）。
  - 若当前选中的打印机脱机/异常，「开始打印」按钮仍可用但给出 hover 提示（Windows 排队打印本来就能脱机提交，不要禁用按钮）。
- 调用方适配：`ui.rs` 里 `self.printers: Vec<String>` 需要跟着改（如 `Vec<PrinterInfo>`），刷新按钮逻辑同样适配。

## 任务 2：打印机设置按钮修复

用户报告「打印机设置…」点了没反应。
原因：`src/shell.rs` 里 `open_printer_settings()` 用 CLSID `::{222245AE-17F0-4ACB-9B8E-3A2EF8BACF9E}` 直接调 ShellExecuteExW，Win11 上不可靠。
修法：改用 `ms-settings:printers` URI（ShellExecuteExW 的 lpFile 直接传 `ms-settings:printers`，verb "open"）。保留函数签名不变。
非 Windows 存根不动。

## 任务 3：图标方框（tofu）

用户报告好几个图标显示成方框，包括「🖨 开始打印」前的打印机符号。
原因：中文字体 msyh.ttc 没有 emoji 字形；egui 默认字体里的 NotoEmoji 覆盖不全；部分符号（⠿ ✎ ▾ ⬆ ⬇ ⟳ ✘）根本不在 emoji 字体里。
修法（两步都要做）：
1. `install_fonts()`（src/ui.rs）：在字体加载里追加 Segoe UI Emoji：
   - 读 `C:/Windows/Fonts/seguiemj.ttf`，`FontData::from_owned`，插入 `FontFamily::Proportional` 的**末尾**（作为回退，不要插到 0），也 push 进 Monospace 末尾。
   - 注意 egui 0.29 对 emoji 渲染不完整，若某些仍方框，靠第 2 步兜底。
2. 把依赖冷门字形的符号全部换成中文字体必有的字形：
   - ⠿（拖拽手柄）→ `≡`
   - ✎（手动输入页面范围）→ `改` 或 `▶`
   - ⬆/⬇（上移/下移）→ `▲` / `▼`
   - ⟳（刷新打印机）→ `刷新` 文字按钮
   - ✘（失败）→ `×`
   - `✔` 保留（Segoe UI Emoji 有）但若担心可换 `√`
   - 所有字符串里的 `️`(U+FE0F variation selector) 全部删掉。
   - 保留的 emoji（🖨 📄 🕘 📁 🗑 ☀ 🌙 ⚠ ℹ ❌ 等）在补载 seguiemj 后应能显示；如个别仍方框，直接换文字或安全字形。
3. 检查全文件其余符号（⚠️ ℹ️ ❌ ▾ 等），确保没有遗漏的冷门码位。

## 验证（必须全做）

1. `taskkill //IM batchprint.exe //F`（可能有旧实例占着 exe 导致链接失败；不存在就忽略报错）
2. `cargo build` 0 error（警告可容忍）
3. 启动 `./target/debug/batchprint.exe` 后台跑，`sleep 5` 后确认进程还在（tasklist），然后 taskkill 关掉
4. 用 `cargo clippy 2>&1 | grep -E "^error"` 确认无 clippy error（原有警告不用管）

## 完成后

在最终回复里报告：每个任务改了哪些文件/函数、cargo build 输出末 5 行、冒烟结果。不要 commit。
