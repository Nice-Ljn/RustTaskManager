use crate::win::{from_wide, wide};
use quick_xml::{Reader, events::Event};
use std::{
    fs::File,
    io::Read,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    ptr::null_mut,
};
use windows::Win32::{
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile, STGM_READ,
    },
    UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
};
use windows::core::{Interface, PCWSTR};
use windows_sys::Win32::{
    Foundation::ERROR_INSUFFICIENT_BUFFER,
    Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
};

pub(super) struct Target {
    pub path: PathBuf,
    pub command: String,
}
struct Com(bool);
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Read a shortcut without resolving it, contacting its target, or executing it.
pub(super) fn shortcut(path: &Path) -> Option<Target> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x80010106u32 as i32 {
        return None;
    }
    let _com = Com(hr.is_ok());
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = link.cast().ok()?;
    let encoded: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe { file.Load(PCWSTR(encoded.as_ptr()), STGM_READ) }.ok()?;
    let mut target = vec![0; 32768];
    unsafe { link.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as u32) }.ok()?;
    let mut arguments = vec![0; 32768];
    unsafe { link.GetArguments(&mut arguments) }.ok()?;
    make_target(PathBuf::from(from_wide(&target)), &from_wide(&arguments))
}
fn make_target(path: PathBuf, args: &str) -> Option<Target> {
    if !path.is_absolute() {
        return None;
    }
    let command = format!(
        "\"{}\"{}{}",
        path.display(),
        if args.is_empty() { "" } else { " " },
        args
    );
    Some(Target { path, command })
}

pub(super) fn package(family: &str, task: &str) -> Option<Target> {
    package_manifest(family, |folder, _, xml| {
        let (exe, args) = manifest_target(xml, task)?;
        let relative = Path::new(&exe);
        relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            .then(|| make_target(folder.join(relative), &args))
            .flatten()
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TaskKind {
    FullTrust,
    Uwp,
    Unspecified,
}

pub(super) fn task_kind(family: &str, task: &str) -> Option<TaskKind> {
    package_manifest(family, |_, _, xml| manifest_kind(xml, task))
}

fn manifest_kind(xml: &str, task: &str) -> Option<TaskKind> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let (mut application, mut extension) = (None, None);
    let mut found = None;
    for _ in 0..32768 {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                let attr = |name: &[u8]| {
                    tag.try_get_attribute(name).ok().flatten().and_then(|a| {
                        a.decode_and_unescape_value(reader.decoder())
                            .ok()
                            .map(|s| s.into_owned())
                    })
                };
                let kind = |entry: &str| match entry {
                    "Windows.FullTrustApplication" => TaskKind::FullTrust,
                    "" => TaskKind::Unspecified,
                    _ => TaskKind::Uwp,
                };
                match tag.local_name().as_ref() {
                    b"Application" => {
                        application = Some(
                            attr(b"EntryPoint")
                                .as_deref()
                                .map(kind)
                                .unwrap_or(TaskKind::Unspecified),
                        )
                    }
                    b"Extension" => {
                        extension = application
                            .filter(|_| attr(b"Category").as_deref() == Some("windows.startupTask"))
                            .map(|parent| {
                                attr(b"EntryPoint").as_deref().map(kind).unwrap_or(parent)
                            })
                    }
                    b"StartupTask"
                        if extension.is_some() && attr(b"TaskId").as_deref() == Some(task) =>
                    {
                        if found.is_some() {
                            return None;
                        }
                        found = extension;
                    }
                    _ => {}
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"Application" => application = None,
                b"Extension" => extension = None,
                _ => {}
            },
            Event::Eof => return found,
            Event::DocType(_) => return None,
            _ => {}
        }
    }
    None
}

pub(crate) fn package_icon_identity(family: &str, task: &str) -> Option<String> {
    package_manifest(family, |_, _, xml| {
        manifest_labels(xml, task).map(|(id, _)| format!("{family}!{id}"))
    })
}

pub(super) fn package_name(family: &str, task: &str) -> Option<std::sync::Arc<str>> {
    package_manifest(family, |_, full_name, xml| {
        let (id, display) = manifest_labels(xml, task)?;
        display
            .as_deref()
            .and_then(|s| task_label(full_name, s))
            .map(Into::into)
            .or_else(|| crate::win::identity::app_name(&format!("{family}!{id}")))
    })
}

fn task_label(package: &str, value: &str) -> Option<String> {
    let value = value.trim();
    let Some(key) = value.strip_prefix("ms-resource:") else {
        return (!value.is_empty()).then(|| value.to_owned());
    };
    let reference = if key.starts_with("//") {
        value.to_owned()
    } else if key.starts_with('/') {
        format!("ms-resource://{key}")
    } else {
        format!("ms-resource:///Resources/{key}")
    };
    crate::win::identity::indirect_name(&format!("@{{{package}?{reference}}}"))
}

pub(super) fn package_publisher(family: &str) -> Option<std::sync::Arc<str>> {
    package_manifest(family, |_, full_name, xml| {
        task_label(full_name, &manifest_publisher(xml)?).map(Into::into)
    })
}

fn manifest_publisher(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut stack = Vec::new();
    for _ in 0..32768 {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                if stack.len() == 2
                    && stack[0] == b"Package"
                    && stack[1] == b"Properties"
                    && tag.local_name().as_ref() == b"PublisherDisplayName"
                {
                    let text = reader.read_text(tag.name()).ok()?;
                    return quick_xml::escape::unescape(&text)
                        .ok()
                        .map(|s| s.into_owned());
                }
                if stack.len() >= 64 {
                    return None;
                }
                stack.push(tag.local_name().as_ref().to_vec());
            }
            Event::End(_) => {
                stack.pop()?;
            }
            Event::DocType(_) | Event::Eof => return None,
            _ => {}
        }
    }
    None
}

fn package_manifest<T>(
    family: &str,
    mut select: impl FnMut(&Path, &str, &str) -> Option<T>,
) -> Option<T> {
    let family = wide(family);
    let (mut count, mut length) = (0, 0);
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        )
    } != ERROR_INSUFFICIENT_BUFFER
        || count > 256
        || length > 1_048_576
    {
        return None;
    }
    let mut names = vec![null_mut(); count as usize];
    let mut buffer = vec![0; length as usize];
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    } != 0
    {
        return None;
    }
    for name in names.into_iter().take(count as usize) {
        let mut length = 0;
        if unsafe { GetPackagePathByFullName(name, &mut length, null_mut()) }
            != ERROR_INSUFFICIENT_BUFFER
            || length > 32768
        {
            continue;
        }
        let mut path = vec![0; length as usize];
        if unsafe { GetPackagePathByFullName(name, &mut length, path.as_mut_ptr()) } != 0 {
            continue;
        }
        let folder = PathBuf::from(from_wide(&path));
        let mut xml = String::new();
        if File::open(folder.join("AppxManifest.xml"))
            .and_then(|file| file.take(2_097_153).read_to_string(&mut xml))
            .is_err()
            || xml.len() > 2_097_152
        {
            continue;
        }
        if let Some(result) = select(&folder, &unsafe { crate::win::owned_wide(name) }, &xml) {
            return Some(result);
        }
    }
    None
}

fn manifest_labels(xml: &str, task: &str) -> Option<(String, Option<String>)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut application = None;
    let mut startup_extension = false;
    for _ in 0..32768 {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => {
                let attribute = |key: &[u8]| {
                    tag.attributes().find_map(|a| {
                        let a = a.ok()?;
                        (a.key.local_name().as_ref() == key)
                            .then(|| {
                                a.decode_and_unescape_value(reader.decoder())
                                    .ok()
                                    .map(|s| s.into_owned())
                            })
                            .flatten()
                    })
                };
                match tag.local_name().as_ref() {
                    b"Application" => application = attribute(b"Id"),
                    b"Extension" => {
                        startup_extension =
                            attribute(b"Category").as_deref() == Some("windows.startupTask")
                    }
                    b"StartupTask"
                        if startup_extension && attribute(b"TaskId").as_deref() == Some(task) =>
                    {
                        return Some((application?, attribute(b"DisplayName")));
                    }
                    _ => {}
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"Application" => application = None,
                b"Extension" => startup_extension = false,
                _ => {}
            },
            Event::Eof | Event::DocType(_) => return None,
            _ => {}
        }
    }
    None
}

fn manifest_target(xml: &str, task: &str) -> Option<(String, String)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut application = None;
    let mut extension = None;
    let mut depth = 0usize;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => {
                let mut exe = None;
                let mut args = String::new();
                let mut category = None;
                let mut id = None;
                for attr in tag.attributes() {
                    let attr = attr.ok()?;
                    let value = attr
                        .decode_and_unescape_value(reader.decoder())
                        .ok()?
                        .into_owned();
                    match attr.key.local_name().as_ref() {
                        b"Executable" => exe = Some(value),
                        b"Arguments" => args = value,
                        b"Category" => category = Some(value),
                        b"TaskId" => id = Some(value),
                        _ => {}
                    }
                }
                match tag.local_name().as_ref() {
                    b"Application" => application = exe,
                    b"Extension" => {
                        extension = if category.as_deref() == Some("windows.startupTask") {
                            exe.or_else(|| application.clone()).map(|exe| (exe, args))
                        } else {
                            None
                        }
                    }
                    b"StartupTask" if id.as_deref() == Some(task) => return extension,
                    _ => {}
                }
                // Bound the number of tags as well as the input file size.
                depth += 1;
                if depth > 32768 {
                    return None;
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"Application" => application = None,
                b"Extension" => extension = None,
                _ => {}
            },
            Event::DocType(_) | Event::Eof => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/startup_targets.rs"]
mod tests;
