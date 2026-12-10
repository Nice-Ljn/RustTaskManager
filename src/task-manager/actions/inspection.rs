use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;

use windows_sys::Win32::System::Diagnostics::Debug::{
    CloseThreadWaitChainSession, GetThreadWaitChain, OpenThreadWaitChainSession,
    WAITCHAIN_NODE_INFO, WCT_MAX_NODE_COUNT, WCT_OUT_OF_PROC_FLAG, WctThreadType,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

use crate::model::ProcessId;
use crate::win::owned;

use super::live_process;

mod dialog;
pub use dialog::{Choice, show};

#[derive(Clone, Debug)]
struct Row {
    label: String,
    target: Option<ProcessId>,
}

type Identities = HashMap<u32, (ProcessId, Arc<str>)>;

pub struct Report {
    source: ProcessId,
    rows: Vec<Row>,
    status: String,
}

impl Report {
    fn add_chain(
        &mut self,
        tid: u32,
        nodes: &[WAITCHAIN_NODE_INFO],
        cycle: bool,
        identities: &Identities,
    ) -> bool {
        let Some(first) = nodes
            .first()
            .filter(|node| node.ObjectType == WctThreadType)
        else {
            return false;
        };
        let source = unsafe { first.Anonymous.ThreadObject };
        if source.ProcessId != self.source.pid || source.ThreadId != tid {
            return false;
        }
        if nodes.len() > 1 || cycle {
            self.rows.push(Row {
                label: crate::local_format!(
                    "线程 {tid}{}",
                    "執行緒 {tid}{}",
                    "Thread {tid}{}",
                    if cycle {
                        crate::i18n::text("（循环等待）")
                    } else {
                        ""
                    }
                ),
                target: None,
            });
            for node in &nodes[1..] {
                if node.ObjectType != WctThreadType {
                    continue;
                }
                let thread = unsafe { node.Anonymous.ThreadObject };
                let known = identities.get(&thread.ProcessId);
                self.rows.push(Row {
                    label: crate::local_format!(
                        "    {}  PID {} / 线程 {}",
                        "    {}  PID {} / 執行緒 {}",
                        "    {}  PID {} / thread {}",
                        known.map_or(crate::i18n::text("进程"), |(_, name)| name),
                        thread.ProcessId,
                        thread.ThreadId
                    ),
                    target: known.map(|&(id, _)| id),
                });
            }
        }
        true
    }
}

struct WaitSession(*mut std::ffi::c_void);

impl Drop for WaitSession {
    fn drop(&mut self) {
        unsafe { CloseThreadWaitChainSession(self.0) };
    }
}

pub fn analyze_wait_chain(id: ProcessId, identities: &Identities) -> io::Result<Report> {
    let _process = live_process(id, 0)?;
    let threads = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    let handle = unsafe { OpenThreadWaitChainSession(0, None) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let session = WaitSession(handle);
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    if unsafe { Thread32First(threads.as_raw_handle(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut report = Report {
        source: id,
        rows: Vec::new(),
        status: String::new(),
    };
    let (mut attempts, mut queried, mut chains) = (0, 0, 0);
    let mut limited = false;
    loop {
        if entry.th32OwnerProcessID == id.pid {
            attempts += 1;
            let mut nodes = [WAITCHAIN_NODE_INFO::default(); WCT_MAX_NODE_COUNT as usize];
            let mut count = nodes.len() as u32;
            let mut cycle = 0;
            if unsafe {
                GetThreadWaitChain(
                    session.0,
                    0,
                    WCT_OUT_OF_PROC_FLAG,
                    entry.th32ThreadID,
                    &mut count,
                    nodes.as_mut_ptr(),
                    &mut cycle,
                )
            } != 0
                && let Some(nodes) = nodes.get(..count as usize)
            {
                let before = report.rows.len();
                if report.add_chain(entry.th32ThreadID, nodes, cycle != 0, identities) {
                    queried += 1;
                    chains += usize::from(report.rows.len() != before);
                }
            }
            if attempts >= 64 || chains >= 12 {
                limited = true;
                break;
            }
        }
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        if unsafe { Thread32Next(threads.as_raw_handle(), &mut entry) } == 0 {
            break;
        }
    }
    if queried == 0 {
        return Err(io::Error::other(crate::i18n::text(
            "Windows 未返回可查询的线程等待链",
        )));
    }
    report.status = crate::local_format!(
        "{} · 已读取 {queried}/{attempts} 个线程{}",
        "{} · 已讀取 {queried}/{attempts} 個執行緒{}",
        "{} · Read {queried}/{attempts} threads{}",
        if chains == 0 {
            crate::i18n::text("未发现等待链")
        } else {
            crate::i18n::text("已发现等待链")
        },
        if limited {
            crate::i18n::text(" · 已达扫描上限")
        } else {
            ""
        },
    );
    Ok(report)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/wait-chain.rs"]
mod tests;
