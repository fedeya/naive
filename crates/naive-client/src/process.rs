//! Processes started by plugins. They have no terminal and report as messages.
use std::{path::PathBuf, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    pub foreground: bool,
    pub service: bool,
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
    /// Report raw bytes of stdout instead of lines.
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessInput {
    /// Write once, then send EOF.
    Text(String),
    /// Accept writes until CloseStdin.
    Pipe,
    /// Start with a seekable regular file as standard input.
    File(PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProcessRequest {
    Start(u64, ProcessSpec),
    Write(u64, Vec<u8>),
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
    /// Raw bytes of stdout, split anywhere.
    Data(Vec<u8>),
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
