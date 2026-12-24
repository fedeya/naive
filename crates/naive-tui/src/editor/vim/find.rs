//! Character searches are confined to the current logical line.
use super::{Vim, end, next, prev, start};

impl Vim {
    pub(super) fn find_char(
        &mut self,
        op: Option<char>,
        motion: char,
        target: char,
        count: usize,
        again: bool,
    ) -> bool {
        let s = &self.state.text;
        let at = self.state.at;
        let forward = motion.is_lowercase();
        let till = matches!(motion, 't' | 'T');
        let mut pos = at;
        let boundary = if forward { end(s, at) } else { start(s, at) };
        for n in 0..count {
            loop {
                if pos == boundary {
                    return false;
                }
                pos = if forward { next(s, pos) } else { prev(s, pos) };
                if forward && pos == boundary {
                    return false;
                }
                if again
                    && till
                    && n == 0
                    && (if forward { prev(s, pos) } else { next(s, pos) }) == at
                {
                    continue;
                }
                if s[pos..].starts_with(target) {
                    break;
                }
            }
        }
        if till {
            pos = if forward { prev(s, pos) } else { next(s, pos) };
        }
        if let Some(op) = op {
            if forward {
                self.operate(op, at, next(s, pos), false)
            } else {
                self.operate(op, pos, at, false)
            }
        } else {
            self.state.at = pos;
            false
        }
    }
}
