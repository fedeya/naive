use super::*;
pub(super) enum Incoming {
    Ready(Box<R>),
    Frame(Box<E>, Vec<u8>),
    ImageCached,
    Lost(io::Error),
}
pub(super) type Sender = mpsc::Sender<(u64, Incoming)>;
pub(super) async fn mount(
    target: serde_json::Value,
    generation: u64,
    incoming: &Sender,
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    let target = serde_json::from_value(target)?;
    let dir = naive_store::data_dir()?;
    let mut stream = naive_remote::connect(&dir, &target).await?;
    let hello = ClientFrame::Request {
        id: 0,
        request: C::Hello(naive_protocol::VERSION),
    };
    let welcome = crate::daemon::exchange(&mut stream, &hello, crate::daemon::Endpoint::Remote)
        .await?
        .map_err(other)?;
    let R::Welcome {
        version,
        capabilities,
        ..
    } = &welcome
    else {
        return Err(other("Missing workspace"));
    };
    if !naive_protocol::compatible(*version) {
        return Err(crate::daemon::incompatible());
    }
    if !capabilities.iter().any(|s| s == "remote") {
        return Err(other("Wrong workspace connection scope"));
    }
    incoming
        .send((generation, Incoming::Ready(Box::new(welcome))))
        .await
        .map_err(other)?;
    drive(stream, generation, incoming, rx).await
}
pub(super) async fn drive(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    generation: u64,
    incoming: &Sender,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
) -> io::Result<()> {
    let (mut reader, writer) = tokio::io::split(stream);

    let receive = async {
        loop {
            let event = wire::read::<E>(&mut reader).await?;
            if let E::Image(header) = event {
                let len = header
                    .png
                    .checked_add(header.source)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "oversized image"))?;
                let bytes = wire::payload(&mut reader, len).await?;
                if bytes.len() >= 256 << 10 {
                    tokio::task::spawn_blocking(move || {
                        naive_backend::restore_image(header, &bytes)
                    })
                    .await
                    .map_err(io::Error::other)??;
                } else {
                    naive_backend::restore_image(header, &bytes)?;
                }
                if incoming
                    .send((generation, Incoming::ImageCached))
                    .await
                    .is_err()
                {
                    return Ok::<_, io::Error>(());
                }
                continue;
            }
            let len = match &event {
                E::Reply {
                    result: Ok(R::TerminalOpened(t)),
                    ..
                }
                | E::TerminalReset(t) => t.len,
                E::TerminalOutput { len, .. } => *len,
                _ => 0,
            };
            let bytes = wire::payload(&mut reader, len).await?;
            let ending = matches!(event, E::Bye(_) | E::Restart(..));
            if incoming
                .send((generation, Incoming::Frame(Box::new(event), bytes)))
                .await
                .is_err()
            {
                return Ok::<_, io::Error>(());
            }
            if ending {
                return Ok(());
            }
        }
    };
    tokio::pin!(receive);
    tokio::select! {
        result = &mut receive => result?,
        result = wire::write(writer, &mut rx) => match result {
            Err(error) if matches!(error.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset) => {
                if !matches!(tokio::time::timeout(CLOSE_TIMEOUT, receive).await, Ok(Ok(()))) {
                    return Err(error);
                }
            }
            other => return other,
        }
    }
    incoming.closed().await;
    Ok(())
}
