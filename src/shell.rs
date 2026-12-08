/// Windows：COM + ShellExecute printto。
#[cfg(windows)]
mod imp {
    use std::path::Path;
    use windows_sys::Win32::System::Com::CoInitializeEx;
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    };

    const SW_SHOWMINNOACTIVE: i32 = 7;

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 执行指定动词。Err(hInstApp) 表示 ShellExecuteEx 失败。
    /// 必须在工作线程调用（COM STA）。
    fn exec_verb(file: &Path, verb: &str, params: Option<&str>) -> Result<(), isize> {
        unsafe {
            CoInitializeEx(std::ptr::null_mut(), 0x2 /* COINIT_APARTMENTTHREADED */);
            let verb_w = to_wide(verb);
            let file_w = to_wide(&file.to_string_lossy());
            let param_w = params.map(to_wide);
            let dir_w = to_wide(
                file.parent()
                    .map(|p| p.to_string_lossy())
                    .unwrap_or_default()
                    .as_ref(),
            );
            let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
            sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
            sei.lpVerb = verb_w.as_ptr();
            sei.lpFile = file_w.as_ptr();
            sei.lpParameters = match &param_w {
                Some(p) => p.as_ptr(),
                None => std::ptr::null(),
            };
            sei.lpDirectory = dir_w.as_ptr();
            sei.nShow = SW_SHOWMINNOACTIVE;
            if ShellExecuteExW(&mut sei) == 0 {
                Err(sei.hInstApp as isize)
            } else {
                Ok(())
            }
        }
    }

    /// ShellExecuteEx 错误码 → 用户可读文案
    pub fn exec_err_text(h: isize) -> String {
        let why = match h {
            2 => "文件关联缺失（未安装可打开此类型的程序）",
            27 => "文件关联不完整（关联程序未注册打印动作）",
            31 => "没有对应类型的打印关联",
            _ => "系统拒绝执行打印",
        };
        format!("{why} (hInstApp={h})")
    }

    /// 未注册打印动作类错误（可用「print 动作 + 临时默认打印机」兜底重试）
    pub fn is_no_assoc(h: isize) -> bool {
        h == 27 || h == 31
    }

    /// 用指定打印机打印文件（printto 动词，依赖系统关联程序，如 WPS/Office）。
    /// Err 携带 hInstApp 错误码，文案用 exec_err_text。
    pub fn print_to(file: &Path, printer: &str) -> Result<(), isize> {
        exec_verb(file, "printto", Some(&format!("\"{}\"", printer)))
    }

    /// 用 print 动词打印到「系统默认打印机」。
    /// 调用方负责先把目标打印机临时设为默认（配合 printer::set_default_printer）。
    pub fn print_verb(file: &Path) -> Result<(), isize> {
        exec_verb(file, "print", None)
    }

    pub fn init_com() {
        unsafe {
            CoInitializeEx(std::ptr::null_mut(), 0x2);
        }
    }

    pub fn open_printer_settings() {
        let verb = to_wide("open");
        // Win11 上 CLSID 调用不可靠，改用系统设置页 URI
        let target = to_wide("ms-settings:printers");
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

    /// 用系统默认程序打开文件
    pub fn open_path(file: &Path) {
        let verb = to_wide("open");
        let file_w = to_wide(&file.to_string_lossy());
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file_w.as_ptr();
        sei.nShow = 5; // SW_SHOW
        unsafe {
            ShellExecuteExW(&mut sei);
        }
    }

    /// 在资源管理器中打开文件所在文件夹并选中该文件
    pub fn reveal_in_explorer(file: &Path) {
        let verb = to_wide("open");
        let exe = to_wide("explorer.exe");
        let target = to_wide(&format!("/select,\"{}\"", file.to_string_lossy()));
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = exe.as_ptr();
        sei.lpParameters = target.as_ptr();
        sei.nShow = 5; // SW_SHOW
        unsafe {
            ShellExecuteExW(&mut sei);
        }
    }
}

/// 非 Windows：占位实现。print_to 返回明确错误，其余为空操作。
#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn print_to(_file: &Path, _printer: &str) -> Result<(), isize> {
        Err(-1)
    }

    pub fn print_verb(_file: &Path) -> Result<(), isize> {
        Err(-1)
    }

    pub fn exec_err_text(_h: isize) -> String {
        "仅支持 Windows：此平台没有 winspool 打印接口".to_string()
    }

    pub fn is_no_assoc(_h: isize) -> bool {
        false
    }

    pub fn init_com() {}

    pub fn open_printer_settings() {}

    pub fn open_path(_file: &Path) {}

    pub fn reveal_in_explorer(_file: &Path) {}
}

pub use imp::*;
