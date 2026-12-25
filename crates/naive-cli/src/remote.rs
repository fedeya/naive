//! Show the workspace of a paired computer in this terminal.
use std::{
    env,
    io::{self, Read, Write},
};

use naive_remote::{Invitation, Target};
use naive_tui::Farewell;
use tokio::time::{Duration, Instant, sleep};

/// How long to look for a computer that was there a moment ago. It may be
/// restarting Naive, or this one may have just woken up.
const RETURN: Duration = Duration::from_secs(30);

#[tokio::main(flavor = "current_thread")]
pub async fn pair() -> io::Result<()> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let invitation: Invitation = serde_json::from_str(&text)?;
    let paired = naive_remote::pair(&naive_store::data_dir()?, &invitation).await?;
    println!("{}", serde_json::to_string(&paired)?);
    Ok(())
}

pub fn attach() -> io::Result<()> {
    crate::require_terminal()?;
    let target = env::var("NAIVE_REMOTE").map_err(io::Error::other)?;
    show(serde_json::from_str(&target)?)
}

#[tokio::main(flavor = "current_thread")]
async fn show(target: Target) -> io::Result<()> {
    let data = naive_store::data_dir()?;
    println!("Connecting to {}…", target.name);
    let mut until: Option<Instant> = None;
    let mut told = false;
    loop {
        let error = match naive_remote::connect(&data, &target).await {
            Ok(stream) => match crate::attach::attach(stream, true).await {
                Ok(Some(Farewell::Bye(_))) => return Ok(()),
                // Only Naive over there can restart itself.
                Ok(Some(Farewell::Restart(..))) => {
                    until = Some(Instant::now() + RETURN);
                    io::Error::other("Naive did not come back there")
                }
                Ok(None) => {
                    until.get_or_insert_with(|| Instant::now() + RETURN);
                    io::Error::other("Naive is closing there")
                }
                Err(error) => {
                    if crate::attach::lost(&error) {
                        until = Some(Instant::now() + RETURN);
                    }
                    error
                }
            },
            Err(error) => error,
        };
        let denied = error.kind() == io::ErrorKind::PermissionDenied;
        if !denied && until.is_some_and(|until| Instant::now() < until) {
            if !std::mem::replace(&mut told, true) {
                println!("Reconnecting to {}… Ctrl-C goes back", target.name);
            }
            sleep(Duration::from_secs(1)).await;
            continue;
        }
        (until, told) = (None, false);
        if !again(&format!("{} · {error}", target.name))? {
            return Ok(());
        }
    }
}

/// Going back to the workspace would hide the reason.
fn again(reason: &str) -> io::Result<bool> {
    print!("\n{reason}\n\nEnter tries again. q and Enter goes back. ");
    io::stdout().flush()?;
    let mut answer = String::new();
    let read = io::stdin().read_line(&mut answer)?;
    Ok(read > 0 && answer.trim().is_empty())
}
