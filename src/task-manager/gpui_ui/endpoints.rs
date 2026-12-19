use std::mem::size_of_val;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV6};
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, WAIT_TIMEOUT};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, WaitForSingleObject};

use crate::{actions::live_process, model::ProcessId};

const LIMIT: usize = 64;
type Facts = Vec<(String, String)>;

pub(super) const TABLES: [(&str, bool, u16); 4] = [
    ("TCP IPv4", true, AF_INET),
    ("TCP IPv6", true, AF_INET6),
    ("UDP IPv4", false, AF_INET),
    ("UDP IPv6", false, AF_INET6),
];

#[derive(Clone, Copy)]
pub(super) struct Endpoint {
    pub pid: u32,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub status: &'static str,
}

pub(super) fn snapshot(tcp: bool, family: u16) -> Result<Vec<Endpoint>, u32> {
    let data = table(tcp, family)?;
    let mut endpoints = Vec::new();
    visit(&data, tcp, family, |endpoint| endpoints.push(endpoint))?;
    Ok(endpoints)
}

pub(super) fn inspect(id: ProcessId) -> Facts {
    let Ok(process) = live_process(id, PROCESS_SYNCHRONIZE) else {
        return vec![("网络端点".into(), "进程已退出或无权查询".into())];
    };
    let mut facts = Vec::new();
    for (name, tcp, family) in TABLES {
        match table(tcp, family).and_then(|data| describe(&data, name, tcp, family, id.pid)) {
            Ok(rows) => facts.extend(rows),
            Err(code) => facts.push((name.into(), format!("不可用（{code}）"))),
        }
    }
    if unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } != WAIT_TIMEOUT {
        return vec![("网络端点".into(), "进程已退出".into())];
    }
    facts
}

fn table(tcp: bool, family: u16) -> Result<Vec<u32>, u32> {
    let mut data = vec![0u32; 1024];
    // The number of sockets may change between the size query and the next read.
    for _ in 0..5 {
        let mut bytes = (data.len() * 4) as u32;
        let buffer = data.as_mut_ptr().cast();
        let code = unsafe {
            if tcp {
                GetExtendedTcpTable(
                    buffer,
                    &mut bytes,
                    1,
                    family.into(),
                    TCP_TABLE_OWNER_PID_ALL,
                    0,
                )
            } else {
                GetExtendedUdpTable(buffer, &mut bytes, 1, family.into(), UDP_TABLE_OWNER_PID, 0)
            }
        };
        match code {
            0 => {
                data.truncate(bytes as usize / 4);
                return Ok(data);
            }
            ERROR_INSUFFICIENT_BUFFER if bytes <= 64 * 1024 * 1024 => {
                data.resize(bytes.div_ceil(4) as usize, 0);
            }
            _ => return Err(code),
        }
    }
    Err(ERROR_INSUFFICIENT_BUFFER)
}

fn describe(data: &[u32], name: &str, tcp: bool, family: u16, pid: u32) -> Result<Facts, u32> {
    let mut facts = Vec::new();
    let mut matched = 0;
    visit(data, tcp, family, |e| {
        if e.pid != pid {
            return;
        }
        matched += 1;
        if matched <= LIMIT {
            let value = match e.remote {
                Some(remote) => format!("{} {} → {remote}", e.status, e.local),
                None if tcp => format!("{} {}", e.status, e.local),
                None => e.local.to_string(),
            };
            facts.push((format!("{name} #{matched}"), value));
        }
    })?;
    let mut summary = format!("{matched} 项");
    if matched > LIMIT {
        summary.push_str(&format!("（省略 {} 项）", matched - LIMIT));
    }
    facts.insert(0, (name.into(), summary));
    Ok(facts)
}

fn visit(data: &[u32], tcp: bool, family: u16, mut emit: impl FnMut(Endpoint)) -> Result<(), u32> {
    use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;
    let (&count, body) = data.split_first().ok_or(ERROR_INVALID_DATA)?;
    macro_rules! rows {
        ($table:ty, $row:ty, $r:ident, $value:expr) => {{
            const {
                assert!(std::mem::offset_of!($table, table) == size_of::<u32>());
            }
            const {
                assert!(align_of::<$row>() <= align_of::<u32>());
            }
            if count as usize > size_of_val(body) / size_of::<$row>() {
                return Err(ERROR_INVALID_DATA);
            }
            // OWNER_PID rows are repr(C) and contain only unsigned integers and byte arrays.
            let entries =
                unsafe { std::slice::from_raw_parts(body.as_ptr().cast::<$row>(), count as usize) };
            for $r in entries {
                emit($value);
            }
        }};
    }
    match (tcp, family) {
        (true, AF_INET) => rows!(
            MIB_TCPTABLE_OWNER_PID,
            MIB_TCPROW_OWNER_PID,
            r,
            connection(
                r.dwOwningPid,
                r.dwState,
                v4(r.dwLocalAddr, r.dwLocalPort),
                v4(r.dwRemoteAddr, r.dwRemotePort)
            )
        ),
        (true, AF_INET6) => rows!(
            MIB_TCP6TABLE_OWNER_PID,
            MIB_TCP6ROW_OWNER_PID,
            r,
            connection(
                r.dwOwningPid,
                r.dwState,
                v6(r.ucLocalAddr, r.dwLocalPort, r.dwLocalScopeId),
                v6(r.ucRemoteAddr, r.dwRemotePort, r.dwRemoteScopeId)
            )
        ),
        (false, AF_INET) => rows!(
            MIB_UDPTABLE_OWNER_PID,
            MIB_UDPROW_OWNER_PID,
            r,
            datagram(r.dwOwningPid, v4(r.dwLocalAddr, r.dwLocalPort))
        ),
        (false, AF_INET6) => rows!(
            MIB_UDP6TABLE_OWNER_PID,
            MIB_UDP6ROW_OWNER_PID,
            r,
            datagram(
                r.dwOwningPid,
                v6(r.ucLocalAddr, r.dwLocalPort, r.dwLocalScopeId)
            )
        ),
        _ => return Err(ERROR_INVALID_DATA),
    }
    Ok(())
}

fn v4(ip: u32, port: u32) -> SocketAddr {
    (Ipv4Addr::from(ip.to_ne_bytes()), u16::from_be(port as u16)).into()
}

fn v6(ip: [u8; 16], port: u32, scope: u32) -> SocketAddr {
    SocketAddrV6::new(ip.into(), u16::from_be(port as u16), 0, u32::from_be(scope)).into()
}

fn datagram(pid: u32, local: SocketAddr) -> Endpoint {
    Endpoint {
        pid,
        local,
        remote: None,
        status: "已绑定",
    }
}

fn connection(pid: u32, state: u32, local: SocketAddr, remote: SocketAddr) -> Endpoint {
    let status = match state as i32 {
        MIB_TCP_STATE_LISTEN => "监听",
        MIB_TCP_STATE_ESTAB => "已建立",
        MIB_TCP_STATE_CLOSED => "已关闭",
        MIB_TCP_STATE_SYN_SENT => "SYN_SENT",
        MIB_TCP_STATE_SYN_RCVD => "SYN_RCVD",
        MIB_TCP_STATE_FIN_WAIT1 => "FIN_WAIT1",
        MIB_TCP_STATE_FIN_WAIT2 => "FIN_WAIT2",
        MIB_TCP_STATE_CLOSE_WAIT => "CLOSE_WAIT",
        MIB_TCP_STATE_CLOSING => "CLOSING",
        MIB_TCP_STATE_LAST_ACK => "LAST_ACK",
        MIB_TCP_STATE_TIME_WAIT => "TIME_WAIT",
        MIB_TCP_STATE_DELETE_TCB => "DELETE_TCB",
        _ => "未知",
    };
    Endpoint {
        pid,
        local,
        remote: (state as i32 != MIB_TCP_STATE_LISTEN).then_some(remote),
        status,
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-endpoints.rs"]
mod tests;
