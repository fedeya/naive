use super::*;
use serde_json::Value;
pub fn images(event: &E) -> Vec<String> {
    fn collect(value: &Value, keys: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(key)) = map.get("graphic")
                    && !keys.contains(key)
                    && naive_backend::graphic(key).is_some()
                {
                    keys.push(key.clone());
                }
                for v in map.values() {
                    collect(v, keys)
                }
            }
            Value::Array(values) => {
                for v in values {
                    collect(v, keys)
                }
            }
            _ => {}
        }
    }
    let mut keys = vec![];
    match event {
        E::AgentEvent(
            _,
            AgentEvent::Turn {
                change: naive_client::Change::Item(item),
                ..
            },
        ) => collect(&item.info.data, &mut keys),
        E::AgentEvent(
            _,
            AgentEvent::Turn {
                change: naive_client::Change::Requested(r),
                ..
            },
        ) => collect(&r.data, &mut keys),
        E::AgentEvent(_, AgentEvent::Signal { data, .. }) => collect(data, &mut keys),
        E::Reply {
            result: Ok(R::Older { turns, .. }),
            ..
        } => {
            for item in turns.iter().flat_map(|t| &t.history.items) {
                collect(&item.info.data, &mut keys)
            }
        }
        E::Reply {
            result: Ok(R::SessionSnapshot(snapshot)),
            ..
        } => snapshot_images(snapshot, &mut keys),
        E::SessionReset(snapshot) => snapshot_images(snapshot, &mut keys),
        _ => {}
    }
    fn snapshot_images(snapshot: &SessionSnapshot, keys: &mut Vec<String>) {
        for item in snapshot.turns.iter().flat_map(|t| &t.history.items) {
            collect(&item.info.data, keys)
        }
        if let Some(live) = &snapshot.live {
            for v in live.live().data() {
                collect(v, keys)
            }
        }
    }
    keys
}
pub(super) fn cached(peer: &mut Peer, keys: Vec<String>) -> Result<(), String> {
    let offered = peer.checks.pop_front().ok_or("Unexpected cache response")?;
    for key in offered {
        if !keys.contains(&key)
            && let Some(image) = naive_backend::export_image(&key)
        {
            let header = serde_json::from_value(serde_json::to_value(image.header).map_err(err)?)
                .map_err(err)?;
            let mut bytes = image.png.as_bytes().to_vec();
            if let Some(source) = image.source {
                bytes.extend_from_slice(&source);
            }
            peer.send(&E::Image(header), &bytes);
        }
    }
    Ok(())
}
pub async fn handle(request: C) -> Answer {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let reply = match request {
        C::ListProjects => R::Projects(
            tokio::task::spawn_blocking(|| {
                crate::projects::discover(&crate::projects::roots())
                    .into_iter()
                    .map(HostPath)
                    .collect()
            })
            .await
            .map_err(err)?,
        ),
        C::ResolvePath(path) => R::ResolvedPath(HostPath(
            crate::projects::resolve(std::path::Path::new("."), &path.0)
                .await
                .map_err(err)?,
        )),
        C::ListFiles { cwd, query, limit } => {
            let paths = tokio::task::spawn_blocking(move || {
                naive_runtime::list_files(
                    cwd.0.to_string_lossy().into_owned(),
                    &query,
                    limit.min(10000) as usize,
                )
            })
            .await
            .map_err(err)??;
            R::Files(paths.into_iter().map(|p| HostPath(p.into())).collect())
        }
        C::ReadFile {
            path,
            offset,
            limit,
        } => {
            let mut file = tokio::fs::File::open(path.0).await.map_err(err)?;
            file.seek(io::SeekFrom::Start(offset)).await.map_err(err)?;
            let mut bytes = vec![];
            let limit = limit.min(naive_protocol::frame::LIMIT);
            file.take(u64::from(limit) + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(err)?;
            let eof = bytes.len() <= limit as usize;
            bytes.truncate(limit as usize);
            return Ok((
                R::File {
                    len: bytes.len() as u32,
                    eof,
                },
                bytes,
            ));
        }
        C::GitStatus(cwd) => {
            let output = tokio::process::Command::new("git")
                .args(["status", "--porcelain=v1", "-z"])
                .current_dir(cwd.0)
                .output()
                .await
                .map_err(err)?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).into_owned());
            }
            R::GitStatus(output.stdout)
        }
        _ => return Err("Unknown host service".into()),
    };
    Ok((reply, vec![]))
}
