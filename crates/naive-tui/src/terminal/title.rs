//! A foreground job can change without sending a terminal title sequence.
use super::Terminal;
use portable_pty::MasterPty;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
fn process_name(pid: i32) -> Option<String> {
    let mut bytes = [0u8; 256];
    // SAFETY: proc_name writes at most the provided buffer length.
    let count = unsafe { libc::proc_name(pid, bytes.as_mut_ptr().cast(), bytes.len() as u32) };
    (count > 0).then(|| String::from_utf8_lossy(&bytes[..count as usize]).into_owned())
}

#[cfg(target_os = "linux")]
fn process_name(pid: i32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()
}

/// The PTY and the last program seen in front of it.
pub(super) struct Foreground {
    pub master: Box<dyn MasterPty + Send>,
    last: RefCell<Option<(i32, String, Instant)>>,
}

impl Foreground {
    /// `launched` stands in until the child has replaced its own image.
    pub fn new(master: Box<dyn MasterPty + Send>, launched: Option<(i32, String)>) -> Self {
        let last = launched.map(|(pid, name)| (pid, name, Instant::now()));
        Self {
            master,
            last: RefCell::new(last),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn name(&self) -> Option<String> {
        let pid = self.master.process_group_leader()?;
        let mut last = self.last.borrow_mut();
        // The process group may exist just before exec. Refresh even
        // if the PID stays the same (also handles a shell's exec builtin).
        if last
            .as_ref()
            .is_none_or(|(old, _, at)| *old != pid || at.elapsed() >= Duration::from_millis(250))
        {
            *last = Some((pid, process_name(pid).unwrap_or_default(), Instant::now()));
        }
        let (_, name, _) = last.as_ref()?;
        Some(name.trim().to_owned()).filter(|name| !name.is_empty())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn name(&self) -> Option<String> {
        None
    }
}

impl Terminal {
    pub fn title(&self) -> String {
        self.foreground
            .name()
            .unwrap_or_else(|| self.emulator.title().unwrap_or_default().trim().to_owned())
    }

    /// Lets plugins ask without keeping the PTY open after it closes.
    pub fn watch(&self) -> naive_client::Foreground {
        let foreground = Rc::downgrade(&self.foreground);
        naive_client::Foreground::new(move || foreground.upgrade()?.name())
    }
}
