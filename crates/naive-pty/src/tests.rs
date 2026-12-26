use super::*;

#[test]
fn replay_keeps_the_exact_suffix_across_wrap_and_oversized_writes() {
    let mut replay = Replay::default();
    let data: Vec<_> = (0..REPLAY_BYTES + 123).map(|i| i as u8).collect();
    for chunk in data.chunks(8191) {
        replay.append(chunk);
        assert!(replay.bytes.len() <= REPLAY_BYTES);
    }
    assert_eq!(replay.bytes, &data[123..]);
    assert_eq!(replay.append(&data), data.len() as u64);
    assert_eq!(replay.bytes, &data[123..]);
    assert_eq!(replay.next_offset, 2 * data.len() as u64);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use rustix::process::{Pid, test_kill_process};
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn shell(script: &str) -> (PtyHost, sync::Receiver<PtyEvent>) {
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
        (host, rx)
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
                PtyEvent::Exited => {
                    assert!(suffix.is_empty(), "early exit with {output:?}");
                    break;
                }
            }
        }
        output
    }

    #[test]
    fn resize_and_input_reach_the_same_process() {
        let (host, rx) =
            shell(r#"stty -echo; stty size; read -r word; stty size; printf '%s' "$word""#);
        assert_eq!(read_until(&rx, b"\n"), b"24 80\r\n");
        host.resize(PtySize {
            rows: 36,
            cols: 120,
            ..Default::default()
        })
        .unwrap();
        host.write(b"hello\r".to_vec()).unwrap();
        assert_eq!(read_until(&rx, b""), b"36 120\r\nhello");
        let snapshot = host.snapshot();
        assert!(snapshot.exited);
        assert_eq!((snapshot.size.rows, snapshot.size.cols), (36, 120));
        assert!(matches!(
            host.write(vec![1]),
            Err(sync::TrySendError::Disconnected(_))
        ));
        assert!(rx.recv_timeout(TIMEOUT).is_err());
    }

    #[test]
    fn queued_output_and_replay_reconstruct_one_raw_stream() {
        let (host, rx) =
            shell(r"stty -echo; printf '\033[31m\377'; read -r word; printf 'done\033[0m'");
        let deadline = Instant::now() + TIMEOUT;
        let snapshot = loop {
            let snapshot = host.snapshot();
            if snapshot.bytes.ends_with(&[255]) {
                break snapshot;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        };
        assert!(!snapshot.exited);
        host.write(vec![b'\r']).unwrap();
        let mut bytes = snapshot.bytes;
        let mut queued = false;
        while let PtyEvent::Output {
            offset,
            bytes: chunk,
        } = rx.recv_timeout(TIMEOUT).unwrap()
        {
            if offset < snapshot.next_offset {
                queued = true;
                continue;
            }
            assert_eq!(offset, bytes.len() as u64);
            bytes.extend(chunk);
        }
        assert!(queued);
        assert_eq!(bytes, b"\x1b[31m\xffdone\x1b[0m");
        let final_snapshot = host.snapshot();
        assert!(final_snapshot.exited);
        assert_eq!(final_snapshot.bytes, bytes);
        assert_eq!(final_snapshot.next_offset, bytes.len() as u64);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn foreground_refreshes_after_exec() {
        let (host, rx) = shell("printf ready; read -r line; exec sleep 30");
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
        let (host, rx) = shell("trap 'printf bye; exit' HUP; printf ready; read -r line");
        read_until(&rx, b"ready");
        host.close().unwrap();
        assert_eq!(read_until(&rx, b""), b"bye");
    }

    #[test]
    fn kill_and_drop_reap_a_child_that_ignores_hangup() {
        for force in [true, false] {
            let (host, rx) = shell("trap '' HUP; printf ready; exec sleep 30");
            read_until(&rx, b"ready");
            let pid = host
                .child
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .process_id()
                .unwrap();
            let pid = Pid::from_raw(pid as i32).unwrap();
            if force {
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
}
