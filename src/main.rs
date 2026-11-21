#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod history;
mod job;
mod model;
mod pdf;
mod printer;
mod shell;
mod ui;

use eframe::egui;
use std::sync::OnceLock;

const EMBEDDED_ICON: &[u8] = include_bytes!("../assets/icon.png");
static APP_ICON: OnceLock<egui::IconData> = OnceLock::new();

fn load_app_icon() -> egui::IconData {
    APP_ICON
        .get_or_init(|| {
            let img = image::load_from_memory(EMBEDDED_ICON).expect("内嵌图标解析失败");
            let rgba = img.to_rgba8();
            egui::IconData {
                width: rgba.width(),
                height: rgba.height(),
                rgba: rgba.into_raw(),
            }
        })
        .clone()
}

fn main() {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("批量打印")
            .with_inner_size([1000.0, 680.0])
            .with_min_inner_size([800.0, 540.0])
            .with_icon(load_app_icon()),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "批量打印",
        native_options,
        Box::new(|cc| {
            ui::install_fonts(&cc.egui_ctx);
            // macOS 上开发时无 CJK 系统字体路径也无需报错，Windows 上会加载微软雅黑
            Ok(Box::new(ui::BatchPrintApp::default()))
        }),
    )
    .expect("启动失败");
}
