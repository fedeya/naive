/// Which side of a workspace a Lua state runs. Both sides load the same
/// init.lua, and `naive.role` tells it where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Both sides in one process.
    #[default]
    Combined,
    /// Sessions, agents, tools and programs, without a screen.
    Daemon,
    /// Layout, keys and dialogs of one terminal.
    Client,
}

impl Role {
    /// The value of `naive.role`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Combined => "combined",
            Self::Daemon => "daemon",
            Self::Client => "client",
        }
    }

    pub fn has_daemon(self) -> bool {
        self != Self::Client
    }

    pub fn has_client(self) -> bool {
        self != Self::Daemon
    }
}
