use crate::{net::Net, process::Processes};
use naive_client::{App, Msg};
use naive_runtime::{Role, config::Source};
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::mpsc,
};
use tokio::time::{Instant, sleep_until};

#[derive(clap::Subcommand)]
pub enum Command {
    Serve {
        #[arg(long)]
        port: u16,
        #[arg(long)]
        socket: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "127.0.0.1")]
        bind: std::net::IpAddr,
        #[arg(long)]
        authorize: bool,
    },
    Pair {
        #[arg(long)]
        auto: bool,
    },
}

pub fn run(command: Command) -> io::Result<()> {
    let data = naive_store::data_dir()?;
    match command {
        Command::Serve {
            port,
            socket,
            name,
            bind,
            authorize,
        } => serve(&data, (bind, port).into(), socket, name, authorize),
        Command::Pair { auto } => pair(data, auto, serde_json::from_reader(io::stdin().lock())?),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn serve(
    data: &std::path::Path,
    address: std::net::SocketAddr,
    socket: PathBuf,
    name: Option<String>,
    authorize: bool,
) -> io::Result<()> {
    naive_remote::serve(data, address, socket, name, authorize).await
}

/// Return the result before runtime shutdown waits for abandoned DNS lookups.
fn run_client<T: Send + 'static>(
    client: impl AsyncFnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    #[tokio::main(flavor = "current_thread")]
    async fn run<T>(
        client: impl AsyncFnOnce() -> io::Result<T>,
        result: mpsc::Sender<io::Result<T>>,
    ) {
        let _ = result.send(client().await);
    }

    let (result, done) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("naive-remote-client".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run(client, result))?;
    match done.recv() {
        Ok(result) => result,
        Err(error) => match worker.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => Err(io::Error::other(error)),
        },
    }
}

fn pair(data: PathBuf, auto: bool, invitation: naive_remote::Invitation) -> io::Result<()> {
    let paired = run_client(async move || naive_remote::pair(&data, &invitation, auto).await)?;
    serde_json::to_writer(io::stdout().lock(), &paired)?;
    Ok(())
}

fn other(error: mlua::Error) -> io::Error {
    io::Error::other(error.to_string())
}

async fn resolve(
    runtime: &mut naive_runtime::Runtime,
    host: String,
) -> io::Result<naive_remote::Target> {
    let mut app = App::default();
    let mut processes = Processes::new();
    let mut sockets = Net::new();
    let cwd = std::env::current_dir()?;
    let mut code = None;
    loop {
        let arg = serde_json::json!({"host":host,"code":code}).to_string();
        let (_, output) = runtime
            .start_action(&mut app, "naive.remote", "resolve", &arg)
            .map_err(other)?;
        let result = loop {
            if let Some(value) = output.get::<Option<String>>("value").map_err(other)? {
                break serde_json::from_str::<serde_json::Value>(&value)?;
            }
            for request in runtime.process_requests() {
                processes.apply(request, &cwd);
            }
            for request in runtime.net_requests() {
                sockets.apply(request);
            }
            let timer = runtime.next_timer().map(Instant::from_std);
            let msg = tokio::select! {
                msg = runtime.worker_ready() => msg,
                (id, event) = processes.next() => Msg::Process(id, event),
                (id, event) = sockets.next() => Msg::Net(id, event),
                _ = sleep_until(timer.unwrap_or_else(Instant::now)), if timer.is_some() => Msg::Timer,
            };
            runtime.update(&mut app, msg);
        };
        if let Some(reason) = result["error"].as_str() {
            return Err(io::Error::other(reason.to_owned()));
        }
        if result["prompt"] != true {
            return Ok(serde_json::from_value(result)?);
        }
        print!("Pairing code from :share: ");
        io::stdout().flush()?;
        code = Some(
            tokio::task::spawn_blocking(|| {
                let mut line = String::new();
                io::stdin().read_line(&mut line)?;
                if line.trim().is_empty() {
                    return Err(io::Error::other("Pairing cancelled"));
                }
                Ok(line)
            })
            .await??,
        );
    }
}

pub fn connect(source: Source, host: String) -> io::Result<()> {
    run_client(async move || attach(source, host).await)
}

async fn attach(source: Source, host: String) -> io::Result<()> {
    crate::require_terminal()?;
    let data = naive_store::data_dir()?;
    naive_store::private_dir(&data)?;
    let mut config = source.load_scoped(Role::Client, true)?;
    let target = resolve(&mut config.runtime, host).await?;
    let stream = naive_remote::connect(&data, &target).await?;
    let name = target.name;
    match crate::workspace::client::attach(stream, || Ok(config), None, None).await {
        Ok(Some(naive_tui::Farewell::Bye(_))) => Ok(()),
        Ok(_) => Err(io::Error::other("Remote workspace disconnected")),
        Err(error) => Err(io::Error::other(format!(
            "Disconnected from {name} · {error}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pending_worker_resumes_a_custom_transport() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("init.lua");
        std::fs::write(
            &config,
            r#"
            local remote = require("naive.remote")
            remote.computers = function()
                return {{name = "test", transport = "indexed", address = ROOT, key = "test"}}
            end
            remote.register("indexed", {
                share = function() end,
                connect = function(address)
                    local search = naive.fs.index(address)
                    assert(search("init", 1)[1] == "init.lua")
                    return { tcp = "127.0.0.1:4281" }
                end,
            })
            "#
            .replace("ROOT", &serde_json::to_string(dir.path()).unwrap()),
        )
        .unwrap();
        let mut runtime = Source::Explicit(config)
            .load_scoped(Role::Client, true)
            .unwrap()
            .runtime;
        let target = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            resolve(&mut runtime, "test".into()),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(target.name, "test");
    }

    #[test]
    #[should_panic(expected = "client panic")]
    fn client_preserves_panic_payload() {
        run_client::<()>(async || panic!("client panic")).unwrap();
    }

    #[test]
    fn client_returns_before_an_abandoned_blocking_lookup_finishes() {
        let (release, wait) = std::sync::mpsc::channel();
        let (started, ready) = tokio::sync::oneshot::channel();
        run_client(async move || {
            tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                let _ = wait.recv_timeout(std::time::Duration::from_secs(3));
            });
            ready.await.unwrap();
            Ok(())
        })
        .unwrap();
        release.send(()).expect("client waited for the lookup");
    }
}
