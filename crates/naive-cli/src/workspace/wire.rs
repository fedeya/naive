use super::*;
use naive_protocol::frame;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub async fn read<T: DeserializeOwned>(input: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let len = input.read_u32().await?;
    frame::payload(&mut &[][..], len)?;
    let mut bytes = vec![0; len as usize + 4];
    bytes[..4].copy_from_slice(&len.to_be_bytes());
    input.read_exact(&mut bytes[4..]).await?;
    frame::decode(&mut bytes.as_slice())?.ok_or(io::ErrorKind::UnexpectedEof.into())
}
pub async fn payload(input: &mut (impl AsyncRead + Unpin), len: u32) -> io::Result<Vec<u8>> {
    frame::payload(&mut &[][..], len)?;
    let mut data = vec![0; len as usize];
    input.read_exact(&mut data).await?;
    Ok(data)
}
pub fn encode(value: &impl serde::Serialize, data: &[u8]) -> io::Result<Vec<u8>> {
    let mut buf = frame::encode(value)?;
    buf.extend(data);
    Ok(buf)
}
pub async fn write(
    mut output: impl AsyncWrite + Unpin,
    mut rx: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    while let Some(data) = rx.recv().await {
        output.write_all(&data).await?;
    }
    Ok(())
}
pub async fn serve(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    peer: u64,
    tx: mpsc::Sender<Input>,
) -> io::Result<()> {
    let (mut input, mut output) = tokio::io::split(stream);
    let ClientFrame::Request { id, request } =
        tokio::time::timeout(std::time::Duration::from_secs(5), read(&mut input)).await??
    else {
        return Ok(());
    };
    let (out, rx) = mpsc::channel(256);
    let send = |event| async { tx.send(event).await.map_err(|_| io::ErrorKind::BrokenPipe) };
    match request {
        C::Hello(version) if naive_protocol::compatible(version) => {
            send(Input::Join(peer, id, out)).await?
        }
        C::Stop { force } => {
            send(Input::Stop(id, force, out)).await?;
            return write(output, rx).await;
        }
        _ => {
            return output
                .write_all(&encode(
                    &E::Reply {
                        id,
                        result: Err("Incompatible Naive workspace".into()),
                    },
                    &[],
                )?)
                .await;
        }
    }
    let receive = async {
        loop {
            let frame = read(&mut input).await?;
            let data = match &frame {
                ClientFrame::Request {
                    request: C::TerminalInput { len, .. },
                    ..
                } => payload(&mut input, *len).await?,
                _ => vec![],
            };
            if send(Input::Frame(peer, frame, data)).await.is_err() {
                break Ok::<(), io::Error>(());
            }
        }
    };
    let result = tokio::select! {r=receive=>r,r=write(output,rx)=>r};
    let _ = send(Input::Left(peer)).await;
    result
}
