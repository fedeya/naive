//! A big-endian u32 length followed by that many bytes of UTF-8 JSON.
//! For a header with a binary payload, append the raw bytes directly to the
//! encoded frame and consume them with payload or image before the next header.
//! Slice-based decoding lets blocking and asynchronous transports share the
//! same parser. A partial frame consumes nothing. Discard the stream on error.
use crate::ImageHeader;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, ErrorKind};

pub const LIMIT: u32 = 64 << 20;

pub fn checked_len(len: u32) -> io::Result<usize> {
    checked_len_with_limit(len, LIMIT)
}

pub fn checked_len_with_limit(len: u32, limit: u32) -> io::Result<usize> {
    if len > limit {
        return Err(io::Error::new(ErrorKind::InvalidData, "oversized frame"));
    }
    Ok(len as usize)
}

pub fn decode_body<T: DeserializeOwned>(json: &[u8]) -> io::Result<T> {
    serde_json::from_slice(json).map_err(io::Error::from)
}

pub fn encode(message: &impl Serialize) -> io::Result<Vec<u8>> {
    encode_with_limit(message, LIMIT)
}

pub fn encode_with_limit(message: &impl Serialize, limit: u32) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, message)?;
    let len = u32::try_from(bytes.len() - 4).map_err(io::Error::other)?;
    checked_len_with_limit(len, limit)?;
    bytes[..4].copy_from_slice(&len.to_be_bytes());
    Ok(bytes)
}

pub fn decode<T: DeserializeOwned>(input: &mut &[u8]) -> io::Result<Option<T>> {
    let Some((prefix, rest)) = input.split_first_chunk::<4>() else {
        return Ok(None);
    };
    let len = checked_len(u32::from_be_bytes(*prefix))?;
    let Some((json, rest)) = rest.split_at_checked(len) else {
        return Ok(None);
    };
    let message = decode_body(json)?;
    *input = rest;
    Ok(Some(message))
}

/// Consume exactly the raw bytes advertised by a PTY or file header.
pub fn payload<'a>(input: &mut &'a [u8], len: u32) -> io::Result<Option<&'a [u8]>> {
    let Some((bytes, rest)) = input.split_at_checked(checked_len(len)?) else {
        return Ok(None);
    };
    *input = rest;
    Ok(Some(bytes))
}

/// After Image, consume the binary payload before decoding another frame.
pub fn image<'a>(
    input: &mut &'a [u8],
    header: &ImageHeader,
) -> io::Result<Option<(&'a [u8], &'a [u8])>> {
    let len = header.png.saturating_add(header.source);
    Ok(payload(input, len)?.map(|bytes| bytes.split_at(header.png as usize)))
}
