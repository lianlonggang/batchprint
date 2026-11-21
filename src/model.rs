use std::path::{Path, PathBuf};

pub const SUPPORTED_EXTS: [&str; 10] = [
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "ofd", "wps",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Word,
    Excel,
    Ppt,
    Ofd,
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
            _ => FileKind::Other,
        }
    }

    /// (badge 字母, 徽章颜色)
    pub fn badge(self) -> (&'static str, egui::Color32) {
        use egui::Color32;
        match self {
            FileKind::Pdf => ("P", Color32::from_rgb(197, 33, 24)),
            FileKind::Word => ("W", Color32::from_rgb(43, 87, 154)),
            FileKind::Excel => ("X", Color32::from_rgb(33, 115, 70)),
            FileKind::Ppt => ("P", Color32::from_rgb(210, 71, 38)),
            FileKind::Ofd => ("O", Color32::from_rgb(124, 58, 237)),
            FileKind::Other => ("T", Color32::from_gray(120)),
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
        let pages = if kind == FileKind::Pdf {
            crate::pdf::page_count(&path)
        } else {
            None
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
