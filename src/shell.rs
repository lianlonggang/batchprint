use std::path::Path;
use windows_sys::Win32::System::Com::CoInitializeEx;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};

const SW_SHOWMINNOACTIVE: i32 = 7;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 用指定打印机打印文件（printto 动词，依赖系统关联程序，如 WPS/Office）。
/// 必须在工作线程调用（COM STA）。
pub fn print_to(file: &Path, printer: &str) -> Result<(), String> {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0x2 /* COINIT_APARTMENTTHREADED */);
        let verb = to_wide("printto");
        let file_w = to_wide(&file.to_string_lossy());
        let param = to_wide(&format!("\"{}\"", printer));
        let dir_w = to_wide(
            file.parent()
                .map(|p| p.to_string_lossy())
                .unwrap_or_default()
                .as_ref(),
        );
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.lpParameters = param.as_ptr();
        sei.lpDirectory = dir_w.as_ptr();
        sei.nShow = SW_SHOWMINNOACTIVE;
        if ShellExecuteExW(&mut sei) == 0 {
            let h = sei.hInstApp as isize;
            let why = match h {
                2 => "文件关联缺失（未安装可打开此类型的程序）",
                31 => "没有对应类型的打印关联",
                _ => "系统拒绝执行打印",
            };
            return Err(format!("{why} (hInstApp={h})"));
        }
        Ok(())
    }
}

pub fn init_com() {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0x2);
    }
}

pub fn open_printer_settings() {
    let verb = to_wide("open");
    let target = to_wide("::{222245AE-17F0-4ACB-9B8E-3A2EF8BACF9E}"); // 打印机控制面板
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOASYNC;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = target.as_ptr();
    sei.nShow = 5; // SW_SHOW
    unsafe {
        ShellExecuteExW(&mut sei);
    }
}
