use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::model::Status;
use crate::{imgprint, pdfprint, printer, shell};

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
    /// PDF 文件：走内置 WinRT 渲染直打，不依赖 WPS/Office
    pub is_pdf: bool,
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
    // PDF：内置 WinRT 渲染直打，不依赖 WPS/Office 关联程序
    if spec.is_pdf {
        print_pdf(spec, printer, cancel, tx);
        return;
    }
    // Office 等文档：有 LibreOffice 则转换 PDF 后内置直打（彻底不碰 WPS）；
    // 没有则回退系统关联程序（printto）
    if crate::office::find_soffice().is_some() {
        print_office_via_lo(spec, printer, cancel, tx);
        return;
    }
    // 其余类型（Word/Excel/PPT/OFD/TXT 等）：依赖系统关联程序 printto
    print_associated(spec, printer, cancel, tx);
}

/// Office 等文档：LibreOffice headless 转 PDF → 内置 WinRT 渲染直打（无需 WPS）。
/// 转换产物在临时目录，结束后清理。
fn print_office_via_lo(spec: &PrintSpec, printer: &str, cancel: &Arc<AtomicBool>, tx: &Sender<UiMsg>) {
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
        note: "LibreOffice 转换中…".to_string(),
    })
    .ok();
    let tmp = std::env::temp_dir().join(format!("batchprint-lo-{}", std::process::id()));
    let result = crate::office::convert_to_pdf(&spec.path, &tmp);
    let mut ok = true;
    match result {
        Ok(pdf) => {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Printing,
                note: format!("转换完成，内置渲染直打中，共 {copies} 份…"),
            })
            .ok();
            match pdfprint::print_pdf_to(&pdf, printer, &spec.doc_name, None, copies) {
                Ok(()) => {
                    tx.send(UiMsg::Status {
                        idx: spec.idx,
                        status: Status::Submitted,
                        note: format!("共 {copies} 份已提交"),
                    })
                    .ok();
                    match wait_job(printer, &spec.doc_name, cancel, 25) {
                        WaitResult::Done => {
                            let _ = tx.send(UiMsg::Status {
                                idx: spec.idx,
                                status: Status::Submitted,
                                note: "打印完成".to_string(),
                            });
                        }
                        WaitResult::Timeout => {
                            let _ = tx.send(UiMsg::Status {
                                idx: spec.idx,
                                status: Status::Submitted,
                                note: "已提交（未捕获到队列任务，按已送达处理）".to_string(),
                            });
                        }
                        WaitResult::Cancelled => {
                            let _ = tx.send(UiMsg::Status {
                                idx: spec.idx,
                                status: Status::Cancelled,
                                note: String::new(),
                            });
                            ok = false;
                        }
                    };
                }
                Err(e) => {
                    tx.send(UiMsg::Status {
                        idx: spec.idx,
                        status: Status::Failed(e),
                        note: String::new(),
                    })
                    .ok();
                    ok = false;
                }
            }
        }
        Err(e) => {
            tx.send(UiMsg::Status {
                idx: spec.idx,
                status: Status::Failed(e),
                note: String::new(),
            })
            .ok();
            ok = false;
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if ok {
        tx.send(UiMsg::Status {
            idx: spec.idx,
            status: Status::Done,
            note: String::new(),
        })
        .ok();
    }
}

/// 非图片非 PDF 文档：系统关联程序（WPS/Office 等）printto 提交。
fn print_associated(spec: &PrintSpec, printer: &str, cancel: &Arc<AtomicBool>, tx: &Sender<UiMsg>) {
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
        match shell::print_to(&spec.path, printer) {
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
                        match shell::print_verb(&spec.path) {
                            Ok(()) => used_fallback = true,
                            Err(h2) => {
                                err_text = Some(if shell::is_no_assoc(h2) {
                                    "该文件类型未注册任何打印动作（printto/print）。\
                                     Office/OFD 等文档需要系统已安装 WPS 或 Microsoft Office；\
                                     PDF 与图片已内置直打，无需任何关联程序"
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
}

/// PDF 内置渲染直打：一次提交全部份数（多页文档），再按队列监控等待完成。
fn print_pdf(spec: &PrintSpec, printer: &str, cancel: &Arc<AtomicBool>, tx: &Sender<UiMsg>) {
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
    let range_note = spec
        .keep_pages
        .as_ref()
        .map(|k| format!("，打印 {} 页", k.len()))
        .unwrap_or_default();
    tx.send(UiMsg::Status {
        idx: spec.idx,
        status: Status::Printing,
        note: format!("内置渲染直打中，共 {copies} 份{range_note}…"),
    })
    .ok();
    if let Err(e) = pdfprint::print_pdf_to(
        &spec.path,
        printer,
        &spec.doc_name,
        spec.keep_pages.clone(),
        copies,
    ) {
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
            note: "PDF 打印完成".to_string(),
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
