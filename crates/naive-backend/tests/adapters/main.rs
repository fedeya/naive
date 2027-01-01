use naive_backend::{InMemory, test_support::*};

mod claude_replay;
mod opencode_replay;
mod replay;

#[derive(Default)]
struct IdleTimers {
    pending: std::collections::BTreeSet<u64>,
}

impl IdleTimers {
    fn collect(&mut self, mut output: Vec<Output>) -> Vec<Output> {
        output.retain(|item| match item {
            Output::Timer(TimerRequest::Schedule(id, delay))
                if *delay == std::time::Duration::from_secs(300) =>
            {
                assert!(self.pending.insert(*id));
                false
            }
            Output::Timer(TimerRequest::Cancel(id)) => !self.pending.remove(id),
            _ => true,
        });
        output
    }

    fn only(&self) -> u64 {
        assert_eq!(
            self.pending.len(),
            1,
            "expected one five-minute idle expiry"
        );
        *self.pending.first().unwrap()
    }
}
