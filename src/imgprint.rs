/// 图片直打：GDI StretchDIBits 输出到指定打印机。
/// 新版 Windows「照片」应用不注册 printto 关联，ShellExecute 打印不可靠，
/// 故图片不走文件关联，直接用 GDI 渲染到打印机 DC。

/// 支持直打的图片扩展名
pub const IMAGE_EXTS: [&str; 8] = ["jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff"];

pub fn is_image(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// 一页待打印的 RGBA8 位图（顶行在前）
#[derive(Clone)]
pub struct PageBitmap {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Windows：GDI 直打实现。
#[cfg(windows)]
mod imp {
    use std::path::Path;

    use image::ImageDecoder;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDCW, DeleteDC, GetDeviceCaps, SetBrushOrgEx, SetStretchBltMode, StretchDIBits,
        BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GDI_ERROR, HALFTONE, HORZRES, SRCCOPY,
        VERTRES,
    };
    use windows_sys::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};

    use super::{PageBitmap, IMAGE_EXTS};

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 解码图片为 RGBA8（应用 EXIF 方向，手机竖拍照片不会横着打）。
    fn decode_rgba(path: &Path) -> Result<(Vec<u8>, u32, u32), String> {
        if !super::is_image(path) {
            return Err(format!(
                "不支持的图片类型（支持 {}）",
                IMAGE_EXTS.join("/")
            ));
        }
        let reader = image::ImageReader::open(path).map_err(|e| format!("打开图片失败: {e}"))?;
        let mut decoder = reader
            .with_guessed_format()
            .map_err(|e| format!("识别图片格式失败: {e}"))?
            .into_decoder()
            .map_err(|e| format!("图片格式不支持: {e}"))?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(decoder)
            .map_err(|e| format!("图片解码失败: {e}"))?;
        img.apply_orientation(orientation);
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        if w == 0 || h == 0 {
            return Err("图片尺寸无效".into());
        }
        Ok((rgba.into_raw(), w, h))
    }

    /// 打印图片到指定打印机：整图等比缩放居中，多份=同一文档多页。
    /// 必须在工作线程调用。
    pub fn print_image_to(
        path: &Path,
        printer: &str,
        doc_name: &str,
        copies: u32,
    ) -> Result<(), String> {
        let path = path.to_path_buf();
        let mut cache: Option<PageBitmap> = None;
        let mut render = move |_page: u32| -> Result<PageBitmap, String> {
            match cache {
                Some(ref b) => Ok(b.clone()),
                None => {
                    let (rgba, w, h) = decode_rgba(&path)?;
                    let b = PageBitmap { rgba, w, h };
                    cache = Some(b.clone());
                    Ok(b)
                }
            }
        };
        print_doc(printer, doc_name, copies, 1, &mut render)
    }

    /// 通用 GDI 文档打印：render_page 提供第 i 页的 RGBA 位图（0 起始），
    /// 整份重复 copies 次（每份从第 0 页开始）。逐页渲染、打印后即释放，内存峰值仅一页。
    /// 必须在工作线程调用。
    pub fn print_doc(
        printer: &str,
        doc_name: &str,
        copies: u32,
        page_count: u32,
        render_page: &mut dyn FnMut(u32) -> Result<PageBitmap, String>,
    ) -> Result<(), String> {
        if page_count == 0 {
            return Err("没有可打印的页面".into());
        }
        let printer_w = to_wide(printer);
        unsafe {
            let hdc = CreateDCW(
                to_wide("WINSPOOL").as_ptr(),
                printer_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if hdc.is_null() {
                return Err(format!("无法连接打印机「{printer}」"));
            }
            let result = print_with_dc(hdc, doc_name, copies, page_count, render_page);
            DeleteDC(hdc);
            result
        }
    }

    unsafe fn print_with_dc(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        doc_name: &str,
        copies: u32,
        page_count: u32,
        render_page: &mut dyn FnMut(u32) -> Result<PageBitmap, String>,
    ) -> Result<(), String> {
        // 可打印区域（设备像素，已扣除硬件边距）
        let page_w = GetDeviceCaps(hdc, HORZRES as i32);
        let page_h = GetDeviceCaps(hdc, VERTRES as i32);
        if page_w <= 0 || page_h <= 0 {
            return Err("打印机可打印区域无效".into());
        }
        let doc_w = to_wide(doc_name);
        let mut di: DOCINFOW = std::mem::zeroed();
        di.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        di.lpszDocName = doc_w.as_ptr();

        if StartDocW(hdc, &di) <= 0 {
            return Err("启动打印文档失败".into());
        }
        let copies = copies.max(1);
        for _ in 0..copies {
            for page in 0..page_count {
                let bmp = match render_page(page) {
                    Ok(b) => b,
                    Err(e) => {
                        EndDoc(hdc);
                        return Err(e);
                    }
                };
                if bmp.w == 0 || bmp.h == 0 {
                    EndDoc(hdc);
                    return Err("页面渲染结果尺寸无效".into());
                }
                let (w, h) = (bmp.w as i32, bmp.h as i32);
                // 等比缩放至整页并居中
                let scale = (page_w as f64 / w as f64).min(page_h as f64 / h as f64);
                let dw = ((w as f64 * scale).round() as i32).clamp(1, page_w);
                let dh = ((h as f64 * scale).round() as i32).clamp(1, page_h);
                let x = (page_w - dw) / 2;
                let y = (page_h - dh) / 2;

                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // 负值 = 顶行在前的 DIB（image crate 行序）
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0, // BI_RGB
                    biSizeImage: (w as u32) * (h as u32) * 4,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                };

                if StartPage(hdc) <= 0 {
                    EndDoc(hdc);
                    return Err("开始打印页失败".into());
                }
                // HALFTONE 抖动对照片质量更好；按文档要求需随后重置画刷原点
                SetStretchBltMode(hdc, HALFTONE);
                SetBrushOrgEx(hdc, 0, 0, std::ptr::null_mut());
                let drawn = StretchDIBits(
                    hdc,
                    x,
                    y,
                    dw,
                    dh,
                    0,
                    0,
                    w,
                    h,
                    bmp.rgba.as_ptr() as *const std::ffi::c_void,
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                if drawn == GDI_ERROR || drawn <= 0 {
                    EndPage(hdc);
                    EndDoc(hdc);
                    return Err("向打印机输出图像失败".into());
                }
                if EndPage(hdc) <= 0 {
                    EndDoc(hdc);
                    return Err("结束打印页失败".into());
                }
            }
        }
        if EndDoc(hdc) <= 0 {
            return Err("结束打印文档失败".into());
        }
        Ok(())
    }
}

/// 非 Windows：占位实现，返回明确错误。
#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn print_image_to(
        _path: &Path,
        _printer: &str,
        _doc_name: &str,
        _copies: u32,
    ) -> Result<(), String> {
        Err("仅支持 Windows：图片直打依赖 GDI".to_string())
    }
}

pub use imp::*;
