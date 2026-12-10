use super::*;

#[test]
#[ignore = "read-only measurement from the Windows memory compression store"]
fn live_compressed_memory() {
    let query = crate::win::system_information_query().unwrap();
    let bytes = compressed_memory(query).expect("the Windows compression store must be available");
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX {
        dwLength: size_of::<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    assert_ne!(
        unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) },
        0
    );
    assert!(bytes <= memory.ullTotalPhys);
    println!(
        "Resident compression store {:.1} MiB",
        bytes as f64 / 1048576.0
    );
}
