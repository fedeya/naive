//! Lua configuration, view composition and callbacks for a single client.
mod agent;
pub mod config;
mod files;
mod float;
mod modal;
mod runtime;
mod workspace;

pub use agent::ToolReply;
pub use runtime::{Runtime, install_modules};
