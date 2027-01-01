use naive_client::AgentEvent;
use naive_protocol::frame;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt};

pub async fn receive<T: DeserializeOwned>(
    input: &mut (impl AsyncRead + Unpin),
    limit: u32,
) -> io::Result<Option<T>> {
    let mut prefix = [0; 4];
    let read = input.read(&mut prefix).await?;
    if read == 0 {
        return Ok(None);
    }
    input.read_exact(&mut prefix[read..]).await?;
    let len = frame::checked_len_with_limit(u32::from_be_bytes(prefix), limit)?;
    let bytes = read_bytes(input, len).await?;
    frame::decode_body(&bytes).map(Some)
}

pub async fn read<T: DeserializeOwned>(input: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    receive(input, frame::LIMIT)
        .await?
        .ok_or(io::ErrorKind::UnexpectedEof.into())
}

pub async fn payload(input: &mut (impl AsyncRead + Unpin), len: u32) -> io::Result<Vec<u8>> {
    read_bytes(input, frame::checked_len(len)?).await
}

async fn read_bytes(input: &mut (impl AsyncRead + Unpin), len: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(len.min(64 * 1024));
    input.take(len as u64).read_to_end(&mut data).await?;
    if data.len() != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(data)
}

pub(crate) fn collect_graphics(value: &Value, keys: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(key)) = map.get("graphic")
                && !keys.contains(key)
                && naive_media::graphic(key).is_some()
            {
                keys.push(key.clone());
            }
            for v in map.values() {
                collect_graphics(v, keys);
            }
        }
        Value::Array(values) => {
            for v in values {
                collect_graphics(v, keys);
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_agent_event_graphics(event: &AgentEvent, images: &mut Vec<String>) {
    use naive_client::Change;
    match event {
        AgentEvent::Turn { change, .. } => match change {
            Change::Item(item) => collect_graphics(&item.info.data, images),
            Change::Requested(request) => collect_graphics(&request.data, images),
            _ => {}
        },
        AgentEvent::History {
            result: Ok(turns), ..
        } => {
            for item in turns.iter().flat_map(|turn| &turn.items) {
                collect_graphics(&item.info.data, images);
            }
        }
        AgentEvent::Signal { data, .. } => collect_graphics(data, images),
        _ => {}
    }
}

pub fn cached(mut keys: Vec<String>) -> Vec<String> {
    keys.retain(|key| naive_media::reuse_image(key));
    keys
}

pub fn remove_cached(offered: &mut Vec<String>, cached: &[String]) {
    offered.retain(|key| !cached.contains(key));
}

pub fn images(keys: Vec<String>) -> impl Iterator<Item = naive_media::ImageTransfer> {
    keys.into_iter()
        .filter_map(|key| naive_media::export_image(&key))
}
