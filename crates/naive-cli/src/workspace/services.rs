use super::*;
use crate::transport::{collect_agent_event_graphics, collect_graphics};

pub fn images(event: &E) -> Vec<String> {
    let mut keys = vec![];
    match event {
        E::AgentEvent(_, event) => collect_agent_event_graphics(event, &mut keys),
        E::Reply {
            result: Ok(R::Older { turns, .. }),
            ..
        } => {
            for item in turns.iter().flat_map(|t| &t.history.items) {
                collect_graphics(&item.info.data, &mut keys)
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
            collect_graphics(&item.info.data, keys)
        }
        if let Some(live) = &snapshot.live {
            for v in live.live().data() {
                collect_graphics(v, keys)
            }
        }
    }
    keys
}
pub(super) fn cached(peer: &mut Peer, keys: Vec<String>) -> Result<(), String> {
    let mut offered = peer.checks.pop_front().ok_or("Unexpected cache response")?;
    crate::transport::remove_cached(&mut offered, &keys);
    for image in crate::transport::images(offered) {
        let mut bytes = Vec::with_capacity(
            image.png.len() + image.source.as_ref().map_or(0, |source| source.len()),
        );
        bytes.extend_from_slice(image.png.as_bytes());
        if let Some(source) = image.source {
            bytes.extend_from_slice(&source);
        }
        peer.send_image(&E::Image(image.header), &bytes);
    }
    Ok(())
}
pub async fn handle(request: C) -> Answer {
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
        _ => return Err("Unknown host service".into()),
    };
    Ok((reply, vec![]))
}
