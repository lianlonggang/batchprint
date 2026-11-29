//! 打印预览：纸张查询、图片尺寸探测与格式映射，供 ui 预览弹窗使用。

use std::path::Path;

/// 纸张信息（毫米），预览弹窗用
pub struct PaperInfo {
    pub w_mm: f64,
    pub h_mm: f64,
    /// 来源说明，如「打印机默认纸张」/「A4（默认）」
    pub label: String,
}

/// A4 兜底
fn a4() -> PaperInfo {
    PaperInfo {
        w_mm: 210.0,
        h_mm: 297.0,
        label: "A4（默认）".to_string(),
    }
}

/// Windows：查询打印机默认纸张（PHYSICALWIDTH/HEIGHT + LOGPIXELS 换算 mm）。
#[cfg(windows)]
mod win {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDCW, DeleteDC, GetDeviceCaps, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALWIDTH,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 返回 (宽 mm, 高 mm)，失败返回 None。
    pub fn paper_mm(printer: &str) -> Option<(f64, f64)> {
        let printer_w = to_wide(printer);
        unsafe {
            let hdc = CreateDCW(
                to_wide("WINSPOOL").as_ptr(),
                printer_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if hdc.is_null() {
                return None;
            }
            let (w, h) = (
                GetDeviceCaps(hdc, PHYSICALWIDTH as i32),
                GetDeviceCaps(hdc, PHYSICALHEIGHT as i32),
            );
            let (dx, dy) = (GetDeviceCaps(hdc, LOGPIXELSX as i32), GetDeviceCaps(hdc, LOGPIXELSY as i32));
            DeleteDC(hdc);
            if w <= 0 || h <= 0 || dx <= 0 || dy <= 0 {
                return None;
            }
            // 设备像素 → mm（25.4mm/英寸）
            Some((
                w as f64 / dx as f64 * 25.4,
                h as f64 / dy as f64 * 25.4,
            ))
        }
    }
}

/// 查询打印机纸张；未选打印机或查询失败回退 A4。
pub fn paper_of(printer: &str) -> PaperInfo {
    if printer.is_empty() {
        return a4();
    }
    #[cfg(windows)]
    if let Some((w, h)) = win::paper_mm(printer) {
        return PaperInfo {
            w_mm: w,
            h_mm: h,
            label: format!("打印机默认纸张 {}×{}mm", w.round() as u32, h.round() as u32),
        };
    }
    a4()
}

/// EXIF 方向是否交换宽高（90°/270° 旋转及伴随翻转的组合）
fn orientation_swaps(o: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation as O;
    matches!(o, O::Rotate90 | O::Rotate270 | O::Rotate90FlipH | O::Rotate270FlipH)
}

/// 读取图片的「打印显示尺寸」：仅解析文件头（不整图解码），
/// 并应用 EXIF 方向（竖拍照片返回旋转后的宽高，与打印渲染一致）。
pub fn image_dims(path: &Path) -> Option<(u32, u32)> {
    let reader = image::ImageReader::open(path).ok()?;
    let mut decoder = reader
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    use image::ImageDecoder as _;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    Some(if orientation_swaps(orientation) { (h, w) } else { (w, h) })
}

/// 扩展名 → gpui 图片格式（预览用 gpui 自带解码，同样应用 EXIF 方向）
pub fn gpui_image_format(path: &Path) -> Option<gpui_kit::ImageFormat> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(match ext.as_str() {
        "jpg" | "jpeg" => gpui_kit::ImageFormat::Jpeg,
        "png" => gpui_kit::ImageFormat::Png,
        "gif" => gpui_kit::ImageFormat::Gif,
        "webp" => gpui_kit::ImageFormat::Webp,
        "bmp" => gpui_kit::ImageFormat::Bmp,
        "tif" | "tiff" => gpui_kit::ImageFormat::Tiff,
        _ => return None,
    })
}

/// 由路径生成 gpui 图片缓存的稳定 id
pub fn image_id(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish()
}
