use super::*;

#[test]
fn capture_receives_the_callers_cancellable_event_for_both_modes() {
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::*,
    };
    let source =
        crate::win::owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
            .unwrap();
    let local = unsafe { GetCurrentProcess() };
    let copy = cancel_event(local, source.as_raw_handle() as usize).unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(copy.as_raw_handle(), 0) },
        WAIT_TIMEOUT
    );
    assert_ne!(unsafe { SetEvent(source.as_raw_handle()) }, 0);
    let mut selection = StackSelection {
        version: 1,
        size: 48,
        flags: 1,
        reserved: [0; 4],
    };
    for mode in [KernelDump::Full, KernelDump::Stacks] {
        let request = LiveDumpRequest::new(
            mode,
            KernelDumpOptions::default(),
            null_mut(),
            copy.as_raw_handle(),
            &mut selection,
        );
        assert_eq!(
            unsafe { WaitForSingleObject(request.cancel, 0) },
            WAIT_OBJECT_0
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing.dmp");
        std::fs::write(&path, b"existing").unwrap();
        assert!(
            !mode
                .write(null_mut(), &path, KernelDumpOptions::default(), &source)
                .unwrap()
        );
        assert_eq!(std::fs::read(path).unwrap(), b"existing");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
    assert!(cancel_event(local, source.as_raw_handle() as usize).is_err());
    let file = tempfile::tempfile().unwrap();
    assert!(cancel_event(local, file.as_raw_handle() as usize).is_err());
}

#[test]
fn live_dump_modes_request_distinct_data_with_windows_memory_pressure_protection() {
    let mut selection = StackSelection {
        version: 1,
        size: 48,
        flags: 1,
        reserved: [0; 4],
    };
    assert_eq!(size_of::<StackSelection>(), 48);
    assert_eq!(
        size_of::<LiveDumpRequest>(),
        if cfg!(target_pointer_width = "64") {
            72
        } else {
            44
        }
    );
    let defaults = KernelDumpOptions::default();
    let full = LiveDumpRequest::new(
        KernelDump::Full,
        defaults,
        null_mut(),
        null_mut(),
        &mut selection,
    );
    assert!(full.selection.is_null());
    assert_eq!(
        (full.flags, full.additional_pages),
        (ABORT_IF_MEMORY_PRESSURE, 0)
    );
    let stacks = LiveDumpRequest::new(
        KernelDump::Stacks,
        defaults,
        null_mut(),
        null_mut(),
        &mut selection,
    );
    assert!(std::ptr::eq(stacks.selection, &selection));
    assert_eq!(stacks.flags, ABORT_IF_MEMORY_PRESSURE | SELECTIVE_DUMP);
    assert_eq!(KernelDump::Stacks.filename(), "KernelStacks.dmp");
    for bits in 0..16 {
        let options = KernelDumpOptions::from_bits(bits).unwrap();
        let pressure = if options.abort_on_pressure { 0x08 } else { 0 };
        let full = LiveDumpRequest::new(
            KernelDump::Full,
            options,
            null_mut(),
            null_mut(),
            &mut selection,
        );
        assert_eq!(
            full.flags,
            pressure | if options.user_pages { 0x04 } else { 0 }
        );
        let additional = match (options.hypervisor_pages, options.nonessential_pages) {
            (true, true) => 3,
            (true, false) => 1,
            (false, _) => 0,
        };
        assert_eq!(full.additional_pages, additional);
        assert!(full.selection.is_null());
        let stacks = LiveDumpRequest::new(
            KernelDump::Stacks,
            options,
            null_mut(),
            null_mut(),
            &mut selection,
        );
        assert!(std::ptr::eq(stacks.selection, &selection));
        assert_eq!(
            (stacks.flags, stacks.additional_pages),
            (pressure | 0x10, 0)
        );
    }
}
