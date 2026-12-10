use super::{check_critical, live_process, push_dword, push_text};
use crate::model::ProcessId;
use crate::win::{self, wide};
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::SystemInformation::{
    GROUP_AFFINITY, GROUP_RELATIONSHIP, GetLogicalProcessorInformationEx, PROCESSOR_GROUP_INFO,
    RelationGroup, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, CheckDlgButton, IsDlgButtonChecked,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CPU_FIRST: u16 = 500;
const GROUP_PICKER: i32 = 600;
const ALL_CPUS: i32 = 601;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        class: i32,
        data: *mut std::ffi::c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn NtSetInformationProcess(
        process: HANDLE,
        class: i32,
        data: *const std::ffi::c_void,
        length: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

struct Masks {
    current: usize,
    system: usize,
    groups: Vec<usize>,
    selections: Vec<usize>,
    group: u16,
}

pub fn affinity_dialog(instance: HINSTANCE, owner: HWND, id: ProcessId) -> io::Result<bool> {
    let affinity = query_affinity(id)?;
    let groups = processor_groups()?;
    let system = *groups
        .get(usize::from(affinity.Group))
        .ok_or_else(|| io::Error::other(crate::i18n::text("进程所在的处理器组已不可用")))?;
    let mut selections = groups.clone();
    selections[usize::from(affinity.Group)] = affinity.Mask & system;
    let mut masks = Masks {
        current: affinity.Mask & system,
        system,
        groups,
        selections,
        group: affinity.Group,
    };
    let template = affinity_template(masks.groups.iter().fold(0, |all, mask| all | mask));
    let changed = unsafe {
        DialogBoxIndirectParamW(
            instance,
            template.as_ptr().cast(),
            owner,
            Some(affinity_proc),
            &mut masks as *mut _ as LPARAM,
        )
    };
    match changed {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(false),
        _ if (masks.group, masks.current) == (affinity.Group, affinity.Mask) => Ok(false),
        _ => super::privileged::Action::Affinity(id, masks.group, masks.current).run(owner),
    }
}

pub(super) fn query_affinity(id: ProcessId) -> io::Result<GROUP_AFFINITY> {
    let read = |access| read_affinity(live_process(id, access)?.as_raw_handle());
    match read(0) {
        Err(e) if e.raw_os_error() == Some(5) => read(PROCESS_QUERY_INFORMATION),
        result => result,
    }
}

fn read_affinity(process: HANDLE) -> io::Result<GROUP_AFFINITY> {
    let mut affinity = GROUP_AFFINITY::default();
    let mut returned = 0;
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            21,
            (&mut affinity as *mut GROUP_AFFINITY).cast(),
            size_of::<GROUP_AFFINITY>() as u32,
            &mut returned,
        )
    };
    nt_result(status)?;
    if returned as usize != size_of::<GROUP_AFFINITY>() || affinity.Mask == 0 {
        return Err(io::Error::other(crate::i18n::text(
            "Windows 未返回有效的进程关联性",
        )));
    }
    Ok(affinity)
}

fn apply_affinity(process: HANDLE, group: u16, mask: usize) -> io::Result<()> {
    let groups = processor_groups()?;
    if mask == 0
        || groups
            .get(usize::from(group))
            .is_none_or(|available| mask & !available != 0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("所选处理器已不可用，请重新打开关联性设置"),
        ));
    }
    let affinity = GROUP_AFFINITY {
        Mask: mask,
        Group: group,
        ..GROUP_AFFINITY::default()
    };
    // ProcessAffinityMask accepts GROUP_AFFINITY, including its processor group, on Windows 11.
    nt_result(unsafe {
        NtSetInformationProcess(
            process,
            21,
            (&affinity as *const GROUP_AFFINITY).cast(),
            size_of::<GROUP_AFFINITY>() as u32,
        )
    })
}

pub(crate) fn apply_affinity_action(id: ProcessId, group: u16, mask: usize) -> io::Result<()> {
    let process = live_process(id, PROCESS_SET_INFORMATION)?;
    check_critical(&process)?;
    apply_affinity(process.as_raw_handle(), group, mask)
}

fn nt_result(status: i32) -> io::Result<()> {
    if status >= 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ))
    }
}

fn processor_groups() -> io::Result<Vec<usize>> {
    let mut bytes = 0;
    unsafe { GetLogicalProcessorInformationEx(RelationGroup, null_mut(), &mut bytes) };
    if bytes == 0 || bytes > 1024 * 1024 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetLogicalProcessorInformationEx(RelationGroup, buffer.as_mut_ptr().cast(), &mut bytes)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let offset = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous)
        + offset_of!(GROUP_RELATIONSHIP, GroupInfo);
    if bytes as usize > std::mem::size_of_val(buffer.as_slice()) || (bytes as usize) < offset {
        return Err(io::Error::other(crate::i18n::text("无效的处理器组信息")));
    }
    let pointer = buffer.as_ptr().cast::<u8>();
    let count = unsafe {
        pointer
            .add(offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous) + 2)
            .cast::<u16>()
            .read_unaligned()
    } as usize;
    if count == 0 || offset + count * size_of::<PROCESSOR_GROUP_INFO>() > bytes as usize {
        return Err(io::Error::other(crate::i18n::text("无效的处理器组数量")));
    }
    let groups = unsafe {
        std::slice::from_raw_parts(pointer.add(offset).cast::<PROCESSOR_GROUP_INFO>(), count)
    };
    Ok(groups
        .iter()
        .map(|group| group.ActiveProcessorMask)
        .collect())
}

fn affinity_template(mask: usize) -> Vec<u32> {
    let count = mask.count_ones() as u16;
    let buttons_y = 62 + count.div_ceil(4) * 13;
    let mut words = Vec::new();
    push_dword(
        &mut words,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_SETFONT as u32,
    );
    push_dword(&mut words, 0);
    words.extend([count + 5, 0, 0, 218, buttons_y + 22, 0, 0]);
    push_text(&mut words, crate::i18n::text("设置处理器关联性"));
    words.push(9);
    push_text(&mut words, "Segoe UI");
    let child = WS_CHILD | WS_VISIBLE;
    let mut item =
        |style: u32, [x, y, width, height]: [u16; 4], id: u16, class: u16, text: &str| {
            if words.len() % 2 != 0 {
                words.push(0);
            }
            push_dword(&mut words, style);
            push_dword(&mut words, 0);
            words.extend([x, y, width, height, id, 0xffff, class]);
            push_text(&mut words, text);
            words.push(0);
        };
    item(
        child,
        [8, 8, 200, 12],
        0xffff,
        0x82,
        crate::i18n::text("选择允许此进程使用的逻辑处理器。"),
    );
    item(
        child | WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        [8, 23, 200, 120],
        GROUP_PICKER as u16,
        0x85,
        "",
    );
    item(
        child | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        [8, 42, 200, 12],
        ALL_CPUS as u16,
        0x80,
        crate::i18n::text("所有处理器"),
    );
    for (index, bit) in mask_bits(mask).enumerate() {
        let index = index as u16;
        item(
            child | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            [8 + index % 4 * 52, 57 + index / 4 * 13, 50, 12],
            CPU_FIRST + bit,
            0x80,
            &format!("CPU {bit}"),
        );
    }
    item(
        child | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        [104, buttons_y, 50, 14],
        IDOK as u16,
        0x80,
        crate::i18n::text("确定"),
    );
    item(
        child | WS_TABSTOP,
        [160, buttons_y, 50, 14],
        IDCANCEL as u16,
        0x80,
        crate::i18n::text("取消"),
    );
    words
        .chunks(2)
        .map(|word| u32::from(word[0]) | u32::from(*word.get(1).unwrap_or(&0)) << 16)
        .collect()
}

fn mask_bits(mask: usize) -> impl Iterator<Item = u16> {
    (0..usize::BITS as u16).filter(move |&bit| mask & (1 << bit) != 0)
}

unsafe extern "system" fn affinity_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        let masks = unsafe { &*(lparam as *const Masks) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, lparam) };
        let combo = unsafe { GetDlgItem(window, GROUP_PICKER) };
        for group in 0..masks.groups.len() {
            unsafe {
                SendMessageW(
                    combo,
                    CB_ADDSTRING,
                    0,
                    wide(&crate::local_format!(
                        "处理器组 {group}",
                        "處理器組 {group}",
                        "Processor group {group}"
                    ))
                    .as_ptr() as LPARAM,
                )
            };
        }
        unsafe { SendMessageW(combo, CB_SETCURSEL, masks.group as usize, 0) };
        update_checks(window, masks);
        return 1;
    }
    if msg != WM_COMMAND {
        return 0;
    }
    match (wparam & 0xffff) as i32 {
        GROUP_PICKER if (wparam >> 16) as u32 == CBN_SELCHANGE => {
            let masks = unsafe { &mut *(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Masks) };
            let group =
                unsafe { SendMessageW(GetDlgItem(window, GROUP_PICKER), CB_GETCURSEL, 0, 0) };
            if let Some(&system) = masks.groups.get(group as usize) {
                masks.selections[masks.group as usize] = selected_mask(window, masks.system);
                masks.group = group as u16;
                masks.system = system;
                masks.current = masks.selections[group as usize];
                update_checks(window, masks);
            }
        }
        ALL_CPUS => {
            let masks = unsafe { &mut *(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Masks) };
            masks.current = if unsafe { IsDlgButtonChecked(window, ALL_CPUS) } == BST_CHECKED {
                masks.system
            } else {
                0
            };
            update_checks(window, masks);
        }
        IDOK => {
            let masks = unsafe { &mut *(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Masks) };
            let selected = selected_mask(window, masks.system);
            if selected == 0 {
                win::message(
                    window,
                    crate::i18n::text("请选择至少一个逻辑处理器。"),
                    true,
                );
            } else {
                masks.current = selected;
                unsafe { EndDialog(window, 1) };
            }
        }
        IDCANCEL => {
            unsafe { EndDialog(window, 0) };
        }
        id if (i32::from(CPU_FIRST)..i32::from(CPU_FIRST) + usize::BITS as i32).contains(&id) => {
            let masks = unsafe { &mut *(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Masks) };
            masks.current = selected_mask(window, masks.system);
            unsafe {
                CheckDlgButton(
                    window,
                    ALL_CPUS,
                    if masks.current == masks.system {
                        BST_CHECKED
                    } else {
                        BST_UNCHECKED
                    },
                )
            };
        }
        _ => return 0,
    }
    1
}

fn selected_mask(window: HWND, system: usize) -> usize {
    mask_bits(system)
        .filter(
            |&bit| unsafe { IsDlgButtonChecked(window, i32::from(CPU_FIRST + bit)) } == BST_CHECKED,
        )
        .fold(0, |mask, bit| mask | (1 << bit))
}

fn update_checks(window: HWND, masks: &Masks) {
    for bit in 0..usize::BITS as u16 {
        let id = i32::from(CPU_FIRST + bit);
        let control = unsafe { GetDlgItem(window, id) };
        if control.is_null() {
            continue;
        }
        unsafe {
            EnableWindow(control, i32::from(masks.system & (1usize << bit) != 0));
            CheckDlgButton(
                window,
                id,
                if masks.current & (1usize << bit) != 0 {
                    BST_CHECKED
                } else {
                    BST_UNCHECKED
                },
            );
        }
    }
    unsafe {
        CheckDlgButton(
            window,
            ALL_CPUS,
            if masks.current == masks.system {
                BST_CHECKED
            } else {
                BST_UNCHECKED
            },
        )
    };
}

#[cfg(test)]
#[path = "../../../tests/task-manager/affinity.rs"]
mod tests;
