use super::{Command, Diagnostics, MAX_FILE, MAX_XML, Process};
use quick_xml::{Reader, events::Event};
use std::io;

fn error(position: u64, field: &str, reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        crate::local_format!(
            "启动诊断 XML 第 {position} 字节，{field}：{reason}",
            "啟動診斷 XML 第 {position} 位元組，{field}：{reason}",
            "Startup diagnostics XML at byte {position}, {field}: {reason}"
        ),
    )
}

pub(super) fn decode(bytes: &[u8]) -> io::Result<String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(error(
            0,
            crate::i18n::text("文件"),
            crate::i18n::text("超过大小限制"),
        ));
    }
    let (bytes, utf16) = if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        (rest, Some(true))
    } else if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        (rest, Some(false))
    } else if bytes.starts_with(b"<\0") {
        (bytes, Some(true))
    } else if bytes.starts_with(b"\0<") {
        (bytes, Some(false))
    } else {
        (
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes),
            None,
        )
    };
    if bytes.is_empty() {
        return Err(error(
            0,
            crate::i18n::text("文件"),
            crate::i18n::text("诊断文件为空"),
        ));
    }
    let xml = if let Some(little) = utf16 {
        if !bytes.len().is_multiple_of(2) {
            return Err(error(
                0,
                crate::i18n::text("编码"),
                crate::i18n::text("UTF-16 数据长度不是偶数"),
            ));
        }
        let units = bytes
            .chunks_exact(2)
            .map(|p| {
                if little {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units).map_err(|_| {
            error(
                0,
                crate::i18n::text("编码"),
                crate::i18n::text("UTF-16 数据无效"),
            )
        })?
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|_| {
            error(
                0,
                crate::i18n::text("编码"),
                crate::i18n::text("数据不是有效的 UTF-8 或 UTF-16"),
            )
        })?
    };
    Ok(xml)
}

#[derive(Default)]
struct Element {
    name: String,
    text: String,
    units: Option<String>,
    nested: bool,
    cdata: bool,
}

pub(super) fn parse(xml: &str) -> io::Result<Diagnostics> {
    if xml.len() > MAX_XML {
        return Err(error(
            0,
            crate::i18n::text("文件"),
            crate::i18n::text("解码后超过大小限制"),
        ));
    }
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<Element>::new();
    let mut process: Option<Process> = None;
    let mut has_pid = false;
    let mut process_fields = Vec::<String>::new();
    let mut rows = Vec::new();
    let mut usable = true;
    let mut startup_root = None;
    loop {
        let event = reader.read_event().map_err(|_| {
            error(
                reader.error_position(),
                crate::i18n::text("结构"),
                crate::i18n::text("XML 不完整或格式无效"),
            )
        })?;
        let position = reader.buffer_position();
        match event {
            Event::Start(tag) => {
                if stack.len() >= 32 {
                    return Err(error(
                        position,
                        crate::i18n::text("结构"),
                        crate::i18n::text("嵌套层级超过限制"),
                    ));
                }
                if stack.is_empty()
                    && startup_root
                        .replace(tag.local_name().as_ref() == b"StartupData")
                        .is_some()
                {
                    return Err(error(
                        position,
                        crate::i18n::text("结构"),
                        crate::i18n::text("存在多个根节点"),
                    ));
                }
                if let Some(parent) = stack.last_mut() {
                    parent.nested = true;
                }
                let name = String::from_utf8(tag.local_name().as_ref().to_vec()).map_err(|_| {
                    error(
                        position,
                        crate::i18n::text("节点"),
                        crate::i18n::text("名称编码无效"),
                    )
                })?;
                if process.is_some()
                    && stack.last().is_some_and(|e| e.name == "Process")
                    && process_fields.len() < 16
                {
                    process_fields.push(name.chars().take(48).collect());
                }
                let mut element = Element {
                    name,
                    ..Default::default()
                };
                let is_process = element.name == "Process";
                if is_process {
                    if process.is_some() || rows.len() >= 16384 {
                        return Err(error(
                            position,
                            "Process",
                            crate::i18n::text("进程节点嵌套或数量超过限制"),
                        ));
                    }
                    process = Some(Process::default());
                    has_pid = false;
                    process_fields.clear();
                }
                for attr in tag.attributes() {
                    let attr = attr.map_err(|_| {
                        error(position, &element.name, crate::i18n::text("属性格式无效"))
                    })?;
                    let key = attr.key.local_name();
                    if is_process && process_fields.len() < 16 {
                        process_fields.push(format!(
                            "@{}",
                            String::from_utf8_lossy(key.as_ref())
                                .chars()
                                .take(48)
                                .collect::<String>()
                        ));
                    }
                    if key.as_ref() == b"PID" && is_process {
                        let text =
                            attr.decode_and_unescape_value(reader.decoder())
                                .map_err(|_| {
                                    error(
                                        position,
                                        "Process/PID",
                                        crate::i18n::text("属性编码无效"),
                                    )
                                })?;
                        process.as_mut().unwrap().pid = text.trim().parse().map_err(|_| {
                            error(
                                position,
                                "Process/PID",
                                crate::i18n::text("不是有效的进程 ID"),
                            )
                        })?;
                        has_pid = true;
                    } else if key.as_ref() == b"Units" {
                        element.units = Some(
                            attr.decode_and_unescape_value(reader.decoder())
                                .map_err(|_| {
                                    error(
                                        position,
                                        &element.name,
                                        crate::i18n::text("单位编码无效"),
                                    )
                                })?
                                .into_owned(),
                        );
                    }
                }
                stack.push(element);
            }
            Event::Text(value) => {
                if let Some(element) = stack.last_mut() {
                    element.text.push_str(&value.decode().map_err(|_| {
                        error(position, &element.name, crate::i18n::text("文本编码无效"))
                    })?);
                }
            }
            Event::CData(value) => {
                if let Some(element) = stack.last_mut() {
                    element.cdata = true;
                    element.text.push_str(&value.decode().map_err(|_| {
                        error(position, &element.name, crate::i18n::text("文本编码无效"))
                    })?);
                }
            }
            Event::GeneralRef(value) => {
                let text = value.decode().map_err(|_| {
                    error(
                        position,
                        crate::i18n::text("文本"),
                        crate::i18n::text("实体编码无效"),
                    )
                })?;
                let escaped = format!("&{text};");
                let text = quick_xml::escape::unescape(&escaped).map_err(|_| {
                    error(
                        position,
                        crate::i18n::text("文本"),
                        crate::i18n::text("包含不支持的实体"),
                    )
                })?;
                if let Some(element) = stack.last_mut() {
                    element.text.push_str(&text);
                }
            }
            Event::End(_) => {
                let element = stack.pop().ok_or_else(|| {
                    error(
                        position,
                        crate::i18n::text("结构"),
                        crate::i18n::text("结束节点缺少起始节点"),
                    )
                })?;
                let field = element.name.as_str();
                if let Some(p) = &mut process {
                    if field == "Process" {
                        if p.pid == 0 {
                            if has_pid {
                                // PID 0 is the system idle process, never a startup application.
                                process.take();
                                continue;
                            }
                            return Err(error(
                                position,
                                "Process/PID",
                                &crate::local_format!(
                                    "缺少进程 ID；已见字段：{}",
                                    "缺少處理程序 ID；已見字段：{}",
                                    "Missing process ID. Fields found: {}",
                                    process_fields.join(", ")
                                ),
                            ));
                        }
                        rows.push(process.take().unwrap());
                    } else if stack.last().is_some_and(|e| e.name == "Process") {
                        if element.nested
                            && matches!(field, "PID" | "ParentPID" | "CpuUsage" | "DiskUsage")
                        {
                            return Err(error(
                                position,
                                field,
                                crate::i18n::text("不能将包含子节点的数据当作数值"),
                            ));
                        }
                        let text = element.text.trim();
                        match field {
                            "PID" => {
                                let value = text.parse().map_err(|_| {
                                    error(position, field, crate::i18n::text("不是有效的进程 ID"))
                                })?;
                                if p.pid != 0 && p.pid != value {
                                    return Err(error(
                                        position,
                                        field,
                                        crate::i18n::text("属性与子节点中的进程 ID 不一致"),
                                    ));
                                }
                                p.pid = value;
                                has_pid = true;
                            }
                            "ParentPID" => {
                                p.parent = text.parse().map_err(|_| {
                                    error(position, field, crate::i18n::text("不是有效的父进程 ID"))
                                })?
                            }
                            "StartTime" | "ParentStartTime" if !text.is_empty() => {
                                let time = diagnostic_time(text);
                                usable &= time.is_some();
                                if field == "StartTime" {
                                    p.start = time.unwrap_or_default();
                                } else {
                                    p.parent_start = time.unwrap_or_default();
                                }
                            }
                            "CommandLine" if usable && (element.cdata || !text.is_empty()) => {
                                // XmlLite emits an empty CDATA node even on PID 0. Task Manager
                                // rejects the whole impact sample when it cannot parse that command.
                                p.command = Command::parse(&element.text);
                                usable &= p.command.is_some();
                            }
                            "CpuUsage" | "DiskUsage" => {
                                let slot = if field == "CpuUsage" {
                                    &mut p.cpu
                                } else {
                                    &mut p.disk
                                };
                                if slot.is_some() {
                                    return Err(error(
                                        position,
                                        field,
                                        crate::i18n::text("存在重复的用量字段"),
                                    ));
                                }
                                let expected = if field == "CpuUsage" { "us" } else { "bytes" };
                                if element
                                    .units
                                    .as_deref()
                                    .is_some_and(|u| u.eq_ignore_ascii_case(expected))
                                    && !text.is_empty()
                                {
                                    *slot = Some(text.parse().map_err(|_| {
                                        error(
                                            position,
                                            field,
                                            crate::i18n::text("不是有效的非负整数"),
                                        )
                                    })?);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Event::DocType(_) => {
                return Err(error(
                    position,
                    crate::i18n::text("结构"),
                    crate::i18n::text("不支持文档类型声明"),
                ));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() || process.is_some() || startup_root.is_none() {
        return Err(error(
            reader.buffer_position(),
            crate::i18n::text("结构"),
            crate::i18n::text("XML 未完整结束"),
        ));
    }
    if rows.is_empty() {
        if startup_root == Some(true) || !usable {
            return Ok(Diagnostics::default());
        }
        return Err(error(
            reader.buffer_position(),
            "Process",
            crate::i18n::text("未找到启动进程记录"),
        ));
    }
    Ok(Diagnostics {
        records: rows,
        usable,
    })
}

// WDI uses YYYY/MM/DD:HH:MM:SS.mmmffff. Normalize the timestamp to the same
// 100 ns FILETIME that Windows uses when matching a PID to a specific parent.
fn diagnostic_time(text: &str) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::SystemTimeToFileTime,
    };
    let (date, fraction) = text.split_once('.')?;
    let mut parts = date.split(['/', ':']).map(str::parse::<u16>);
    if fraction.len() < 4 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let time = SYSTEMTIME {
        wYear: parts.next()?.ok()?,
        wMonth: parts.next()?.ok()?,
        wDay: parts.next()?.ok()?,
        wHour: parts.next()?.ok()?,
        wMinute: parts.next()?.ok()?,
        wSecond: parts.next()?.ok()?,
        wMilliseconds: fraction[..3].parse().ok()?,
        ..Default::default()
    };
    let mut filetime = FILETIME::default();
    if parts.next().is_some() || unsafe { SystemTimeToFileTime(&time, &mut filetime) } == 0 {
        return None;
    }
    crate::win::ticks(filetime).checked_add(fraction[3..fraction.len().min(7)].parse().ok()?)
}
