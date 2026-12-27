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

/// Show the workspace until either side ends the connection and return its
/// farewell. None means that it was already closing, so nothing was shown.
pub async fn attach(
    stream: impl AsyncRead + AsyncWrite,
    mut jobs: tokio::sync::mpsc::Receiver<crate::process::Job>,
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
    let mut running: std::pin::Pin<Box<dyn Future<Output = ()> + Send>> =
        Box::pin(std::future::pending());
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
            tokio::select! {
                result = &mut next => break result?.ok_or_else(|| io::Error::other("Naive stopped unexpectedly"))?,
                Some(mut job) = jobs.recv(), if terminal.is_some() => {
                    drop(terminal.take());
                    running = Box::pin(async move {
                        tokio::select! {
                            result = job.command.status() => { let _ = job.done.send(result); }
                            _ = job.done.closed() => {}
                        }
                    });
                }
                () = &mut running, if terminal.is_none() => {
                    terminal = Some(Console::open()?);
                    let size = Console::size()?;
                    cell = Console::kitty_cell();
                    protocol::send(&mut out, &Request::Cell(cell)).await?;
                    protocol::send(&mut out, &Request::Event(Event::Resize(size.width, size.height))).await?;
                }
                result = async { terminal.as_mut().unwrap().1.next().await }, if terminal.is_some() => {
                    let Some(event) = result? else { return Ok(Some(Farewell::Bye(String::new()))) };
                    if matches!(event, Event::Resize(..)) && cell != Console::kitty_cell() {
                        cell = Console::kitty_cell();
                        protocol::send(&mut out, &Request::Cell(cell)).await?;
                    }
                    protocol::send(&mut out, &Request::Event(event)).await?;
                }
            }
        };
    }
}
