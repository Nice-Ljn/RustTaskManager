use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::Win32::{
    Foundation::{HANDLE, LocalFree},
    Security::{
        CheckTokenCapability, CopySid, DeriveCapabilitySidsFromName, DuplicateToken, GetLengthSid,
        PSID, SecurityIdentification, TOKEN_DUPLICATE, TOKEN_QUERY, TokenIsAppContainer,
        TokenIsAppSilo,
    },
    System::Threading::OpenProcessToken,
};

use crate::{model::Isolation, win::owned};

pub(super) fn read(process: HANDLE) -> Option<Isolation> {
    let token = open_token(process, TOKEN_QUERY)?;
    let silo = super::details::token_value(token.as_raw_handle(), TokenIsAppSilo)?;
    let container = super::details::token_value(token.as_raw_handle(), TokenIsAppContainer)?;
    Some(classify(silo, container, || {
        has_agentic_capability(process)
    }))
}

fn classify(silo: bool, container: bool, agentic: impl FnOnce() -> bool) -> Isolation {
    match (silo, container) {
        (true, _) => Isolation::Silo,
        (false, false) => Isolation::None,
        (false, true) if agentic() => Isolation::AgenticAppContainer,
        (false, true) => Isolation::AppContainer,
    }
}

fn open_token(process: HANDLE, access: u32) -> Option<OwnedHandle> {
    let mut token = null_mut();
    (unsafe { OpenProcessToken(process, access, &mut token) } != 0)
        .then(|| owned(token).ok())
        .flatten()
}

fn has_agentic_capability(process: HANDLE) -> bool {
    static SID: OnceLock<Option<Vec<u32>>> = OnceLock::new();
    let Some(sid) = SID.get_or_init(agentic_sid) else {
        return false;
    };
    let Some(primary) = open_token(process, TOKEN_QUERY | TOKEN_DUPLICATE) else {
        return false;
    };
    // CheckTokenCapability takes an impersonation token. Only use the copy for this query.
    let mut copy = null_mut();
    if unsafe { DuplicateToken(primary.as_raw_handle(), SecurityIdentification, &mut copy) } == 0 {
        return false;
    }
    let Ok(copy) = owned(copy) else { return false };
    let mut present = 0;
    unsafe {
        CheckTokenCapability(
            copy.as_raw_handle(),
            sid.as_ptr().cast_mut().cast(),
            &mut present,
        ) != 0
            && present != 0
    }
}

fn agentic_sid() -> Option<Vec<u32>> {
    let (mut groups, mut capabilities): (*mut PSID, *mut PSID) = (null_mut(), null_mut());
    let (mut group_count, mut count) = (0, 0);
    unsafe {
        if DeriveCapabilitySidsFromName(
            windows_sys::w!("AgenticAppContainer"),
            &mut groups,
            &mut group_count,
            &mut capabilities,
            &mut count,
        ) == 0
        {
            return None;
        }
        let sid = (count > 0 && !capabilities.is_null())
            .then(|| {
                let length = GetLengthSid(*capabilities);
                let mut words = vec![0u32; (length as usize).div_ceil(4)];
                (CopySid(length, words.as_mut_ptr().cast(), *capabilities) != 0).then_some(words)
            })
            .flatten();
        for (array, length) in [(groups, group_count), (capabilities, count)] {
            if !array.is_null() {
                for index in 0..length as usize {
                    LocalFree(*array.add(index));
                }
                LocalFree(array.cast());
            }
        }
        sid
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/isolation.rs"]
mod tests;
