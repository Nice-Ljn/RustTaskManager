use std::collections::HashMap;
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::io::AsRawHandle;
use std::ptr::null;
use std::slice;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::Threading::{
    GetProcessIdOfThread, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows_sys::core::GUID;

use crate::model::TransferCounters;
use crate::win::owned;

#[cfg(test)]
#[path = "../../tests/task-manager/io_trace.rs"]
mod tests;

const TRACE_NAME: windows_sys::core::PCWSTR = windows_sys::core::w!("RustTaskManager-ProcessIO");
const MAX_TRACKED_IDS: usize = 8192;

#[derive(Default)]
pub struct Bytes {
    pub disk: HashMap<u32, u64>,
    pub network: HashMap<u32, TransferCounters>,
    pub total_disk_bytes: u128,
}

#[derive(Default)]
struct TraceData {
    bytes: Bytes,
    thread_pids: HashMap<u32, Option<u32>>,
}

pub struct Trace {
    session: CONTROLTRACE_HANDLE,
    receiver: Option<PROCESSTRACE_HANDLE>,
    thread: Option<JoinHandle<()>>,
    data: Arc<Mutex<TraceData>>,
}

#[repr(C)]
struct Properties {
    fields: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

impl Properties {
    fn new() -> Self {
        let mut fields = EVENT_TRACE_PROPERTIES::default();
        fields.Wnode.BufferSize = size_of::<Self>() as u32;
        fields.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        fields.Wnode.ClientContext = 1;
        fields.BufferSize = 16;
        fields.MinimumBuffers = 2;
        fields.MaximumBuffers = 8;
        fields.LogFileMode = EVENT_TRACE_SYSTEM_LOGGER_MODE
            | EVENT_TRACE_REAL_TIME_MODE
            | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        fields.FlushTimer = 1;
        fields.EnableFlags = EVENT_TRACE_FLAG_DISK_IO | EVENT_TRACE_FLAG_NETWORK_TCPIP;
        fields.LoggerNameOffset = offset_of!(Self, name) as u32;
        Self {
            fields,
            name: [0; 64],
        }
    }
}

impl Trace {
    pub fn start() -> io::Result<Self> {
        let data = Arc::new(Mutex::new(TraceData::default()));
        let mut properties = Properties::new();
        let mut session = CONTROLTRACE_HANDLE::default();
        let status = unsafe { StartTraceW(&mut session, TRACE_NAME, &mut properties.fields) };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut trace = Self {
            session,
            receiver: None,
            thread: None,
            data,
        };
        let mut name = crate::win::wide("RustTaskManager-ProcessIO");
        let mut logfile = EVENT_TRACE_LOGFILEW {
            LoggerName: name.as_mut_ptr(),
            Anonymous1: EVENT_TRACE_LOGFILEW_0 {
                ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD,
            },
            Anonymous2: EVENT_TRACE_LOGFILEW_1 {
                EventRecordCallback: Some(receive),
            },
            Context: Arc::as_ptr(&trace.data).cast_mut().cast(),
            ..Default::default()
        };
        let receiver = unsafe { OpenTraceW(&mut logfile) };
        if receiver.Value == u64::MAX || receiver.Value == usize::MAX as u64 {
            return Err(io::Error::last_os_error());
        }
        trace.receiver = Some(receiver);
        let data = trace.data.clone();
        trace.thread = Some(
            thread::Builder::new()
                .name("task-manager-io".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    unsafe { ProcessTrace(&receiver, 1, null(), null()) };
                    drop(data);
                })?,
        );
        Ok(trace)
    }

    pub fn sample(&self, bytes: &mut Bytes) -> bool {
        if self
            .thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
        {
            return false;
        }
        let mut data = self.data.lock().unwrap();
        bytes.disk.clear();
        bytes.total_disk_bytes = 0;
        bytes.network.clear();
        std::mem::swap(&mut data.bytes, bytes);
        data.thread_pids.clear();
        true
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if let Some(receiver) = self.receiver {
            unsafe { CloseTrace(receiver) };
        }
        let mut properties = Properties::new();
        unsafe {
            ControlTraceW(
                self.session,
                null(),
                &mut properties.fields,
                EVENT_TRACE_CONTROL_STOP,
            )
        };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn guid_is(left: GUID, right: GUID) -> bool {
    (left.data1, left.data2, left.data3, left.data4)
        == (right.data1, right.data2, right.data3, right.data4)
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn disk_event(bytes: &[u8], version: u8, pointer_size: usize) -> Option<(u32, u32)> {
    if version != 3 || !matches!(pointer_size, 4 | 8) {
        return None;
    }
    // DiskIo read/write v3 has two pointer-sized fields before HighResResponseTime.
    let time = 24 + 2 * pointer_size;
    Some((read_u32(bytes, time + 8)?, read_u32(bytes, 8)?))
}

fn add(map: &mut HashMap<u32, u64>, id: u32, value: u64) {
    if value == 0 || id == 0 {
        return;
    }
    if let Some(total) = map.get_mut(&id) {
        *total = total.saturating_add(value);
    } else if map.len() < MAX_TRACKED_IDS {
        map.insert(id, value);
    }
}

unsafe extern "system" fn receive(record: *mut EVENT_RECORD) {
    let record = unsafe { &*record };
    if record.UserData.is_null() || record.UserContext.is_null() {
        return;
    }
    let header = &record.EventHeader;
    let event = header.EventDescriptor;
    let bytes = unsafe {
        slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength as usize)
    };
    let data = unsafe { &*record.UserContext.cast::<Mutex<TraceData>>() };

    if (guid_is(header.ProviderId, TcpIpGuid) || guid_is(header.ProviderId, UdpIpGuid))
        && matches!(event.Opcode, 10 | 11 | 26 | 27)
        && event.Version >= 2
    {
        if let (Some(pid), Some(bytes)) = (read_u32(bytes, 0), read_u32(bytes, 4)) {
            let mut data = data.lock().unwrap();
            let network = &mut data.bytes.network;
            if pid != 0
                && bytes != 0
                && (network.len() < MAX_TRACKED_IDS || network.contains_key(&pid))
            {
                let counters = network.entry(pid).or_default();
                let counter = if matches!(event.Opcode, 10 | 26) {
                    &mut counters.bytes_out
                } else {
                    &mut counters.bytes_in
                };
                *counter = counter.saturating_add(u64::from(bytes));
            }
        }
    } else if guid_is(header.ProviderId, DiskIoGuid) && matches!(event.Opcode, 10 | 11) {
        let pointer_size = if u32::from(header.Flags) & EVENT_HEADER_FLAG_32_BIT_HEADER != 0 {
            4
        } else {
            8
        };
        let Some((tid, bytes)) = disk_event(bytes, event.Version, pointer_size) else {
            return;
        };
        let mut data = data.lock().unwrap();
        // Keep unresolvable requests in the denominator, not in another PID's share.
        data.bytes.total_disk_bytes += u128::from(bytes);
        let pid = if let Some(cached) = data.thread_pids.get(&tid) {
            *cached
        } else if data.thread_pids.len() < MAX_TRACKED_IDS {
            let handle = owned(unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) });
            let pid = handle
                .ok()
                .map(|thread| unsafe { GetProcessIdOfThread(thread.as_raw_handle()) });
            data.thread_pids.insert(tid, pid);
            pid
        } else {
            None
        };
        if let Some(pid) = pid {
            add(&mut data.bytes.disk, pid, u64::from(bytes));
        }
    }
}
