//! Explicit developer check. Targets only a newly spawned disposable child.
use super::{affinity, elevation, privileged::Action};
use crate::{
    model::ProcessId,
    win::{owned, ticks, wide},
};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, LocalFree},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        DACL_SECURITY_INFORMATION, SetKernelObjectSecurity,
    },
    System::Threading::*,
};

const FLAG: &str = "--check-privileged-actions";

pub fn check_mode(args: &[OsString]) -> Option<i32> {
    if args.first().is_none_or(|a| a != FLAG) {
        return None;
    }
    if args.len() != 1 {
        return Some(2);
    }
    Some(match check() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Privileged action check failed: {e}");
            1
        }
    })
}

struct Fixture {
    child: Child,
    folder: PathBuf,
    dump: PathBuf,
    owns_folder: bool,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !self.owns_folder {
            return;
        }
        let _ = fs::remove_file(&self.dump);
        let mut partial = self.dump.as_os_str().to_owned();
        partial.push(format!(".{}.partial", std::process::id()));
        let _ = fs::remove_file(partial);
        let _ = fs::remove_dir(&self.folder);
    }
}

fn require(ok: bool, message: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

fn check() -> io::Result<()> {
    require(
        !elevation::is_elevated()?,
        "Start this check without administrator rights",
    )?;
    let system =
        std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("Missing SystemRoot"))?;
    let child = Command::new(PathBuf::from(&system).join("System32").join("cmd.exe"))
        .args(["/d", "/q", "/c", "set /p hold=R"])
        .env_clear()
        .env("SystemRoot", system)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let folder = std::env::temp_dir().join(format!(
        "RustTaskManager-check-{}-{}",
        std::process::id(),
        child.id()
    ));
    let mut fixture = Fixture {
        child,
        dump: folder.join("test.dmp"),
        folder,
        owns_folder: false,
    };
    // create_dir refuses to reuse a directory from an earlier run.
    fs::create_dir(&fixture.folder)?;
    fixture.owns_folder = true;
    let mut ready = [0];
    if let Err(e) = fixture
        .child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut ready)
    {
        let mut message = String::new();
        fixture
            .child
            .stderr
            .as_mut()
            .unwrap()
            .read_to_string(&mut message)?;
        return Err(io::Error::other(format!("Child readiness: {e}; {message}")));
    }
    require(ready == [b'R'], "Child did not signal readiness")?;
    let handle = fixture.child.as_raw_handle();
    let mut start = FILETIME::default();
    let mut times = [FILETIME::default(); 3];
    if unsafe {
        GetProcessTimes(
            handle,
            &mut start,
            &mut times[0],
            &mut times[1],
            &mut times[2],
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let id = ProcessId {
        pid: fixture.child.id(),
        started: ticks(start),
    };
    let before = affinity::query_affinity(id)?;
    require(
        before.Mask.count_ones() > 1,
        "At least two available CPUs are required",
    )?;
    let subset = before.Mask & (before.Mask - 1);
    let sid = crate::panels::startup::impact::process_sid(unsafe { GetCurrentProcess() })?;
    // Only elevated administrators may write; the caller retains query access
    // and its original handle for cleanup. No existing process ACL is changed.
    let sddl = wide(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x101400;;;{sid})"));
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
    let applied = unsafe { SetKernelObjectSecurity(handle, DACL_SECURITY_INFORMATION, descriptor) };
    let error = (applied == 0).then(io::Error::last_os_error);
    unsafe { LocalFree(descriptor) };
    if let Some(e) = error {
        return Err(e);
    }
    for access in [
        PROCESS_VM_READ | PROCESS_QUERY_INFORMATION,
        PROCESS_SET_INFORMATION,
    ] {
        let attempt = owned(unsafe { OpenProcess(access, 0, id.pid) });
        require(
            matches!(attempt, Err(ref e) if e.raw_os_error() == Some(5)),
            "Fixture did not reject ordinary write access",
        )?;
    }
    println!(
        "fixture_pid={}; caller_elevated=false; ordinary_dump_and_affinity=denied",
        id.pid
    );
    require(
        super::write_dump(null_mut(), id, &fixture.dump)?,
        "Dump authorization cancelled",
    )?;
    let mut signature = [0; 4];
    File::open(&fixture.dump)?.read_exact(&mut signature)?;
    require(signature == *b"MDMP", "Invalid dump signature")?;
    require(!elevation::is_elevated()?, "Caller unexpectedly elevated")?;
    println!("elevated_dump=passed; caller_elevated=false");
    require(
        Action::Affinity(id, before.Group, subset).run(null_mut())?,
        "Affinity authorization cancelled",
    )?;
    let after = affinity::query_affinity(id)?;
    require(
        (after.Group, after.Mask) == (before.Group, subset),
        "CPU affinity was not applied",
    )?;
    require(!elevation::is_elevated()?, "Caller unexpectedly elevated")?;
    println!("elevated_affinity=passed; caller_elevated=false");
    let folder = fixture.folder.clone();
    drop(fixture);
    require(!folder.exists(), "Temporary output could not be removed")?;
    println!("disposable_child_and_dump=cleaned");
    Ok(())
}
