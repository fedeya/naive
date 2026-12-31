use super::*;

#[test]
fn host_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PtyHost>();
}

#[cfg(unix)]
mod unix {
    use super::*;
    use rustix::process::{Pid, test_kill_process};
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(5);

    /// Limit PTY allocation across both libtest threads and Nextest processes.
    fn pty_permit() -> std::fs::File {
        let file = std::fs::File::open(env::current_exe().unwrap()).unwrap();
        file.lock().unwrap();
        file
    }

    fn shell(script: &str) -> (std::fs::File, PtyHost, sync::Receiver<PtyEvent>) {
        let permit = pty_permit();
        let spec = PtySpec {
            cwd: env::temp_dir(),
            argv: ["/bin/sh", "-c", script].map(Into::into).into(),
            control: None,
        };
        let (tx, rx) = sync::channel();
        let host = PtyHost::spawn(42, spec, PtySize::default(), move |id, event| {
            assert_eq!(id, 42);
            let _ = tx.send(event);
        })
        .unwrap();
        (permit, host, rx)
    }

    fn read_until(rx: &sync::Receiver<PtyEvent>, suffix: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        loop {
            match rx.recv_timeout(TIMEOUT).unwrap() {
                PtyEvent::Output { bytes, .. } => {
                    output.extend(bytes);
                    if !suffix.is_empty() && output.ends_with(suffix) {
                        break;
                    }
                }
                PtyEvent::Resized { .. } => panic!("unexpected resize"),
                PtyEvent::Exited { .. } => {
                    assert!(suffix.is_empty(), "early exit with {output:?}");
                    break;
                }
            }
        }
        output
    }

    #[test]
    fn resize_dispatches_off_the_calling_thread() {
        let (tx, rx) = sync::channel();
        let spec = PtySpec {
            cwd: env::temp_dir(),
            argv: ["/bin/sh", "-c", "read -r line"].map(Into::into).into(),
            control: None,
        };
        let _permit = pty_permit();
        let host = PtyHost::spawn(42, spec, PtySize::default(), move |_, event| {
            let _ = tx.send((thread::current().id(), event));
        })
        .unwrap();
        let size = PtySize {
            cols: 99,
            ..Default::default()
        };
        host.resize(size).unwrap();
        let (thread, event) = rx.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(event, PtyEvent::Resized { seq: 0, size });
        assert_ne!(thread, thread::current().id());
    }

    #[test]
    fn kill_after_close_reaches_the_process_group() {
        let (_permit, host, rx) = shell(r#"trap '' HUP; sleep 10 & printf '%d\n' "$!"; wait"#);
        let output = read_until(&rx, b"\n");
        let pid = Pid::from_raw(
            std::str::from_utf8(&output)
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        )
        .unwrap();
        assert!(test_kill_process(pid).is_ok());
        host.close().unwrap();
        assert!(lock(&host.child).is_some());
        host.kill().unwrap();
        assert!(lock(&host.child).is_none());
        read_until(&rx, b"");
        let deadline = Instant::now() + TIMEOUT;
        while test_kill_process(pid).is_ok() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn resize_and_input_reach_the_same_process() {
        let (_permit, host, rx) =
            shell(r#"stty -echo; stty size; read -r word; stty size; printf '%s' "$word""#);
        let mut before = Vec::new();
        let mut seq = 0;
        while !before.ends_with(b"\n") {
            let PtyEvent::Output {
                seq: actual,
                offset,
                bytes,
            } = rx.recv_timeout(TIMEOUT).unwrap()
            else {
                panic!()
            };
            assert_eq!(actual, seq);
            assert_eq!(offset, before.len() as u64);
            before.extend(bytes);
            seq += 1;
        }
        assert_eq!(before, b"24 80\r\n");
        let size = PtySize {
            rows: 36,
            cols: 120,
            ..Default::default()
        };
        host.resize(size).unwrap();
        assert_eq!(host.size(), size);
        assert_eq!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            PtyEvent::Resized { seq, size }
        );
        host.write(b"hello\r".to_vec()).unwrap();
        seq += 1;
        let mut output = Vec::new();
        loop {
            let event = rx.recv_timeout(TIMEOUT).unwrap();
            match event {
                PtyEvent::Output {
                    seq: actual,
                    offset,
                    bytes,
                } => {
                    assert_eq!(actual, seq);
                    assert_eq!(offset, (before.len() + output.len()) as u64);
                    output.extend(bytes);
                    seq += 1;
                }
                _ => {
                    assert_eq!(
                        event,
                        PtyEvent::Exited {
                            seq,
                            status: Some(PtyExitStatus::Code(0))
                        }
                    );
                    break;
                }
            }
        }
        assert_eq!(output, b"36 120\r\nhello");
        assert!(host.resize(size).is_err());
        assert_eq!(host.size(), size);
        assert!(matches!(
            host.write(vec![1]),
            Err(sync::TrySendError::Disconnected(_))
        ));
        assert!(rx.recv_timeout(TIMEOUT).is_err());
    }

    #[test]
    fn nonzero_exit_is_emitted_once_across_repeated_shutdown() {
        let (_permit, host, rx) = shell("exit 37");
        let status = Some(PtyExitStatus::Code(37));
        assert_eq!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            PtyEvent::Exited { seq: 0, status }
        );
        host.close().unwrap();
        host.kill().unwrap();
        assert!(matches!(
            rx.recv_timeout(TIMEOUT),
            Err(sync::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn resize_during_blocked_output_stays_ordered() {
        let (tx, rx) = sync::sync_channel(0);
        let (started, ready) = sync::channel();
        let spec = PtySpec {
            cwd: env::temp_dir(),
            argv: ["/bin/sh", "-c", "printf x; read -r line"]
                .map(Into::into)
                .into(),
            control: None,
        };
        let _permit = pty_permit();
        let host = PtyHost::spawn(42, spec, PtySize::default(), move |_, event| {
            let _ = started.send(());
            let _ = tx.send(event);
        })
        .unwrap();
        ready.recv_timeout(TIMEOUT).unwrap();
        let size = PtySize {
            cols: 100,
            ..Default::default()
        };
        let host = Arc::new(host);
        let resizer = host.clone();
        let (done, resized) = sync::channel();
        thread::spawn(move || done.send(resizer.resize(size)).unwrap());
        resized.recv_timeout(TIMEOUT).unwrap().unwrap();
        for _ in 1..MAX_PENDING_RESIZES {
            host.resize(size).unwrap();
        }
        assert_eq!(
            host.resize(PtySize::default()).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(host.size(), size);
        assert!(matches!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            PtyEvent::Output { seq: 0, .. }
        ));
        for seq in 1..=MAX_PENDING_RESIZES as u64 {
            assert_eq!(
                rx.recv_timeout(TIMEOUT).unwrap(),
                PtyEvent::Resized { seq, size }
            );
        }
    }

    #[test]
    fn output_offsets_reconstruct_one_raw_stream() {
        let (_permit, host, rx) =
            shell(r"stty -echo; printf '\033[31m\377'; read -r word; printf 'done\033[0m'");
        let mut bytes = Vec::new();
        let mut sent = false;
        for expected in 0.. {
            match rx.recv_timeout(TIMEOUT).unwrap() {
                PtyEvent::Output {
                    seq,
                    offset,
                    bytes: chunk,
                } => {
                    assert_eq!(seq, expected);
                    assert_eq!(offset, bytes.len() as u64);
                    bytes.extend(chunk);
                    if !sent && bytes.ends_with(&[255]) {
                        host.write(vec![b'\r']).unwrap();
                        sent = true;
                    }
                }
                PtyEvent::Exited { seq, status } => {
                    assert_eq!(seq, expected);
                    assert_eq!(status, Some(PtyExitStatus::Code(0)));
                    break;
                }
                _ => panic!(),
            }
        }
        assert_eq!(bytes, b"\x1b[31m\xffdone\x1b[0m");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn foreground_refreshes_after_exec() {
        let (_permit, host, rx) = shell("printf ready; read -r line; exec sleep 30");
        read_until(&rx, b"ready");
        assert_eq!(host.foreground_process().as_deref(), Some("sh"));
        host.write(vec![b'\r']).unwrap();
        let deadline = Instant::now() + TIMEOUT;
        while host.foreground_process().as_deref() != Some("sleep") {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn close_allows_a_hangup_handler_to_flush_output() {
        let (_permit, host, rx) =
            shell("trap 'printf bye; exit 19' HUP; printf ready; read -r line");
        read_until(&rx, b"ready");
        host.close().unwrap();
        host.close().unwrap();
        assert_eq!(read_until(&rx, b"bye"), b"bye");
        assert!(matches!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            PtyEvent::Exited {
                status: Some(PtyExitStatus::Code(19)),
                ..
            }
        ));
    }

    #[test]
    fn drop_cannot_accept_a_prompt_that_ignores_hangup() {
        let (_permit, host, rx) =
            shell("trap '' HUP; printf '[Y/n]'; read -r answer && printf accepted");
        read_until(&rx, b"[Y/n]");
        host.close().unwrap();
        drop(host);
        assert_eq!(read_until(&rx, b""), b"");
    }

    #[test]
    fn writer_teardown_cannot_echo_into_a_still_open_slave() {
        let (_permit, host, rx) = shell("trap '' HUP; sleep 0.3 & printf ready; exit 0");
        read_until(&rx, b"ready");
        drop(host);
        assert_eq!(read_until(&rx, b""), b"");
    }

    #[test]
    fn drop_finishes_escalation_before_returning() {
        let (_permit, host, rx) = shell("trap '' HUP; printf ready; exec sleep 30");
        read_until(&rx, b"ready");
        let process = host.child.clone();
        drop(host);
        assert!(lock(&process).is_none());
        read_until(&rx, b"");
    }

    #[test]
    fn exit_during_grace_is_reported_promptly() {
        let (_permit, host, rx) =
            shell("trap '' HUP; printf ready; exec sleep 0.05 </dev/null >/dev/null 2>&1");
        read_until(&rx, b"ready");
        host.close().unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(150)).unwrap(),
            PtyEvent::Exited {
                status: Some(PtyExitStatus::Code(0)),
                ..
            }
        ));
    }

    #[test]
    fn denied_group_kill_still_reaps_the_child() {
        let (_permit, host, rx) = shell("trap '' HUP; printf ready; exec sleep 30");
        read_until(&rx, b"ready");
        terminate(&host.child, |process| {
            kill_group(process, |_, _| Err(rustix::io::Errno::PERM))
        })
        .unwrap();
        assert!(matches!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            PtyEvent::Exited {
                status: Some(PtyExitStatus::Signal(_)),
                ..
            }
        ));
    }

    #[test]
    fn kill_and_drop_reap_a_child_that_ignores_hangup() {
        for force in [true, false] {
            let (_permit, host, rx) = shell("trap '' HUP; printf ready; exec sleep 30");
            read_until(&rx, b"ready");
            let pid = host
                .child
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .child
                .process_id()
                .unwrap();
            let pid = Pid::from_raw(pid as i32).unwrap();
            if force {
                host.kill().unwrap();
                host.kill().unwrap()
            } else {
                drop(host)
            }
            read_until(&rx, b"");
            let deadline = Instant::now() + TIMEOUT;
            while test_kill_process(pid).is_ok() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn kill_terminates_the_entire_process_group() {
        let (_permit, host, rx) = shell("sleep 30 & printf '%d\\n' \"$!\"; wait");
        let output = read_until(&rx, b"\n");
        let grandchild: i32 = std::str::from_utf8(&output)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let grandchild = Pid::from_raw(grandchild).unwrap();
        assert!(test_kill_process(grandchild).is_ok());
        host.kill().unwrap();
        read_until(&rx, b"");
        let deadline = Instant::now() + TIMEOUT;
        while test_kill_process(grandchild).is_ok() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
    }
}
