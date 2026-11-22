fn main() {
    // 把应用图标编进 exe 的 PE 资源段：Windows 任务栏/资源管理器/标题栏图标
    // 只认 exe 内嵌资源，gpui 的 WindowOptions.icon 在 Windows 上不生效（仅 x11）。
    // icon.ico 由 assets/icon.png 生成（多尺寸 16-256）。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if std::path::Path::new("assets/icon.ico").exists() {
            match winresource::WindowsResource::new().set_icon("assets/icon.ico").compile() {
                Ok(()) => {}
                Err(e) => {
                    // 已编译资源时重复设置会报错，不算致命
                    eprintln!("build.rs: 图标资源编译告警: {e}");
                }
            }
        } else {
            eprintln!("build.rs: assets/icon.ico 不存在，跳过图标嵌入");
        }
    }
}
