//! Shared session state for the composer and plugin views.
use naive_client::{History, LastResult, Outcome, Session, Setup, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Waiting for its directory.
    Preparing,
    Saved,
    Loading,
    New,
    Error,
    NeedsInput,
    Sending,
    Working,
    Done,
    Interrupted,
}

impl Activity {
    pub fn of(s: &Session) -> Self {
        use naive_client::AdvertisedTurn;
        if let Some(status) = s.advertised {
            return match status {
                AdvertisedTurn::Queued => Self::Preparing,
                AdvertisedTurn::Sending => Self::Sending,
                AdvertisedTurn::Running => Self::Working,
                AdvertisedTurn::NeedsInput => Self::NeedsInput,
            };
        }
        match s.setup {
            Some(Setup::Running { .. }) => return Self::Preparing,
            Some(Setup::Failed(_)) => return Self::Error,
            Some(Setup::Deferred) => return Self::New,
            None => {}
        }
        if matches!(s.history, History::Failed(_)) {
            return Self::Error;
        }
        if s.active_turn().is_none()
            && let Some(result) = s.summary.result
        {
            return match result {
                LastResult::Completed => Self::Done,
                LastResult::Interrupted => Self::Interrupted,
                LastResult::Failed => Self::Error,
            };
        }
        let Some(turn) = s.latest() else {
            return match s.history {
                History::Unloaded => Self::Saved,
                History::Loading => Self::Loading,
                History::Ready => Self::New,
                History::Failed(_) => Self::Error,
            };
        };
        if !turn.requests.is_empty() {
            return Self::NeedsInput;
        }
        match turn.status {
            Status::Queued => Self::Preparing,
            Status::Sending => Self::Sending,
            Status::Running => Self::Working,
            Status::Finished(Outcome::Completed) => Self::Done,
            Status::Finished(Outcome::Interrupted) => Self::Interrupted,
            Status::Finished(Outcome::Failed(_)) => Self::Error,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Saved => "saved",
            Self::Loading => "loading",
            Self::New => "new",
            Self::Error => "error",
            Self::NeedsInput => "needs_input",
            Self::Sending => "sending",
            Self::Working => "working",
            Self::Done => "done",
            Self::Interrupted => "interrupted",
        }
    }
}
