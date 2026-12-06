use std::fmt::Write;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::System::Diagnostics::Debug::{
    CloseThreadWaitChainSession, GetThreadWaitChain, OpenThreadWaitChainSession,
    WAITCHAIN_NODE_INFO, WCT_MAX_NODE_COUNT, WctThreadType,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

use crate::model::ProcessId;
use crate::win::owned;

use super::live_process;

struct WaitSession(*mut std::ffi::c_void);

impl Drop for WaitSession {
    fn drop(&mut self) {
        unsafe { CloseThreadWaitChainSession(self.0) };
    }
}

pub fn analyze_wait_chain(id: ProcessId) -> io::Result<String> {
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
    let mut message = format!("等待链 · PID {}\n", id.pid);
    let (mut attempts, mut queried, mut chains) = (0, 0, 0);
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
                    0,
                    entry.th32ThreadID,
                    &mut count,
                    nodes.as_mut_ptr(),
                    &mut cycle,
                )
            } != 0
            {
                queried += 1;
                if count > 1 || cycle != 0 {
                    chains += 1;
                    let _ = write!(message, "\n线程 {}", entry.th32ThreadID);
                    for node in nodes
                        .iter()
                        .take(count as usize)
                        .skip(1)
                        .filter(|node| node.ObjectType == WctThreadType)
                    {
                        let thread = unsafe { node.Anonymous.ThreadObject };
                        let _ = write!(
                            message,
                            "  →  PID {} / 线程 {}",
                            thread.ProcessId, thread.ThreadId
                        );
                    }
                    if cycle != 0 {
                        message.push_str("（检测到循环等待）");
                    }
                }
            }
            if attempts >= 64 || chains >= 12 {
                message.push_str("\n\n已达到本次扫描上限。");
                break;
            }
        }
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        if unsafe { Thread32Next(threads.as_raw_handle(), &mut entry) } == 0 {
            break;
        }
    }
    if queried == 0 {
        return Err(io::Error::other("Windows 未返回可查询的线程等待链"));
    }
    if chains == 0 {
        message.push_str("\n在已查询线程中未发现等待链。");
    }
    if queried < attempts {
        let _ = write!(message, "\n查询了 {queried}/{attempts} 个线程。");
    }
    Ok(message)
}
