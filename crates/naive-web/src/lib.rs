//! Follow and answer sessions from a browser. A Lua plugin starts this server,
//! describes what to show and performs the actions. See `runtime/lua/naive/web.lua`.
mod devices;
mod hub;
mod markdown;
mod pages;
mod protocol;

use std::{io, net::Ipv4Addr, path::Path, sync::Arc};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::mpsc,
    time::{Duration, Instant, sleep},
};
use topcoat::asset::AssetBundle;
use topcoat_asset::{Bundler, BundlerConfig};

use crate::{devices::Devices, hub::Hub, protocol::Output};

/// Serve until the plugin closes stdin. Only this computer can connect. Another
/// program, such as `tailscale serve`, has to make the pages reachable.
#[tokio::main]
pub async fn run(data: &Path, port: u16) -> io::Result<()> {
    let listener = listen(port).await?;
    std::fs::create_dir_all(data)?;
    let devices = Devices::open(data.join("web-devices.json"))?;
    let (output, mut messages) = mpsc::unbounded_channel();
    let hub = Hub::new(devices, output);

    let files = tempfile::tempdir()?;
    let directory = files.path().join("assets");
    let assets = tokio::task::spawn_blocking(move || bundle(&directory)).await??;
    let router = pages::router(hub.clone(), assets);
    hub.send(Output::Ready {
        address: format!("http://{}", listener.local_addr()?),
    });

    let write = async {
        let mut stdout = tokio::io::stdout();
        while let Some(message) = messages.recv().await {
            let mut line = serde_json::to_vec(&message)?;
            line.push(b'\n');
            stdout.write_all(&line).await?;
            stdout.flush().await?;
        }
        Ok(())
    };
    tokio::select! {
        result = topcoat::serve(listener, router) => result,
        result = read(&hub) => result,
        result = write => result,
    }
}

/// After a restart, the previous process may still be leaving the port.
async fn listen(port: u16) -> io::Result<TcpListener> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                sleep(Duration::from_millis(100)).await;
            }
            result => {
                return result.map_err(|e| io::Error::new(e.kind(), format!("Port {port} · {e}")));
            }
        }
    }
}

async fn read(hub: &Arc<Hub>) -> io::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        // One bad message must not close every page.
        let result = serde_json::from_str(&line)
            .map_err(io::Error::from)
            .and_then(|input| hub.receive(input));
        if let Err(error) = result {
            eprintln!("{error}");
        }
    }
    Ok(())
}

/// Topcoat finds the browser files it needs by scanning the executable, a step
/// that its own CLI runs after `cargo build`. Doing it here keeps one build command.
fn bundle(directory: &Path) -> io::Result<AssetBundle> {
    let executable = std::fs::read(std::env::current_exe()?)?;
    Bundler::new(&BundlerConfig::new().cache_dir(directory.join("cache")))
        .bundle(&executable, directory)
        .map_err(|error| io::Error::other(format!("Browser files · {error}")))?;
    AssetBundle::load_dir(directory)
}
