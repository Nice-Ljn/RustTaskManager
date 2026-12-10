//! One-shot UAC transport and startup diagnostic reads. Both pipe endpoints
//! validate the peer; the transport never executes shell commands or paths.
use crate::{
    panels::startup::impact::{self, Diagnostics},
    win::{owned, wide},
};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    mem::size_of,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{Com::CoCreateGuid, Pipes::*, Threading::*},
    UI::{
        Shell::*,
        WindowsAndMessaging::{AllowSetForegroundWindow, SW_HIDE},
    },
};

const PREFIX: &str = "--read-startup-diagnostics=";
const LIMIT: usize = impact::MAX_XML;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct PromptState {
    pub access_denied: bool,
    attempted: bool,
}
impl PromptState {
    pub fn can_request(&self, on_startup: bool, elevated: bool) -> bool {
        on_startup && self.access_denied && !elevated
    }
    pub fn should_prompt(
        &self,
        on_startup: bool,
        elevated: bool,
        busy: bool,
        cached: bool,
    ) -> bool {
        self.can_request(on_startup, elevated) && !busy && !cached && !self.attempted
    }
    pub fn attempted(&mut self) {
        self.attempted = true;
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        crate::i18n::text("授权操作响应无效"),
    )
}
fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        crate::i18n::text("等待授权操作超时，请重试"),
    )
}
fn pipe_name(id: &str) -> io::Result<String> {
    if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    Ok(format!(r"\\.\pipe\RustTaskManager.Startup.{id}"))
}

struct Security(*mut std::ffi::c_void);
impl Drop for Security {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}
fn server() -> io::Result<(String, File)> {
    let mut guid = windows_sys::core::GUID::from_u128(0);
    let hr = unsafe { CoCreateGuid(&mut guid) };
    if hr < 0 {
        return Err(io::Error::from_raw_os_error(hr));
    }
    let id = format!(
        "{:08x}{:04x}{:04x}{}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    );
    let name = wide(&pipe_name(&id)?);
    let sid = impact::process_sid(unsafe { GetCurrentProcess() })?;
    let sddl = wide(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{sid})"));
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let _security = Security(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &attributes,
        )
    };
    let handle = owned(handle)?;
    Ok((id, File::from(handle)))
}

#[derive(Debug)]
pub struct ReadError {
    stage: &'static str,
    cause: io::Error,
}
impl ReadError {
    fn at(stage: &'static str, cause: io::Error) -> Self {
        Self { stage, cause }
    }
    pub fn code(&self) -> i32 {
        self.cause.raw_os_error().unwrap_or(13)
    }
}
impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}：{}", self.stage, self.cause)
    }
}

pub fn request(owner: HWND) -> Result<Option<Diagnostics>, ReadError> {
    let local =
        impact::process_sid(unsafe { GetCurrentProcess() }).and_then(|sid| impact::read_xml(&sid));
    match local {
        Ok(xml) => return parse_reply(xml.as_deref()).map(Some),
        Err(e)
            if e.raw_os_error() == Some(5)
                && !super::elevation::is_elevated()
                    .map_err(|e| ReadError::at(crate::i18n::text("核对授权状态失败"), e))? =>
            {}
        Err(e) => return Err(ReadError::at(crate::i18n::text("读取启动诊断失败"), e)),
    }
    exchange(owner, |id| format!("{PREFIX}{id}"))
        .map_err(|e| ReadError::at(crate::i18n::text("管理员授权后的诊断读取或传输失败"), e))?
        // An empty success payload means the helper found no WDI file for the original user.
        .map(|xml| parse_reply((!xml.is_empty()).then_some(xml.as_str())))
        .transpose()
}

fn parse_reply(xml: Option<&str>) -> Result<Diagnostics, ReadError> {
    Diagnostics::from_file(xml)
        .map_err(|e| ReadError::at(crate::i18n::text("启动诊断已读取，但解析失败"), e))
}

/// Developer check: uses the same UAC and parsing path, prints no XML or commands.
pub fn check_mode(args: &[OsString]) -> Option<i32> {
    if args.len() != 1
        || !matches!(
            args[0].to_str(),
            Some("--check-startup-diagnostics" | "--check-startup-impact")
        )
    {
        return None;
    }
    Some(match request(null_mut()) {
        Ok(Some(data)) => {
            if args[0] == "--check-startup-impact" {
                let mut entries = crate::panels::startup::enumerate().to_vec();
                data.apply(&mut entries);
                entries.sort_by(|a, b| a.name.cmp(&b.name));
                if let Some(report) = crate::panels::startup::impact_report(entries.iter()) {
                    println!("{report}");
                }
                return Some(0);
            }
            let (records, measured) = data.counts();
            let available = if data.usable() {
                "available"
            } else {
                "unmeasured"
            };
            println!(
                "Startup diagnostics: {records} processes; {measured} complete measurements; task impact {available}"
            );
            0
        }
        Ok(None) => {
            eprintln!("Startup diagnostic authorization was cancelled");
            2
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    })
}

pub(super) fn exchange(
    owner: HWND,
    argument: impl FnOnce(&str) -> String,
) -> io::Result<Option<String>> {
    exchange_action(owner, false, argument)
}

pub(super) fn exchange_action(
    owner: HWND,
    writing_dump: bool,
    argument: impl FnOnce(&str) -> String,
) -> io::Result<Option<String>> {
    let (id, mut pipe) = server()?;
    let exe = std::env::current_exe()?;
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let parameters = wide(&argument(&id));
    let verb = wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: owner,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    let mut foreground = super::elevation::ReturnToForeground::capture(owner);
    let launched = unsafe { ShellExecuteExW(&mut info) };
    let launch_error = (launched == 0).then(io::Error::last_os_error);
    foreground.prompt_returned();
    if let Some(error) = launch_error {
        return if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    if info.hProcess.is_null() {
        return Err(invalid());
    }
    let process = owned(info.hProcess)?;
    let pid = unsafe { GetProcessId(process.as_raw_handle()) };
    if pid == 0 {
        return Err(io::Error::last_os_error());
    }
    let packet = if writing_dump {
        // Keep the caller's output handle alive until the helper has finished,
        // including when the transport fails before it duplicates that handle.
        match receive_until(
            &mut pipe,
            pid,
            process.as_raw_handle(),
            Instant::now() + Duration::from_secs(30 * 60),
        ) {
            Ok(packet) => packet,
            Err(error) => {
                drop(pipe);
                unsafe { WaitForSingleObject(process.as_raw_handle(), INFINITE) };
                return Err(error);
            }
        }
    } else {
        receive(&mut pipe, pid, process.as_raw_handle())?
    };
    let result = decode(&packet);
    // Acknowledgment lets the helper exit. The pipe closes on every error path.
    let _ = pipe.write_all(&[1]);
    result.map(Some)
}

fn receive(pipe: &mut File, expected_pid: u32, process: HANDLE) -> io::Result<Vec<u8>> {
    receive_until(pipe, expected_pid, process, Instant::now() + TIMEOUT)
}

fn receive_until(
    pipe: &mut File,
    expected_pid: u32,
    process: HANDLE,
    deadline: Instant,
) -> io::Result<Vec<u8>> {
    let mut connected = false;
    let mut data = Vec::new();
    let mut buffer = [0u8; 16384];
    while Instant::now() < deadline {
        if !connected {
            let mut pid = 0;
            if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } != 0 {
                if pid != expected_pid {
                    unsafe { DisconnectNamedPipe(pipe.as_raw_handle()) };
                } else {
                    connected = true;
                }
            }
        }
        if connected {
            match pipe.read(&mut buffer) {
                Ok(0) => {}
                Ok(n) => {
                    data.extend_from_slice(&buffer[..n]);
                    if complete(&data)? {
                        return Ok(data);
                    }
                }
                Err(e) if transient(&e) => {}
                Err(e) => return Err(e),
            }
        }
        if unsafe { WaitForSingleObject(process, 0) } != WAIT_TIMEOUT {
            return Err(io::Error::other(crate::i18n::text(
                "启动诊断辅助进程已退出，数据未完整返回",
            )));
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err(timed_out())
}
fn transient(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(232 | 233 | 536))
}
fn complete(data: &[u8]) -> io::Result<bool> {
    if data.len() < 8 {
        return Ok(false);
    }
    let size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    if size > LIMIT || data.len() > size + 8 {
        return Err(invalid());
    }
    Ok(data.len() == size + 8)
}
fn encode(result: io::Result<String>) -> Vec<u8> {
    let (code, bytes) = match result {
        Ok(xml) if xml.len() <= LIMIT => (0u32, xml.into_bytes()),
        Ok(_) => (13, Vec::new()),
        Err(e) => match e.raw_os_error() {
            Some(code) => (code as u32, Vec::new()),
            None => {
                let message = e.to_string();
                if message.len() <= LIMIT {
                    (1, message.into_bytes())
                } else {
                    (13, Vec::new())
                }
            }
        },
    };
    let mut data = Vec::with_capacity(bytes.len() + 8);
    data.extend_from_slice(&code.to_le_bytes());
    data.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    data.extend(bytes);
    data
}
fn decode(data: &[u8]) -> io::Result<String> {
    if !complete(data)? {
        return Err(invalid());
    }
    let code = u32::from_le_bytes(data[..4].try_into().unwrap());
    if code != 0 {
        if data.len() > 8 {
            let message = String::from_utf8(data[8..].to_vec()).map_err(|_| invalid())?;
            return Err(io::Error::other(message));
        }
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    String::from_utf8(data[8..].to_vec()).map_err(|_| invalid())
}

/// Return Some(exit code) only for helper mode; never open the normal UI.
pub fn helper_mode(args: &[OsString]) -> Option<i32> {
    let id = args.first()?.to_str()?.strip_prefix(PREFIX)?;
    Some(if args.len() == 1 && helper(id).is_ok() {
        0
    } else {
        1
    })
}
fn helper(id: &str) -> io::Result<()> {
    let (mut pipe, parent) = connect(id)?;
    let result = impact::process_sid(parent.as_raw_handle())
        .map_err(|e| {
            io::Error::other(crate::local_format!(
                "无法识别原用户：{e}",
                "無法識別原使用者：{e}",
                "Could not identify the original user: {e}"
            ))
        })
        .and_then(|sid| {
            impact::read_xml(&sid)
                .map(Option::unwrap_or_default)
                .map_err(|e| {
                    io::Error::other(crate::local_format!(
                        "读取或解码启动诊断文件失败：{e}",
                        "讀取或解碼啟動診斷檔案失敗：{e}",
                        "Could not read or decode startup diagnostics: {e}"
                    ))
                })
        });
    send_response(&mut pipe, result)
}

pub(super) fn connect(id: &str) -> io::Result<(File, std::os::windows::io::OwnedHandle)> {
    connect_with_access(id, 0)
}
pub(super) fn connect_with_access(
    id: &str,
    access: u32,
) -> io::Result<(File, std::os::windows::io::OwnedHandle)> {
    if !super::elevation::is_elevated()? {
        return Err(io::Error::from_raw_os_error(5));
    }
    let pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe_name(id)?)?;
    let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
    if unsafe { SetNamedPipeHandleState(pipe.as_raw_handle(), &mode, null(), null()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let parent = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, pid) })?;
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(parent.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    let own = std::env::current_exe()?;
    if !String::from_utf16_lossy(&path[..len as usize]).eq_ignore_ascii_case(&own.to_string_lossy())
    {
        return Err(invalid());
    }
    // Retain the requesting token so diagnostic reads use the original user,
    // even when UAC authenticated a different administrator account.
    unsafe { AllowSetForegroundWindow(pid) };
    Ok((pipe, parent))
}

pub(super) fn send_response(pipe: &mut File, result: io::Result<String>) -> io::Result<()> {
    let packet = encode(result);
    let deadline = Instant::now() + TIMEOUT;
    let mut remaining = packet.as_slice();
    while !remaining.is_empty() {
        if Instant::now() >= deadline {
            return Err(timed_out());
        }
        // Nonblocking Windows pipes can report zero bytes when a write is
        // larger than the available pipe quota. Send bounded chunks.
        match pipe.write(&remaining[..remaining.len().min(16384)]) {
            Ok(n) => remaining = &remaining[n..],
            Err(e) if transient(&e) => {}
            Err(e) => return Err(e),
        }
        thread::sleep(Duration::from_millis(1));
    }
    let mut ack = [0];
    while Instant::now() < deadline {
        match pipe.read(&mut ack) {
            Ok(1) if ack[0] == 1 => return Ok(()),
            Ok(_) => {}
            Err(e) if transient(&e) => {}
            Err(e) => return Err(e),
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err(timed_out())
}

#[cfg(test)]
#[path = "../../../tests/task-manager/diagnostics.rs"]
mod tests;
