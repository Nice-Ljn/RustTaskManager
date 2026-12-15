use crate::{
    i18n::text,
    win::{SystemLibrary, owned_wide},
};
use std::{borrow::Cow, ptr, sync::OnceLock};
use windows_sys::core::{PCWSTR, w};

pub(super) fn protection_enabled() -> bool {
    windows::Security::EnterpriseData::ProtectionPolicyManager::IsProtectionEnabled()
        .unwrap_or(false)
}

#[repr(C)]
struct EdpContext {
    states: u32,
    count: u32,
    enforcement_identity: PCWSTR,
    // edputil returns a trailing array of string pointers owned by this context.
    enterprise_ids: [PCWSTR; 0],
}

type Read = unsafe extern "system" fn(u32, *mut *mut EdpContext) -> i32;
type Free = unsafe extern "system" fn(*mut EdpContext);

pub(super) fn context(pid: u32, protected: bool) -> Option<Cow<'static, str>> {
    if !protected {
        return Some(Cow::Borrowed(text("不适用")));
    }
    static LIBRARY: OnceLock<Option<SystemLibrary>> = OnceLock::new();
    let lib = LIBRARY
        .get_or_init(|| SystemLibrary::load(w!("edputil.dll")))
        .as_ref()?;
    let read: Read = unsafe { std::mem::transmute(lib.symbol(c"EdpGetContextForProcess")?) };
    let free: Free = unsafe { std::mem::transmute(lib.symbol(c"EdpFreeContext")?) };
    let mut data = ptr::null_mut();
    let result = unsafe { read(pid, &mut data) };
    if data.is_null() {
        return None;
    }
    let label = (result >= 0).then(|| unsafe {
        let header = &*data;
        format_context(header.states, || {
            (0..header.count)
                .map(|i| owned_wide(*header.enterprise_ids.as_ptr().add(i as usize)))
                .collect::<Vec<_>>()
                .join(text("、"))
        })
    });
    unsafe { free(data) };
    label
}

fn format_context(states: u32, identities: impl FnOnce() -> String) -> Cow<'static, str> {
    if states & 1 != 0 {
        return Cow::Borrowed(text("例外"));
    }
    if states == 0 || states & 0x20 != 0 {
        return Cow::Borrowed(text("个人"));
    }
    let policies: Vec<_> = [
        (2, "已启用"),
        (4, "已禁用"),
        (8, "许可"),
        (16, "文件复制例外"),
    ]
    .into_iter()
    .filter(|(flag, _)| states & flag != 0)
    .map(|(_, name)| text(name))
    .collect();
    Cow::Owned(format!("{} ({})", identities(), policies.join(text("、"))))
}

#[cfg(test)]
#[path = "../../../tests/task-manager/enterprise.rs"]
mod tests;
