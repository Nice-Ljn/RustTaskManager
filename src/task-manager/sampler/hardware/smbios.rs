use std::ptr::null_mut;

use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;

use crate::model::MemoryModules;

#[cfg(test)]
#[path = "../../../../tests/task-manager/smbios.rs"]
mod tests;

const RAW_SMBIOS: u32 = u32::from_be_bytes(*b"RSMB");
const SYSTEM_MEMORY: u8 = 0x03;
const PHYSICAL_MEMORY_ARRAY: u8 = 16;
const MEMORY_DEVICE: u8 = 17;
const END_OF_TABLE: u8 = 127;

pub(in crate::sampler) fn memory_modules() -> Option<MemoryModules> {
    let length = unsafe { GetSystemFirmwareTable(RAW_SMBIOS, 0, null_mut(), 0) };
    if length < 8 {
        return None;
    }
    let mut data = Vec::new();
    data.try_reserve_exact(length as usize).ok()?;
    data.resize(length as usize, 0_u8);
    let amount = unsafe { GetSystemFirmwareTable(RAW_SMBIOS, 0, data.as_mut_ptr(), length) };
    if amount == 0 || amount > length {
        return None;
    }
    let size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
    let raw = data.get(..amount as usize)?.get(8..)?.get(..size)?;
    parse(raw)
}

fn parse(raw: &[u8]) -> Option<MemoryModules> {
    let arrays: Vec<_> = records(raw)
        .filter(|record| {
            record[0] == PHYSICAL_MEMORY_ARRAY && record.get(5) == Some(&SYSTEM_MEMORY)
        })
        .filter_map(|record| Some((word(record, 2)?, word(record, 13)?)))
        .collect();
    let slots = arrays
        .iter()
        .map(|(_, count)| u32::from(*count))
        .sum::<u32>();
    let mut populated = 0_u32;
    let mut speed: Option<u32> = None;
    let mut form = None;
    for device in records(raw).filter(|record| record[0] == MEMORY_DEVICE) {
        let Some(array) = word(device, 4) else {
            continue;
        };
        if !arrays.iter().any(|(handle, _)| *handle == array)
            || word(device, 12).unwrap_or_default() == 0
        {
            continue;
        }
        populated += 1;
        if let Some(configured) = configured_speed(device) {
            speed = Some(speed.map_or(configured, |old| old.min(configured)));
        }
        if let Some(factor) = device.get(14).and_then(|&value| form_factor(value)) {
            form = Some(form.map_or(factor, |current| {
                if current == factor {
                    factor
                } else {
                    crate::i18n::text("混合")
                }
            }));
        }
    }
    (populated > 0).then_some(MemoryModules {
        speed,
        slots: (slots >= populated).then_some((populated, slots)),
        form_factor: form,
    })
}

fn records(mut raw: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let &kind = raw.first()?;
        let length = usize::from(*raw.get(1)?);
        if length < 4 || kind == END_OF_TABLE {
            return None;
        }
        let record = raw.get(..length)?;
        let strings = raw.get(length..)?;
        let end = strings.windows(2).position(|pair| pair == [0, 0])?;
        raw = &strings[end + 2..];
        Some(record)
    })
}

fn word(record: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        record.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn configured_speed(device: &[u8]) -> Option<u32> {
    match word(device, 0x20)? {
        0 => None,
        u16::MAX => {
            let speed = u32::from_le_bytes(device.get(0x58..0x5c)?.try_into().ok()?);
            (speed > 0).then_some(speed)
        }
        speed => Some(u32::from(speed)),
    }
}

fn form_factor(value: u8) -> Option<&'static str> {
    match value {
        0x08 => Some("SIMM"),
        0x09 => Some("DIMM"),
        0x0B | 0x10 => Some(crate::i18n::text("板载")),
        0x0C => Some("RIMM"),
        0x0D => Some("SODIMM"),
        0x0E => Some("SRIMM"),
        0x0F => Some("FB-DIMM"),
        0x11 => Some("CAMM"),
        _ => None,
    }
}
