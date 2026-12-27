//! Client side of a connection. It owns the user's terminal and nothing else.
use std::{env, io};

use crossterm::event::Event;
use naive_tui::{Console, Farewell};
use tokio::io::{AsyncRead, AsyncWrite, split};

use crate::protocol::{self, Control, Hello, Reply, Request};

fn hello() -> io::Result<Hello> {
    Ok(Hello {
        version: protocol::VERSION,
        build: crate::server::build(),
        size: Console::size()?.into(),
        kitty_cell: Console::kitty_cell(),
        directory: env::current_dir()?,
        inside: env::var_os("NAIVE_SOCKET").map(Into::into),
    })
}

struct Running {
    task: std::pin::Pin<Box<dyn Future<Output = ()> + Send>>,
    cancel: tokio::sync::oneshot::Sender<()>,
}

/// Show the workspace until either side ends the connection and return its
/// farewell. None means that it was already closing, so nothing was shown.
pub async fn attach(
    stream: impl AsyncRead + AsyncWrite,
    jobs: tokio::sync::mpsc::Receiver<crate::process::Job>,
    workspace: impl Future<Output = io::Result<Option<Farewell>>>,
) -> io::Result<Option<Farewell>> {
    let mut running = None;
    let result = tokio::select! {
        biased;
        result = workspace => result,
        result = display(stream, jobs, &mut running) => result,
    };
    if let Some(job) = running {
        let _ = job.cancel.send(());
        job.task.await;
    }
    result
}

async fn display(
    stream: impl AsyncRead + AsyncWrite,
    mut jobs: tokio::sync::mpsc::Receiver<crate::process::Job>,
    running: &mut Option<Running>,
) -> io::Result<Option<Farewell>> {
    let (mut input, mut out) = split(stream);
    if protocol::send(&mut out, &Request::Attach(hello()?))
        .await
        .is_err()
    {
        return Ok(None);
    }
    let first = match protocol::reply(&mut input).await {
        Ok(Some(Reply::Control(Control::Refused(reason)))) => {
            return Err(io::Error::other(reason));
        }
        Ok(None | Some(Reply::Control(Control::Bye(_)))) | Err(_) => return Ok(None),
        Ok(Some(reply)) => reply,
    };
    let mut terminal = Some(Console::open()?);
    let mut cell = Console::kitty_cell();
    let mut forwarding = true;
    let mut reply = first;
    loop {
        match reply {
            Reply::Control(Control::Restart(path, data)) => {
                return Ok(Some(Farewell::Restart(path, data)));
            }
            Reply::Control(Control::Bye(text) | Control::Refused(text)) => {
                return Ok(Some(Farewell::Bye(text)));
            }
            Reply::Paint(bytes) => {
                if let Some((console, _)) = &mut terminal {
                    console.write(&bytes)?;
                }
            }
            Reply::Control(Control::TerminalKeys(active)) => {
                if let Some((console, _)) = &mut terminal {
                    console.terminal_keys(active)?;
                }
            }
        }
        let next = protocol::reply(&mut input);
        tokio::pin!(next);
        reply = loop {
            let (event, resumed) = tokio::select! {
                result = &mut next => break result?.ok_or_else(|| io::Error::other("Naive stopped unexpectedly"))?,
                Some(job) = jobs.recv(), if terminal.is_some() && forwarding => {
                    drop(terminal.take());
                    let (cancel, cancelled) = tokio::sync::oneshot::channel();
                    *running = Some(Running { cancel, task: Box::pin(job.run(cancelled)) });
                    continue;
                }
                () = async { running.as_mut().unwrap().task.as_mut().await }, if running.is_some() => {
                    *running = None;
                    terminal = Some(Console::open()?);
                    let size = Console::size()?;
                    (Event::Resize(size.width, size.height), true)
                }
                result = async { terminal.as_mut().unwrap().1.next().await }, if terminal.is_some() && forwarding => {
                    let Some(event) = result? else { return Ok(Some(Farewell::Bye(String::new()))) };
                    (event, false)
                }
            };
            if matches!(event, Event::Resize(..)) {
                let size = Console::kitty_cell();
                if resumed || cell != size {
                    cell = size;
                    if protocol::send(&mut out, &Request::Cell(cell))
                        .await
                        .is_err()
                    {
                        forwarding = false;
                        continue;
                    }
                }
            }
            forwarding = protocol::send(&mut out, &Request::Event(event))
                .await
                .is_ok();
        };
    }
}
