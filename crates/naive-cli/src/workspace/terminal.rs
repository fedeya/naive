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
pub struct Shell {
    controller: u64,
    host: Arc<PtyHost>,
    spec: PtySpec,
    id: u64,
    tracker: Responder,
    outstanding: std::sync::mpsc::Receiver<()>,
}
impl Shell {
    pub fn info(&self) -> Terminal {
        Terminal {
            id: self.id,
            title: self.host.foreground_process().unwrap_or_default(),
            cwd: HostPath(self.spec.cwd.clone()),
            argv: self.spec.argv.clone(),
            size: size(self.host.size()),
        }
    }
    fn snapshot(&self) -> (R, Vec<u8>) {
        let state = self.host.snapshot();
        let mut terminal = self.info();
        terminal.size = size(state.size);
        let mut bytes = state.bytes;
        if state.next_offset > bytes.len() as u64 {
            let prefix = self.tracker.modes();
            bytes.drain(..prefix.len().min(bytes.len()));
            bytes.splice(..0, prefix);
        }
        (
            R::TerminalOpened(TerminalSnapshot {
                terminal,
                len: bytes.len() as u32,
                next_seq: state.next_seq,
                exited: state.exited,
                status: state.status.map(exit),
            }),
            bytes,
        )
    }
}
fn exit(status: PtyExitStatus) -> TerminalExit {
    match status {
        PtyExitStatus::Code(c) => TerminalExit::Code(c),
        PtyExitStatus::Signal(s) => TerminalExit::Signal(s),
    }
}
impl Hub {
    pub fn window(&mut self, request: crate::ipc::Request) {
        self.windows.retain(|_, r| r.pending());
        if let Some(shell) = self.shells.get(&request.terminal())
            && let Some(p) = self.peers.get_mut(&shell.controller)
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
        let tracker = Responder::new(grid(initial)).map_err(err)?;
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
                cwd: spec.cwd.clone(),
                argv: spec.argv.clone(),
            },
        );
        let shell = Shell {
            controller: peer,
            id,
            spec,
            host: Arc::new(host),
            tracker,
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
            C::AttachTerminal(id) => id,
            C::DetachTerminal(id) => {
                self.peers.get_mut(&peer).unwrap().terminals.remove(&id);
                return ok();
            }
            C::TerminalInput { id, .. } => {
                self.shell(id)?.host.write(data).map_err(err)?;
                if let Some(shell) = self.shells.get_mut(&id) {
                    shell.controller = peer;
                }
                return ok();
            }
            C::TerminalResize { id, size } => {
                self.shell(id)?.host.resize(grid(size)).map_err(err)?;
                return ok();
            }
            C::CloseTerminal(id) => {
                self.shell(id)?.host.close().map_err(err)?;
                return ok();
            }
            _ => return Err("Invalid terminal request".into()),
        };
        let pair = self.shell(id)?.snapshot();
        if let R::TerminalOpened(snapshot) = &pair.0 {
            self.peers
                .get_mut(&peer)
                .unwrap()
                .terminals
                .insert(id, snapshot.next_seq);
        }
        Ok(pair)
    }
    fn shell(&self, id: u64) -> Result<&Shell, String> {
        self.shells.get(&id).ok_or_else(|| "Terminal exited".into())
    }
    pub fn output(&mut self, id: u64, event: PtyEvent, app: &mut App) {
        let Some(shell) = self.shells.get_mut(&id) else {
            return;
        };
        let (event, data, seq) = match event {
            PtyEvent::Output { seq, bytes, .. } => {
                let _ = shell.outstanding.try_recv();
                let reply = shell.tracker.process(&bytes);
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
                self.shells.remove(&id);
                app.terminal_exited(naive_client::ResourceId::Terminal(id));
                (
                    E::TerminalExited {
                        id,
                        seq,
                        status: status.map(exit),
                    },
                    vec![],
                    seq,
                )
            }
        };
        for p in self.peers.values_mut() {
            if p.terminals.get(&id).is_some_and(|&next| seq >= next) {
                p.send(&event, &data);
            }
            if matches!(event, E::TerminalExited { .. }) {
                p.terminals.remove(&id);
            }
        }
    }
}
