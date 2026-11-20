#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod job;
mod model;
mod pdf;
mod printer;
mod shell;
mod ui;

use eframe::egui;

fn main() {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("批量打印")
            .with_inner_size([1000.0, 680.0])
            .with_min_inner_size([800.0, 540.0]),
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
