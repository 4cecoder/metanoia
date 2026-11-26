use crate::event::{Event, Filter};
use std::collections::VecDeque;

/// Bounded in-memory window of the newest events.
#[derive(Debug)]
pub(crate) struct Ring {
    capacity: usize,
    buf: VecDeque<Event>,
}

impl Ring {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            buf: VecDeque::with_capacity(capacity.min(4096)),
        }
    }

    pub(crate) fn push(&mut self, event: Event) {
        if self.capacity == 0 {
            return;
        }
        while self.buf.len() >= self.capacity {
            self.buf.pop_front();
        }
        self.buf.push_back(event);
    }

    /// Up to `limit` matching events, newest window, oldest first.
    pub(crate) fn query(&self, limit: usize, filter: &Filter) -> Vec<Event> {
        let mut out: Vec<Event> = self
            .buf
            .iter()
            .rev()
            .filter(|e| filter.matches(e))
            .take(limit)
            .cloned()
            .collect();
        out.reverse();
        out
    }
}
