use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use naive_client::{
    App, Binding, Command, Mode, PanelId, ResourceId, TerminalPlacement, TerminalSpec,
};
use naive_tui::{Appearance, Input, TerminalCommand, TerminalOutput, Tui, View, test_support::*};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Position, Rect},
    style::Color,
};
use std::time::Duration;
use tokio::{sync::mpsc, time::Instant};

mod fonts;
mod prefix;
mod tables;
mod view;
mod vim;
mod windows;
