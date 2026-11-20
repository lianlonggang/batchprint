use std::path::Path;

/// 解析页面范围字符串，如 "1-3,5,8-10"。空串或 "all" 表示全部页。
/// 返回需要保留的 0 起始页号列表（升序、去重）。
pub fn parse_ranges(text: &str, total_pages: u32) -> Option<Vec<u32>> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("all") {
        return None;
    }
    let mut keep = Vec::new();
    for part in text.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        if let Some((a, b)) = part.split_once('-') {
            let a: u32 = a.trim().parse().ok()?;
            let b: u32 = b.trim().parse().ok()?;
            if a == 0 || b < a || b > total_pages {
                return None;
            }
            keep.extend(a - 1..b);
        } else {
            let n: u32 = part.parse().ok()?;
            if n == 0 || n > total_pages {
                return None;
            }
            keep.push(n - 1);
        }
    }
    keep.sort_unstable();
    keep.dedup();
    if keep.is_empty() {
        None
    } else {
        Some(keep)
    }
}

pub fn page_count(path: &Path) -> Option<u32> {
    let doc = lopdf::Document::load(path).ok()?;
    Some(doc.get_pages().len() as u32)
}

/// 把 keep0 中列出的页(0 起始)提取到 out_path。
pub fn extract_pages(src: &Path, keep0: &[u32], out_path: &Path) -> Result<(), String> {
    let mut doc = lopdf::Document::load(src).map_err(|e| format!("读取 PDF 失败: {e}"))?;
    let total = doc.get_pages().len() as u32;
    let delete: Vec<u32> = (0..total)
        .filter(|i| !keep0.contains(i))
        .collect();
    if !delete.is_empty() {
        // lopdf::delete_pages 参数是"要删除的页号列表"
        doc.delete_pages(&delete);
    }
    doc.save(out_path)
        .map_err(|e| format!("写出临时 PDF 失败: {e}"))?;
    Ok(())
}
