//! Client side of a connection. It owns the user's terminal and nothing else.
use std::{
    env, io,
    sync::atomic::{AtomicBool, Ordering},
};

use crossterm::event::Event;
use naive_tui::{Console, Farewell};
use tokio::{
    io::{AsyncRead, AsyncWrite, split},
    sync::mpsc,
};

use crate::protocol::{self, Control, Ended, Hello, Program, Reply, Request};

/// While a program has the terminal, Ctrl-C belongs to it.
static LENT: AtomicBool = AtomicBool::new(false);

pub fn lent() -> bool {
    LENT.load(Ordering::Relaxed)
}

/// Whether the workspace went away without saying so.
pub fn lost(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
    )
}

fn hello(remote: bool) -> io::Result<Hello> {
    Ok(Hello {
        version: protocol::VERSION,
        build: crate::server::build(),
        size: Console::size()?.into(),
        kitty_cell: Console::kitty_cell(),
        directory: env::current_dir()?,
        inside: env::var_os("NAIVE_SOCKET").map(Into::into),
        remote,
    })
}

enum Next {
    End(Farewell),
    Lend(u64, Program),
}

/// Show the workspace until either side ends the connection and return its
/// farewell. None means that it was already closing, so nothing was shown.
/// A remote workspace can draw on this terminal but never run a program here.
pub async fn attach(
    stream: impl AsyncRead + AsyncWrite,
    remote: bool,
) -> io::Result<Option<Farewell>> {
    let (mut input, mut out) = split(stream);
    if protocol::send(&mut out, &Request::Attach(hello(remote)?))
        .await
        .is_err()
    {
        return Ok(None);
    }
    // Errors that prevent attaching belong on the normal screen.
    let first = match protocol::reply(&mut input).await {
        Ok(Some(Reply::Control(Control::Refused(reason)))) => {
            return Err(io::Error::other(reason));
        }
        Ok(None | Some(Reply::Control(Control::Bye(_)))) | Err(_) => return Ok(None),
        Ok(Some(reply)) => reply,
    };
    let mut first = Some(first);
    // Lending the terminal must not cut a request in half.
    let (requests, mut queue) = mpsc::channel(16);
    let mut write = std::pin::pin!(async {
        while let Some(request) = queue.recv().await {
            if protocol::send(&mut out, &request).await.is_err() {
                break;
            }
        }
        // The other half reads why the connection ended.
        std::future::pending::<()>().await;
    });
    let mut ended = None;
    loop {
        let (mut console, mut events) = Console::open()?;
        // Frames drawn for the screen that the program replaced.
        let mut stale = ended.is_some();
        let show = async {
            loop {
                let reply = match first.take() {
                    Some(reply) => reply,
                    None => protocol::reply(&mut input).await?.ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::ConnectionAborted,
                            "Naive stopped unexpectedly",
                        )
                    })?,
                };
                match reply {
                    Reply::Control(Control::Restart(path, data)) => {
                        return Ok(Next::End(Farewell::Restart(path, data)));
                    }
                    Reply::Control(Control::Bye(text) | Control::Refused(text)) => {
                        return Ok(Next::End(Farewell::Bye(text)));
                    }
                    Reply::Control(Control::Lend(id, program)) if !remote => {
                        return Ok(Next::Lend(id, program));
                    }
                    Reply::Control(Control::Lend(..)) => {}
                    Reply::Control(Control::Resumed) => stale = false,
                    _ if stale => {}
                    Reply::Paint(bytes) => console.write(&bytes)?,
                    Reply::Control(Control::TerminalKeys(active)) => {
                        console.terminal_keys(active)?;
                    }
                }
            }
        };
        let returned = ended.take();
        let listen = async {
            let mut cell = Console::kitty_cell();
            if let Some(ended) = returned {
                let _ = requests.send(Request::Returned(ended)).await;
                let _ = requests.send(Request::Cell(cell)).await;
                let size = Console::size()?;
                let resized = Event::Resize(size.width, size.height);
                let _ = requests.send(Request::Event(resized)).await;
            }
            while let Some(event) = events.next().await? {
                // Changing the font size also changes the grid.
                if matches!(event, Event::Resize(..)) && cell != Console::kitty_cell() {
                    cell = Console::kitty_cell();
                    let _ = requests.send(Request::Cell(cell)).await;
                }
                let _ = requests.send(Request::Event(event)).await;
            }
            Ok(Next::End(Farewell::Bye(String::new())))
        };
        let next: io::Result<Next> = tokio::select! {
            biased;
            result = show => result,
            result = listen => result,
            () = &mut write => unreachable!("writing never finishes"),
        };
        // Restore the terminal and stop reading from it.
        drop((console, events));
        let (id, program) = match next? {
            Next::End(farewell) => return Ok(Some(farewell)),
            Next::Lend(id, program) => (id, program),
        };
        LENT.store(true, Ordering::Relaxed);
        let result = tokio::select! {
            result = run(program) => result,
            () = &mut write => unreachable!("writing never finishes"),
        };
        LENT.store(false, Ordering::Relaxed);
        ended = Some(match result {
            Ok(status) => Ended {
                id,
                code: status.code(),
                signal: crate::process::signal(status),
                error: None,
            },
            Err(error) => Ended {
                id,
                code: None,
                signal: None,
                error: Some(error.to_string()),
            },
        });
    }
}

async fn run(program: Program) -> io::Result<std::process::ExitStatus> {
    let cwd = crate::projects::resolve(&env::current_dir()?, &program.cwd)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{} · {e}", program.cwd.display())))?;
    let [name, args @ ..] = &program.command[..] else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    tokio::process::Command::new(name)
        .args(args)
        .envs(program.env)
        .current_dir(cwd)
        .status()
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("{name} · {e}")))
}
