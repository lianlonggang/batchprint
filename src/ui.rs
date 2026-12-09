use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{
    DialogAction, DialogClose, DialogFooter, DialogHeader, DialogTitle,
};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::select::{
    Select, SelectDelegate, SelectEvent, SelectItem, SelectState,
};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::tag::Tag;
use gpui_kit::assets::IconName;
use gpui_kit::base::IndexPath;
use gpui_kit::component::Icon;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::{FluentBuilder as _, ParentElement as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, DragMoveEvent, Entity, ExternalPaths, Image,
    IntoElement, InteractiveElement as _, Pixels, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Window, div, img, px, white,
};

use crate::history::{self, HistoryEntry};
use crate::job::{self, PrintSpec, UiMsg};
use crate::model::{FileKind, PrintFile, Status};
use crate::preview;
use crate::printer;
use crate::shell;
use crate::theme::{self, ACCENT, DANGER};

// ---------------------------------------------------------------------------
// 视图与过滤
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum View {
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

// ---------------------------------------------------------------------------
// 打印机选择委托（Select）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PrinterItem {
    name: String,
    ok: bool,
    state: String,
}

impl SelectItem for PrinterItem {
    type Value = String;

    fn title(&self) -> SharedString {
        if self.ok {
            format!("{} · 在线", self.name).into()
        } else {
            format!("{}（{}）", self.name, self.state).into()
        }
    }

    fn value(&self) -> &Self::Value {
        &self.name
    }
}

struct PrinterDelegate {
    items: Vec<PrinterItem>,
}

impl PrinterDelegate {
    #[allow(dead_code)]
    fn position_of(&self, name: &str) -> Option<IndexPath> {
        self.items
            .iter()
            .position(|p| p.name == name)
            .map(IndexPath::new)
    }
}

impl SelectDelegate for PrinterDelegate {
    type Item = PrinterItem;

    fn items_count(&self, _section: usize) -> usize {
        self.items.len()
    }

    fn item(&self, ix: IndexPath) -> Option<&Self::Item> {
        self.items.get(ix.row)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        Self::Item: SelectItem<Value = V>,
        V: PartialEq,
    {
        // PrinterItem::Value = String，与库内 SearchableVec::position 同款写法
        self.items
            .iter()
            .position(|p| p.value() == value)
            .map(IndexPath::new)
    }
}

// ---------------------------------------------------------------------------
// 文件表 Delegate
// ---------------------------------------------------------------------------

/// 行拖拽排序的拖拽数据
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DragRow {
    /// 拖拽起始行下标
    row_ix: usize,
}

/// 拖拽时的行预览（跟随鼠标的浮层）
impl gpui_kit::Render for DragRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_md()
            .whitespace_nowrap()
            .max_w(px(320.))
            .child("移动行")
    }
}

/// 列语义下标
const COL_CHECK: usize = 0;
const COL_NAME: usize = 1;
const COL_PAGES: usize = 2;
const COL_RANGE: usize = 3;
const COL_COPIES: usize = 4;
const COL_STATUS: usize = 5;
const COL_ACTIONS: usize = 6;

pub(crate) struct FileTableDelegate {
    app: Entity<BatchPrintApp>,
    /// 窗口内容宽度（拖宽窗口后由 render 循环更新），用于文件名列自适应
    viewport_w: f32,
}

impl FileTableDelegate {
    /// 文件名列宽度：视口宽度减去其余固定列（勾选 44 + 页数 72 + 范围 150 +
    /// 份数 72 + 状态 92 + 操作 148 ≈ 578），最少 200。
    fn name_width(&self) -> Pixels {
        px((self.viewport_w - 578.0).clamp(200.0, 1200.0))
    }
}

impl TableDelegate for FileTableDelegate {
    fn columns_count(&self, _: &App) -> usize {
        7
    }

    fn rows_count(&self, cx: &App) -> usize {
        self.app.read(cx).files.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        match col_ix {
            COL_CHECK => Column::new("check", "").width(px(44.0)).resizable(false),
            COL_NAME => Column::new("name", "文件名")
                .width(self.name_width())
                .min_width(px(160.0))
                .max_width(px(1200.0))
                .resizable(true),
            COL_PAGES => Column::new("pages", "页数")
                .width(px(72.0))
                .resizable(false),
            COL_RANGE => Column::new("range", "页面范围")
                .width(px(150.0))
                .resizable(false),
            COL_COPIES => Column::new("copies", "份数")
                .width(px(72.0))
                .resizable(false),
            COL_STATUS => Column::new("status", "状态")
                .width(px(92.0))
                .resizable(false),
            COL_ACTIONS => Column::new("actions", "操作")
                .width(px(148.0))
                .resizable(false),
            _ => Column::new("empty", "").width(px(10.0)),
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let app = self.app.clone();
        let app_state = app.read(cx);
        let printing = app_state.printing;

        // 库的 cell 外壳不是 flex 容器（div().h_full()），内容自己包一层垂直居中
        match col_ix {
            COL_CHECK => {
                let checked = app_state.files[row_ix].checked;
                h_flex()
                    .h_full()
                    .items_center()
                    .child(
                        Checkbox::new(("chk", row_ix))
                            .checked(checked)
                            .on_click({
                                let app = app.clone();
                                move |checked: &bool, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        if let Some(f) = a.files.get_mut(row_ix) {
                                            f.checked = *checked;
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .into_any_element()
            }
            COL_NAME => {
                let f = &app_state.files[row_ix];
                let badge = f.kind.badge();
                let badge_color = match f.kind {
                    FileKind::Pdf => 0xC52118,
                    FileKind::Word => 0x2B579A,
                    FileKind::Excel => 0x217346,
                    FileKind::Ppt => 0xD24726,
                    FileKind::Ofd => 0x7C3AED,
                    FileKind::Image => 0x0EA5E9,
                    FileKind::Other => 0x787878,
                };
                h_flex()
                    .h_full()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        Tag::custom(theme::hsl(badge_color), white(), white())
                            .child(badge),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(f.name.clone()),
                    )
                    .into_any_element()
            }
            COL_PAGES => {
                let f = &app_state.files[row_ix];
                match f.pages {
                    Some(p) => h_flex()
                        .h_full()
                        .items_center()
                        .child(format!("{p}"))
                        .into_any_element(),
                    None => h_flex()
                        .h_full()
                        .items_center()
                        .text_color(cx.theme().muted_foreground)
                        .child("—")
                        .into_any_element(),
                }
            }
            COL_RANGE => {
                let is_pdf = app_state.files[row_ix].kind == FileKind::Pdf
                    && app_state.files[row_ix].pages.is_some();
                if !is_pdf {
                    h_flex()
                        .h_full()
                        .items_center()
                        .text_color(cx.theme().muted_foreground)
                        .child("整份")
                        .into_any_element()
                } else {
                    let f = &app_state.files[row_ix];
                    let n = f.pages.unwrap_or(1);
                    let cur = f.range_text.trim().to_string();
                    let label: SharedString = if cur.is_empty() {
                        "全部".into()
                    } else {
                        theme::range_presets(n)
                            .iter()
                            .find(|(_, v)| v.as_str() == cur)
                            .map(|(l, _)| SharedString::from(*l))
                            .unwrap_or_else(|| format!("自定义（{cur}）").into())
                    };
                    let app2 = app.clone();
                    h_flex()
                        .h_full()
                        .items_center()
                        .child(
                            gpui_kit::component::button::DropdownButton::new(("range", row_ix))
                                .button(
                                    Button::new(("range-btn", row_ix))
                                        .label(label)
                                        .outline()
                                        .compact()
                                        .disabled(printing),
                                )
                                .dropdown_menu(move |menu, _, _| {
                            let app = app2.clone();
                            let mut menu = menu;
                            for (l, v) in theme::range_presets(n) {
                                let app = app.clone();
                                let v2 = v.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(l)
                                        .checked(v == cur)
                                        .on_click(move |_, _, cx: &mut App| {
                                            app.update(cx, |a, cx| {
                                                if let Some(f) = a.files.get_mut(row_ix) {
                                                    f.range_text = v2.clone();
                                                    f.range_custom = false;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            let app = app.clone();
                            menu = menu.separator().item(
                                PopupMenuItem::new("自定义…").on_click(move |_, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        a.range_edit_target = Some(row_ix);
                                        cx.notify();
                                    });
                                }),
                            );
                            menu
                        })
                        .into_any_element(),
                        )
                        .into_any_element()
                }
            }
            COL_COPIES => {
                let f = &app_state.files[row_ix];
                h_flex()
                    .h_full()
                    .items_center()
                    .child(format!("×{}", f.copies))
                    .into_any_element()
            }
            COL_STATUS => {
                let f = &app_state.files[row_ix];
                let (text, color) = theme::status_text(&f.status);
                h_flex()
                    .h_full()
                    .items_center()
                    .text_color(color)
                    .child(text.to_string())
                    .into_any_element()
            }
            COL_ACTIONS => {
                let n = app_state.files.len();
                h_flex()
                    .h_full()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(("preview", row_ix))
                            .ghost()
                            .compact()
                            .icon(IconName::Eye)
                            .tooltip("打印预览")
                            .on_click({
                                let app = app.clone();
                                move |_, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        a.preview_target = Some(row_ix);
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new(("up", row_ix))
                            .ghost()
                            .compact()
                            .disabled(printing || row_ix == 0)
                            .icon(IconName::ArrowUp)
                            .on_click({
                                let app = app.clone();
                                move |_, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        a.pending_move = Some((row_ix, -1));
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new(("down", row_ix))
                            .ghost()
                            .compact()
                            .disabled(printing || row_ix + 1 >= n)
                            .icon(IconName::ArrowDown)
                            .on_click({
                                let app = app.clone();
                                move |_, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        a.pending_move = Some((row_ix, 1));
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .child(
                        Button::new(("del", row_ix))
                            .ghost()
                            .compact()
                            .disabled(printing)
                            .icon(IconName::Trash)
                            .on_click({
                                let app = app.clone();
                                move |_, _, cx: &mut App| {
                                    app.update(cx, |a, cx| {
                                        a.pending_delete = Some(row_ix);
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        // 拖拽状态：row_dragging = 被拖行；row_drag_over = 插入线所在行的下标
        // （插入线画在该行顶边；行自身事件闭包里用 bounds 上下半判定插到行前/行后）
        let app = self.app.clone();
        let (dragging, drag_over, printing, n) = {
            let st = app.read(cx);
            (st.row_dragging, st.row_drag_over, st.printing, st.files.len())
        };
        let is_dragging_row = dragging == Some(row_ix);

        // 拖拽中：起始行半透明；插入线 = 画在 drag_over 行顶边（或末行底边）
        let show_top_line = drag_over == Some(row_ix);
        let show_bottom_line = drag_over == Some(n) && row_ix + 1 == n;
        let mut tr = div()
            .id(("file-row", row_ix))
            .relative()
            .when(is_dragging_row, |tr| tr.opacity(0.35))
            .when(show_top_line || show_bottom_line, |tr| {
                tr.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .right(px(0.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(crate::theme::hsl(crate::theme::ACCENT))
                        .when(show_top_line, |line| line.top(px(-1.)))
                        .when(show_bottom_line, |line| line.bottom(px(-1.))),
                )
            });

        // 打印中禁用拖拽（拖拽阈值 2px，普通点击不受影响；拖拽启动会清 pending
        // click 状态，不与按钮/行选冲突）。fake rows（row_ix >= n）不挂事件，
        // 否则 drop 时 files.remove(from) 越界
        if !printing && row_ix < n {
            tr = tr
                .on_drag(
                    DragRow { row_ix },
                    {
                        let app = app.clone();
                        move |drag, _, _, cx| {
                            app.update(cx, |a, cx| {
                                if a.row_dragging != Some(drag.row_ix) {
                                    a.row_dragging = Some(drag.row_ix);
                                    a.row_drag_over = None;
                                    cx.notify();
                                }
                            });
                            cx.new(|_| drag.clone())
                        }
                    },
                )
                // capture 阶段全窗口触发：用行自身 bounds 判光标在上半/下半，
                // 算出插入点（行 i 上半 → 线画在 i 顶边；下半 → 线画在 i+1 顶边）
                .on_drag_move({
                    let app = app.clone();
                    move |ev: &DragMoveEvent<DragRow>, _, cx| {
                        let pos = ev.event.position;
                        let b = ev.bounds;
                        if !b.contains(&pos) {
                            return;
                        }
                        let rows = app.read(cx).files.len();
                        // 上半 → 插到本行前（线在本行顶边）；下半 → 插到本行后
                        let mid = b.top() + b.size.height / 2.;
                        let target = if pos.y < mid {
                            row_ix
                        } else {
                            row_ix + 1
                        };
                        if target <= rows {
                            app.update(cx, |a, cx| {
                                if a.row_drag_over != Some(target) {
                                    a.row_drag_over = Some(target);
                                    cx.notify();
                                }
                            });
                        }
                    }
                })
                .on_drop({
                    let app = app.clone();
                    move |drag: &DragRow, _, cx| {
                        app.update(cx, |a, cx| {
                            let from = drag.row_ix;
                            let gap = a.row_drag_over.take();
                            a.row_dragging = None;
                            a.row_drag_over = None;
                            if let Some(gap) = gap {
                                // 无位移：目标即原位或原位后一格
                                if gap != from && gap != from + 1 && gap <= a.files.len() {
                                    let moved = a.files.remove(from);
                                    let name = moved.name.clone();
                                    let to = if gap > from { gap - 1 } else { gap };
                                    a.files.insert(to, moved);
                                    a.log.push((format!("已移动「{name}」"), LogKind::Info));
                                }
                            }
                            cx.notify();
                        });
                    }
                });
        }
        tr
    }
}

// ---------------------------------------------------------------------------
// 主应用
// ---------------------------------------------------------------------------

/// PDF 预览弹窗的渲染结果（首屏页面真实渲染）
#[derive(Clone)]
pub struct PreviewPdf {
    pub idx: usize,
    pub page_count: u32,
    pub image: Option<Arc<Image>>,
    pub disp_w: f32,
    pub disp_h: f32,
    pub error: Option<String>,
}

pub struct BatchPrintApp {
    pub files: Vec<PrintFile>,
    pub printers: Vec<printer::PrinterInfo>,
    pub printing: bool,
    /// PDF 真实预览渲染结果（后台线程渲染完成后更新）
    pub preview_pdf: Option<PreviewPdf>,
    pub progress: (usize, usize),
    pub rx: mpsc::Receiver<UiMsg>,
    pub tx: mpsc::Sender<UiMsg>,
    pub cancel: Arc<AtomicBool>,
    pub log: Vec<(String, LogKind)>,
    pub dark_theme: bool,
    pub view: View,
    pub history: Vec<HistoryEntry>,
    pub hist_filter: HistFilter,
    pub confirm_delete: bool,
    // 行操作请求（帧末统一执行）
    pub pending_delete: Option<usize>,
    pub pending_move: Option<(usize, isize)>,
    // 行拖拽排序状态：row_dragging = 被拖行；row_drag_over = 悬停行（插入线显示在其顶边）
    pub row_dragging: Option<usize>,
    pub row_drag_over: Option<usize>,
    // 历史行删除请求
    pub hist_pending_delete: Option<usize>,
    // 弹窗状态
    pub page_confirm: Option<(usize, String)>,
    pub hist_confirm_target: Option<usize>,
    pub hist_confirm_clear: bool,
    pub range_edit_target: Option<usize>,
    /// 打印预览请求（文件下标）
    pub preview_target: Option<usize>,
    /// 自定义范围输入框状态（打开弹窗前创建，避免重建丢失编辑内容）
    pub range_input: Option<Entity<InputState>>,
    // 本批次 文件下标 -> 历史下标 映射
    pub hist_batch_map: Vec<(usize, usize)>,
    /// 进度轮询任务是否已启动（防止每帧重复 spawn）
    pub progress_task_started: bool,
    // 组件状态
    pub file_table: Entity<TableState<FileTableDelegate>>,
    printer_select: Entity<SelectState<PrinterDelegate>>,
}

impl BatchPrintApp {
    /// 在 open_window 构建闭包内创建：window/cx 可用时一并构建表格与下拉状态。
    pub fn new_in(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut printers = printer::list_printers();
        printers.sort_by(|a, b| a.name.cmp(&b.name));
        let default_name = printer::default_printer();

        let items: Vec<PrinterItem> = printers
            .iter()
            .map(|p| PrinterItem {
                name: p.name.clone(),
                ok: p.ok,
                state: p.state.clone(),
            })
            .collect();
        let default_pos = default_name
            .as_ref()
            .and_then(|d| items.iter().position(|p| &p.name == d))
            .unwrap_or(0);

        let (tx, rx) = mpsc::channel();

        let app_entity = cx.entity().clone();
        let viewport_w = f32::from(window.viewport_size().width);
        let file_table = cx.new(|cx| {
            TableState::new(
                FileTableDelegate {
                    app: app_entity,
                    viewport_w,
                },
                window,
                cx,
            )
        });

        let printer_select = cx.new(|cx| {
            SelectState::new(
                PrinterDelegate { items },
                Some(IndexPath::new(default_pos)),
                window,
                cx,
            )
        });

        cx.subscribe_in(
            &printer_select,
            window,
            |this, _, ev: &SelectEvent<PrinterDelegate>, _, _| {
                if let SelectEvent::Confirm(Some(name)) = ev {
                    this.log
                        .push((format!("已选择打印机：{name}"), LogKind::Info));
                }
            },
        )
        .detach();

        let history = history::load();

        Self {
            files: Vec::new(),
            printers,
            printing: false,
            progress: (0, 0),
            rx,
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
            log: Vec::new(),
            dark_theme: true,
            view: View::Files,
            history,
            hist_filter: HistFilter::All,
            confirm_delete: true,
            pending_delete: None,
            pending_move: None,
            row_dragging: None,
            row_drag_over: None,
            hist_pending_delete: None,
            page_confirm: None,
            preview_target: None,
            preview_pdf: None,
            hist_confirm_target: None,
            hist_confirm_clear: false,
            range_edit_target: None,
            range_input: None,
            hist_batch_map: Vec::new(),
            progress_task_started: false,
            file_table,
            printer_select,
        }
    }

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
            if PrintFile::is_supported(&p) && !self.files.iter().any(|f| f.path == p) {
                self.files.push(PrintFile::new(p));
                added += 1;
            }
        }
        if added > 0 {
            self.log
                .push((format!("已添加 {added} 个文件"), LogKind::Info));
        }
    }

    /// 外部文件拖放：清空现有列表，替换为拖入的文件/文件夹（递归展开目录）。
    /// 打印中忽略拖放。与「添加文件/文件夹」按钮同一套支持类型过滤。
    fn handle_drop_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.printing {
            self.log.push((
                "打印进行中，已忽略拖入的文件".to_string(),
                LogKind::Info,
            ));
            cx.notify();
            return;
        }
        let mut collected: Vec<PathBuf> = Vec::new();
        for p in paths {
            collect_drop_path(&p, &mut collected, 0);
        }
        collected.sort();
        collected.dedup();
        if collected.is_empty() {
            self.log
                .push(("拖入的内容中没有支持的文档格式".to_string(), LogKind::Info));
            cx.notify();
            return;
        }
        let count = collected.len();
        self.files.clear();
        self.add_paths(collected);
        self.view = View::Files;
        self.log
            .push((format!("已清空列表，拖入 {count} 个文件"), LogKind::Info));
        cx.notify();
    }

    fn selected_printer(&self, cx: &App) -> Option<String> {
        self.printer_select
            .read(cx)
            .selected_value()
            .cloned()
    }

    fn start_print(&mut self, force_idx: Option<usize>, cx: &App) {
        let printer = match self.selected_printer(cx) {
            Some(p) => p,
            None => return,
        };
        struct PendingSpec {
            #[allow(dead_code)] // 保留：后续「单文件重打」要用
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
                    match f.pages.and_then(|t| crate::pdf::parse_ranges(&f.range_text, t)) {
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
                        is_image: crate::imgprint::is_image(&f.path),
                        is_pdf: f.kind == FileKind::Pdf,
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
        self.log.push((
            format!("开始打印 {} 个文件到「{}」", specs.len(), printer),
            LogKind::Info,
        ));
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
                FileKind::Image => "图片",
                FileKind::Other => "其他",
            };
            let page_range = if spec.keep_pages.is_some() {
                let t = f.range_text.trim();
                if t.is_empty() {
                    "全部".to_string()
                } else {
                    t.to_string()
                }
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
}

impl Render for BatchPrintApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 处理打印线程消息
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                UiMsg::Status { idx, status, note } => {
                    if let Some(f) = self.files.get_mut(idx) {
                        if let Status::Failed(reason) = &status {
                            self.log
                                .push((format!("❌ {} - {reason}", f.name), LogKind::Error));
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
                                    Status::Failed(_) => {
                                        ("failed".to_string(), f.note.clone())
                                    }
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

        // 窗口尺寸变化 → 更新文件名列宽并刷新表格列布局（列宽自适应的根治点）
        let viewport_w = f32::from(window.viewport_size().width);
        let mut w_changed = false;
        self.file_table.update(cx, |t, _| {
            if (t.delegate_mut().viewport_w - viewport_w).abs() > f32::EPSILON {
                t.delegate_mut().viewport_w = viewport_w;
                w_changed = true;
            }
        });
        if w_changed {
            self.file_table.update(cx, |t, cx| {
                t.refresh(cx);
                cx.notify();
            });
        }

        // 确认弹窗（命令式；返回 true 关闭）
        self.show_dialogs(window, cx);

        // 打印中周期性刷新进度（250ms），finished 后自动停止
        if self.printing && !self.progress_task_started {
            self.progress_task_started = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(250))
                        .await;
                    let still = this
                        .update(cx, |a, cx| {
                            let printing = a.printing;
                            if !printing {
                                a.progress_task_started = false;
                            }
                            cx.notify();
                            printing
                        })
                        .unwrap_or(false);
                    if !still {
                        break;
                    }
                }
            })
            .detach();
        }

        v_flex()
            .id("root")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            // 兜底：拖拽在表格行之外松手时清掉脏的拖拽视觉状态
            .on_drop(cx.listener(|this, _: &DragRow, _, cx| {
                if this.row_dragging.is_some() || this.row_drag_over.is_some() {
                    this.row_dragging = None;
                    this.row_drag_over = None;
                    cx.notify();
                }
            }))
            // 外部文件拖放：清空列表后加入拖入的文件（目录递归展开）
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.handle_drop_paths(paths.paths().to_vec(), cx);
            }))
            .child(self.render_title_bar(cx))
            .child(self.render_toolbar(cx))
            .child(match self.view {
                View::Files => self.render_files_view(cx).into_any_element(),
                View::History => self.render_history_view(cx).into_any_element(),
            })
            .child(self.render_bottom_bar(cx))
            .child(self.render_log_bar(cx))
    }
}

impl BatchPrintApp {
    fn render_title_bar(&self, _cx: &Context<Self>) -> impl IntoElement {
        TitleBar::new().child(
            h_flex()
                .items_center()
                .gap_2()
                .pl_2()
                .child(
                    Icon::new(IconName::Printer)
                        .size_5()
                        .text_color(theme::hsl(ACCENT)),
                )
                .child(Label::new("批量打印").font_weight(gpui_kit::FontWeight::SEMIBOLD)),
        )
    }

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let view_files = self.view == View::Files;
        h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("tab-files")
                    .label(format!("文件 ({})", self.files.len()))
                    .selected(view_files)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = View::Files;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("tab-history")
                    .label("打印历史")
                    .selected(!view_files)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = View::History;
                        cx.notify();
                    })),
            )
            .when(view_files, |bar| {
                bar.child(
                    Button::new("add-files")
                        .primary()
                        .label("添加文件")
                        .icon(IconName::Plus)
                        .tooltip("支持多选：PDF / Word / Excel / PPT / TXT / OFD / 图片")
                        .disabled(self.printing)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_files(cx);
                        })),
                )
                .child(
                    Button::new("add-folder")
                        .label("添加文件夹")
                        .icon(IconName::FolderOpen)
                        .tooltip("添加文件夹中全部支持的文档")
                        .disabled(self.printing)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_folder(cx);
                        })),
                )
                .child(
                    Button::new("clear-checked")
                        .label("清除选中")
                        .icon(IconName::Eraser)
                        .disabled(self.printing || self.checked().count() == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.files.retain(|f| !f.checked);
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .when(view_files, |bar| {
                bar.child(
                    Label::new(self.summary()).text_color(cx.theme().muted_foreground),
                )
            })
            .child(
                Button::new("toggle-theme")
                    .ghost()
                    .icon(if self.dark_theme {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .tooltip(if self.dark_theme {
                        "切换浅色"
                    } else {
                        "切换深色"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dark_theme = !this.dark_theme;
                        let mode = if this.dark_theme {
                            gpui_kit::component::ThemeMode::Dark
                        } else {
                            gpui_kit::component::ThemeMode::Light
                        };
                        gpui_kit::component::Theme::change(mode, None, cx);
                        cx.notify();
                    })),
            )
    }

    fn pick_files(&mut self, _cx: &mut Context<Self>) {
        if self.printing {
            return;
        }
        let paths = rfd::FileDialog::new()
            .add_filter(
                "可打印文档",
                &[
                    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "ofd", "wps",
                    "jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff",
                ],
            )
            .add_filter(
                "图片文件",
                &["jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff"],
            )
            .pick_files();
        if let Some(paths) = paths {
            self.add_paths(paths);
        }
    }

    fn pick_folder(&mut self, _cx: &mut Context<Self>) {
        if self.printing {
            return;
        }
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

    // --------------------------- 文件页 ---------------------------

    fn render_files_view(&mut self, cx: &Context<Self>) -> impl IntoElement {
        if self.files.is_empty() {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .child(
                    Icon::new(IconName::Printer)
                        .size_12()
                        .text_color(cx.theme().muted_foreground.opacity(0.5)),
                )
                .child(Label::new("还没有文件").text_2xl())
                .child(
                    Label::new("点击「添加文件/文件夹」，或直接从资源管理器拖文件到这里（拖入即替换当前列表）")
                        .text_color(cx.theme().muted_foreground),
                )
                .into_any_element();
        }

        DataTable::new(&self.file_table)
            .stripe(true)
            .bordered(false)
            .into_any_element()
    }

    // --------------------------- 历史页 ---------------------------

    fn render_history_view(&mut self, cx: &Context<Self>) -> impl IntoElement {
        let entries: Vec<usize> = (0..self.history.len())
            .filter(|&i| self.hist_filter.matches(&self.history[i]))
            .collect();

        let filter_bar = h_flex()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .child(
                Label::new("状态:").text_color(cx.theme().muted_foreground),
            )
            .children(
                [
                    (HistFilter::All, "全部"),
                    (HistFilter::Done, "已完成"),
                    (HistFilter::Failed, "失败"),
                    (HistFilter::Cancelled, "已取消"),
                ]
                .map(|(mode, label)| {
                    Button::new(("hf", mode as usize))
                        .label(label)
                        .selected(self.hist_filter == mode)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.hist_filter = mode;
                            cx.notify();
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                Label::new(format!("共 {} 条", self.history.len()))
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                Button::new("confirm-del-toggle")
                    .ghost()
                    .label(if self.confirm_delete {
                        "删除前确认：开"
                    } else {
                        "删除前确认：关"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_delete = !this.confirm_delete;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("clear-history")
                    .danger()
                    .label("清空记录")
                    .icon(IconName::Trash)
                    .disabled(self.history.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hist_confirm_clear = true;
                        cx.notify();
                    })),
            );

        if entries.is_empty() {
            return v_flex()
                .flex_1()
                .child(filter_bar)
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            Icon::new(IconName::RotateCcw)
                                .size_12()
                                .text_color(cx.theme().muted_foreground.opacity(0.5)),
                        )
                        .child(Label::new("暂无打印记录").text_2xl())
                        .child(
                            Label::new("打印过的文件会自动记录在这里")
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .into_any_element();
        }

        // 每条记录一行卡片式布局；操作：打开 / 文件夹 / 删除
        let items: Vec<_> = entries
            .iter()
            .map(|&idx| {
                let e = self.history[idx].clone();
                let (st_text, st_color) = theme::hist_state_text(&e.state);
                h_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_sm()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .w(px(130.))
                            .text_size(px(12.))
                            .text_color(cx.theme().muted_foreground)
                            .child(e.time.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(e.name.clone()),
                    )
                    .child(
                        Tag::custom(theme::kind_color(&e.kind), white(), white())
                            .child(e.kind.clone()),
                    )
                    .child(
                        div().w(px(50.)).child(if e.pages > 0 {
                            e.pages.to_string()
                        } else {
                            "—".to_string()
                        }),
                    )
                    .child(div().w(px(80.)).child(e.page_range.clone()))
                    .child(div().w(px(40.)).child(format!("×{}", e.copies)))
                    .child(
                        div()
                            .max_w(px(160.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(cx.theme().muted_foreground)
                            .child(e.printer.clone()),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .text_color(st_color)
                            .child(st_text.to_string()),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(("h-open", idx))
                                    .ghost()
                                    .compact()
                                    .label("打开")
                                    .on_click({
                                        let path = e.path.clone();
                                        move |_, _, _| {
                                            shell::open_path(&path);
                                        }
                                    }),
                            )
                            .child(
                                Button::new(("h-folder", idx))
                                    .ghost()
                                    .compact()
                                    .label("文件夹")
                                    .on_click({
                                        let path = e.path.clone();
                                        move |_, _, _| {
                                            shell::reveal_in_explorer(&path);
                                        }
                                    }),
                            )
                            .child(
                                Button::new(("h-del", idx))
                                    .ghost()
                                    .compact()
                                    .icon(IconName::Trash)
                                    .tooltip("删除这条记录")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.hist_pending_delete = Some(idx);
                                        cx.notify();
                                    })),
                            ),
                    )
            })
            .collect();

        v_flex()
            .id("history-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(filter_bar)
            .children(items)
            .into_any_element()
    }

    // --------------------------- 底栏 ---------------------------

    fn render_bottom_bar(&mut self, cx: &Context<Self>) -> impl IntoElement {
        let (p_done, p_total) = self.progress;
        let printing = self.printing;

        let printer_row = h_flex()
            .items_center()
            .gap_2()
            .child(Label::new("打印机:"))
            .child(
                Select::new(&self.printer_select)
                    .menu_width(px(360.))
                    .max_w(px(320.)),
            )
            .child(
                Button::new("refresh-printers")
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip("刷新打印机列表")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let mut list = printer::list_printers();
                        list.sort_by(|a, b| a.name.cmp(&b.name));
                        let def = printer::default_printer();
                        let items: Vec<PrinterItem> = list
                            .iter()
                            .map(|p| PrinterItem {
                                name: p.name.clone(),
                                ok: p.ok,
                                state: p.state.clone(),
                            })
                            .collect();
                        let pos = def
                            .as_ref()
                            .and_then(|d| items.iter().position(|p| &p.name == d))
                            .unwrap_or(0);
                        this.printers = list;
                        this.printer_select.update(cx, |s, cx| {
                            s.set_items(PrinterDelegate { items }, window, cx);
                            s.set_selected_index(Some(IndexPath::new(pos)), window, cx);
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("printer-settings")
                    .ghost()
                    .label("打印机设置…")
                    .icon(IconName::Settings)
                    .on_click(|_, _, _| shell::open_printer_settings()),
            );

        let progress_or_space = if printing {
            h_flex()
                .flex_1()
                .items_center()
                .gap_2()
                .child(Progress::new("print-progress").value(if p_total > 0 {
                    p_done as f32 * 100.0 / p_total as f32
                } else {
                    0.0
                }))
                .child(
                    Label::new(format!("{} / {}", p_done, p_total))
                        .text_color(cx.theme().muted_foreground),
                )
        } else {
            div().flex_1()
        };

        let action = if printing {
            Button::new("cancel-print")
                .danger()
                .label("取消打印")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel.store(true, Ordering::Relaxed);
                    this.log
                        .push(("已请求取消，正在等待当前任务结束…".into(), LogKind::Info));
                    cx.notify();
                }))
        } else {
            let has_printer = !self.printers.is_empty();
            let can_start = has_printer && self.files.iter().any(|f| f.checked);
            Button::new("start-print")
                .primary()
                .label("开始打印")
                .icon(IconName::Printer)
                .disabled(!can_start)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_print(None, cx);
                    cx.notify();
                }))
        };

        h_flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(printer_row)
            .child(progress_or_space)
            .child(action)
    }

    // --------------------------- 日志条 ---------------------------

    fn render_log_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let has_error = self.log.iter().any(|(_, k)| *k == LogKind::Error);
        let lines: Vec<_> = self
            .log
            .iter()
            .rev()
            .take(30)
            .map(|(line, kind)| {
                let color = match kind {
                    LogKind::Info => cx.theme().muted_foreground,
                    LogKind::Error => theme::hsl(DANGER),
                };
                div()
                    .text_size(px(12.))
                    .text_color(color)
                    .child(line.clone())
            })
            .collect();

        v_flex()
            .max_h(px(96.))
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .when(has_error, |bar| bar.bg(theme::hsl(DANGER).opacity(0.06)))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Label::new(format!("打印日志（{}）", self.log.len()))
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Button::new("clear-log")
                            .text()
                            .compact()
                            .label("清空")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.log.clear();
                                cx.notify();
                            })),
                    ),
            )
            .children(lines)
    }

    // --------------------------- 弹窗 ---------------------------

    fn show_dialogs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 页面范围无效确认
        if let Some((idx, bad)) = self.page_confirm.take() {
            let name = self
                .files
                .get(idx)
                .map(|f| f.name.clone())
                .unwrap_or_default();
            let this = cx.weak_entity();
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let this = this.clone();
                dialog
                    .title("页面范围无效")
                    .description(format!(
                        "文件「{name}」的页面范围“{bad}”无法解析。\n可以按全部页面继续打印，或取消后修改范围。"
                    ))
                    .confirm()
                    .ok_text("仍按全部打印")
                    .cancel_text("取消")
                    .on_ok(move |_, _, cx| {
                        let _ = this.update(cx, |a, cx| {
                            a.start_print(Some(idx), cx);
                            cx.notify();
                        });
                        true
                    })
                    .on_cancel(|_, _, _| true)
            });
        }

        // 打印预览弹窗：图片=纸张模拟真实预览；PDF=页格图示范围；其余=打印信息卡
        if let Some(idx) = self.preview_target.take() {
            let Some(f) = self.files.get(idx) else {
                return;
            };
            let name = f.name.clone();
            let kind = f.kind;
            let pages = f.pages;
            let range_text = f.range_text.trim().to_string();
            let copies = f.copies.max(1);
            let printer_name = self.selected_printer(cx).unwrap_or_default();
            let paper = preview::paper_of(&printer_name);

            // 图片：原始字节交给 gpui 解码渲染（其内部同样应用 EXIF 方向），
            // 尺寸仅读文件头并换算 EXIF 方向，与打印布局一致
            let (img_src, img_dims) = if kind == FileKind::Image {
                let src = preview::gpui_image_format(&f.path).and_then(|fmt| {
                    std::fs::read(&f.path).ok().map(|bytes| {
                        Arc::new(Image {
                            format: fmt,
                            bytes,
                            id: preview::image_id(&f.path),
                        })
                    })
                });
                (src, preview::image_dims(&f.path))
            } else {
                (None, None)
            };

            // PDF：当前范围对应的保留页（0 起始）
            let kept: Option<Vec<u32>> = if kind == FileKind::Pdf && !range_text.is_empty() {
                pages.and_then(|t| crate::pdf::parse_ranges(&range_text, t))
            } else {
                None
            };

            // PDF：后台线程真实渲染「首屏页」（页面范围时渲染保留首页）为 PNG，
            // 完成后经 preview_pdf 更新，弹窗实时显示。
            if kind == FileKind::Pdf {
                let path = f.path.clone();
                let render_idx = kept
                    .as_ref()
                    .and_then(|k| k.first().copied())
                    .unwrap_or(0);
                let img_id = preview::image_id(&path)
                    ^ ((render_idx as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                let pdf_path = path.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            crate::pdfprint::render_page_png(&pdf_path, render_idx, 700)
                        })
                        .await;
                    this.update(cx, |a, cx| {
                        a.preview_pdf = Some(match result {
                            Ok((total, w, h, bytes)) => PreviewPdf {
                                idx,
                                page_count: total,
                                image: Some(Arc::new(Image {
                                    format: gpui_kit::ImageFormat::Png,
                                    bytes,
                                    id: img_id,
                                })),
                                disp_w: w as f32,
                                disp_h: h as f32,
                                error: None,
                            },
                            Err(e) => PreviewPdf {
                                idx,
                                page_count: 0,
                                image: None,
                                disp_w: 0.0,
                                disp_h: 0.0,
                                error: Some(e),
                            },
                        });
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }

            let kind_label = match kind {
                FileKind::Pdf => "PDF",
                FileKind::Word => "Word",
                FileKind::Excel => "Excel",
                FileKind::Ppt => "PPT",
                FileKind::Ofd => "OFD",
                FileKind::Image => "图片",
                FileKind::Other => "其他",
            };
            let range_label = if kind == FileKind::Pdf {
                if range_text.is_empty() {
                    "全部".to_string()
                } else if kept.is_none() {
                    format!("{range_text}（无效，打印时会弹窗确认）")
                } else {
                    range_text.clone()
                }
            } else {
                "整份打印".to_string()
            };
            let how_label = match kind {
                FileKind::Image => "内置 GDI 直打（无需关联程序）",
                FileKind::Pdf => "内置渲染直打（无需 WPS/Office）",
                _ if crate::office::find_soffice().is_some() => {
                    "LibreOffice 转换后内置直打（无需 WPS）"
                }
                _ => "系统关联程序（printto）",
            };
            // PDF 渲染结果（首次打开时可能尚未完成，闭包每帧重建会自动更新）
            let preview_pdf = self.preview_pdf.clone();
            // 页数兜底：渲染管线返回的总页数优先（lopdf 解析失败时也能显示真实页数）
            let pages_shown = match (&preview_pdf, pages) {
                (Some(p), _) if kind == FileKind::Pdf && p.page_count > 0 => Some(p.page_count),
                _ => pages,
            };
            // Office 文档：有 LibreOffice → 后台转换 PDF 后真实渲染预览；
            // 没有 → 同步提取文本内容（zip 解压 + XML，耗时毫秒级）
            let has_lo = crate::office::find_soffice().is_some();
            let is_office = matches!(kind, FileKind::Word | FileKind::Excel | FileKind::Ppt);
            let office_preview = if is_office && !has_lo {
                crate::office::extract(&f.path)
            } else {
                None
            };
            if is_office && has_lo {
                let path = f.path.clone();
                let img_id = preview::image_id(&path) ^ 0x6f66_6669_6365_0001;
                let office_path = path.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { crate::office::preview_office_png(&office_path, 700) })
                        .await;
                    this.update(cx, |a, cx| {
                        a.preview_pdf = Some(match result {
                            Ok((total, w, h, bytes)) => PreviewPdf {
                                idx,
                                page_count: total,
                                image: Some(Arc::new(Image {
                                    format: gpui_kit::ImageFormat::Png,
                                    bytes,
                                    id: img_id,
                                })),
                                disp_w: w as f32,
                                disp_h: h as f32,
                                error: None,
                            },
                            Err(e) => PreviewPdf {
                                idx,
                                page_count: 0,
                                image: None,
                                disp_w: 0.0,
                                disp_h: 0.0,
                                error: Some(e),
                            },
                        });
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }

            window.open_dialog(cx, move |dialog, _, _| {
                // 外层构建闭包是 Fn（每次渲染都会调用），先克隆一份再交给内层
                let name = name.clone();
                let range_label = range_label.clone();
                let printer_name = printer_name.clone();
                let paper_label = paper.label.clone();
                let (paper_w, paper_h) = (paper.w_mm, paper.h_mm);
                let img_src = img_src.clone();
                let kept = kept.clone();
                let preview_pdf = preview_pdf.clone();
                let pages_shown = pages_shown.clone();
                let office_preview = office_preview.clone();
                dialog
                    .title("打印预览")
                    .max_w(px(560.))
                    .content(move |content, _, cx| {
                        let border = cx.theme().border;
                        let muted = cx.theme().muted_foreground;

                        // 信息行
                        let info = |label: &str, value: String| -> Div {
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(
                                    div().w(px(76.)).flex_shrink_0().child(
                                        Label::new(label).text_color(muted).text_sm(),
                                    ),
                                )
                                .child(Label::new(value).text_sm())
                        };
                        let info_card = v_flex()
                            .w_full()
                            .gap_1()
                            .child(info("类型", kind_label.to_string()))
                            .child(
                                info("页数", pages_shown.map(|p| format!("{p} 页")).unwrap_or("未知".into())),
                            )
                            .child(info("页面范围", range_label.clone()))
                            .child(info("份数", format!("×{copies}")))
                            .child(info("纸张", paper_label.clone()))
                            .child(
                                info(
                                    "打印机",
                                    if printer_name.is_empty() {
                                        "未选择".to_string()
                                    } else {
                                        printer_name.clone()
                                    },
                                ),
                            )
                            .child(info("打印方式", how_label.to_string()))
                            .into_any_element();

                        let mut items: Vec<AnyElement> = vec![info_card];

                        match kind {
                            FileKind::Image => {
                                // 纸张模拟：260px 宽页框，等比换算高度；内边距示意可打印边距
                                const PAGE_W: f32 = 260.0;
                                const MARGIN: f32 = 12.0;
                                let page_h = (PAGE_W as f64 * paper_h / paper_w) as f32;
                                let inner_w = PAGE_W - MARGIN * 2.0;
                                let inner_h = page_h - MARGIN * 2.0;
                                // 与 GDI 直打同款：等比缩放居中（允许放大铺满）
                                let (disp_w, disp_h) = match img_dims {
                                    Some((iw, ih)) if iw > 0 && ih > 0 => {
                                        let s = (inner_w / iw as f32).min(inner_h / ih as f32);
                                        ((iw as f32 * s).round(), (ih as f32 * s).round())
                                    }
                                    _ => (0.0, 0.0),
                                };
                                items.push(
                                    div()
                                        .w(px(PAGE_W))
                                        .h(px(page_h))
                                        .bg(white())
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(border)
                                        .shadow_md()
                                        .p(px(MARGIN))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .child(match (&img_src, disp_w > 0.0) {
                                            (Some(src), true) => img(src.clone())
                                                .w(px(disp_w))
                                                .h(px(disp_h))
                                                .with_fallback(|| {
                                                    Label::new("图片加载失败").into_any_element()
                                                })
                                                .into_any_element(),
                                            _ => Label::new("无法加载图片（文件缺失或损坏）")
                                                .text_color(muted)
                                                .into_any_element(),
                                        })
                                        .into_any_element(),
                                );
                                items.push(
                                    Label::new("内置 GDI 直打 · EXIF 方向已应用 · 等比缩放居中整页")
                                        .text_color(muted)
                                        .text_xs()
                                        .into_any_element(),
                                );
                            }
                            FileKind::Pdf => {
                                // 真实页面预览：后台 WinRT 渲染首屏页，未完成时显示占位
                                match &preview_pdf {
                                    Some(p) if p.idx == idx => match &p.image {
                                        Some(img_arc) => {
                                            let (iw, ih) = (p.disp_w.max(1.0), p.disp_h.max(1.0));
                                            const PW: f32 = 420.0;
                                            let ph = (PW * ih / iw).round().clamp(100.0, 640.0);
                                            items.push(
                                                div()
                                                    .w(px(PW))
                                                    .h(px(ph))
                                                    .bg(white())
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(border)
                                                    .shadow_md()
                                                    .p(px(8.))
                                                    .overflow_hidden()
                                                    .child(
                                                        img(img_arc.clone())
                                                            .w(px((PW - 16.).max(1.)))
                                                            .h(px((ph - 16.).max(1.)))
                                                            .into_any_element(),
                                                    )
                                                    .into_any_element(),
                                            );
                                            items.push(
                                                Label::new(format!(
                                                    "真实页面渲染 · 共 {} 页 · 预览为{}",
                                                    p.page_count,
                                                    if kept.is_some() {
                                                        "页面范围首屏页"
                                                    } else {
                                                        "第 1 页"
                                                    }
                                                ))
                                                .text_color(muted)
                                                .text_xs()
                                                .into_any_element(),
                                            );
                                        }
                                        None => {
                                            items.push(
                                                div()
                                                    .w_full()
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(border)
                                                    .p_3()
                                                    .child(
                                                        Label::new(
                                                            if let Some(e) = &p.error {
                                                                format!("PDF 预览渲染失败：{e}")
                                                            } else {
                                                                "PDF 页面渲染中…".to_string()
                                                            },
                                                        )
                                                        .text_color(muted)
                                                        .text_sm(),
                                                    )
                                                    .into_any_element(),
                                            );
                                        }
                                    },
                                    _ => {
                                        items.push(
                                            div()
                                                .w_full()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(border)
                                                .p_3()
                                                .child(
                                                    Label::new("PDF 页面渲染中…")
                                                        .text_color(muted)
                                                        .text_sm(),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                }
                            }
                            _ => {
                                // LibreOffice 转换后的真实页面预览（无 LibreOffice 时 office_preview 走文本提取）
                                let mut page_shown = false;
                                if let Some(p) = &preview_pdf {
                                    if p.idx == idx {
                                        match &p.image {
                                            Some(img_arc) => {
                                                let (iw, ih) = (p.disp_w.max(1.0), p.disp_h.max(1.0));
                                                const PW: f32 = 420.0;
                                                let ph = (PW * ih / iw).round().clamp(100.0, 640.0);
                                                items.push(
                                                    div()
                                                        .w(px(PW))
                                                        .h(px(ph))
                                                        .bg(white())
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(border)
                                                        .shadow_md()
                                                        .p(px(8.))
                                                        .overflow_hidden()
                                                        .child(
                                                            img(img_arc.clone())
                                                                .w(px((PW - 16.).max(1.)))
                                                                .h(px((ph - 16.).max(1.)))
                                                                .into_any_element(),
                                                        )
                                                        .into_any_element(),
                                                );
                                                items.push(
                                                    Label::new(format!(
                                                        "真实页面渲染（LibreOffice 转换后预览）· 共 {} 页",
                                                        p.page_count
                                                    ))
                                                    .text_color(muted)
                                                    .text_xs()
                                                    .into_any_element(),
                                                );
                                                page_shown = true;
                                            }
                                            None => {
                                                items.push(
                                                    div()
                                                        .w_full()
                                                        .rounded_sm()
                                                        .border_1()
                                                        .border_color(border)
                                                        .p_3()
                                                        .child(
                                                            Label::new(
                                                                if let Some(e) = &p.error {
                                                                    format!("预览渲染失败：{e}")
                                                                } else {
                                                                    "LibreOffice 转换渲染中…".to_string()
                                                                },
                                                            )
                                                            .text_color(muted)
                                                            .text_sm(),
                                                        )
                                                        .into_any_element(),
                                                );
                                                page_shown = true;
                                            }
                                        }
                                    }
                                }
                                if !page_shown {
                                    // 文本内容预览（无 LibreOffice 时）或其他类型提示
                                    match &office_preview {
                                        Some(p) => {
                                        // 附加信息行
                                        let mut extra = String::new();
                                        if p.images > 0 {
                                            extra.push_str(&format!(" · 图片 {} 张", p.images));
                                        }
                                        if p.slides > 0 {
                                            extra.push_str(&format!(" · 幻灯片 {} 张", p.slides));
                                        }
                                        if p.sheets > 0 {
                                            extra.push_str(&format!(" · 工作表 {} 个", p.sheets));
                                        }
                                        items.push(
                                            Label::new(format!(
                                                "{} 文本内容预览（内置解析，无需 WPS）{}{}",
                                                p.kind,
                                                if extra.is_empty() {
                                                    String::new()
                                                } else {
                                                    extra
                                                },
                                                if p.truncated {
                                                    " · 内容过长已截断".to_string()
                                                } else {
                                                    String::new()
                                                }
                                            ))
                                            .text_color(muted)
                                            .text_xs()
                                            .into_any_element(),
                                        );
                                        items.push(
                                            div()
                                                .id("office-text-preview")
                                                .w_full()
                                                .max_h(px(340.))
                                                .overflow_y_scroll()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(border)
                                                .bg(cx.theme().background)
                                                .p_3()
                                                .child(
                                                    Label::new(if p.text.trim().is_empty() {
                                                        "未提取到文本内容（可能是纯图片文档）"
                                                            .to_string()
                                                    } else {
                                                        p.text.clone()
                                                    })
                                                    .text_sm(),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                    None => {
                                        items.push(
                                            div()
                                                .w_full()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(border)
                                                .p_3()
                                                .child(
                                                    Label::new(
                                                        "该类型由系统关联程序打印（如 WPS / Office），无法预览页面内容。请确保双击该文件能正常打开。",
                                                    )
                                                    .text_color(muted)
                                                    .text_sm(),
                                                )
                                                .into_any_element(),
                                        );
                                    }
                                }
                                }
                            }
                        }

                        content
                            .child(
                                DialogHeader::new()
                                    .child(DialogTitle::new().child(format!("「{name}」"))),
                            )
                            .child(v_flex().w_full().gap_3().children(items))
                    })
                    .footer(
                        DialogFooter::new()
                            .child(DialogClose::new().trigger(|b| b.label("关闭"))),
                    )
                    .on_cancel(|_, _, _| true)
            });
        }

        // 历史记录删除确认
        if let Some(i) = self.hist_confirm_target.take() {
            let name = self
                .history
                .get(i)
                .map(|e| e.name.clone())
                .unwrap_or_default();
            if name.is_empty() {
                return;
            }
            let this = cx.weak_entity();
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let this = this.clone();
                dialog
                    .title("删除记录")
                    .description(format!(
                        "确定删除「{name}」的打印记录吗？\n只删除记录，不会删除文件本身。"
                    ))
                    .confirm()
                    .ok_text("删除记录")
                    .cancel_text("取消")
                    .on_ok(move |_, _, cx| {
                        let _ = this.update(cx, |a, cx| {
                            if i < a.history.len() {
                                let name = a.history[i].name.clone();
                                a.history.remove(i);
                                history::save(&a.history);
                                a.log.push((
                                    format!("已删除历史记录：{name}"),
                                    LogKind::Info,
                                ));
                            }
                            cx.notify();
                        });
                        true
                    })
                    .on_cancel(|_, _, _| true)
            });
        }

        // 清空历史确认
        if self.hist_confirm_clear {
            self.hist_confirm_clear = false;
            let n = self.history.len();
            let this = cx.weak_entity();
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let this = this.clone();
                dialog
                    .title("清空记录")
                    .description(format!(
                        "确定清空全部 {n} 条打印记录吗？\n只删除记录，不会删除文件本身，此操作不可撤销。"
                    ))
                    .confirm()
                    .ok_text("全部删除")
                    .cancel_text("取消")
                    .on_ok(move |_, _, cx| {
                        let _ = this.update(cx, |a, cx| {
                            a.history.clear();
                            history::save(&a.history);
                            a.log.push(("已清空全部打印记录".into(), LogKind::Info));
                            cx.notify();
                        });
                        true
                    })
                    .on_cancel(|_, _, _| true)
            });
        }

        // 手动输入页面范围：Input + Dialog，确认写回 range_text
        if let Some(idx) = self.range_edit_target.take() {
            let cur = self
                .files
                .get(idx)
                .map(|f| f.range_text.clone())
                .unwrap_or_default();
            let name = self
                .files
                .get(idx)
                .map(|f| f.name.clone())
                .unwrap_or_default();
            let pages = self.files.get(idx).and_then(|f| f.pages);
            let input = cx.new(|cx| {
                let mut st = InputState::new(window, cx);
                st.set_value(cur.as_str(), window, cx);
                st.set_placeholder(
                    format!("如 1-3,5；留空打印全部（共 {} 页）", pages.unwrap_or(0)),
                    window,
                    cx,
                );
                st
            });
            self.range_input = Some(input.clone());
            let weak_input = input.downgrade();
            let weak_app = cx.weak_entity();
            let name2 = name.clone();
            window.open_dialog(cx, move |dialog, _, _| {
                let input = weak_input.upgrade();
                let name = name2.clone();
                let weak_app_cancel = weak_app.clone();
                let weak_app_ok = weak_app.clone();
                let weak_input_ok = weak_input.clone();
                dialog
                    .title("自定义页面范围")
                    .content(move |content, _, _| {
                        let Some(input) = input.clone() else {
                            return content;
                        };
                        content
                            .child(
                                DialogHeader::new().child(
                                    DialogTitle::new().child(format!("「{name}」的页面范围")),
                                ),
                            )
                            .child(Input::new(&input).cleanable(true).w_full())
                    })
                    .footer(
                        DialogFooter::new()
                            .child(
                                DialogClose::new().trigger(|b| b.label("取消")),
                            )
                            .child(
                                DialogAction::new()
                                    .child(Button::new("range-ok").label("确定").primary()),
                            ),
                    )
                    .on_cancel(move |_, _, cx| {
                        if let Some(app) = weak_app_cancel.upgrade() {
                            app.update(cx, |a, _| a.range_input = None);
                        }
                        true
                    })
                    .on_ok({
                        let name = name2.clone();
                        move |_, _, cx| {
                            let Some(value) = weak_input_ok
                                .upgrade()
                                .map(|st| st.read(cx).value().to_string())
                            else {
                                return false;
                            };
                            let value = value.trim().to_string();
                            let mut close = true;
                            if let Some(app) = weak_app_ok.upgrade() {
                                app.update(cx, |a, cx| {
                                    if let Some(f) = a.files.get_mut(idx) {
                                        // 非空时先验证，无效则写日志不关闭对话框
                                        let valid = value.is_empty()
                                            || f.pages
                                                .and_then(|t| crate::pdf::parse_ranges(&value, t))
                                                .is_some();
                                        if valid {
                                            f.range_text = value.clone();
                                            f.range_custom = !value.is_empty();
                                            a.log.push((
                                                format!("已设置「{name}」页面范围：{}", if value.is_empty() { "全部".to_string() } else { value.clone() }),
                                                LogKind::Info,
                                            ));
                                            a.range_input = None;
                                        } else {
                                            close = false;
                                            a.log.push((
                                                format!("页面范围“{value}”无效（该文件共 {} 页），请修改后重试", f.pages.unwrap_or(0)),
                                                LogKind::Error,
                                            ));
                                        }
                                    }
                                    cx.notify();
                                });
                            }
                            close
                        }
                    })
            });
        }
    }
}

/// 递归收集拖入路径中的支持文档：文件按类型过滤，目录展开到最深 8 层（防符号链接循环）。
fn collect_drop_path(p: &std::path::Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 8 {
        return;
    }
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                collect_drop_path(&e.path(), out, depth + 1);
            }
        }
    } else if PrintFile::is_supported(p) {
        out.push(p.to_path_buf());
    }
}
