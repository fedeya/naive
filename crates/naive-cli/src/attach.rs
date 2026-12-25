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
pub async fn attach(stream: impl AsyncRead + AsyncWrite) -> io::Result<Option<Farewell>> {
    let (mut input, mut out) = split(stream);
    if protocol::send(&mut out, &Request::Attach(hello()?))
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
    let (mut console, mut events) = Console::open()?;
    let show = async {
        let mut reply = first;
        loop {
            match reply {
                Reply::Control(Control::Restart(path, data)) => {
                    return Ok(Some(Farewell::Restart(path, data)));
                }
                Reply::Paint(bytes) => console.write(&bytes)?,
                Reply::Control(Control::TerminalKeys(active)) => console.terminal_keys(active)?,
                Reply::Control(Control::Bye(text) | Control::Refused(text)) => {
                    return Ok(Some(Farewell::Bye(text)));
                }
            }
            reply = protocol::reply(&mut input)
                .await?
                .ok_or_else(|| io::Error::other("Naive stopped unexpectedly"))?;
        }
    };
    let listen = async {
        let mut cell = Console::kitty_cell();
        while let Some(event) = events.next().await? {
            // Changing the font size also changes the grid.
            if matches!(event, Event::Resize(..)) && cell != Console::kitty_cell() {
                cell = Console::kitty_cell();
                // A closed connection also fails the event below.
                let _ = protocol::send(&mut out, &Request::Cell(cell)).await;
            }
            if protocol::send(&mut out, &Request::Event(event))
                .await
                .is_err()
            {
                // The other half reads why the connection ended.
                std::future::pending::<()>().await;
            }
        }
        Ok(Some(Farewell::Bye(String::new())))
    };
    tokio::select! {
        biased;
        result = show => result,
        result = listen => result,
    }
}
