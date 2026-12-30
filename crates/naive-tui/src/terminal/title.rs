use super::{Endpoint, Terminal};
use std::rc::Rc;

impl Terminal {
    pub fn is_local(&self) -> bool {
        matches!(*self.pty, Endpoint::Local(_))
    }

    pub fn title(&self) -> String {
        self.pty
            .foreground_process()
            .unwrap_or_else(|| self.osc_title().to_owned())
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
