
/// Windows：直接调 winspool FFI。
#[cfg(windows)]
mod imp {
    use std::slice;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Graphics::Printing::{
        EnumJobsW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, ClosePrinter,
        JOB_INFO_1W, JOB_STATUS_COMPLETE, JOB_STATUS_ERROR, JOB_STATUS_PRINTED,
        JOB_STATUS_PRINTING, PRINTER_ATTRIBUTE_WORK_OFFLINE, PRINTER_ENUM_CONNECTIONS,
        PRINTER_ENUM_LOCAL, PRINTER_INFO_2W, PRINTER_STATUS_DOOR_OPEN, PRINTER_STATUS_ERROR,
        PRINTER_STATUS_NO_TONER, PRINTER_STATUS_NOT_AVAILABLE, PRINTER_STATUS_OFFLINE,
        PRINTER_STATUS_OUT_OF_MEMORY, PRINTER_STATUS_OUTPUT_BIN_FULL, PRINTER_STATUS_PAPER_JAM,
        PRINTER_STATUS_PAPER_OUT, PRINTER_STATUS_PAPER_PROBLEM, PRINTER_STATUS_PAUSED,
        PRINTER_STATUS_PENDING_DELETION, PRINTER_STATUS_SERVER_OFFLINE,
        PRINTER_STATUS_SERVER_UNKNOWN, PRINTER_STATUS_TONER_LOW,
        PRINTER_STATUS_USER_INTERVENTION,
    };

    /// 打印机信息：name 打印机名，ok 是否在线/正常，state 异常状态文本（正常为空）
    #[derive(Clone, Debug)]
    pub struct PrinterInfo {
        pub name: String,
        pub ok: bool,
        pub state: String,
    }

    /// 按 PRINTER_INFO_2 的 Status/Attributes 判定（是否正常, 状态文本），
    /// 异常位按严重程度从高到低取第一个命中；脱机同时看 WORK_OFFLINE 属性。
    fn status_of(status: u32, attributes: u32) -> (bool, String) {
        const ERRORS: &[(u32, &str)] = &[
            (PRINTER_STATUS_OFFLINE, "脱机"),
            (PRINTER_STATUS_PAPER_JAM, "卡纸"),
            (PRINTER_STATUS_PAPER_OUT, "缺纸"),
            (PRINTER_STATUS_PAPER_PROBLEM, "纸张问题"),
            (PRINTER_STATUS_DOOR_OPEN, "仓门打开"),
            (PRINTER_STATUS_NO_TONER, "无墨粉"),
            (PRINTER_STATUS_TONER_LOW, "墨粉不足"),
            (PRINTER_STATUS_ERROR, "错误"),
            (PRINTER_STATUS_NOT_AVAILABLE, "不可用"),
            (PRINTER_STATUS_USER_INTERVENTION, "需人工处理"),
            (PRINTER_STATUS_PAUSED, "已暂停"),
            (PRINTER_STATUS_PENDING_DELETION, "正在删除"),
            (PRINTER_STATUS_OUT_OF_MEMORY, "内存不足"),
            (PRINTER_STATUS_OUTPUT_BIN_FULL, "出纸槽已满"),
            (PRINTER_STATUS_SERVER_OFFLINE, "服务器离线"),
            (PRINTER_STATUS_SERVER_UNKNOWN, "服务器未知"),
        ];
        for (bit, text) in ERRORS {
            if status & bit != 0 {
                return (false, (*text).to_string());
            }
        }
        if attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0 {
            return (false, "脱机".to_string());
        }
        // BUSY / PRINTING / PROCESSING / INITIALIZING 等属于正常活动状态
        (true, String::new())
    }

    pub unsafe fn wide_to_string(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(slice::from_raw_parts(p, len))
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn list_printers() -> Vec<PrinterInfo> {
        unsafe {
            let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
            let mut needed = 0u32;
            let mut returned = 0u32;
            // 第一次调用取所需缓冲区大小
            EnumPrintersW(flags, std::ptr::null(), 2, std::ptr::null_mut(), 0, &mut needed, &mut returned);
            if needed == 0 {
                return Vec::new();
            }
            let mut buf = vec![0u8; needed as usize];
            let ok = EnumPrintersW(
                flags,
                std::ptr::null(),
                2,
                buf.as_mut_ptr(),
                needed,
                &mut needed,
                &mut returned,
            );
            if ok == 0 || returned == 0 {
                return Vec::new();
            }
            let infos = slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_2W, returned as usize);
            infos
                .iter()
                .map(|i| {
                    let name = wide_to_string(i.pPrinterName);
                    let (ok, state) = status_of(i.Status, i.Attributes);
                    PrinterInfo { name, ok, state }
                })
                .filter(|i| !i.name.is_empty())
                .collect()
        }
    }

    pub fn default_printer() -> Option<String> {
        unsafe {
            let mut len = 0u32;
            GetDefaultPrinterW(std::ptr::null_mut(), &mut len);
            if len == 0 {
                return None;
            }
            let mut buf = vec![0u16; len as usize];
            let ok = GetDefaultPrinterW(buf.as_mut_ptr(), &mut len);
            if ok == 0 {
                return None;
            }
            let mut end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            while end > 0 && buf[end - 1] == 0 {
                end -= 1;
            }
            Some(String::from_utf16_lossy(&buf[..end]))
        }
    }

    /// 临时切换系统默认打印机（print 动词兜底用；打印完调用方应恢复）
    pub fn set_default_printer(name: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::Graphics::Printing::SetDefaultPrinterW;
        unsafe {
            let name_w = to_wide(name);
            if SetDefaultPrinterW(name_w.as_ptr()) == 0 {
                return Err(format!("SetDefaultPrinterW 失败 (GetLastError={})", GetLastError()));
            }
            Ok(())
        }
    }

    #[derive(Clone, Debug)]
    pub struct SpoolJob {
        pub id: u32,
        pub doc: String,
        #[allow(dead_code)]
        pub printing: bool,
        pub finished: bool,
        pub errored: bool,
    }

    /// 枚举指定打印机当前队列里的任务。
    pub fn list_jobs(printer: &str) -> Vec<SpoolJob> {
        unsafe {
            let name_w = to_wide(printer);
            let mut handle: HANDLE = std::ptr::null_mut();
            if OpenPrinterW(name_w.as_ptr(), &mut handle, std::ptr::null()) == 0 {
                return Vec::new();
            }
            let mut jobs = Vec::new();
            let mut needed = 0u32;
            let mut returned = 0u32;
            EnumJobsW(
                handle,
                0,
                u32::MAX,
                1,
                std::ptr::null_mut(),
                0,
                &mut needed,
                &mut returned,
            );
            if needed > 0 {
                let mut buf = vec![0u8; needed as usize];
                let ok = EnumJobsW(
                    handle,
                    0,
                    u32::MAX,
                    1,
                    buf.as_mut_ptr(),
                    needed,
                    &mut needed,
                    &mut returned,
                );
                if ok != 0 && returned > 0 {
                    let infos = slice::from_raw_parts(buf.as_ptr() as *const JOB_INFO_1W, returned as usize);
                    for j in infos {
                        let doc = wide_to_string(j.pDocument);
                        let printing = j.Status & JOB_STATUS_PRINTING != 0;
                        let finished =
                            j.Status & (JOB_STATUS_PRINTED | JOB_STATUS_COMPLETE) != 0;
                        let errored = j.Status & JOB_STATUS_ERROR != 0;
                        jobs.push(SpoolJob {
                            id: j.JobId,
                            doc,
                            printing,
                            finished,
                            errored,
                        });
                    }
                }
            }
            ClosePrinter(handle);
            jobs
        }
    }
}

/// 非 Windows：占位实现，界面可用，打印相关返回空。
#[cfg(not(windows))]
mod imp {
    #[derive(Clone, Debug)]
    pub struct SpoolJob {
        pub id: u32,
        pub doc: String,
        #[allow(dead_code)]
        pub printing: bool,
        pub finished: bool,
        pub errored: bool,
    }

    /// 打印机信息：name 打印机名，ok 是否在线/正常，state 异常状态文本（正常为空）
    #[derive(Clone, Debug)]
    pub struct PrinterInfo {
        pub name: String,
        pub ok: bool,
        pub state: String,
    }

    pub fn list_printers() -> Vec<PrinterInfo> {
        Vec::new()
    }

    pub fn default_printer() -> Option<String> {
        None
    }

    pub fn set_default_printer(_name: &str) -> Result<(), String> {
        Err("仅支持 Windows".to_string())
    }

    pub fn list_jobs(_printer: &str) -> Vec<SpoolJob> {
        Vec::new()
    }
}

pub use imp::*;
