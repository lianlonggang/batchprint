#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod history;
mod imgprint;
mod job;
mod model;
mod office;
mod pdfprint;
mod preview;
mod pdf;
mod printer;
mod shell;
mod theme;
mod ui;

use gpui_kit::{App, AppContext as _, WindowOptions, px, size};
use std::sync::OnceLock;

const EMBEDDED_ICON: &[u8] = include_bytes!("../assets/icon.png");
static APP_ICON: OnceLock<image::RgbaImage> = OnceLock::new();

/// 解码内嵌图标，失败时返回 None（仅影响窗口图标，不阻断启动）。
fn load_app_icon() -> Option<image::RgbaImage> {
    APP_ICON
        .get_or_init(|| {
            image::load_from_memory(EMBEDDED_ICON)
                .expect("内嵌图标解析失败")
                .to_rgba8()
        })
        .clone()
        .into()
}

fn main() {
    // 诊断：BATCHPRINT_DIAG=1 → 写 batchprint_diag.txt（exe 路径 + LibreOffice 检测结果）后退出
    if std::env::var("BATCHPRINT_DIAG").is_ok() {
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|e| format!("<error {e}>"));
        let soffice = match crate::office::find_soffice() {
            Some(p) => p.display().to_string(),
            None => "NOT FOUND（Office 文档将走系统关联程序/WPS）".to_string(),
        };
        let report = format!(
            "version: {}\nexe: {}\nsoffice: {}\n",
            env!("CARGO_PKG_VERSION"),
            exe,
            soffice
        );
        let path = std::env::temp_dir().join("batchprint_diag.txt");
        let _ = std::fs::write(&path, &report);
        std::process::exit(0);
    }
    let icon = load_app_icon();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            crate::theme::install_fonts(cx);

            let mut options = WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: gpui_kit::point(px(120.), px(80.)),
                    size: size(px(1080.), px(720.)),
                })),
                window_min_size: Some(size(px(880.), px(560.))),
                ..gpui_kit::component::TitleBar::window_options()
            };
            options.titlebar.as_mut().map(|t| t.title = Some("批量打印".into()));
            if let Some(icon) = icon {
                options.icon = Some(std::sync::Arc::new(icon));
            }

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ui::BatchPrintApp::new_in(window, cx))
            })
            .expect("failed to open window");
        });
}
