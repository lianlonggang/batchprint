use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 历史记录最多保留条数（超出后丢弃最旧的）
pub const MAX_ENTRIES: usize = 500;

/// 一条打印历史记录
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// 打印时间（本地时间）
    pub time: String,
    pub path: PathBuf,
    pub name: String,
    /// 文件类型标签：PDF / Word / Excel / PPT / OFD / 其他
    pub kind: String,
    /// PDF 页数（未知为 0）
    pub pages: u32,
    /// 页面范围描述，如 "1-3,5"；"全部" 表示整份打印
    pub page_range: String,
    pub copies: u32,
    pub printer: String,
    /// pending / done / failed / cancelled
    pub state: String,
    /// 失败原因等备注
    pub note: String,
}

fn data_file() -> PathBuf {
    if let Ok(app) = std::env::var("APPDATA") {
        return PathBuf::from(app).join("batchprint").join("history.json");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".batchprint").join("history.json");
    }
    PathBuf::from("batchprint-history.json")
}

/// 从磁盘加载历史；文件缺失或损坏时返回空列表。
pub fn load() -> Vec<HistoryEntry> {
    let path = data_file();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 保存历史（尽力而为，失败不打断界面）。超出 MAX_ENTRIES 丢弃最旧的。
pub fn save(entries: &[HistoryEntry]) {
    let entries: &[HistoryEntry] = if entries.len() > MAX_ENTRIES {
        &entries[entries.len() - MAX_ENTRIES..]
    } else {
        entries
    };
    let path = data_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(entries) {
        let _ = std::fs::write(&path, text);
    }
}
