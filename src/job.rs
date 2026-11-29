use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::model::Status;
use crate::{imgprint, pdf, printer, shell};

#[derive(Clone, Debug)]
pub struct PrintSpec {
    pub idx: usize,
    pub path: PathBuf,
    pub doc_name: String,
    /// 保留的 0 起始页号列表（仅 PDF 生效）
    pub keep_pages: Option<Vec<u32>>,
    pub copies: u32,
    /// 图片文件：走 GDI 直打，不依赖系统文件关联
    pub is_image: bool,
}

pub enum UiMsg {
    Status {
        idx: usize,
        status: Status,
        note: String,
    },
    Progress {
        done: usize,
        total: usize,
    },
    Finished,
}

pub fn spawn(specs: Vec<PrintSpec>, printer: String, cancel: Arc<AtomicBool>, tx: Sender<UiMsg>) {
    std::thread::spawn(move || {
        shell::init_com();
        let total = specs.len();
        for (done, spec) in specs.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                tx.send(UiMsg::Status {
                    idx: spec.idx,
                    status: Status::Cancelled,
                    note: String::new(),
                })
                .ok();
                continue;
            }
            tx.send(UiMsg::Progress {
                done,
                total,
            })
            .ok();
            print_one(spec, &printer, &cancel, &tx);
        }
        tx.send(UiMsg::Progress {
            done: total,
            total,
        })
        .ok();
        tx.send(UiMsg::Finished).ok();
    });
}

fn print_one(spec: &PrintSpec, printer: &str, cancel: &Arc<AtomicBool>, tx: &Sender<UiMsg>) {
    // 图片：GDI 直打（多份合并为同一文档多页）
    if spec.is_image {
        print_image(spec, printer, cancel, tx);
        return;
    }

    let mut temp_path: Option<PathBuf> = None;

    // PDF 页面范围拆分
    let print_path: PathBuf = match spec.keep_pages.clone() {
        Some(keep) if spec.path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false) => {
            let tmp = std::env::temp_dir()
                .join(format!("batchprint-{}-{}.pdf", std::process::id(), spec.idx));
            match pdf::extract_pages(&spec.path, &keep, &tmp) {
                Ok(()) => {
                    temp_path = Some(tmp.clone());
                    tmp
                }
                Err(e) => {
                    tx.send(UiMsg::Status {
                        idx: spec.idx,
                        status: Status::Failed(format!("页面范围: {e}")),
                        note: String::new(),
                    })
                    .ok();
                    return;
                }
            }
        }
        _ => spec.path.clone(),
    };

    let mut ok = true;
    for copy in 1..=spec.copies.max(1) {
        if cancel.load(Ordering::Relaxed) {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Cancelled,
                note: String::new(),
            })
            .ok();
            ok = false;
            break;
        }
        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Printing,
            note: format!("第 {}/{} 份，提交中…", copy, spec.copies),
        })
        .ok();

        let submitted = shell::print_to(&print_path, printer);
        if let Err(e) = submitted {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Failed(format!("{e}")),
                note: format!("第 {copy} 份"),
            })
            .ok();
            ok = false;
            break;
        }

        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Submitted,
            note: format!("第 {}/{} 份已提交", copy, spec.copies),
        })
        .ok();

        // 等待该份打印完成（监控打印队列）
        let wait = wait_job(printer, &spec.doc_name, cancel);
        match wait {
            WaitResult::Done => tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Submitted,
                note: format!("第 {}/{} 份完成", copy, spec.copies),
            })
            .ok(),
            WaitResult::Timeout => tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Submitted,
                note: format!("第 {}/{} 份已提交（未捕获到队列任务，按已送达处理）", copy, spec.copies),
            })
            .ok(),
            WaitResult::Cancelled => {
                tx.send(UiMsg::Status {
                    idx: spec.idx,
                    status: Status::Cancelled,
                    note: String::new(),
                })
                .ok();
                ok = false;
                break;
            }
        };
    }
    if ok {
        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Done,
            note: String::new(),
        })
        .ok();
    }
    if let Some(t) = temp_path {
        std::fs::remove_file(&t).ok();
    }
}

enum WaitResult {
    Done,
    Timeout,
    Cancelled,
}

/// 图片直打：一次提交全部份数（同一文档多页），再按队列监控等待完成。
fn print_image(spec: &PrintSpec, printer: &str, cancel: &Arc<AtomicBool>, tx: &Sender<UiMsg>) {
    if cancel.load(Ordering::Relaxed) {
        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Cancelled,
            note: String::new(),
        })
        .ok();
        return;
    }
    let copies = spec.copies.max(1);
    tx.send(UiMsg::Status {
        idx: spec.idx,
        status: Status::Printing,
        note: format!("图片直打中，共 {copies} 份…"),
    })
    .ok();
    if let Err(e) = imgprint::print_image_to(&spec.path, printer, &spec.doc_name, copies) {
        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Failed(e),
            note: String::new(),
        })
        .ok();
        return;
    }
    tx.send(UiMsg::Status {
        idx: spec.idx,
        status: Status::Submitted,
        note: format!("共 {copies} 份已提交"),
    })
    .ok();
    match wait_job(printer, &spec.doc_name, cancel) {
        WaitResult::Done => tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Submitted,
            note: "图片打印完成".to_string(),
        })
        .ok(),
        WaitResult::Timeout => tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Submitted,
            note: "已提交（未捕获到队列任务，按已送达处理）".to_string(),
        })
        .ok(),
        WaitResult::Cancelled => {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Cancelled,
                note: String::new(),
            })
            .ok();
            return;
        }
    };
    tx.send(UiMsg::Status {
        idx: spec.idx,
        status: Status::Done,
        note: String::new(),
    })
    .ok();
}

/// 轮询打印队列，直到该文档的队列任务消失（打印完成）或超时。
fn wait_job(printer: &str, doc_name: &str, cancel: &Arc<AtomicBool>) -> WaitResult {
    let mut job_id: Option<u32> = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    while job_id.is_none() {
        if cancel.load(Ordering::Relaxed) {
            return WaitResult::Cancelled;
        }
        let job = printer::list_jobs(printer)
            .into_iter()
            .find(|j| doc_matches(&j.doc, doc_name));
        if let Some(j) = job {
            job_id = Some(j.id);
            break;
        }
        if std::time::Instant::now() > deadline {
            return WaitResult::Timeout;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    let id = job_id.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15 * 60);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return WaitResult::Cancelled;
        }
        let jobs = printer::list_jobs(printer);
        match jobs.iter().find(|j| j.id == id) {
            None => {
                // 队列任务消失：等待 1.6 秒确认不再出现，视为完成
                std::thread::sleep(std::time::Duration::from_millis(800));
                let still = printer::list_jobs(printer).iter().any(|j| j.id == id);
                if !still {
                    return WaitResult::Done;
                }
            }
            Some(j) if j.errored || j.finished => return WaitResult::Done, // 出错或已标记完成都算结束
            Some(_) => {
                if std::time::Instant::now() > deadline {
                    return WaitResult::Timeout;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn doc_matches(job_doc: &str, file_name: &str) -> bool {
    let a = job_doc.to_lowercase();
    let b = file_name.to_lowercase();
    let b_stem = b.trim_end_matches(".pdf").to_string();
    a.contains(&b_stem) || a.contains(&b)
}
