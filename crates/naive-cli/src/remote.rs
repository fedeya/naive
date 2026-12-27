use crate::{net::Net, process::Processes};
use naive_client::{App, Msg};
use naive_runtime::{Role, config::Source};
use std::{
    io::{self, Write},
    path::PathBuf,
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
        } => naive_remote::serve(&data, (bind, port).into(), socket, name, authorize),
        Command::Pair { auto } => pair(data, auto, serde_json::from_reader(io::stdin().lock())?),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn pair(data: PathBuf, auto: bool, invitation: naive_remote::Invitation) -> io::Result<()> {
    let paired = naive_remote::pair(&data, &invitation, auto).await?;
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

#[tokio::main(flavor = "current_thread")]
pub async fn connect(source: Source, host: String) -> io::Result<()> {
    crate::require_terminal()?;
    let data = naive_store::data_dir()?;
    naive_store::private_dir(&data)?;
    let mut config = source.load_scoped(Role::Client, true)?;
    let target = resolve(&mut config.runtime, host).await?;
    let stream = naive_remote::connect(&data, &target).await?;
    match crate::workspace::client::attach(stream, || Ok(config), None, None).await {
        Ok(Some(naive_tui::Farewell::Bye(_))) => Ok(()),
        Ok(_) => Err(io::Error::other("Remote workspace disconnected")),
        Err(error) => Err(io::Error::other(format!(
            "Disconnected from {} · {error}",
            target.name
        ))),
    }
}
