use crate::win::{from_wide, owned_wide, wide};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    NetworkManagement::NetManagement::{
        NetApiBufferFree, NetUserGetInfo, USER_INFO_10, USER_INFO_24,
    },
    System::WindowsProgramming::GetComputerNameW,
};

pub(super) fn computer_name() -> String {
    let mut name = [0; 16];
    let mut size = name.len() as u32;
    if unsafe { GetComputerNameW(name.as_mut_ptr(), &mut size) } == 0 {
        return String::new();
    }
    from_wide(&name[..size as usize])
}

pub(super) fn display(user: &str, domain: &str, computer: &str, full: bool) -> String {
    if domain.is_empty() {
        return user.to_owned();
    }
    if !domain.eq_ignore_ascii_case(computer) {
        return if full {
            format!("{domain}\\{user}")
        } else {
            user.to_owned()
        };
    }
    let user_wide = wide(user);
    let principal = local_info(&user_wide, 24);
    let full_name = full.then(|| local_info(&user_wide, 10)).flatten();
    local_display(user, principal.as_deref(), full_name.as_deref())
}

fn local_display(user: &str, principal: Option<&str>, full_name: Option<&str>) -> String {
    let short = principal.filter(|s| !s.is_empty()).unwrap_or(user);
    match full_name.filter(|s| !s.is_empty()) {
        Some(name) => format!("{name} ({short})"),
        None => short.to_owned(),
    }
}

fn local_info(user: &[u16], level: u32) -> Option<String> {
    let mut buffer = null_mut();
    if unsafe { NetUserGetInfo(null(), user.as_ptr(), level, &mut buffer) } != 0 || buffer.is_null()
    {
        return None;
    }
    // NetUserGetInfo owns the returned strings until NetApiBufferFree.
    let text = unsafe {
        match level {
            10 => owned_wide((*buffer.cast::<USER_INFO_10>()).usri10_full_name),
            24 => {
                let info = &*buffer.cast::<USER_INFO_24>();
                if info.usri24_internet_identity != 0 {
                    owned_wide(info.usri24_internet_principal_name)
                } else {
                    String::new()
                }
            }
            _ => unreachable!(),
        }
    };
    unsafe { NetApiBufferFree(buffer.cast()) };
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/session-names.rs"]
mod tests;
