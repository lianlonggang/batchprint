use gpui_kit::{App, SharedString};

/// 应用主题色（对齐 egui 版：ACCENT 蓝 / DANGER 红）
pub const ACCENT: u32 = 0x2563EB;
pub const DANGER: u32 = 0xCC3333;
/// 打印机异常状态的橙色提示
pub const WARN: u32 = 0xD97706;
/// 状态色：完成绿
pub const OK_GREEN: u32 = 0x168542;

pub fn install_fonts(cx: &mut App) {
    // Windows 中文字体回退：微软雅黑 → 黑体 → 宋体，按存在与否注册。
    // GPUI 的字体按 family 名解析（Windows 以本地化名注册），读入字体文件
    // 后用 family 名指定，避免 CJK 缺字。
    let candidates: [(&str, &str); 3] = [
        ("Microsoft YaHei", "C:/Windows/Fonts/msyh.ttc"),
        ("SimHei", "C:/Windows/Fonts/simhei.ttf"),
        ("SimSun", "C:/Windows/Fonts/simsun.ttc"),
    ];
    for (family, path) in candidates {
        if let Ok(data) = std::fs::read(path) {
            let _ = cx
                .text_system()
                .add_fonts(vec![std::borrow::Cow::Owned(data)]);
            set_theme_font(cx, family);
            break;
        }
    }
}

fn set_theme_font(cx: &mut App, family: &str) {
    gpui_kit::component::Theme::update(cx, |theme| {
        theme.font_family = SharedString::new(family);
    });
}

/// 主题色访问便捷封装（0xRRGGBB → Hsla）
pub fn hsl(hex: u32) -> gpui_kit::Hsla {
    gpui_kit::rgb(hex).into()
}

pub fn kind_color(kind: &str) -> gpui_kit::Hsla {
    match kind {
        "PDF" => hsl(0xC52118),
        "Word" => hsl(0x2B579A),
        "Excel" => hsl(0x217346),
        "PPT" => hsl(0xD24726),
        "OFD" => hsl(0x7C3AED),
        "图片" => hsl(0x0EA5E9),
        _ => hsl(0x787878),
    }
}

/// 文件状态文本（颜色 + 文案）
pub fn status_text(s: &crate::model::Status) -> (&'static str, gpui_kit::Hsla) {
    match s {
        crate::model::Status::Pending => ("待打印", hsl(0x828282)),
        crate::model::Status::Submitted => ("已提交", hsl(ACCENT)),
        crate::model::Status::Printing => ("打印中…", hsl(WARN)),
        crate::model::Status::Done => ("✔ 完成", hsl(OK_GREEN)),
        crate::model::Status::Failed(_) => ("× 失败", hsl(DANGER)),
        crate::model::Status::Cancelled => ("已取消", hsl(0x828282)),
    }
}

/// 历史记录状态文本
pub fn hist_state_text(state: &str) -> (&'static str, gpui_kit::Hsla) {
    match state {
        "done" => ("✔ 完成", hsl(OK_GREEN)),
        "failed" => ("× 失败", hsl(DANGER)),
        "cancelled" => ("已取消", hsl(0x828282)),
        _ => ("打印中…", hsl(WARN)),
    }
}

/// 页面范围预设：(显示名, 写入 range_text 的值；空串=全部)
pub fn range_presets(n: u32) -> Vec<(&'static str, String)> {
    let n = n.max(1);
    vec![
        ("全部", String::new()),
        ("仅首页", "1".to_string()),
        ("最近 5 页", format!("{}-{n}", (n.saturating_sub(4)).max(1))),
        ("最近 10 页", format!("{}-{n}", (n.saturating_sub(9)).max(1))),
        (
            "第 2 页起",
            if n >= 2 {
                format!("2-{n}")
            } else {
                "1".to_string()
            },
        ),
    ]
}

/// 打印机下拉项文本：正常显示「名称 · 在线」（仅弹开列表时），异常显示「名称（状态）」
#[allow(dead_code)] // gpui 版下拉由 PrinterItem 渲染；此函数留给单打印机摘要复用
pub fn printer_label(p: &crate::printer::PrinterInfo, in_list: bool) -> String {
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
