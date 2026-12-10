use super::*;

#[test]
#[ignore = "reads Win32_Process debugger method metadata from the local WMI provider"]
fn live_debugger_provider() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    {
        let mut class = None;
        unsafe {
            services()
                .unwrap()
                .GetObject(
                    &BSTR::from("Win32_Process"),
                    WBEM_FLAG_RETURN_WBEM_COMPLETE,
                    None,
                    Some(&mut class),
                    None,
                )
                .unwrap()
        };
        let (mut input, mut output) = (None, None);
        unsafe {
            class
                .unwrap()
                .GetMethod(w!("AttachDebugger"), 0, &mut input, &mut output)
                .unwrap()
        };
        assert!(output.is_some());
    }
    unsafe { CoUninitialize() };
}
