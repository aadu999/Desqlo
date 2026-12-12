use std::collections::{BTreeMap, VecDeque};

use crate::action::ActionResult;

pub const DEFAULT_JOURNAL_CAPACITY: usize = 512;

const MAX_CACHED_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
struct Entry {
    binding: [u8; 32],
    result: Option<ActionResult>,
    bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryError {
    Conflict,
    ResultExpired,
}

/// Bounded FIFO deduplication journal ensuring non-idempotent retried actions return the prior result.
#[derive(Debug, Clone)]
pub struct IdempotencyJournal {
    capacity: usize,
    order: VecDeque<String>,
    entries: BTreeMap<String, Entry>,
    bytes: usize,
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
            bytes: 0,
        }
    }

    pub fn get(&self, key: &str, binding: [u8; 32]) -> Result<Option<&ActionResult>, RetryError> {
        let Some(entry) = self.entries.get(key) else {
            return Ok(None);
        };
        if binding != entry.binding {
            return Err(RetryError::Conflict);
        }
        entry
            .result
            .as_ref()
            .map(Some)
            .ok_or(RetryError::ResultExpired)
    }

    pub fn record(&mut self, key: impl Into<String>, binding: [u8; 32], result: ActionResult) {
        self.insert(key.into(), binding, result, MAX_CACHED_BYTES);
    }

    fn insert(&mut self, key: String, binding: [u8; 32], result: ActionResult, limit: usize) {
        if self.entries.contains_key(&key) {
            return;
        }
        if self.order.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
            && let Some(removed) = self.entries.remove(&oldest)
        {
            self.bytes -= removed.bytes;
        }
        let bytes = result.action_id.len()
            + result.verification.detail.len()
            + result.message.as_ref().map_or(0, String::len)
            + result.error_code.as_ref().map_or(0, String::len)
            + result.artifact_webp_b64.as_ref().map_or(0, String::len)
            + result
                .observed_effects
                .iter()
                .map(String::len)
                .sum::<usize>();
        self.order.push_back(key.clone());
        self.entries.insert(
            key,
            Entry {
                binding,
                bytes,
                result: Some(result),
            },
        );
        self.bytes += bytes;
        // Retain the key even if the response has to be dropped. A large screenshot
        // must not cause a recent command to run twice.
        for id in &self.order {
            if self.bytes <= limit {
                break;
            }
            if let Some(entry) = self.entries.get_mut(id) {
                self.bytes -= entry.bytes;
                entry.bytes = 0;
                entry.result = None;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
