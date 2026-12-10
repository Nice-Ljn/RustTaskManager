use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows_sys::Win32::System::Registry::*;

use crate::win::{from_wide, wide};

pub(super) struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    pub(super) fn open(root: HKEY, path: &str, access: u32) -> io::Result<Self> {
        let mut key = null_mut();
        result(unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, access, &mut key) })?;
        Ok(Self(key))
    }

    pub(super) fn create(root: HKEY, path: &str) -> io::Result<Self> {
        let mut key = null_mut();
        result(unsafe {
            RegCreateKeyExW(
                root,
                wide(path).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_WOW64_64KEY,
                null(),
                &mut key,
                null_mut(),
            )
        })?;
        Ok(Self(key))
    }

    pub(super) fn remove_value(&self, name: &str) -> io::Result<()> {
        let code = unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        if code == 2 { Ok(()) } else { result(code) }
    }

    pub(super) fn read(
        &self,
        name: &str,
        flags: REG_ROUTINE_FLAGS,
        buffer: &mut [u8],
    ) -> io::Result<usize> {
        let mut size = buffer.len() as u32;
        result(unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                flags,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        })?;
        Ok(size as usize)
    }

    pub(super) fn write(&self, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> io::Result<()> {
        result(unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                kind,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        })
    }

    pub(super) fn each_name(&self, subkeys: bool, mut visit: impl FnMut(String)) -> io::Result<()> {
        let mut name = vec![0u16; if subkeys { 256 } else { 1024 }];
        for index in 0..4096 {
            let mut length = name.len() as u32;
            let status = unsafe {
                if subkeys {
                    RegEnumKeyExW(
                        self.0,
                        index,
                        name.as_mut_ptr(),
                        &mut length,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                } else {
                    RegEnumValueW(
                        self.0,
                        index,
                        name.as_mut_ptr(),
                        &mut length,
                        null(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                }
            };
            match status {
                0 => visit(from_wide(&name[..length as usize])),
                ERROR_MORE_DATA => continue,
                ERROR_NO_MORE_ITEMS => break,
                error => return result(error),
            }
        }
        Ok(())
    }
}

fn result(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}
