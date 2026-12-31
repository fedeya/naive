use super::*;
use naive_protocol::{Terminal, TerminalExit, TerminalSize, TerminalSnapshot};
use naive_pty::{PtyEvent, PtyExitStatus, PtyHost, PtySize, PtySpec};
use naive_tui::Responder;
use std::{path::PathBuf, sync::Arc};

pub fn grid(size: TerminalSize) -> PtySize {
    let TerminalSize {
        cols,
        rows,
        pixel_width,
        pixel_height,
    } = size;
    PtySize {
        cols: cols.clamp(1, 1000),
        rows: rows.clamp(1, 1000),
        pixel_width,
        pixel_height,
    }
}
pub fn size(grid: PtySize) -> TerminalSize {
    let PtySize {
        cols,
        rows,
        pixel_width,
        pixel_height,
    } = grid;
    TerminalSize {
        cols,
        rows,
        pixel_width,
        pixel_height,
    }
}
pub struct Viewer {
    next: u64,
    proposed: Option<PtySize>,
}
pub struct Shell {
    pub title: String,
    controller: u64,
    host: Arc<PtyHost>,
    spec: PtySpec,
    id: u64,
    tracker: Responder,
    tracked_size: PtySize,
    next_seq: u64,
    outstanding: std::sync::mpsc::Receiver<()>,
}
impl Shell {
    fn palette(&mut self, [fg, bg]: [Option<[u8; 3]>; 2]) -> Result<(), String> {
        let reply = self.tracker.colors(fg, bg).map_err(err)?;
        if !reply.is_empty() {
            self.host.write(reply).map_err(err)?;
        }
        Ok(())
    }
    fn control(&mut self, peer: u64, p: &Peer) -> Result<(), String> {
        let viewer = p
            .terminals
            .get(&self.id)
            .ok_or("Terminal is not attached")?;
        if let Some(size) = viewer.proposed
            && size != self.host.size()
        {
            self.host.resize(size).map_err(err)?;
        }
        self.controller = peer;
        self.palette(p.colors)
    }
    pub fn info(&self) -> Terminal {
        Terminal {
            id: self.id,
            title: self.title.clone(),
            cwd: HostPath(self.spec.cwd.clone()),
            argv: self.spec.argv.clone(),
            size: size(self.host.size()),
        }
    }
    fn snapshot(&self) -> io::Result<(TerminalSnapshot, Vec<u8>)> {
        let mut terminal = self.info();
        terminal.size = size(self.tracked_size);
        let bytes = self
            .tracker
            .snapshot(TerminalSnapshot::MAX_REPLAY as usize)?;
        Ok((
            TerminalSnapshot {
                terminal,
                len: bytes.len() as u32,
                next_seq: self.next_seq,
                exited: false,
                status: None,
            },
            bytes,
        ))
    }
}
fn exit(status: PtyExitStatus) -> TerminalExit {
    match status {
        PtyExitStatus::Code(c) => TerminalExit::Code(c),
        PtyExitStatus::Signal(s) => TerminalExit::Signal(s),
    }
}
impl Hub {
    pub fn reclaim(&mut self, id: u64, departed: u64) {
        if let Some(shell) = self.shells.get_mut(&id)
            && shell.controller == departed
            && let Some((&peer, p)) = self
                .peers
                .iter()
                .filter(|(_, p)| p.terminals.contains_key(&id))
                .max_by_key(|(peer, _)| *peer)
        {
            let _ = shell.control(peer, p);
        }
    }
    pub fn close_shell(&mut self, peer: u64, request: u64, id: u64) {
        let Some(shell) = self.shells.get(&id) else {
            if let Some(p) = self.peers.get_mut(&peer) {
                p.reply(request, Err("Terminal exited".into()));
            }
            return;
        };
        let host = shell.host.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || host.close())
                .await
                .map_err(err)
                .and_then(|r| r.map_err(err))
                .and_then(|_| ok());
            let _ = tx.send(Input::Done(peer, request, result)).await;
        });
    }
    pub fn window(&mut self, request: crate::ipc::Request) {
        self.windows.retain(|_, r| r.pending());
        if let Some(shell) = self.shells.get(&request.terminal())
            && let Some(p) = self.peers.get_mut(&shell.controller)
            && !p.remote
            && let Ok(message) = request.message()
        {
            self.next_window += 1;
            p.send(
                &E::Window {
                    token: self.next_window,
                    message,
                },
                &[],
            );
            self.windows
                .insert((shell.controller, self.next_window), request);
        } else {
            request.finish(false)
        }
    }
    async fn open(
        &mut self,
        peer: u64,
        spec: PtySpec,
        initial: TerminalSize,
        app: &mut App,
    ) -> Result<u64, String> {
        let id = self.next_shell + 1;
        self.next_shell = id;
        let tx = self.pty.clone();
        let mut tracker = Responder::new(grid(initial)).map_err(err)?;
        let [fg, bg] = self.peers.get(&peer).ok_or("Peer disconnected")?.colors;
        tracker.colors(fg, bg).map_err(err)?;
        let (limit, outstanding) = std::sync::mpsc::sync_channel(128);
        let launch = spec.clone();
        let host = tokio::task::spawn_blocking(move || {
            PtyHost::spawn(id, launch, grid(initial), move |id, e| {
                if matches!(e, PtyEvent::Output { .. }) && limit.send(()).is_err() {
                    return;
                }
                let _ = tx.send((id, e));
            })
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        app.register_terminal(
            id,
            naive_client::TerminalSpec {
                host: None,
                cwd: spec.cwd.clone(),
                argv: spec.argv.clone(),
            },
        );
        let host = Arc::new(host);
        let weak = Arc::downgrade(&host);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let mut previous = String::new();
            while let Some(host) = weak.upgrade() {
                let Ok(title) = tokio::task::spawn_blocking(move || {
                    host.foreground_process().unwrap_or_default()
                })
                .await
                else {
                    break;
                };
                if title != previous {
                    previous.clone_from(&title);
                    if tx.send(Input::Title(id, title)).await.is_err() {
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        });
        let shell = Shell {
            title: String::new(),
            controller: peer,
            id,
            spec,
            host,
            tracker,
            tracked_size: grid(initial),
            next_seq: 0,
            outstanding,
        };
        let event = E::TerminalOpened(shell.info());
        for (&other, p) in &mut self.peers {
            if other != peer {
                p.send(&event, &[]);
            }
        }
        self.shells.insert(id, shell);
        Ok(id)
    }
    pub async fn terminal(
        &mut self,
        peer: u64,
        request: C,
        data: Vec<u8>,
        control: Option<PathBuf>,
        app: &mut App,
    ) -> Result<(R, Vec<u8>), String> {
        let id = match request {
            C::OpenTerminal { cwd, argv, size } => {
                self.open(
                    peer,
                    PtySpec {
                        cwd: cwd.0,
                        argv,
                        control,
                    },
                    size,
                    app,
                )
                .await?
            }
            C::TerminalColors(colors) => {
                self.peers.get_mut(&peer).ok_or("Peer disconnected")?.colors = colors;
                for shell in self.shells.values_mut().filter(|s| s.controller == peer) {
                    shell.palette(colors)?;
                }
                return ok();
            }
            C::AttachTerminal(id) => id,
            C::DetachTerminal(id) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.terminals.remove(&id);
                }
                self.reclaim(id, peer);
                return ok();
            }
            C::TerminalInput { id, .. } => {
                let p = self.peers.get(&peer).ok_or("Peer disconnected")?;
                let shell = self.shells.get_mut(&id).ok_or("Terminal exited")?;
                shell.control(peer, p)?;
                shell.host.write(data).map_err(err)?;
                return ok();
            }
            C::TerminalResize { id, size } => {
                let p = self.peers.get_mut(&peer).ok_or("Peer disconnected")?;
                p.terminals
                    .get_mut(&id)
                    .ok_or("Terminal is not attached")?
                    .proposed = Some(grid(size));
                self.shells
                    .get_mut(&id)
                    .ok_or("Terminal exited")?
                    .control(peer, p)?;
                return ok();
            }
            _ => return Err("Invalid terminal request".into()),
        };
        let (snapshot, bytes) = self
            .shells
            .get(&id)
            .ok_or("Terminal exited")?
            .snapshot()
            .map_err(err)?;
        self.peers
            .get_mut(&peer)
            .ok_or("Peer disconnected")?
            .terminals
            .insert(
                id,
                Viewer {
                    next: snapshot.next_seq,
                    proposed: None,
                },
            );
        Ok((R::TerminalOpened(snapshot), bytes))
    }
    pub fn output(&mut self, id: u64, event: PtyEvent, app: &mut App) {
        let Some(shell) = self.shells.get_mut(&id) else {
            return;
        };
        let (event, data, seq) = match event {
            PtyEvent::Output { seq, bytes, .. } => {
                let _ = shell.outstanding.try_recv();
                let (reply, alerts) = shell.tracker.process(&bytes);
                for alert in alerts {
                    let event = E::TerminalAlert(id, alert);
                    for p in self
                        .peers
                        .values_mut()
                        .filter(|p| !p.terminals.contains_key(&id))
                    {
                        p.send(&event, &[]);
                    }
                }
                if !reply.is_empty() {
                    let _ = shell.host.write(reply);
                }
                (
                    E::TerminalOutput {
                        id,
                        seq,
                        len: bytes.len() as u32,
                    },
                    bytes,
                    seq,
                )
            }
            PtyEvent::Resized {
                seq,
                size: dimensions,
            } => {
                shell.tracker.resize(dimensions);
                shell.tracked_size = dimensions;
                (
                    E::TerminalResized {
                        id,
                        seq,
                        size: size(dimensions),
                    },
                    vec![],
                    seq,
                )
            }
            PtyEvent::Exited { seq, status } => {
                let event = E::TerminalExited {
                    id,
                    seq,
                    status: status.map(exit),
                };
                self.shells.remove(&id);
                app.terminal_exited(naive_client::ResourceId::Terminal(id));
                for p in self.peers.values_mut() {
                    p.terminals.remove(&id);
                    p.send(&event, &[]);
                }
                return;
            }
        };
        shell.next_seq = seq + 1;
        for p in self.peers.values_mut() {
            let Some(viewer) = p.terminals.get_mut(&id) else {
                continue;
            };
            if seq < viewer.next || p.failed {
                continue;
            }
            match p.out.pty(id, &event, &data, || shell.snapshot()) {
                Ok(next) => viewer.next = next.unwrap_or(seq + 1),
                Err(_) => p.failed = true,
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn controller_detach_restores_the_remaining_grid_and_close_completes_asynchronously() {
        let mut hub = Hub::new();
        let mut app = App::default();
        let mut readers = vec![];
        for peer in 1..=2 {
            let (out, rx) = Outbox::new();
            readers.push(rx);
            hub.peers.insert(
                peer,
                Peer {
                    remote: false,
                    out,
                    failed: false,
                    sessions: Default::default(),
                    terminals: Default::default(),
                    colors: Default::default(),
                    checks: Default::default(),
                },
            );
        }
        let grid = |cols| TerminalSize {
            cols,
            rows: 20,
            pixel_width: cols * 9,
            pixel_height: 360,
        };
        for (peer, request) in [
            (
                1,
                C::OpenTerminal {
                    cwd: HostPath(std::env::temp_dir()),
                    argv: vec!["/bin/cat".into()],
                    size: grid(109),
                },
            ),
            (
                1,
                C::TerminalResize {
                    id: 1,
                    size: grid(109),
                },
            ),
            (2, C::AttachTerminal(1)),
            (
                2,
                C::TerminalResize {
                    id: 1,
                    size: grid(49),
                },
            ),
        ] {
            hub.terminal(peer, request, vec![], None, &mut app)
                .await
                .unwrap();
        }
        assert_eq!(hub.shells[&1].info().size, grid(49));
        hub.terminal(2, C::DetachTerminal(1), vec![], None, &mut app)
            .await
            .unwrap();
        assert_eq!(hub.shells[&1].info().size, grid(109));
        hub.close_shell(1, 42, 1);
        assert!(!matches!(hub.rx.try_recv(), Ok(Input::Done(..))));
        while let Some(event) = hub.rx.recv().await {
            if let Input::Done(1, 42, result) = event {
                assert!(result.is_ok());
                return;
            }
        }
        panic!("missing close reply")
    }
}
