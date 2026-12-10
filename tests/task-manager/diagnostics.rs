use super::*;

#[test]
fn diagnostic_prompt_is_specific_and_does_not_repeat_after_cancel() {
    let mut gate = PromptState::default();
    assert!(!gate.can_request(true, false));
    assert!(!gate.should_prompt(true, false, false, false));
    gate.access_denied = true;
    assert!(!gate.should_prompt(false, false, false, false));
    assert!(!gate.should_prompt(true, true, false, false));
    assert!(!gate.should_prompt(true, false, true, false));
    assert!(!gate.should_prompt(true, false, false, true));
    assert!(gate.should_prompt(true, false, false, false));
    gate.attempted();
    assert!(!gate.should_prompt(true, false, false, false));
    assert!(gate.can_request(true, false));
    gate.access_denied = false;
    assert!(!gate.can_request(true, false));
}

#[test]
fn diagnostic_protocol_bounds_data_and_preserves_errors() {
    let packet = encode(Ok("<Root>中文</Root>".into()));
    assert_eq!(decode(&packet).unwrap(), "<Root>中文</Root>");
    for n in 0..packet.len() {
        assert!(!complete(&packet[..n]).unwrap());
    }
    let mut extra = packet.clone();
    extra.push(1);
    assert!(decode(&extra).is_err());
    let mut bad = vec![0; 8];
    bad[4..8].copy_from_slice(&(LIMIT as u32 + 1).to_le_bytes());
    assert!(complete(&bad).is_err());
    assert_eq!(
        decode(&encode(Err(io::Error::from_raw_os_error(5))))
            .unwrap_err()
            .raw_os_error(),
        Some(5)
    );
    assert_eq!(
        decode(&encode(Err(io::Error::other("关键系统进程不能结束"))))
            .unwrap_err()
            .to_string(),
        "关键系统进程不能结束"
    );
    let invalid_utf8 = [0, 0, 0, 0, 1, 0, 0, 0, 255];
    assert!(decode(&invalid_utf8).is_err());
    assert!(pipe_name("../../file").is_err());
    assert!(
        pipe_name("0123456789abcdef0123456789abcdef")
            .unwrap()
            .starts_with(r"\\.\pipe\RustTaskManager.Startup.")
    );
    assert!(helper_mode(&[]).is_none());
    assert!(helper_mode(&["--page=3".into()]).is_none());
    assert_eq!(
        helper_mode(&[format!("{PREFIX}bad").into(), "extra".into()]),
        Some(1)
    );
    let error = parse_reply(Some("<StartupInfo><Process/></StartupInfo>"))
        .err()
        .unwrap();
    assert!(error.to_string().contains("已读取"));
    assert!(error.to_string().contains("Process/PID"));
    assert_eq!(error.code(), 13);
}

#[test]
fn diagnostic_pipe_transfers_large_bounded_response_and_acknowledges() {
    // Same protocol and Win32 pipe settings, without UAC or a real diagnostic read.
    let (id, mut pipe) = server().unwrap();
    let xml = format!("<Root>{}</Root>", "x".repeat(200_000));
    let expected = xml.clone();
    let worker = thread::spawn(move || {
        let mut client = OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe_name(&id).unwrap())
            .unwrap();
        let mut server_pid = 0;
        assert_ne!(
            unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &mut server_pid) },
            0
        );
        assert_eq!(server_pid, std::process::id());
        let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
        assert_ne!(
            unsafe { SetNamedPipeHandleState(client.as_raw_handle(), &mode, null(), null()) },
            0
        );
        send_response(&mut client, Ok(xml)).unwrap();
    });
    let packet = receive(&mut pipe, std::process::id(), unsafe {
        GetCurrentProcess()
    })
    .unwrap();
    assert_eq!(decode(&packet).unwrap(), expected);
    pipe.write_all(&[1]).unwrap();
    worker.join().unwrap();
}

#[test]
fn diagnostic_pipe_rejects_wrong_peer_and_times_out_without_hanging() {
    let (id, mut pipe) = server().unwrap();
    let mut client = OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe_name(&id).unwrap())
        .unwrap();
    client.write_all(&encode(Ok("<Root/>".into()))).unwrap();
    let result = receive_until(
        &mut pipe,
        u32::MAX,
        unsafe { GetCurrentProcess() },
        Instant::now() + Duration::from_millis(60),
    );
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(client.write_all(&[1]).is_err());
}
