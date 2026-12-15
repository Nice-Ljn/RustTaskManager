use super::*;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

#[test]
fn live_details_read_the_current_process_command_and_counters() {
    let process = unsafe { GetCurrentProcess() };
    let metrics = read(process, owner(process));
    assert!(metrics.owner.is_some());
    assert!(metrics.working_set.is_some_and(|bytes| bytes > 0));
    assert!(metrics.extended.cycles.is_some_and(|cycles| cycles > 0));
    assert!(metrics.extended.io.is_some());
    assert!(metrics.extended.elevated.is_some());
    assert_eq!(metrics.extended.protection, Some("无"));
    assert!(metrics.extended.dpi_awareness.is_some());
    assert_eq!(metrics.extended.dep, Some(true));
    assert!(metrics.extended.in_job.is_some());
    assert!(metrics.extended.xfg.is_some());
    for (flags, label) in [
        (0, "已禁用"),
        (1, "仅限兼容模块"),
        (3, "仅限兼容模块(审核模式)"),
        (16, "所有模块"),
        (19, "所有模块(审核模式)"),
    ] {
        assert_eq!(shadow_stack_label(flags), label);
    }
    assert_eq!(xfg_label(0x10), "已禁用");
    assert_eq!(xfg_label(0x08), "已启用");
    assert_eq!(xfg_label(0x19), "已启用(审核模式)");
    assert_eq!(
        metrics
            .extended
            .private_working_set
            .zip(metrics.extended.shared_working_set)
            .map(|(private, shared)| private + shared),
        metrics.working_set
    );
    assert!(image_path(process).unwrap().ends_with(".exe"));
    assert!(!immersive(process));
    let command = command_line(process).unwrap();
    assert!(command.contains("rust_task_manager"));
}

#[test]
fn working_set_delta_retains_decreases_and_missing_baselines() {
    assert_eq!(working_set_delta(Some(4096), Some(8192)), Some(-4096));
    assert_eq!(working_set_delta(Some(8192), Some(4096)), Some(4096));
    assert_eq!(working_set_delta(Some(8192), None), None);
    assert_eq!(working_set_delta(Some(u64::MAX), Some(0)), None);
}

#[test]
fn command_decoder_rejects_pointers_outside_the_returned_buffer() {
    let mut buffer = vec![0usize; 32];
    let length = std::mem::size_of_val(buffer.as_slice());
    let text = "测试 \"file path\"".encode_utf16().collect::<Vec<_>>();
    let address = unsafe {
        buffer
            .as_mut_ptr()
            .cast::<u8>()
            .add(size_of::<UNICODE_STRING>())
            .cast::<u16>()
    };
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), address, text.len());
        buffer
            .as_mut_ptr()
            .cast::<UNICODE_STRING>()
            .write(UNICODE_STRING {
                Length: (text.len() * 2) as u16,
                MaximumLength: (text.len() * 2) as u16,
                Buffer: address,
            });
    }
    assert_eq!(
        decode_command(&buffer, length).as_deref(),
        Some("测试 \"file path\"")
    );
    unsafe {
        (*buffer.as_mut_ptr().cast::<UNICODE_STRING>()).Buffer = std::ptr::dangling_mut();
    }
    assert!(decode_command(&buffer, length).is_none());
    assert!(decode_command(&buffer, 1).is_none());
}
