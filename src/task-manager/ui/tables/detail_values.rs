use super::data::{Field, Value};
use crate::win::{from_wide, wide};
use std::{fmt, ptr::null};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    Globalization::{
        GetLocaleInfoEx, GetNumberFormatEx, GetTimeFormatEx, LOCALE_SDECIMAL, LOCALE_STIME,
        TIME_FORCE24HOURFORMAT, TIME_NOTIMEMARKER,
    },
};

pub(super) fn write(out: &mut impl fmt::Write, field: Field, value: Value<'_>) -> fmt::Result {
    use Field::*;
    match (field, value) {
        (Cpu | Gpu | Npu, Value::Percent(p)) => write!(out, "{p:02.0} "),
        (CpuUtility, Value::Percent(p)) => write!(out, "{p:.0}%"),
        (Cycles, Value::Percent(p)) => write!(out, "{p:.0}"),
        (CpuTime, Value::CpuTicks(ticks)) => out.write_str(&cpu_time(ticks)),
        (IoReadBytes | IoWriteBytes | IoOtherBytes, Value::Bytes(n)) => out.write_str(&integer(n)),
        (
            WorkingSet | PeakWorkingSet | PrivateMemory | PrivateWorkingSet | SharedWorkingSet
            | Commit | PagedPool | NonpagedPool | DedicatedGpu | SharedGpu | DedicatedNpu
            | SharedNpu,
            Value::Bytes(n),
        ) => write!(out, "{}{}", integer(n / 1024), crate::i18n::text(" K")),
        (WorkingSetDelta, Value::SignedBytes(n)) => {
            write!(out, "{}{}", integer(n / 1024), crate::i18n::text(" K"))
        }
        (Handles | Threads, Value::Integer(0)) => out.write_str("-"),
        (
            PageFaults | PageFaultDelta | Handles | Threads | GdiObjects | UserObjects | IoReads
            | IoWrites | IoOther,
            Value::Integer(n),
        ) => out.write_str(&integer(n)),
        _ => write!(out, "{value}"),
    }
}

fn separator(setting: u32) -> String {
    let mut buf = [0u16; 16];
    unsafe { GetLocaleInfoEx(null(), setting, buf.as_mut_ptr(), buf.len() as i32) };
    from_wide(&buf)
}

fn integer(value: impl fmt::Display) -> String {
    let raw = value.to_string();
    let input = wide(&raw);
    let mut buf = [0u16; 96];
    let count = unsafe {
        GetNumberFormatEx(
            null(),
            0,
            input.as_ptr(),
            null(),
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if count == 0 {
        return raw;
    }
    let mut formatted = from_wide(&buf);
    // The Details table uses Windows number grouping and drops any fractional suffix.
    static DECIMAL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let decimal = DECIMAL.get_or_init(|| separator(LOCALE_SDECIMAL));
    if !decimal.is_empty()
        && let Some(at) = formatted.find(decimal.as_str())
    {
        formatted.truncate(at);
    }
    formatted
}

fn cpu_time(ticks: u64) -> String {
    let seconds = ticks / 10_000_000;
    let hours = seconds / 3600;
    let time = SYSTEMTIME {
        wHour: (hours % 24) as u16,
        wMinute: (seconds / 60 % 60) as u16,
        wSecond: (seconds % 60) as u16,
        ..Default::default()
    };
    let mut buf = [0u16; 96];
    let count = unsafe {
        GetTimeFormatEx(
            null(),
            TIME_FORCE24HOURFORMAT | TIME_NOTIMEMARKER,
            &time,
            null(),
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if count == 0 {
        return format!("{hours}:{:02}:{:02}", time.wMinute, time.wSecond);
    }
    let mut result = from_wide(&buf);
    if hours >= 24 {
        let sep = separator(LOCALE_STIME);
        if !sep.is_empty()
            && let Some(at) = result.find(&sep)
        {
            result.replace_range(..at, &hours.to_string());
        }
    }
    result
}
