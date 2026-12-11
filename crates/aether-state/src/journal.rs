use std::collections::{BTreeMap, VecDeque};

use crate::action::ActionResult;

pub const DEFAULT_JOURNAL_CAPACITY: usize = 512;

/// Bounded FIFO deduplication journal ensuring non-idempotent retried actions return the prior result.
#[derive(Debug, Clone)]
pub struct IdempotencyJournal {
    capacity: usize,
    order: VecDeque<String>,
    entries: BTreeMap<String, ActionResult>,
}

impl Default for IdempotencyJournal {
    fn default() -> Self {
        Self::new(DEFAULT_JOURNAL_CAPACITY)
    }
}

impl IdempotencyJournal {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::new(),
            entries: BTreeMap::new(),
        }
    }

    pub fn get(&self, idempotency_key: &str) -> Option<&ActionResult> {
        self.entries.get(idempotency_key)
    }

    pub fn record(&mut self, idempotency_key: impl Into<String>, result: ActionResult) {
        let key = idempotency_key.into();
        if let std::collections::btree_map::Entry::Occupied(mut e) = self.entries.entry(key.clone())
        {
            e.insert(result);
            return;
        }
        while self.order.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, result);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
