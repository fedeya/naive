//! Lua configuration, view composition and callbacks. A `Role` selects the daemon, a client or both.
mod agent;
pub mod config;
mod document;
mod expression;
mod files;
pub use files::list_files;
mod float;
mod modal;
#[cfg(any(test, feature = "live-lua"))]
mod optional;
mod role;
mod runtime;
mod workspace;

pub use agent::{ToolReply, ToolRequest};
pub use role::Role;
pub use runtime::{OutboundPlugin, Runtime, SessionEvent, install_modules};
