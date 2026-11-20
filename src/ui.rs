use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, FontData, FontDefinitions, FontFamily, RichText, Sense};

use crate::job::{self, PrintSpec, UiMsg};
use crate::model::{FileKind, PrintFile, Status};
use crate::{printer, shell};

const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);

pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let candidates: [(&str, &str); 4] = [
        ("cjk-msyh", "C:/Windows/Fonts/msyh.ttc"),
        ("cjk-msyhbd", "C:/Windows/Fonts/msyhbd.ttc"),
        ("cjk-simhei", "C:/Windows/Fonts/simhei.ttf"),
        ("cjk-simsun", "C:/Windows/Fonts/simsun.ttc"),
    ];
    for (id, path) in candidates {
        if let Ok(data) = std::fs::read(path) {
            defs.font_data.insert(id.to_string(), FontData::from_owned(data));
            defs.families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, id.to_string());
            defs.families
                .entry(FontFamily::Monospace)
                .or_default()
                .push(id.to_string());
            break;
        }
    }
    ctx.set_fonts(defs);
}

pub struct BatchPrintApp {
    pub files: Vec<PrintFile>,
    pub printers: Vec<String>,
    pub printer_idx: usize,
    pub printing: bool,
    pub progress: (usize, usize),
    pub rx: mpsc::Receiver<UiMsg>,
    pub tx: mpsc::Sender<UiMsg>,
    pub cancel: Arc<AtomicBool>,
    pub log: Vec<(String, LogKind)>,
    pub drag: Option<usize>,
    pub drag_y: f32,
    pub row_centers: Vec<f32>,
    pub insert_at: Option<usize>,
    pub drag_done: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum LogKind {
    Info,
    Error,
}

impl Default for BatchPrintApp {
    fn default() -> Self {
        let printers = {
            let mut p = printer::list_printers();
            p.sort();
            p
        };
        let default_idx = printer::default_printer()
            .and_then(|d| printers.iter().position(|p| *p == d))
            .unwrap_or(0);
        let (tx, rx) = mpsc::channel();
        Self {
            files: Vec::new(),
            printers,
            printer_idx: default_idx,
            printing: false,
            progress: (0, 0),
            rx,
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            log: Vec::new(),
            drag: None,
            drag_y: 0.0,
            row_centers: Vec::new(),
            insert_at: None,
            drag_done: false,
        }
    }
}

impl eframe::App for BatchPrintApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 处理打印线程消息
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::Status { idx, status, note } => {
                    if let Some(f) = self.files.get_mut(idx) {
                        if let Status::Failed(_) = status {
                            self.log.push((
                                format!("❌ {} - {}", f.name, note),
                                LogKind::Error,
                            ));
                        }
                        let msg_text = note.clone();
                        f.status = status;
                        f.note = msg_text;
                    }
                }
                UiMsg::Progress { done, total } => self.progress = (done, total),
                UiMsg::Finished => {
                    self.printing = false;
                    let failed = self
                        .files
                        .iter()
                        .filter(|f| matches!(f.status, Status::Failed(_)))
                        .count();
                    let done = self
                        .files
                        .iter()
                        .filter(|f| matches!(f.status, Status::Done))
                        .count();
                    self.log.push((
                        format!(
                            "打印批次结束：成功 {} 个，失败 {} 个",
                            done, failed
                        ),
                        if failed > 0 {
                            LogKind::Error
                        } else {
                            LogKind::Info
                        },
                    ));
                }
            }
        }

        self.draw_toolbar(ctx);
        self.draw_file_table(ctx);
        self.draw_bottom_bar(ctx);
        self.draw_log_window(ctx);

        if self.printing {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

impl BatchPrintApp {
    fn checked(&self) -> impl Iterator<Item = &PrintFile> {
        self.files.iter().filter(|f| f.checked)
    }

    fn summary(&self) -> String {
        let n = self.files.len();
        let mut pages = 0u32;
        let mut sheets = 0u32;
        for f in &self.files {
            let p = f.pages.unwrap_or(1);
            pages += p;
            sheets += p * f.copies.max(1);
        }
        format!("总计：{n} 个文件，共 {pages} 页，耗纸约 {sheets} 张")
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        let mut added = 0;
        for p in paths {
            if PrintFile::is_supported(&p)
                && !self.files.iter().any(|f| f.path == p)
            {
                self.files.push(PrintFile::new(p));
                added += 1;
            }
        }
        if added > 0 {
            self.log.push((format!("已添加 {added} 个文件"), LogKind::Info));
        }
    }

    fn draw_toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui
                    .button("＋ 添加文件")
                    .on_hover_text("支持多选：PDF / Word / Excel / PPT / TXT / OFD")
                    .clicked()
                    && !self.printing
                {
                    let paths = rfd::FileDialog::new()
                        .add_filter(
                            "可打印文档",
                            &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "ofd", "wps"],
                        )
                        .pick_files();
                    if let Some(paths) = paths {
                        self.add_paths(paths);
                    }
                }
                if ui
                    .button("📁 添加文件夹")
                    .on_hover_text("添加文件夹中全部支持的文档")
                    .clicked()
                    && !self.printing
                {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        let mut paths = Vec::new();
                        if let Ok(rd) = std::fs::read_dir(&dir) {
                            for e in rd.flatten() {
                                let p = e.path();
                                if p.is_file() && PrintFile::is_supported(&p) {
                                    paths.push(p);
                                }
                            }
                        }
                        paths.sort();
                        self.add_paths(paths);
                    }
                }
                let checked_n = self.checked().count();
                if ui
                    .add_enabled(checked_n > 0 && !self.printing, egui::Button::new("🗑 清除选中"))
                    .clicked()
                {
                    self.files.retain(|f| !f.checked);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.weak(self.summary());
                });
            });
            ui.add_space(6.0);
        });
    }

    fn draw_file_table(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            self.row_centers.clear();

            if self.files.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.heading("还没有文件");
                    ui.add_space(8.0);
                    ui.weak("点击左上角“添加文件”或“添加文件夹”，支持多选");
                });
                return;
            }

            egui::Grid::new("files")
                .num_columns(8)
                .spacing([6.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.weak("排序");
                    ui.weak("文件名");
                    ui.weak("页数");
                    ui.weak("页面范围");
                    ui.weak("份数");
                    ui.weak("状态");
                    ui.weak("操作");
                    ui.end_row();

                    let n = self.files.len();
                    for i in 0..n {
                        self.draw_row(ui, i);
                        ui.end_row();
                    }
                });

            // 计算拖拽插入位置
            if let Some(from) = self.drag {
                let py = self.drag_y;
                let mut at = 0usize;
                for &b in &self.row_centers {
                    if py > b {
                        at += 1;
                    }
                }
                self.insert_at = Some(at.min(self.files.len()));
                // 画插入线
                let y = self.row_centers.get(at).copied().unwrap_or_else(|| {
                    self.row_centers.last().copied().unwrap_or(0.0) + 24.0
                });
                let width = ui.ctx().screen_rect().width() - 24.0;
                ui.painter().line_segment(
                    [egui::pos2(12.0, y), egui::pos2(width, y)],
                    egui::Stroke::new(2.5_f32, ACCENT),
                );
                let _ = from;
            }
            if self.drag_done {
                self.finish_drag();
                self.drag_done = false;
            }
        });
    }

    fn draw_row(&mut self, ui: &mut egui::Ui, i: usize) {
        let printing = self.printing;
        let f = &mut self.files[i];
        let row_color = f.kind.badge().1;

        // 拖拽手柄
        let handle = ui.add_sized(
            [18.0, 22.0],
            egui::Label::new(RichText::new("⠿").color(Color32::from_gray(150)).size(12.0))
                .sense(Sense::click_and_drag()),
        );
        if handle.dragged() {
            self.drag = Some(i);
            self.drag_y = ui.input(|r| r.pointer.latest_pos().unwrap_or_default().y);
        }
        if handle.drag_stopped() {
            self.drag_done = true;
        }

        ui.checkbox(&mut f.checked, "");

        // 徽章 + 文件名
        let (name_dragged, name_stopped) = ui
            .horizontal(|ui| {
                ui.label(
                    RichText::new(f.kind.badge().0)
                        .color(Color32::WHITE)
                        .background_color(row_color),
                );
                let label = ui.add(
                    egui::Label::new(RichText::new(&f.name).size(13.0))
                        .sense(Sense::click_and_drag())
                        .truncate(),
                );
                let d = (label.dragged(), label.drag_stopped());
                label.on_hover_text(f.path.to_string_lossy());
                d
            })
            .inner;
        if name_dragged {
            self.drag = Some(i);
            self.drag_y = ui.input(|r| r.pointer.latest_pos().unwrap_or_default().y);
        }
        if name_stopped {
            self.drag_done = true;
        }

        // 页数
        ui.label(match f.pages {
            Some(p) => format!("{p}"),
            None => "—".to_string(),
        })
        .on_hover_text(if f.pages.is_none() {
            "非 PDF 文件，页数未知"
        } else {
            ""
        });

        // 页面范围
        let range_enabled = f.pages.is_some() && !printing;
        let range_edit = ui.add_enabled(
            range_enabled,
            egui::TextEdit::singleline(&mut f.range_text)
                .desired_width(92.0)
                .hint_text("1-全部"),
        );
        if !range_enabled {
            range_edit.on_disabled_hover_text("仅支持 PDF 文件，其他类型按原样打印");
        } else {
            range_edit.on_hover_text("如 1-3,5；留空打印全部");
        }

        // 份数
        let copies_edit = ui.add_enabled(
            !printing,
            egui::DragValue::new(&mut f.copies)
                .range(1..=99)
                .speed(0.2)
                .prefix("×"),
        );
        if printing {
            copies_edit.on_disabled_hover_text("打印中不可修改");
        }

        // 状态
        let status = f.status.clone();
        ui.label(status_text(&status).0.color(status_text(&status).1))
            .on_hover_text(f.note.clone());

        // 操作
        let (up, down, del) = ui
            .horizontal(|ui| {
                let up = ui
                    .add_enabled(!printing && i > 0, egui::Button::new("⬆").small())
                    .clicked();
                let down = ui
                    .add_enabled(
                        !printing && i + 1 < self.files.len(),
                        egui::Button::new("⬇").small(),
                    )
                    .clicked();
                let del = ui
                    .add_enabled(!printing, egui::Button::new("🗑").small())
                    .clicked();
                (up, down, del)
            })
            .inner;
        if up {
            self.files.swap(i, i - 1);
        }
        if down {
            self.files.swap(i, i + 1);
        }
        if del {
            self.files.remove(i);
        }

        // 记录行的下边界，作为拖拽插入位置参照
        self.row_centers.push(ui.cursor().top());
    }

    fn finish_drag(&mut self) {
        if let (Some(from), Some(at)) = (self.drag.take(), self.insert_at.take()) {
            if from != at {
                let file = self.files.remove(from);
                let target = if at > from { at - 1 } else { at };
                self.files.insert(target.min(self.files.len()), file);
            }
        }
    }

    fn draw_bottom_bar(&mut self, ctx: &egui::Context) {
        let (p_done, p_total) = self.progress;
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.separator();
            if self.printing {
                ui.add(
                    egui::ProgressBar::new(if p_total > 0 { p_done as f32 / p_total as f32 } else { 0.0 })
                        .show_percentage()
                        .text(format!("{} / {}", p_done, p_total)),
                );
            }
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label("打印机:");
                let selected = self
                    .printers
                    .get(self.printer_idx)
                    .cloned()
                    .unwrap_or_else(|| "（未检测到打印机）".into());
                egui::ComboBox::from_id_salt("printer")
                    .selected_text(selected)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, p) in self.printers.iter().enumerate() {
                            ui.selectable_value(&mut self.printer_idx, i, p);
                        }
                    });
                if ui.button("⟳").on_hover_text("刷新打印机列表").clicked() {
                    let mut list = printer::list_printers();
                    list.sort();
                    let def = printer::default_printer();
                    self.printer_idx = def
                        .and_then(|d| list.iter().position(|p| *p == d))
                        .unwrap_or(0);
                    self.printers = list;
                }
            });

            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui.button("⟳ 刷新打印机").clicked() {
                    let mut list = printer::list_printers();
                    list.sort();
                    let def = printer::default_printer();
                    self.printer_idx = def
                        .and_then(|d| list.iter().position(|p| *p == d))
                        .unwrap_or(0);
                    self.printers = list;
                }
                if ui.button("🖨 打印机设置…").clicked() {
                    shell::open_printer_settings();
                }
                if self.printing {
                    let cancel_btn =
                        ui.add_sized([90.0, 26.0], egui::Button::new("取消"));
                    if cancel_btn.clicked() {
                        self.cancel.store(true, Ordering::Relaxed);
                        self.log.push(("已请求取消，正在等待当前任务结束…".into(), LogKind::Info));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        ui.weak("打印中…");
                    });
                } else {
                    let has_printer = !self.printers.is_empty();
                    let can_start = has_printer && self.files.iter().any(|f| f.checked);
                    let mut start_btn = ui.add_enabled(
                        can_start,
                        egui::Button::new(
                            RichText::new("开始打印").color(Color32::WHITE).strong(),
                        )
                        .fill(ACCENT),
                    );

                    if !can_start {
                        start_btn = start_btn.on_disabled_hover_text(if !has_printer {
                            "未检测到打印机，请先连接打印机或点击刷新"
                        } else {
                            "请先勾选要打印的文件"
                        });
                    }
                    if start_btn.clicked() {
                        self.start_print();
                    }
                }
            });
            ui.add_space(8.0);
        });
    }

    fn start_print(&mut self) {
        let printer = match self.printers.get(self.printer_idx) {
            Some(p) => p.clone(),
            None => return,
        };
        let mut specs = Vec::new();
        let mut range_warnings: Vec<String> = Vec::new();
        for (idx, f) in self.files.iter_mut().enumerate() {
            if !f.checked {
                continue;
            }
            let keep = if f.kind == FileKind::Pdf && !f.range_text.trim().is_empty() {
                match f.pages.and_then(|t| crate::pdf::parse_ranges(&f.range_text, t)) {
                    Some(keep) => Some(keep),
                    None => {
                        range_warnings.push(format!(
                            "⚠️ 页面范围无效（{}）：{}，按全部打印",
                            f.name, f.range_text
                        ));
                        None
                    }
                }
            } else {
                None
            };
            specs.push(PrintSpec {
                idx,
                path: f.path.clone(),
                doc_name: f.name.clone(),
                keep_pages: keep,
                copies: f.copies.max(1),
            });
            f.status = Status::Pending;
            f.note.clear();
        }
        for w in range_warnings {
            self.log.push((w, LogKind::Error));
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        self.printing = true;
        self.progress = (0, specs.len());
        self.log
            .push((format!("开始打印 {} 个文件到「{}」", specs.len(), printer), LogKind::Info));
        let cancel = self.cancel.clone();
        let tx = self.tx.clone();
        job::spawn(specs, printer, cancel, tx);
    }

    fn draw_log_window(&mut self, ctx: &egui::Context) {
        let has_error = self.log.iter().any(|(_, k)| *k == LogKind::Error);
        egui::TopBottomPanel::bottom("log")
            .resizable(true)
            .default_height(if has_error { 140.0 } else { 44.0 })
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.strong(format!("打印日志（{}）", self.log.len()));
                    if ui.small_button("清空").clicked() {
                        self.log.clear();
                    }
                });
                let (_, height) = ui.max_rect().size().into();
                egui::ScrollArea::vertical().max_height(height - 40.0).show(ui, |ui| {
                    for (line, kind) in self.log.iter().rev() {
                        let color = match kind {
                            LogKind::Info => Color32::from_gray(120),
                            LogKind::Error => Color32::from_rgb(204, 51, 51),
                        };
                        ui.label(RichText::new(line).small().color(color));
                    }
                    if self.log.is_empty() {
                        ui.weak("暂无日志");
                    }
                });
            });
    }
}

fn status_text(s: &Status) -> (RichText, Color32) {
    match s {
        Status::Pending => (RichText::new("待打印"), Color32::from_gray(130)),
        Status::Submitted => (RichText::new("已提交"), Color32::from_rgb(37, 99, 235)),
        Status::Printing => (RichText::new("打印中…"), Color32::from_rgb(217, 119, 6)),
        Status::Done => (RichText::new("✔ 完成"), Color32::from_rgb(22, 133, 66)),
        Status::Failed(_) => (RichText::new("✘ 失败"), Color32::from_rgb(204, 51, 51)),
        Status::Cancelled => (RichText::new("已取消"), Color32::from_gray(130)),
    }
}
