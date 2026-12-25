//! Processes started by plugins. They have no terminal and report as messages.
use std::{path::PathBuf, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    /// Program followed by its arguments. No shell interprets them.
    pub argv: Vec<String>,
    /// Defaults to the directory of the terminal in use.
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub stdin: Option<ProcessInput>,
    pub timeout: Option<Duration>,
    /// Report lines as they arrive instead of collecting them.
    pub stream_stdout: bool,
    pub stream_stderr: bool,
    /// Supports the workspace instead of doing work that someone waits for.
    pub service: bool,
    /// Borrow the terminal in use instead of running without one.
    pub foreground: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessInput {
    /// Write once, then send EOF.
    Text(String),
    /// Accept writes until CloseStdin.
    Pipe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessRequest {
    Start(u64, ProcessSpec),
    Write(u64, String),
    CloseStdin(u64),
    Kill(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProcessEvent {
    Output(Stream, Vec<String>),
    /// Always the last event.
    Exited(ProcessResult),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProcessResult {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// Why Naive could not start the process or had to stop it.
    pub error: Option<String>,
}
