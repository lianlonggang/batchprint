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
    // printto 未注册时的兜底状态：临时切换系统默认打印机 + print 动作
    let mut default_switched = false;
    let mut prev_default: Option<String> = None;
    // 退出前恢复默认打印机
    macro_rules! restore_default {
        () => {
            if default_switched {
                if let Some(prev) = &prev_default {
                    let _ = printer::set_default_printer(prev);
                }
            }
        };
    }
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

        // 先试 printto（直接指定打印机）；未注册打印动作时兜底：
        // 临时把所选打印机设为系统默认 → print 动词 → 打完恢复默认
        let mut err_text: Option<String> = None;
        let mut used_fallback = false;
        let mut find_secs = 25u64;
        match shell::print_to(&print_path, printer) {
            Ok(()) => {}
            Err(h) if shell::is_no_assoc(h) => {
                tx.send(UiMsg::Status {
                    idx: spec.idx,
                    status: Status::Printing,
                    note: "未注册 printto 动作，临时切换默认打印机改用 print 动作…".to_string(),
                })
                .ok();
                prev_default = printer::default_printer();
                match printer::set_default_printer(printer) {
                    Ok(()) => {
                        default_switched = true;
                        // 关联程序冷启动较慢，放宽队列捕获超时
                        find_secs = 60;
                        match shell::print_verb(&print_path) {
                            Ok(()) => used_fallback = true,
                            Err(h2) => {
                                err_text = Some(if shell::is_no_assoc(h2) {
                                    "该文件类型未注册任何打印动作（printto/print）。\
                                     请安装 WPS 或 Microsoft Office，或将此类型的默认打开方式设置为 Word/WPS 后重试"
                                        .to_string()
                                } else {
                                    shell::exec_err_text(h2)
                                });
                            }
                        }
                    }
                    Err(e) => err_text = Some(format!("切换默认打印机失败: {e}")),
                }
            }
            Err(h) => err_text = Some(shell::exec_err_text(h)),
        }
        if let Some(e) = err_text {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Failed(e),
                note: format!("第 {copy} 份"),
            })
            .ok();
            restore_default!();
            ok = false;
            break;
        }
        let _ = used_fallback;

        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Submitted,
            note: format!("第 {}/{} 份已提交", copy, spec.copies),
        })
        .ok();

        // 等待该份打印完成（监控打印队列）
        let wait = wait_job(printer, &spec.doc_name, cancel, find_secs);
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
    restore_default!();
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
    match wait_job(printer, &spec.doc_name, cancel, 25) {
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
/// find_secs = 等待队列任务「首次出现」的超时（兜底路径下关联程序冷启动慢，需要放宽）。
fn wait_job(printer: &str, doc_name: &str, cancel: &Arc<AtomicBool>, find_secs: u64) -> WaitResult {
    let mut job_id: Option<u32> = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(find_secs);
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
