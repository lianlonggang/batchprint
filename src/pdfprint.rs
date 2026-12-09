//! PDF 内置打印：WinRT Windows.Data.Pdf 渲染页面为位图，再用 GDI 直打。
//! 完全不依赖 WPS / Office / 任何关联程序（Windows 10+ 自带渲染引擎）。

use std::path::Path;

/// Windows：WinRT PDF 渲染 + GDI 直打。
#[cfg(windows)]
mod imp {
    use super::*;
    use crate::imgprint::{print_doc, PageBitmap};
    use windows::core::HSTRING;
    use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
    use windows::Storage::StorageFile;
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};

    /// 打印目标渲染 DPI（300 约为印刷级）
    const PRINT_DPI: f32 = 300.0;

    fn err_text(e: windows::core::Error, ctx: &str) -> String {
        format!("{ctx}: {}", e.message())
    }

    /// 打开 PDF 文档，返回 (文档, 总页数)。必须在工作线程调用。
    fn open_document(path: &Path) -> Result<(PdfDocument, u32), String> {
        let hpath = HSTRING::from(path.to_string_lossy().as_ref());
        let file = StorageFile::GetFileFromPathAsync(&hpath)
            .map_err(|e| err_text(e, "打开 PDF 文件失败"))?
            .get()
            .map_err(|e| err_text(e, "打开 PDF 文件失败"))?;
        let doc = PdfDocument::LoadFromFileAsync(&file)
            .map_err(|e| err_text(e, "加载 PDF 失败"))?
            .get()
            .map_err(|e| err_text(e, "加载 PDF 失败"))?;
        let total = doc
            .PageCount()
            .map_err(|e| err_text(e, "读取 PDF 页数失败"))?;
        Ok((doc, total))
    }

    /// 渲染 PDF 中第 page_index 页（0 起始）为 RGBA 位图，目标 DPI 可指定。
    fn render_page_at(doc: &PdfDocument, page_index: u32, dpi: f32) -> Result<PageBitmap, String> {
        let page: PdfPage = doc
            .GetPage(page_index)
            .map_err(|e| err_text(e, "打开 PDF 页面失败"))?;
        let size = page
            .Size()
            .map_err(|e| err_text(e, "读取 PDF 页面尺寸失败"))?;
        let w_dip = size.Width.max(1.0);
        let h_dip = size.Height.max(1.0);
        let scale = dpi / 96.0; // PDF 页面单位是 DIP（96dpi）
        let w_px = (w_dip * scale).round() as u32;
        let h_px = (h_dip * scale).round() as u32;

        let opts = PdfPageRenderOptions::new()
            .map_err(|e| err_text(e, "创建渲染选项失败"))?;
        opts.SetDestinationWidth(w_px)
            .map_err(|e| err_text(e, "设置渲染宽度失败"))?;
        opts.SetDestinationHeight(h_px)
            .map_err(|e| err_text(e, "设置渲染高度失败"))?;

        // 渲染为 PNG 位图流，读回字节后用 image crate 解码（与图片直打同一数据通路）
        let stream = InMemoryRandomAccessStream::new()
            .map_err(|e| err_text(e, "创建输出流失败"))?;
        page.RenderToStreamAsync(&stream)
            .map_err(|e| err_text(e, "启动 PDF 页面渲染失败"))?
            .get()
            .map_err(|e| err_text(e, "渲染 PDF 页面失败"))?;
        stream.Seek(0).map_err(|e| err_text(e, "重置输出流失败"))?;

        let reader = DataReader::CreateDataReader(&stream)
            .map_err(|e| err_text(e, "创建读取器失败"))?;
        let n = reader
            .LoadAsync(u32::MAX)
            .map_err(|e| err_text(e, "读取渲染结果失败"))?
            .get()
            .map_err(|e| err_text(e, "读取渲染结果失败"))?;
        let mut bytes = vec![0u8; n as usize];
        reader
            .ReadBytes(&mut bytes)
            .map_err(|e| err_text(e, "读取渲染结果失败"))?;

        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("解码 PDF 渲染结果失败: {e}"))?
            .to_rgba8();
        let (w, h) = (img.width(), img.height());
        if w == 0 || h == 0 {
            return Err("PDF 渲染结果尺寸无效".into());
        }
        Ok(PageBitmap {
            rgba: img.into_raw(),
            w,
            h,
        })
    }

    /// 打印 PDF 到指定打印机（内置渲染，无需 WPS/Office）。
    /// keep_pages: Some=仅打印这些 0 起始页（页面范围），None=全部页。
    /// copies 份整份重复。必须在工作线程调用。
    pub fn print_pdf_to(
        path: &Path,
        printer: &str,
        doc_name: &str,
        keep_pages: Option<Vec<u32>>,
        copies: u32,
    ) -> Result<(), String> {
        let (doc, total) = open_document(path)?;
        if total == 0 {
            return Err("PDF 没有可打印的页面".into());
        }
        let keep: Vec<u32> = match keep_pages {
            Some(k) if !k.is_empty() => k,
            _ => (0..total).collect(),
        };

        let page_count = keep.len() as u32;
        let mut render = move |page: u32| -> Result<PageBitmap, String> {
            let real = keep[page as usize];
            render_page_at(&doc, real, PRINT_DPI)
        };
        print_doc(printer, doc_name, copies, page_count, &mut render)
    }

    /// 渲染 PDF 第 page_index 页（0 起始）为 PNG 字节（预览用）。
    /// 宽度上限 max_w 像素，按页面比例缩小；返回 (总页数, 宽, 高, PNG 字节)。
    /// 必须在工作线程调用。
    pub fn render_page_png(
        path: &Path,
        page_index: u32,
        max_w: u32,
    ) -> Result<(u32, u32, u32, Vec<u8>), String> {
        let (doc, total) = open_document(path)?;
        if total == 0 {
            return Err("PDF 没有可预览的页面".into());
        }
        let idx = page_index.min(total - 1);
        // 按目标宽度反推渲染 DPI（预览不需要印刷级分辨率，省内存）
        let page = doc
            .GetPage(idx)
            .map_err(|e| err_text(e, "打开 PDF 页面失败"))?;
        let w_dip = page
            .Size()
            .map_err(|e| err_text(e, "读取页面尺寸失败"))?
            .Width
            .max(1.0);
        let dpi = ((max_w as f32) / w_dip * 96.0).clamp(48.0, PRINT_DPI);
        let bmp = render_page_at(&doc, idx, dpi)?;

        let img = image::RgbaImage::from_raw(bmp.w, bmp.h, bmp.rgba)
            .ok_or_else(|| "PDF 渲染结果尺寸无效".to_string())?;
        // 超宽则等比缩小（按页面自身比例）
        let img: image::DynamicImage = if img.width() > max_w {
            image::DynamicImage::ImageRgba8(img)
                .resize(max_w, u32::MAX, image::imageops::FilterType::Lanczos3)
        } else {
            image::DynamicImage::ImageRgba8(img)
        };
        let (w, h) = (img.width(), img.height());
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|e| format!("编码预览图失败: {e}"))?;
        Ok((total, w, h, out))
    }
}

/// 非 Windows：占位实现，返回明确错误。
#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn print_pdf_to(
        _path: &Path,
        _printer: &str,
        _doc_name: &str,
        _keep_pages: Option<Vec<u32>>,
        _copies: u32,
    ) -> Result<(), String> {
        Err("仅支持 Windows：PDF 内置打印依赖 WinRT".to_string())
    }

    pub fn render_page_png(
        _path: &Path,
        _page_index: u32,
        _max_w: u32,
    ) -> Result<(u32, u32, u32, Vec<u8>), String> {
        Err("仅支持 Windows：PDF 预览渲染依赖 WinRT".to_string())
    }
}

pub use imp::*;
