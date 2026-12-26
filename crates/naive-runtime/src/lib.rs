//! Lua configuration, view composition and callbacks for a single client.
mod agent;
pub mod config;
mod crypto;
mod expression;
mod files;
mod float;
mod modal;
#[cfg(any(test, feature = "live-lua"))]
mod optional;
mod runtime;
mod workspace;

pub use agent::{AgentConfig, ToolReply, ToolRequest};
pub use runtime::{Runtime, install_modules};
