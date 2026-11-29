use std::path::{Path, PathBuf};

pub const SUPPORTED_EXTS: [&str; 18] = [
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "ofd", "wps", "jpg", "jpeg", "png",
    "bmp", "gif", "webp", "tif", "tiff",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Word,
    Excel,
    Ppt,
    Ofd,
    Image,
    Other,
}

impl FileKind {
    pub fn from_path(path: &Path) -> Self {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "pdf" => FileKind::Pdf,
            "doc" | "docx" | "wps" => FileKind::Word,
            "xls" | "xlsx" => FileKind::Excel,
            "ppt" | "pptx" => FileKind::Ppt,
            "ofd" => FileKind::Ofd,
            "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" | "tif" | "tiff" => FileKind::Image,
            _ => FileKind::Other,
        }
    }

    /// 徽章字母（gpui 版颜色由 ui 层按 kind 决定）
    pub fn badge(self) -> &'static str {
        match self {
            FileKind::Pdf => "P",
            FileKind::Word => "W",
            FileKind::Excel => "X",
            FileKind::Ppt => "P",
            FileKind::Ofd => "O",
            FileKind::Image => "I",
            FileKind::Other => "T",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Submitted,
    Printing,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct PrintFile {
    pub checked: bool,
    pub path: PathBuf,
    pub name: String,
    pub kind: FileKind,
    pub pages: Option<u32>,
    pub range_text: String,
    /// 页面范围编辑模式：false=下拉预设，true=手动输入
    pub range_custom: bool,
    pub copies: u32,
    pub status: Status,
    pub note: String,
}

impl PrintFile {
    pub fn new(path: PathBuf) -> Self {
        let kind = FileKind::from_path(&path);
        let pages = match kind {
            FileKind::Pdf => crate::pdf::page_count(&path),
            // 图片固定单页，供总页数/耗纸统计
            FileKind::Image => Some(1),
            _ => None,
        };
        Self {
            checked: true,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path,
            kind,
            pages,
            range_text: String::new(),
            range_custom: false,
            copies: 1,
            status: Status::Pending,
            note: String::new(),
        }
    }

    pub fn is_supported(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| SUPPORTED_EXTS.contains(&e.to_ascii_lowercase().as_str()))
            .unwrap_or(false)
    }
}
