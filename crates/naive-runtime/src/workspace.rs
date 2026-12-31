//! Lua owns layout and content. Only visible rows and stable action keys reach the frontend.
use std::collections::HashMap;

use mlua::{Function, Lua, LuaSerdeExt, Result, Table};
use naive_client::{App, Outcome, PanelId, RunId, Session, Status};

use crate::runtime::rendering;

mod input;
mod lines;
mod resource;
mod text;
mod transcript;

pub(crate) use lines::{display, item_key, line, lines, placements};
pub(super) use resource::Resource;

mod layout;
mod lazy;
mod lend;
mod rows;
mod scene;
mod snapshot;

pub(crate) use layout::{extent, node_extent};
use lend::item_status;
pub(super) use lend::lend;
pub(super) use rows::{html_lines, project_rows, styled_rows};
pub(crate) use rows::{parse_thumbnail, thumbnail_graphic};
pub(crate) use scene::Scene;
pub(super) use snapshot::{RequestTarget, option_list, session_item, terminal_item, terminal_list};

pub(crate) use scene::resource_error;
