//! Office 文档（docx/xlsx/pptx）文本提取预览：零外部依赖。
//! 这些格式都是 zip 容器 + XML；只提取可读文本，不做排版渲染。

use std::path::Path;

/// 提取结果（预览用，文本已截断）
#[derive(Debug, Clone)]
pub struct OfficePreview {
    pub kind: &'static str, // "Word" / "Excel" / "PPT"
    pub text: String,
    pub truncated: bool,
    pub images: u32,    // 嵌入图片数（word/media/）
    pub slides: u32,    // PPT 幻灯片数
    pub sheets: u32,    // Excel 工作表数
}

/// 单卡片文本上限（超出截断并标注）
const MAX_CHARS: usize = 3000;

/// 支持的扩展名 → 类型标签
pub fn kind_of(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "docx" => Some("Word"),
        "xlsx" => Some("Excel"),
        "pptx" => Some("PPT"),
        _ => None,
    }
}

/// 提取文档文本；不支持的类型返回 None（调用方按原逻辑提示）。
pub fn extract(path: &Path) -> Option<OfficePreview> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match kind_of(ext) {
        Some("Word") => extract_docx(path),
        Some("Excel") => extract_xlsx(path),
        Some("PPT") => extract_pptx(path),
        _ => None,
    }
}

/// 查找 LibreOffice 的 soffice 可执行文件。
/// 优先级：exe 同目录（绿色便携部署）→ 系统标准安装路径 → PATH。
pub fn find_soffice() -> Option<std::path::PathBuf> {
    // 1. exe 同目录便携部署：解压即用，不依赖系统安装
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in [
                "LibreOffice/program/soffice.exe",
                "LibreOfficePortable/App/libreoffice/program/soffice.exe",
                "libreoffice/program/soffice.exe",
                "program/soffice.exe",
                "soffice.exe",
            ] {
                let p = dir.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    // 2. 系统安装路径
    let candidates = [
        r"C:\Program Files\LibreOffice\program\soffice.exe",
        r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
        r"C:\Program Files\LibreOffice\program\soffice.com",
        r"C:\Program Files (x86)\LibreOffice\program\soffice.com",
    ];
    for c in candidates {
        let p = std::path::PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    // 3. PATH
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join("soffice.exe");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 等待子进程完成，超过 secs 秒则终止并报超时。
fn wait_with_timeout(child: &mut std::process::Child, secs: u64) -> Result<std::process::ExitStatus, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        if let Some(st) = child
            .try_wait()
            .map_err(|e| format!("等待转换进程失败: {e}"))?
        {
            return Ok(st);
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return Err("LibreOffice 转换超时".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// 用 LibreOffice headless 把文档转换为 PDF，返回输出 PDF 路径。
/// 使用独立 user profile（-env:UserInstallation），避免与正在运行的 LibreOffice 实例冲突。
pub fn convert_to_pdf(src: &Path, out_dir: &Path) -> Result<std::path::PathBuf, String> {
    let soffice = find_soffice()
        .ok_or_else(|| "未找到 LibreOffice（soffice.exe）。安装 LibreOffice 后 Office 文档即可直接打印，无需 WPS".to_string())?;
    std::fs::create_dir_all(out_dir).map_err(|e| format!("创建转换目录失败: {e}"))?;
    let profile = out_dir.join("lo_profile");
    std::fs::create_dir_all(&profile).map_err(|e| format!("创建 LibreOffice 配置目录失败: {e}"))?;

    let outdir_str = out_dir.to_string_lossy().replace('\\', "/");
    let profile_arg = format!("-env:UserInstallation=file:///{outdir_str}/lo_profile");
    let outdir_arg = out_dir.to_string_lossy();
    let outdir_arg: &str = outdir_arg.as_ref();

    let mut child = std::process::Command::new(&soffice)
        .arg("--headless")
        .arg("--norestore")
        .arg("--nolockcheck")
        .arg(profile_arg)
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(outdir_arg)
        .arg(src)
        .spawn()
        .map_err(|e| format!("启动 LibreOffice 失败: {e}"))?;

    let status = wait_with_timeout(&mut child, 120)?;
    if !status.success() {
        return Err(format!("LibreOffice 转换失败 (exit code {status})"));
    }
    let out_name = src
        .file_stem()
        .ok_or_else(|| "文件名无效".to_string())?
        .to_string_lossy();
    let out = out_dir.join(format!("{out_name}.pdf"));
    if !out.is_file() {
        return Err("LibreOffice 未生成 PDF 输出".into());
    }
    Ok(out)
}

/// 预览 Office 文档：LibreOffice 转 PDF 后渲染首页 PNG（返回 总页数, 宽, 高, PNG 字节）。
/// 必须在工作线程调用。转换产物在临时目录，用完自动清理。
pub fn preview_office_png(
    src: &Path,
    max_w: u32,
) -> Result<(u32, u32, u32, Vec<u8>), String> {
    let tmp = std::env::temp_dir().join(format!("batchprint-lo-{}", std::process::id()));
    let pdf = convert_to_pdf(src, &tmp)?;
    let r = crate::pdfprint::render_page_png(&pdf, 0, max_w);
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

fn read_zip_entries(path: &Path) -> Option<Vec<(String, Vec<u8>)>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).ok()?;
        let name = entry.name().to_string();
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).ok()?;
        out.push((name, buf));
    }
    Some(out)
}

/// 提取 XML 中所有 <tag ...>...</tag> 的文本并拼接（处理 w:t / a:t / t / v）。
fn xml_text(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start..];
        let Some(gt) = after.find('>') else { break };
        let content = &after[gt + 1..];
        let Some(end) = content.find(&close) else { break };
        out.push_str(&content[..end]);
        rest = &content[end..];
    }
    unescape(&out)
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn truncated(mut text: String) -> (String, bool) {
    let truncated = text.chars().count() > MAX_CHARS;
    if truncated {
        text = text.chars().take(MAX_CHARS).collect();
        text.push_str("\n…（内容过长已截断）");
    }
    (text, truncated)
}

/// Word（.docx）：word/document.xml 的 w:p 段落 → w:t 文本；统计 word/media/ 图片。
fn extract_docx(path: &Path) -> Option<OfficePreview> {
    let entries = read_zip_entries(path)?;
    let (_, doc) = entries
        .iter()
        .find(|(n, _)| n == "word/document.xml")?;
    let xml = String::from_utf8_lossy(doc).into_owned();

    let mut paragraphs = Vec::new();
    for part in xml.split("<w:p").skip(1) {
        let para = part.split("</w:p>").next().unwrap_or("");
        let t = xml_text(para, "w:t");
        if !t.trim().is_empty() {
            paragraphs.push(t.trim().to_string());
        }
        if paragraphs.len() >= 200 {
            break;
        }
    }
    let images = entries
        .iter()
        .filter(|(n, _)| n.starts_with("word/media/"))
        .count() as u32;

    let (text, truncated) = truncated(paragraphs.join("\n"));
    Some(OfficePreview {
        kind: "Word",
        text,
        truncated,
        images,
        slides: 0,
        sheets: 0,
    })
}

/// Excel（.xlsx）：sharedStrings 词典 + 前几个工作表的 v 值。
fn extract_xlsx(path: &Path) -> Option<OfficePreview> {
    let entries = read_zip_entries(path)?;
    // 共享字符串表
    let shared: Vec<String> = entries
        .iter()
        .find(|(n, _)| n == "xl/sharedStrings.xml")
        .map(|(_, b)| {
            let xml = String::from_utf8_lossy(b).into_owned();
            xml.split("<si>")
                .skip(1)
                .map(|si| {
                    let item = si.split("</si>").next().unwrap_or("");
                    xml_text(item, "t")
                })
                .collect()
        })
        .unwrap_or_default();

    let sheets = entries
        .iter()
        .filter(|(n, _)| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .count() as u32;

    let mut cells: Vec<String> = Vec::new();
    for (_, data) in entries
        .iter()
        .filter(|(n, _)| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .take(3)
    {
        let xml = String::from_utf8_lossy(data).into_owned();
        for c in xml.split("<c ").skip(1) {
            let attrs = c.split('>').next().unwrap_or("");
            let v = xml_text(c, "v");
            let value = if attrs.contains("t=\"s\"") {
                v.trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i))
                    .cloned()
                    .unwrap_or_default()
            } else {
                v
            };
            if !value.trim().is_empty() {
                cells.push(value.trim().to_string());
            }
            if cells.len() >= 200 {
                break;
            }
        }
        if cells.len() >= 200 {
            break;
        }
    }

    let (text, truncated) = truncated(cells.join("  |  "));
    Some(OfficePreview {
        kind: "Excel",
        text,
        truncated,
        images: 0,
        slides: 0,
        sheets,
    })
}

/// PPT（.pptx）：前几张幻灯片的 a:t 文本。
fn extract_pptx(path: &Path) -> Option<OfficePreview> {
    let entries = read_zip_entries(path)?;
    let slides = entries
        .iter()
        .filter(|(n, _)| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .count() as u32;

    let mut lines: Vec<String> = Vec::new();
    for (name, data) in entries
        .iter()
        .filter(|(n, _)| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .take(10)
    {
        let xml = String::from_utf8_lossy(data).into_owned();
        let t = xml_text(&xml, "a:t");
        if !t.trim().is_empty() {
            let no = name
                .trim_start_matches("ppt/slides/slide")
                .trim_end_matches(".xml")
                .trim_start_matches('0')
                .to_string();
            lines.push(format!("[第 {no} 张] {}", t.trim()));
        }
    }

    let (text, truncated) = truncated(lines.join("\n"));
    Some(OfficePreview {
        kind: "PPT",
        text,
        truncated,
        images: 0,
        slides,
        sheets: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn build_docx(path: &Path, paragraphs: &[&str]) {
        let doc = format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
            paragraphs
                .iter()
                .map(|p| format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", p))
                .collect::<String>()
        );
        let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
        let types = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::default();
        z.start_file("[Content_Types].xml", opts).unwrap();
        z.write_all(types.as_bytes()).unwrap();
        z.start_file("_rels/.rels", opts).unwrap();
        z.write_all(rels.as_bytes()).unwrap();
        z.start_file("word/document.xml", opts).unwrap();
        z.write_all(doc.as_bytes()).unwrap();
        z.finish().unwrap();
    }

    #[test]
    fn extracts_docx_text() {
        let p = std::env::temp_dir().join("batchprint-office-test.docx");
        build_docx(&p, &["第一段中文", "Second & English 123", "第三段"]);
        let r = extract(&p).expect("should extract");
        assert_eq!(r.kind, "Word");
        assert!(r.text.contains("第一段中文"), "got: {}", r.text);
        assert!(r.text.contains("Second & English 123"), "got: {}", r.text);
        assert!(r.text.contains("第三段"), "got: {}", r.text);
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn rejects_unknown_ext() {
        let p = std::path::Path::new("foo.odt");
        assert!(extract(p).is_none());
    }
}
