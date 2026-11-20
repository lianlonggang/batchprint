use std::slice;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Graphics::Printing::{
    EnumJobsW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, ClosePrinter,
    JOB_INFO_1W, JOB_STATUS_COMPLETE, JOB_STATUS_ERROR, JOB_STATUS_PRINTED,
    JOB_STATUS_PRINTING, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W,
};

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

pub fn list_printers() -> Vec<String> {
    unsafe {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let mut needed = 0u32;
        let mut returned = 0u32;
        // 第一次调用取所需缓冲区大小
        EnumPrintersW(flags, std::ptr::null(), 4, std::ptr::null_mut(), 0, &mut needed, &mut returned);
        if needed == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = EnumPrintersW(
            flags,
            std::ptr::null(),
            4,
            buf.as_mut_ptr(),
            needed,
            &mut needed,
            &mut returned,
        );
        if ok == 0 || returned == 0 {
            return Vec::new();
        }
        let infos = slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, returned as usize);
        infos
            .iter()
            .map(|i| wide_to_string(i.pPrinterName))
            .filter(|s| !s.is_empty())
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

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
