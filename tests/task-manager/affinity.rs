use super::*;

#[test]
fn group_affinity_round_trips_the_current_process_without_changing_its_mask() {
    let process = unsafe { GetCurrentProcess() };
    let before = read_affinity(process).unwrap();
    let groups = processor_groups().unwrap();
    assert_eq!(before.Mask & !groups[before.Group as usize], 0);
    apply_affinity(process, before.Group, before.Mask).unwrap();
    let after = read_affinity(process).unwrap();
    assert_eq!((before.Group, before.Mask), (after.Group, after.Mask));
    assert!(apply_affinity(process, u16::MAX, before.Mask).is_err());
    assert!(apply_affinity(process, before.Group, 0).is_err());
}

#[test]
fn group_picker_switches_available_processors_and_preserves_each_groups_selection() {
    let mut masks = Masks {
        current: 3,
        system: 15,
        groups: vec![15, 240],
        selections: vec![3, 240],
        group: 0,
    };
    let template = affinity_template(255);
    let window = unsafe {
        CreateDialogIndirectParamW(
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()),
            template.as_ptr().cast(),
            null_mut(),
            Some(affinity_proc),
            &mut masks as *mut Masks as LPARAM,
        )
    };
    assert!(!window.is_null());
    let combo = unsafe { GetDlgItem(window, GROUP_PICKER) };
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, 1, 0);
        SendMessageW(
            window,
            WM_COMMAND,
            GROUP_PICKER as usize | (CBN_SELCHANGE as usize) << 16,
            combo as LPARAM,
        );
    }
    assert_eq!((masks.group, masks.system, masks.current), (1, 240, 240));
    assert_eq!(
        unsafe { IsDlgButtonChecked(window, CPU_FIRST as i32) },
        BST_UNCHECKED
    );
    assert_eq!(
        unsafe { IsDlgButtonChecked(window, CPU_FIRST as i32 + 4) },
        BST_CHECKED
    );
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
        SendMessageW(
            window,
            WM_COMMAND,
            GROUP_PICKER as usize | (CBN_SELCHANGE as usize) << 16,
            combo as LPARAM,
        );
    }
    assert_eq!((masks.group, masks.current), (0, 3));
    unsafe { DestroyWindow(window) };
}
