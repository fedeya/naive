//! A foreground job can change without sending a terminal title sequence.
use super::Terminal;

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

impl Terminal {
    pub fn title(&mut self) -> &str {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(pid) = self.master.process_group_leader() {
            // The process group may exist just before exec. Refresh even
            // if the PID stays the same (also handles a shell's exec builtin).
            if self
                .foreground
                .as_ref()
                .is_none_or(|(last, _, at)| *last != pid || at.elapsed().as_millis() >= 250)
            {
                let name = process_name(pid).unwrap_or_default();
                self.foreground = Some((pid, name, std::time::Instant::now()));
            }
            if let Some((_, name, _)) = &self.foreground
                && !name.trim().is_empty()
            {
                return name.trim();
            }
        }
        self.emulator.title().unwrap_or_default().trim()
    }
}
