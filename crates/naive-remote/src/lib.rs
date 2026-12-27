//! Reach the workspace of another computer. A Lua transport supplies a command
//! whose stdin and stdout lead there. Encryption, pairing and permissions live
//! here, so a transport can neither read a session nor let anybody in.
#![cfg(unix)]
mod client;
mod devices;
mod gateway;
mod identity;
mod tunnel;

pub use client::{Invitation, Paired, Target, connect, pair};
pub use gateway::serve;

pub fn socket(workspace: &std::path::Path) -> std::path::PathBuf {
    workspace.with_extension("remote.sock")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How this computer introduces itself unless the plugin chooses a name.
fn host_name() -> String {
    let system = rustix::system::uname();
    let name = system.nodename().to_string_lossy();
    clean(name.split('.').next().unwrap_or_default())
}

/// The other side chooses its name, and it ends up on screen.
fn clean(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    if name.is_empty() {
        "Computer".into()
    } else {
        name
    }
}
