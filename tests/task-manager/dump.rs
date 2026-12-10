use super::*;
use crate::{
    actions::affinity,
    win::{ticks, wide},
};
use std::{
    cell::Cell,
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, LocalFree},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        DACL_SECURITY_INFORMATION, SetKernelObjectSecurity,
    },
};

#[test]
fn cancel_during_capture_discards_partial_output_even_when_the_writer_reports_success() {
    use std::{io::Write, sync::mpsc, thread, time::Duration};

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.dmp");
    fs::write(&path, b"original").unwrap();
    let event = owned(unsafe { CreateEventW(null(), 1, 0, null()) }).unwrap();
    let (started, ready) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            let saved = save_cancellable(&path, &event, |mut file| {
                file.write_all(b"incomplete dump")?;
                started.send(()).unwrap();
                assert_eq!(
                    unsafe { WaitForSingleObject(event.as_raw_handle(), 5000) },
                    WAIT_OBJECT_0
                );
                Ok(true)
            })
            .unwrap();
            assert!(!saved);
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(unsafe { SetEvent(event.as_raw_handle()) }, 0);
    });
    assert_eq!(fs::read(path).unwrap(), b"original");
    assert_eq!(folder.path().read_dir().unwrap().count(), 1);
}

#[test]
fn dump_and_affinity_retry_only_after_an_actual_denial_on_a_queryable_child() {
    let mut child = Command::new(std::env::var_os("ComSpec").unwrap())
        .args(["/d", "/q", "/c", "set /p hold=R"])
        .env_clear()
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    let mut ready = [0];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(ready, [b'R']);
    let handle = child.as_raw_handle();
    let mut start = FILETIME::default();
    let mut times = [FILETIME::default(); 3];
    assert_ne!(
        unsafe {
            GetProcessTimes(
                handle,
                &mut start,
                &mut times[0],
                &mut times[1],
                &mut times[2],
            )
        },
        0
    );
    let id = ProcessId {
        pid: child.id(),
        started: ticks(start),
    };
    let path = std::env::temp_dir().join(format!("RustTaskManager-{}-{}.dmp", id.pid, id.started));
    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0);
        }
    }
    let _cleanup = Cleanup(&path);
    let no_prompt = || panic!("ordinary access must not request authorization");
    let run = |file: &File| {
        Action::Dump(id, file.as_raw_handle() as usize).run_with(|| panic!(), no_prompt)
    };
    assert!(save(&path, run).unwrap());
    let mut signature = [0; 4];
    File::open(&path)
        .unwrap()
        .read_exact(&mut signature)
        .unwrap();
    assert_eq!(&signature, b"MDMP");

    let before = affinity::query_affinity(id).unwrap();
    let subset = if before.Mask.count_ones() > 1 {
        before.Mask & (before.Mask - 1)
    } else {
        before.Mask
    };
    let set = Action::Affinity(id, before.Group, subset);
    let stale = ProcessId {
        started: id.started - 1,
        ..id
    };
    assert_eq!(
        Action::Affinity(stale, before.Group, subset)
            .run_with(|| panic!(), no_prompt)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        save(&path, |file| Action::Dump(
            stale,
            file.as_raw_handle() as usize
        )
        .run_with(|| panic!(), no_prompt))
        .unwrap_err()
        .kind(),
        io::ErrorKind::NotFound
    );
    assert!(set.run_with(|| panic!(), no_prompt).unwrap());
    assert_eq!(affinity::query_affinity(id).unwrap().Mask, subset);
    let restore = Action::Affinity(id, before.Group, before.Mask);
    assert!(restore.run_with(|| panic!(), no_prompt).unwrap());
    // Only this disposable child gets a query-only DACL. Its original handle
    // stays open so the test can always stop it without changing the ACL back.
    let sid = crate::panels::startup::impact::process_sid(unsafe { GetCurrentProcess() }).unwrap();
    let sddl = wide(&format!("D:P(A;;0x101400;;;{sid})"));
    let mut descriptor = null_mut();
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        },
        0
    );
    let applied = unsafe { SetKernelObjectSecurity(handle, DACL_SECURITY_INFORMATION, descriptor) };
    unsafe { LocalFree(descriptor) };
    assert_ne!(applied, 0);
    let after = affinity::query_affinity(id).unwrap();
    assert_eq!((after.Group, after.Mask), (before.Group, before.Mask));
    let prompts = Cell::new(0);
    let cancel = || {
        prompts.set(prompts.get() + 1);
        Ok(false)
    };
    fs::write(&path, b"previous dump").unwrap();
    assert!(
        !save(&path, |file| Action::Dump(
            id,
            file.as_raw_handle() as usize
        )
        .run_with(|| Ok(false), cancel))
        .unwrap()
    );
    assert_eq!(prompts.get(), 1);
    assert_eq!(fs::read(&path).unwrap(), b"previous dump");
    assert!(
        !path
            .with_extension(format!("dmp.{}.partial", std::process::id()))
            .exists()
    );
    assert!(!set.run_with(|| Ok(false), cancel).unwrap());
    assert_eq!(prompts.get(), 2);
    let unchanged = affinity::query_affinity(id).unwrap();
    assert_eq!(
        (unchanged.Group, unchanged.Mask),
        (before.Group, before.Mask)
    );
    assert_eq!(
        set.run_with(|| Ok(true), no_prompt)
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );
    assert!(affinity::query_affinity(stale).is_err());
    drop(child.stdin.take());
    child.wait().unwrap();
}

#[test]
fn cancelled_kernel_capture_preserves_the_existing_file() {
    if crate::actions::elevation::is_elevated().unwrap() {
        return;
    }
    let path = std::env::temp_dir().join(format!(
        "RustTaskManager-kernel-cancel-{}.dmp",
        std::process::id()
    ));
    fs::write(&path, b"existing").unwrap();
    let result = save(&path, |file| {
        Action::KernelDump(
            KernelDump::Stacks,
            KernelDumpOptions::from_bits(15).unwrap(),
            file.as_raw_handle() as usize,
            None,
        )
        .run_with(|| Ok(false), || Ok(false))
    })
    .unwrap();
    assert!(!result);
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    assert!(
        !path
            .with_extension(format!("dmp.{}.partial", std::process::id()))
            .exists()
    );
    fs::remove_file(path).unwrap();
}
