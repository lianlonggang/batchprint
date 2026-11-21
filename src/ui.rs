use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use eframe::egui;
use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, Sense};
use egui_extras::{Column, TableBuilder, TableRow};

use crate::history::{self, HistoryEntry};
use crate::job::{self, PrintSpec, UiMsg};
use crate::model::{FileKind, PrintFile, Status};
use crate::{printer, shell};

const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);
const DANGER: Color32 = Color32::from_rgb(204, 51, 51);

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
    // 中文字体没有 emoji 字形，把 Segoe UI Emoji 追加到末尾作为回退
    // （egui 内置 NotoEmoji 覆盖不全，且不能插到最前，否则影响中文渲染）
    if let Ok(data) = std::fs::read("C:/Windows/Fonts/seguiemj.ttf") {
        defs.font_data
            .insert("emoji-segoe".to_string(), FontData::from_owned(data));
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("emoji-segoe".to_string());
        defs.families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("emoji-segoe".to_string());
    }
    ctx.set_fonts(defs);

    // 全局文字尺寸与控件间距
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        s.text_styles = [
            (egui::TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
            (egui::TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (egui::TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (egui::TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
            (egui::TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
    });
}

/// 应用深色/浅色主题（带自定义配色：面板底色、按钮描边、圆角）。
pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let (panel, window, extreme, faint, stroke) = if dark {
        (
            Color32::from_rgb(24, 26, 33),
            Color32::from_rgb(30, 33, 42),
            Color32::from_rgb(20, 22, 28),
            Color32::from_rgb(38, 42, 52),
            Color32::from_rgb(70, 76, 90),
        )
    } else {
        (
            Color32::from_rgb(245, 247, 250),
            Color32::WHITE,
            Color32::from_rgb(252, 253, 255),
            Color32::from_rgb(233, 238, 245),
            Color32::from_rgb(205, 212, 222),
        )
    };
    v.panel_fill = panel;
    v.window_fill = window;
    v.extreme_bg_color = extreme;
    v.faint_bg_color = faint;
    v.widgets.noninteractive.bg_fill = panel;
    // 按钮有描边 + 底色，看起来像按钮
    v.widgets.inactive.weak_bg_fill = if dark { Color32::from_rgb(43, 47, 58) } else { Color32::WHITE };
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, stroke);
    v.widgets.hovered.weak_bg_fill = if dark { Color32::from_rgb(53, 58, 72) } else { Color32::from_rgb(240, 244, 250) };
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.2, ACCENT);
    v.widgets.active.weak_bg_fill = if dark { Color32::from_rgb(36, 40, 50) } else { Color32::from_rgb(228, 234, 243) };
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
    ] {
        w.rounding = egui::Rounding::same(5.0);
    }
    ctx.set_visuals(v);
}

#[derive(Clone, Copy, PartialEq)]
pub enum HistoryViewMode {
    Files,
    History,
}

#[derive(Clone, Copy, PartialEq)]
pub enum HistFilter {
    All,
    Done,
    Failed,
    Cancelled,
}

impl HistFilter {
    fn matches(self, e: &HistoryEntry) -> bool {
        match self {
            HistFilter::All => true,
            HistFilter::Done => e.state == "done",
            HistFilter::Failed => e.state == "failed",
            HistFilter::Cancelled => e.state == "cancelled",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum LogKind {
    Info,
    Error,
}

pub struct BatchPrintApp {
    pub files: Vec<PrintFile>,
    pub printers: Vec<printer::PrinterInfo>,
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
    pub dark_theme: bool,
    pub theme_initialized: bool,
    // 列表行的删除/移动请求，帧末统一执行（避免遍历中变更导致越界）
    pub pending_delete: Option<usize>,
    pub pending_move: Option<(usize, isize)>,
    // 视图与历史
    pub view: HistoryViewMode,
    pub history: Vec<HistoryEntry>,
    pub hist_filter: HistFilter,
    pub confirm_delete: bool,
    pub hist_pending_delete: Option<usize>,
    pub hist_confirm_target: Option<usize>,
    pub hist_confirm_clear: bool,
    // 页面范围无效确认弹窗：(文件下标, 无效的范围文本)
    pub page_confirm: Option<(usize, String)>,
    // 本批次 文件下标 -> 历史下标 映射（打印结束时回写状态）
    pub hist_batch_map: Vec<(usize, usize)>,
}

impl Default for BatchPrintApp {
    fn default() -> Self {
        let printers = {
            let mut p = printer::list_printers();
            p.sort_by(|a, b| a.name.cmp(&b.name));
            p
        };
        let default_idx = printer::default_printer()
            .and_then(|d| printers.iter().position(|p| p.name == d))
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
            dark_theme: true,
            theme_initialized: false,
            pending_delete: None,
            pending_move: None,
            view: HistoryViewMode::Files,
            history: history::load(),
            hist_filter: HistFilter::All,
            confirm_delete: true,
            hist_pending_delete: None,
            hist_confirm_target: None,
            hist_confirm_clear: false,
            page_confirm: None,
            hist_batch_map: Vec::new(),
        }
    }
}

impl eframe::App for BatchPrintApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 主题与开关：首次帧从持久化存储恢复（默认深色）
        if !self.theme_initialized {
            let dark = ctx
                .data_mut(|d| d.get_persisted::<bool>(egui::Id::new("dark_theme")))
                .unwrap_or(true);
            self.dark_theme = dark;
            apply_theme(ctx, dark);
            self.confirm_delete = ctx
                .data_mut(|d| d.get_persisted::<bool>(egui::Id::new("confirm_delete")))
                .unwrap_or(true);
            self.theme_initialized = true;
        }

        // 处理打印线程消息
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::Status { idx, status, note } => {
                    if let Some(f) = self.files.get_mut(idx) {
                        if let Status::Failed(reason) = &status {
                            self.log.push((format!("❌ {} - {reason}", f.name), LogKind::Error));
                            f.note = reason.clone();
                        } else {
                            f.note = note;
                        }
                        f.status = status;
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
                        format!("打印批次结束：成功 {} 个，失败 {} 个", done, failed),
                        if failed > 0 {
                            LogKind::Error
                        } else {
                            LogKind::Info
                        },
                    ));
                    // 回写历史状态
                    let updates: Vec<(usize, (String, String))> = self
                        .hist_batch_map
                        .iter()
                        .filter_map(|(file_idx, hist_idx)| {
                            self.files.get(*file_idx).map(|f| {
                                let (state, note) = match &f.status {
                                    Status::Done => ("done".to_string(), String::new()),
                                    Status::Failed(_) => ("failed".to_string(), f.note.clone()),
                                    Status::Cancelled => ("cancelled".to_string(), String::new()),
                                    _ => ("done".to_string(), String::new()),
                                };
                                (*hist_idx, (state, note))
                            })
                        })
                        .collect();
                    for (hist_idx, (state, note)) in updates {
                        if let Some(e) = self.history.get_mut(hist_idx) {
                            e.state = state;
                            e.note = note;
                        }
                    }
                    self.hist_batch_map.clear();
                    history::save(&self.history);
                }
            }
        }

        self.draw_toolbar(ctx);
        match self.view {
            HistoryViewMode::Files => {
                self.draw_file_table(ctx);
                self.draw_bottom_bar(ctx);
            }
            HistoryViewMode::History => {
                self.draw_history_view(ctx);
            }
        }
        self.draw_log_window(ctx);

        // 确认弹窗
        self.draw_dialogs(ctx);

        // 帧末统一执行行操作，避免遍历中增删行导致越界
        if let Some(i) = self.pending_delete.take() {
            if i < self.files.len() {
                self.files.remove(i);
            }
        }
        if let Some((i, dir)) = self.pending_move.take() {
            let target = (i as isize + dir).max(0) as usize;
            if target < self.files.len() && target != i {
                self.files.swap(i, target);
            }
        }
        // 历史行删除请求：按开关决定是否弹确认
        if let Some(i) = self.hist_pending_delete.take() {
            if i < self.history.len() {
                if self.confirm_delete {
                    self.hist_confirm_target = Some(i);
                } else {
                    let name = self.history[i].name.clone();
                    self.history.remove(i);
                    history::save(&self.history);
                    self.log
                        .push((format!("已删除历史记录：{name}"), LogKind::Info));
                }
            }
        }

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
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                // 顶部标签页
                if ui
                    .selectable_label(
                        self.view == HistoryViewMode::Files,
                        RichText::new(format!("📄 文件 ({})", self.files.len())).size(14.0),
                    )
                    .clicked()
                {
                    self.view = HistoryViewMode::Files;
                }
                if ui
                    .selectable_label(
                        self.view == HistoryViewMode::History,
                        RichText::new("🕘 打印历史").size(14.0),
                    )
                    .clicked()
                {
                    self.view = HistoryViewMode::History;
                }
                ui.separator();

                if self.view == HistoryViewMode::Files {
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
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    let theme_label = if self.dark_theme { "☀ 浅色" } else { "🌙 深色" };
                    if ui
                        .button(theme_label)
                        .on_hover_text("切换深色/浅色主题")
                        .clicked()
                    {
                        self.dark_theme = !self.dark_theme;
                        let dark = self.dark_theme;
                        ctx.data_mut(|d| d.insert_persisted(egui::Id::new("dark_theme"), dark));
                        apply_theme(ctx, dark);
                    }
                    if self.view == HistoryViewMode::Files {
                        ui.weak(self.summary());
                    }
                });
            });
            ui.add_space(8.0);
        });
    }

    fn draw_file_table(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            self.row_centers.clear();

            if self.files.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.label(RichText::new("🖨").size(44.0).weak());
                    ui.add_space(8.0);
                    ui.heading("还没有文件");
                    ui.add_space(8.0);
                    ui.weak("点击左上角「＋ 添加文件」或「📁 添加文件夹」，支持多选");
                });
                return;
            }

            TableBuilder::new(ui)
                .striped(true)
                .vscroll(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::exact(24.0).resizable(false))
                .column(Column::exact(30.0).resizable(false))
                // 文件名列吃剩余空间，可拖拽调节
                .column(Column::remainder().resizable(true).range(140.0..=900.0))
                .column(Column::initial(52.0).resizable(true).range(40.0..=120.0))
                .column(Column::initial(128.0).resizable(true).range(72.0..=240.0))
                .column(Column::initial(60.0).resizable(true).range(44.0..=120.0))
                .column(Column::initial(84.0).resizable(true).range(60.0..=180.0))
                .column(Column::exact(118.0).resizable(false))
                .header(24.0, |mut header| {
                    header.col(|ui| {
                        ui.weak("排序");
                    });
                    header.col(|ui| {
                        ui.weak("");
                    });
                    header.col(|ui| {
                        ui.weak("文件名");
                    });
                    header.col(|ui| {
                        ui.weak("页数");
                    });
                    header.col(|ui| {
                        ui.weak("页面范围");
                    });
                    header.col(|ui| {
                        ui.weak("份数");
                    });
                    header.col(|ui| {
                        ui.weak("状态");
                    });
                    header.col(|ui| {
                        ui.weak("操作");
                    });
                })
                .body(|mut body| {
                    let n = self.files.len();
                    for i in 0..n {
                        body.row(28.0, |mut row| {
                            self.draw_row(&mut row, i);
                        });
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

    fn draw_row(&mut self, row: &mut TableRow, i: usize) {
        let printing = self.printing;
        let f = &mut self.files[i];
        let row_color = f.kind.badge().1;

        // 拖拽手柄
        row.col(|ui| {
            let handle = ui.add_sized(
                [18.0, 22.0],
                egui::Label::new(RichText::new("≡").color(Color32::from_gray(150)).size(12.0))
                    .sense(Sense::click_and_drag()),
            );
            if handle.dragged() {
                self.drag = Some(i);
                self.drag_y = ui.input(|r| r.pointer.latest_pos().unwrap_or_default().y);
            }
            if handle.drag_stopped() {
                self.drag_done = true;
            }
        });

        row.col(|ui| {
            ui.checkbox(&mut f.checked, "")
                .on_hover_text("勾选后参与打印");
        });

        // 徽章 + 文件名
        row.col(|ui| {
            let (name_dragged, name_stopped) = ui
                .horizontal(|ui| {
                    ui.label(
                        RichText::new(f.kind.badge().0)
                            .color(Color32::WHITE)
                            .background_color(row_color)
                            .size(12.0),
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
        });

        // 页数
        row.col(|ui| {
            ui.label(match f.pages {
                Some(p) => format!("{p}"),
                None => "—".to_string(),
            })
            .on_hover_text(if f.pages.is_none() {
                "非 PDF 文件，页数未知"
            } else {
                ""
            });
        });

        // 页面范围：下拉预设 + 可切换手动输入
        row.col(|ui| {
            let is_pdf = f.kind == FileKind::Pdf && f.pages.is_some();
            if !is_pdf {
                ui.add_enabled(false, egui::Button::new(RichText::new("整份").weak()))
                    .on_disabled_hover_text("仅 PDF 支持页面范围");
            } else {
                let n = f.pages.unwrap_or(1);
                let presets = range_presets(n);
                let trimmed = f.range_text.trim().to_string();
                let cur_label = presets
                    .iter()
                    .find(|(_, v)| v.as_str() == trimmed)
                    .map(|(l, _)| *l)
                    .unwrap_or("自定义…");
                ui.horizontal(|ui| {
                    if f.range_custom {
                        let w = (ui.available_width() - 26.0).max(40.0);
                        let edit = ui.add_sized(
                            [w, 20.0],
                            egui::TextEdit::singleline(&mut f.range_text).hint_text("1-3,5"),
                        );
                        edit.on_hover_text("如 1-3,5；留空打印全部");
                        if ui
                            .small_button("▼")
                            .on_hover_text("返回预设列表")
                            .clicked()
                        {
                            f.range_custom = false;
                        }
                    } else {
                        let mut chosen: Option<String> = None;
                        egui::ComboBox::from_id_salt(format!("range-{i}"))
                            .selected_text(cur_label)
                            .width((ui.available_width() - 26.0).max(60.0))
                            .show_ui(ui, |ui| {
                                for (label, val) in &presets {
                                    if ui.selectable_label(cur_label == *label, *label).clicked() {
                                        chosen = Some(val.clone());
                                    }
                                }
                            });
                        if let Some(v) = chosen {
                            f.range_text = v;
                        }
                        if ui
                            .small_button("改")
                            .on_hover_text("手动输入页面范围")
                            .clicked()
                        {
                            f.range_custom = true;
                        }
                    }
                });
            }
        });

        // 份数
        row.col(|ui| {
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
        });

        // 状态
        row.col(|ui| {
            let status = f.status.clone();
            ui.label(status_text(&status).0.color(status_text(&status).1))
                .on_hover_text(f.note.clone());
        });

        // 操作
        row.col(|ui| {
            let (up, down, del) = ui
                .horizontal(|ui| {
                    let up = ui
                        .add_enabled(!printing && i > 0, egui::Button::new("▲").small())
                        .clicked();
                    let down = ui
                        .add_enabled(
                            !printing && i + 1 < self.files.len(),
                            egui::Button::new("▼").small(),
                        )
                        .clicked();
                    let del = ui
                        .add_enabled(!printing, egui::Button::new("🗑").small())
                        .clicked();
                    (up, down, del)
                })
                .inner;
            if up {
                self.pending_move = Some((i, -1));
            }
            if down {
                self.pending_move = Some((i, 1));
            }
            if del {
                self.pending_delete = Some(i);
            }
        });

        // 记录行的下边界，作为拖拽插入位置参照
        let row_top = row.response().rect.top();
        self.row_centers.push(row_top);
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
                // 选中项显示「名称（状态）」，正常时不加尾巴
                let selected = match self.printers.get(self.printer_idx) {
                    Some(p) => printer_label(p, false),
                    None => "（未检测到打印机）".into(),
                };
                let selected_offline = self
                    .printers
                    .get(self.printer_idx)
                    .map(|p| !p.ok)
                    .unwrap_or(false);
                egui::ComboBox::from_id_salt("printer")
                    .selected_text(selected)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, p) in self.printers.iter().enumerate() {
                            // 脱机/异常的项用橙色标记，hover 显示完整状态
                            let mut text = RichText::new(printer_label(p, true));
                            if !p.ok {
                                text = text.color(egui::Color32::from_rgb(217, 119, 6));
                            }
                            let mut item = ui.selectable_value(&mut self.printer_idx, i, text);
                            if !p.ok {
                                item = item.on_hover_text(format!("状态：{}", p.state));
                            }
                        }
                    });
                if ui.button("刷新").on_hover_text("刷新打印机列表").clicked() {
                    let mut list = printer::list_printers();
                    list.sort_by(|a, b| a.name.cmp(&b.name));
                    let def = printer::default_printer();
                    self.printer_idx = def
                        .and_then(|d| list.iter().position(|p| p.name == d))
                        .unwrap_or(0);
                    self.printers = list;
                }
                if ui.button("🖨 打印机设置…").clicked() {
                    shell::open_printer_settings();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    if self.printing {
                        if ui
                            .add_sized([90.0, 28.0], egui::Button::new("取消打印"))
                            .clicked()
                        {
                            self.cancel.store(true, Ordering::Relaxed);
                            self.log
                                .push(("已请求取消，正在等待当前任务结束…".into(), LogKind::Info));
                        }
                        ui.weak("打印中…");
                    } else {
                        let has_printer = !self.printers.is_empty();
                        let can_start = has_printer && self.files.iter().any(|f| f.checked);
                        let start_btn = egui::Button::new(
                            RichText::new("🖨 开始打印").color(Color32::WHITE).strong(),
                        )
                        .fill(ACCENT);
                        let mut start = ui.add_enabled(can_start, start_btn);
                        if !can_start {
                            start = start.on_disabled_hover_text(if !has_printer {
                                "未检测到打印机，请先连接打印机或点击刷新"
                            } else {
                                "请先勾选要打印的文件"
                            });
                        } else if selected_offline {
                            // Windows 排队打印允许脱机提交：按钮可用，仅提示状态
                            let state = self.printers[self.printer_idx].state.clone();
                            start = start.on_hover_text(format!(
                                "打印机当前{state}，任务会先排队，请确认打印机已就绪"
                            ));
                        }
                        if start.clicked() {
                            self.start_print(None);
                        }
                    }
                });
            });
            ui.add_space(8.0);
        });
    }

    /// force_idx：用户确认后仍要打印的无效范围文件（按全部打印）
    fn start_print(&mut self, force_idx: Option<usize>) {
        let printer = match self.printers.get(self.printer_idx) {
            Some(p) => p.name.clone(),
            None => return,
        };
        struct PendingSpec {
            idx: usize,
            spec: PrintSpec,
        }
        let mut pending: Vec<PendingSpec> = Vec::new();
        let mut invalid: Option<(usize, String)> = None;
        for (idx, f) in self.files.iter_mut().enumerate() {
            if !f.checked {
                continue;
            }
            let mut keep = None;
            if f.kind == FileKind::Pdf && !f.range_text.trim().is_empty() {
                if Some(idx) != force_idx {
                    match f
                        .pages
                        .and_then(|t| crate::pdf::parse_ranges(&f.range_text, t))
                    {
                        Some(k) => keep = Some(k),
                        None => {
                            if invalid.is_none() {
                                invalid = Some((idx, f.range_text.clone()));
                            }
                        }
                    }
                }
            }
            if invalid.is_none() {
                pending.push(PendingSpec {
                    idx,
                    spec: PrintSpec {
                        idx,
                        path: f.path.clone(),
                        doc_name: f.name.clone(),
                        keep_pages: keep,
                        copies: f.copies.max(1),
                    },
                });
            }
        }
        // 有无效范围：弹确认框，不启动打印
        if let Some((idx, bad)) = invalid {
            self.page_confirm = Some((idx, bad));
            return;
        }
        let specs: Vec<PrintSpec> = pending.into_iter().map(|p| p.spec).collect();
        let file_indices: Vec<usize> = specs.iter().map(|s| s.idx).collect();
        for &idx in &file_indices {
            if let Some(f) = self.files.get_mut(idx) {
                f.status = Status::Pending;
                f.note.clear();
            }
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        self.printing = true;
        self.progress = (0, specs.len());
        self.log
            .push((format!("开始打印 {} 个文件到「{}」", specs.len(), printer), LogKind::Info));
        self.record_batch(&specs, &printer);
        let cancel = self.cancel.clone();
        let tx = self.tx.clone();
        job::spawn(specs, printer, cancel, tx);
    }

    /// 批次开始时写入历史（最新在最前），并记录 文件下标->历史下标 映射
    fn record_batch(&mut self, specs: &[PrintSpec], printer_name: &str) {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let mut entries: Vec<HistoryEntry> = Vec::new();
        let mut map: Vec<(usize, usize)> = Vec::new();
        for spec in specs {
            let f = match self.files.get(spec.idx) {
                Some(f) => f,
                None => continue,
            };
            let kind = match f.kind {
                FileKind::Pdf => "PDF",
                FileKind::Word => "Word",
                FileKind::Excel => "Excel",
                FileKind::Ppt => "PPT",
                FileKind::Ofd => "OFD",
                FileKind::Other => "其他",
            };
            let page_range = if spec.keep_pages.is_some() {
                let t = f.range_text.trim();
                if t.is_empty() { "全部".to_string() } else { t.to_string() }
            } else {
                "全部".to_string()
            };
            entries.push(HistoryEntry {
                time: time.clone(),
                path: spec.path.clone(),
                name: spec.doc_name.clone(),
                kind: kind.to_string(),
                pages: f.pages.unwrap_or(0),
                page_range,
                copies: spec.copies.max(1),
                printer: printer_name.to_string(),
                state: "pending".to_string(),
                note: String::new(),
            });
        }
        // 倒序插入到头部，保证同批次内按文件顺序展示
        let count = entries.len();
        for (k, e) in entries.into_iter().enumerate() {
            let pos = count - 1 - k;
            self.history.insert(0, e);
            if let Some(spec) = specs.get(pos) {
                map.push((spec.idx, pos));
            }
        }
        self.hist_batch_map = map;
        history::save(&self.history);
    }

    fn draw_history_view(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(4.0);
            // 过滤与工具行
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                ui.weak("状态:");
                for (mode, label) in [
                    (HistFilter::All, "全部"),
                    (HistFilter::Done, "已完成"),
                    (HistFilter::Failed, "失败"),
                    (HistFilter::Cancelled, "已取消"),
                ] {
                    if ui.selectable_label(self.hist_filter == mode, label).clicked() {
                        self.hist_filter = mode;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(10.0);
                    if ui.button("🗑 清空记录").clicked() && !self.history.is_empty() {
                        self.hist_confirm_clear = true;
                    }
                    if ui
                        .checkbox(&mut self.confirm_delete, "删除前确认")
                        .changed()
                    {
                        let v = self.confirm_delete;
                        ctx.data_mut(|d| d.insert_persisted(egui::Id::new("confirm_delete"), v));
                    }
                    ui.weak(format!("共 {} 条", self.history.len()));
                });
            });
            ui.add_space(4.0);
            ui.separator();

            let entries: Vec<usize> = (0..self.history.len())
                .filter(|&i| self.hist_filter.matches(&self.history[i]))
                .collect();
            if entries.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.label(RichText::new("🕘").size(44.0).weak());
                    ui.add_space(8.0);
                    ui.heading("暂无打印记录");
                    ui.add_space(8.0);
                    ui.weak("打印过的文件会自动记录在这里");
                });
                return;
            }

            TableBuilder::new(ui)
                .striped(true)
                .vscroll(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::initial(118.0).resizable(true).range(80.0..=200.0))
                .column(Column::remainder().resizable(true).range(160.0..=900.0))
                .column(Column::initial(64.0).resizable(true).range(44.0..=100.0))
                .column(Column::initial(56.0).resizable(true).range(40.0..=100.0))
                .column(Column::initial(92.0).resizable(true).range(56.0..=180.0))
                .column(Column::initial(52.0).resizable(true).range(40.0..=90.0))
                .column(Column::initial(130.0).resizable(true).range(80.0..=220.0))
                .column(Column::initial(84.0).resizable(true).range(60.0..=140.0))
                .column(Column::exact(186.0).resizable(false))
                .header(24.0, |mut header| {
                    for title in [
                        "时间",
                        "文件",
                        "类型",
                        "页数",
                        "页面范围",
                        "份数",
                        "打印机",
                        "状态",
                        "操作",
                    ] {
                        header.col(|ui| {
                            ui.weak(title);
                        });
                    }
                })
                .body(|mut body| {
                    for &idx in &entries {
                        body.row(30.0, |mut row| {
                            self.draw_history_row(&mut row, idx);
                        });
                    }
                });

            ui.add_space(4.0);
            ui.weak(if self.confirm_delete {
                "ℹ 删除需确认已开启：点 🗑 会弹出确认框"
            } else {
                "ℹ 删除需确认已关闭：点 🗑 直接删除"
            });
        });
    }

    fn draw_history_row(&mut self, row: &mut TableRow, idx: usize) {
        let e = self.history[idx].clone();

        // 时间
        row.col(|ui| {
            ui.label(RichText::new(&e.time).small());
        });
        // 文件名
        row.col(|ui| {
            ui.add(
                egui::Label::new(RichText::new(&e.name).size(13.0))
                    .truncate()
                    .sense(Sense::hover()),
            )
            .on_hover_text(e.path.to_string_lossy().to_string());
        });
        // 类型徽章
        row.col(|ui| {
            ui.label(
                RichText::new(&e.kind)
                    .color(Color32::WHITE)
                    .background_color(kind_color(&e.kind))
                    .size(12.0),
            );
        });
        // 页数
        row.col(|ui| {
            ui.label(if e.pages > 0 {
                e.pages.to_string()
            } else {
                "—".to_string()
            });
        });
        // 页面范围
        row.col(|ui| {
            ui.label(&e.page_range);
        });
        // 份数
        row.col(|ui| {
            ui.label(format!("×{}", e.copies));
        });
        // 打印机
        row.col(|ui| {
            ui.add(
                egui::Label::new(RichText::new(&e.printer).small())
                    .truncate()
                    .sense(Sense::hover()),
            )
            .on_hover_text(&e.printer);
        });
        // 状态
        row.col(|ui| {
            let (text, color) = hist_state_text(&e.state);
            ui.label(text.color(color)).on_hover_text(&e.note);
        });
        // 操作：打开文件 / 打开所在文件夹 / 删除
        row.col(|ui| {
            let (open, folder, del) = ui
                .horizontal(|ui| {
                    let open = ui.button("打开").clicked();
                    let folder = ui.button("文件夹").clicked();
                    let del = ui
                        .add(egui::Button::new("🗑").small())
                        .on_hover_text("删除这条记录")
                        .clicked();
                    (open, folder, del)
                })
                .inner;
            if open {
                shell::open_path(&e.path);
            }
            if folder {
                shell::reveal_in_explorer(&e.path);
            }
            if del {
                self.hist_pending_delete = Some(idx);
            }
        });
    }

    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        // 页面范围无效确认
        if let Some((idx, bad)) = self.page_confirm.clone() {
            let name = self
                .files
                .get(idx)
                .map(|f| f.name.clone())
                .unwrap_or_default();
            if name.is_empty() {
                self.page_confirm = None;
            } else {
                let mut open = true;
                egui::Window::new("⚠ 页面范围无效")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label(format!("文件「{name}」的页面范围“{bad}”无法解析。"));
                        ui.weak("可以按全部页面继续打印，或取消后修改范围。");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("取消").clicked() {
                                self.page_confirm = None;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("仍按全部打印").color(Color32::WHITE),
                                    )
                                    .fill(ACCENT),
                                )
                                .clicked()
                            {
                                let idx = idx;
                                self.page_confirm = None;
                                self.start_print(Some(idx));
                            }
                        });
                    });
                if !open {
                    self.page_confirm = None;
                }
            }
        }

        // 历史记录删除确认
        if let Some(i) = self.hist_confirm_target {
            let name = self
                .history
                .get(i)
                .map(|e| e.name.clone())
                .unwrap_or_default();
            if name.is_empty() {
                self.hist_confirm_target = None;
            } else {
                let mut open = true;
                egui::Window::new("删除记录")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label(format!("确定删除「{name}」的打印记录吗？"));
                        ui.weak("只删除记录，不会删除文件本身。");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui.button("取消").clicked() {
                                self.hist_confirm_target = None;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("删除记录").color(Color32::WHITE),
                                    )
                                    .fill(DANGER),
                                )
                                .clicked()
                            {
                                self.history.remove(i);
                                history::save(&self.history);
                                self.hist_confirm_target = None;
                                self.log
                                    .push((format!("已删除历史记录：{name}"), LogKind::Info));
                            }
                        });
                    });
                if !open {
                    self.hist_confirm_target = None;
                }
            }
        }

        // 清空历史确认
        if self.hist_confirm_clear {
            let n = self.history.len();
            let mut open = true;
            egui::Window::new("清空记录")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!("确定清空全部 {n} 条打印记录吗？"));
                    ui.weak("只删除记录，不会删除文件本身，此操作不可撤销。");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("取消").clicked() {
                            self.hist_confirm_clear = false;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("全部删除").color(Color32::WHITE),
                                )
                                .fill(DANGER),
                            )
                            .clicked()
                        {
                            self.history.clear();
                            history::save(&self.history);
                            self.hist_confirm_clear = false;
                            self.log.push(("已清空全部打印记录".into(), LogKind::Info));
                        }
                    });
                });
            if !open {
                self.hist_confirm_clear = false;
            }
        }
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
                            LogKind::Error => DANGER,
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

/// 页面范围预设：(显示名, 写入 range_text 的值；空串=全部)
fn range_presets(n: u32) -> Vec<(&'static str, String)> {
    let n = n.max(1);
    vec![
        ("全部", String::new()),
        ("仅首页", "1".to_string()),
        ("最近 5 页", format!("{}-{n}", (n.saturating_sub(4)).max(1))),
        ("最近 10 页", format!("{}-{n}", (n.saturating_sub(9)).max(1))),
        (
            "第 2 页起",
            if n >= 2 { format!("2-{n}") } else { "1".to_string() },
        ),
    ]
}

/// 打印机下拉项文本：正常显示「名称 · 在线」（仅弹开列表时），异常显示「名称（状态）」
fn printer_label(p: &printer::PrinterInfo, in_list: bool) -> String {
    if p.ok {
        if in_list {
            format!("{} · 在线", p.name)
        } else {
            p.name.clone()
        }
    } else {
        format!("{}（{}）", p.name, p.state)
    }
}

fn kind_color(kind: &str) -> Color32 {
    match kind {
        "PDF" => Color32::from_rgb(197, 33, 24),
        "Word" => Color32::from_rgb(43, 87, 154),
        "Excel" => Color32::from_rgb(33, 115, 70),
        "PPT" => Color32::from_rgb(210, 71, 38),
        "OFD" => Color32::from_rgb(124, 58, 237),
        _ => Color32::from_gray(120),
    }
}

fn hist_state_text(state: &str) -> (RichText, Color32) {
    match state {
        "done" => (RichText::new("✔ 完成"), Color32::from_rgb(22, 133, 66)),
        "failed" => (RichText::new("× 失败"), DANGER),
        "cancelled" => (RichText::new("已取消"), Color32::from_gray(130)),
        _ => (RichText::new("打印中…"), Color32::from_rgb(217, 119, 6)),
    }
}

fn status_text(s: &Status) -> (RichText, Color32) {
    match s {
        Status::Pending => (RichText::new("待打印"), Color32::from_gray(130)),
        Status::Submitted => (RichText::new("已提交"), ACCENT),
        Status::Printing => (RichText::new("打印中…"), Color32::from_rgb(217, 119, 6)),
        Status::Done => (RichText::new("✔ 完成"), Color32::from_rgb(22, 133, 66)),
        Status::Failed(_) => (RichText::new("× 失败"), DANGER),
        Status::Cancelled => (RichText::new("已取消"), Color32::from_gray(130)),
    }
}
