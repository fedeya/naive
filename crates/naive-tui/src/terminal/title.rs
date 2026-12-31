use super::{Endpoint, Terminal};
use std::rc::Rc;

impl Terminal {
    pub fn local_host(&self) -> Option<std::sync::Weak<naive_pty::PtyHost>> {
        match &*self.pty {
            Endpoint::Local(host) => Some(std::sync::Arc::downgrade(host)),
            Endpoint::Shared(..) => None,
        }
    }

    pub fn osc_title(&self) -> &str {
        self.emulator.title().unwrap_or_default().trim()
    }

    /// Lets plugins ask without keeping the PTY open after it closes.
    pub fn watch(&self) -> naive_client::Foreground {
        let pty = Rc::downgrade(&self.pty);
        naive_client::Foreground::new(move || pty.upgrade()?.foreground_process())
    }
}
