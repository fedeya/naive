//! Lua configuration, view composition and callbacks. A `Role` selects the daemon, a client or both.
mod agent;
pub mod config;
mod crypto;
mod expression;
mod files;
mod float;
mod modal;
#[cfg(any(test, feature = "live-lua"))]
mod optional;
mod role;
mod runtime;
mod workspace;

pub use agent::{AgentConfig, ToolReply, ToolRequest};
pub use role::Role;
pub use runtime::{Runtime, install_modules};
