//! Classify background images using the installed system directory and Windows
//! Resource Protection. This is a display heuristic, not an authorization check.
use crate::win::{QuerySystem, from_wide, known_folder, system_information_query, wide};
use std::{
    mem::size_of,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::UNICODE_STRING,
    Storage::FileSystem::QueryDosDeviceW,
    System::{
        ApplicationInstallationAndServicing::SfcIsFileProtected,
        Diagnostics::ToolHelp::PROCESSENTRY32W,
    },
    UI::Shell::{FOLDERID_System, FOLDERID_SystemX86},
};

pub(super) struct Classifier {
    system: Option<PathBuf>,
    native: Option<PathBuf>,
    system_x86: Option<PathBuf>,
    native_x86: Option<PathBuf>,
    query: Option<QuerySystem>,
}

impl Classifier {
    pub fn new() -> Self {
        let system = known_folder(&FOLDERID_System);
        let to_native = |path: &Path| {
            let path = path.to_str()?;
            let (drive, tail) = path.split_once(':')?;
            let mut buffer = [0u16; 1024];
            if unsafe {
                QueryDosDeviceW(
                    wide(&format!("{drive}:")).as_ptr(),
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                )
            } == 0
            {
                return None;
            }
            Some(PathBuf::from(format!("{}{tail}", from_wide(&buffer))))
        };
        let native = system.as_deref().and_then(to_native);
        let system_x86 = known_folder(&FOLDERID_SystemX86);
        let native_x86 = system_x86.as_deref().and_then(to_native);
        Self {
            system,
            native,
            system_x86,
            native_x86,
            query: system_information_query(),
        }
    }

    pub fn is_system_component(
        &self,
        entry: &PROCESSENTRY32W,
        session: Option<u32>,
        identity: Option<&str>,
    ) -> bool {
        let pid = entry.th32ProcessID;
        let name = from_wide(&entry.szExeFile);
        if pid == 4
            || (entry.th32ParentProcessID == 4
                && ["Registry", "Memory Compression", "Secure System"]
                    .iter()
                    .any(|n| name.eq_ignore_ascii_case(n)))
        {
            return true;
        }
        // Outside session 0, ordinary utilities and background apps can also
        // be protected Windows files. Only session infrastructure belongs here.
        let session_host = [
            "csrss.exe",
            "winlogon.exe",
            "dwm.exe",
            "fontdrvhost.exe",
            "svchost.exe",
            "sihost.exe",
            "taskhostw.exe",
            "RuntimeBroker.exe",
        ]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n));
        let Some(system) = self.system.as_deref() else {
            return false;
        };
        let native_image;
        let (image, parent, alternate) =
            if let Some(path) = identity.filter(|s| Path::new(s).is_absolute()) {
                (Path::new(path), system, self.system_x86.as_deref())
            } else {
                let Some(path) = self.query.and_then(|query| process_image(query, pid)) else {
                    return false;
                };
                native_image = path;
                let Some(parent) = self.native.as_deref() else {
                    return false;
                };
                (native_image.as_path(), parent, self.native_x86.as_deref())
            };
        if image
            .file_name()
            .is_none_or(|file| !file.eq_ignore_ascii_case(&name))
        {
            return false;
        }
        let installed = if (session == Some(0) || session_host)
            && image
                .parent()
                .is_some_and(|dir| dir.as_os_str().eq_ignore_ascii_case(parent.as_os_str()))
        {
            system.join(name)
        } else if (session == Some(0) || session_host)
            && image
                .parent()
                .zip(alternate)
                .is_some_and(|(dir, other)| dir.as_os_str().eq_ignore_ascii_case(other.as_os_str()))
        {
            let Some(system) = self.system_x86.as_deref() else {
                return false;
            };
            system.join(name)
        } else {
            let Some(base) = parent.parent().map(|p| p.join("SystemApps")) else {
                return false;
            };
            let Some(relative) = under_directory(image, &base) else {
                return false;
            };
            if !relative
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                return false;
            }
            let Some(windows) = system.parent() else {
                return false;
            };
            windows.join("SystemApps").join(relative)
        };
        unsafe { SfcIsFileProtected(null_mut(), wide(&installed.to_string_lossy()).as_ptr()) != 0 }
    }
}

fn under_directory(image: &Path, directory: &Path) -> Option<PathBuf> {
    let mut components = image.components();
    for expected in directory.components() {
        if !components
            .next()?
            .as_os_str()
            .eq_ignore_ascii_case(expected.as_os_str())
        {
            return None;
        }
    }
    let relative = components.as_path();
    (!relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_))))
    .then(|| relative.to_path_buf())
}

// SystemProcessIdInformation can supply the NT image path even when opening
// a limited-query process handle is denied. An unsupported result is unknown.
fn process_image(query: QuerySystem, pid: u32) -> Option<PathBuf> {
    #[repr(C)]
    struct Image {
        pid: usize,
        path: UNICODE_STRING,
    }
    let mut buffer = vec![0u16; 32767];
    let mut image = Image {
        pid: pid as usize,
        path: UNICODE_STRING {
            Length: 0,
            MaximumLength: (buffer.len() * 2) as u16,
            Buffer: buffer.as_mut_ptr(),
        },
    };
    let status = unsafe {
        query(
            88,
            (&mut image as *mut Image).cast(),
            size_of::<Image>() as u32,
            null_mut(),
        )
    };
    let n = image.path.Length as usize;
    if status < 0
        || image.path.Buffer != buffer.as_mut_ptr()
        || n == 0
        || !n.is_multiple_of(2)
        || n / 2 > buffer.len()
    {
        return None;
    }
    Some(PathBuf::from(from_wide(&buffer[..n / 2])))
}

#[cfg(test)]
#[path = "../../../tests/task-manager/components.rs"]
mod tests;
