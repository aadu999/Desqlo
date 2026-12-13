//! Per-viewer screen pacing. Admission happens before capture so no encoded
//! deltas are dropped and a single frame larger than the budget can progress.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_FRAMES: usize = 3;
const INITIAL: usize = 512 * 1024;
const MIN: usize = 128 * 1024;
const MAX: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

struct Frame {
    id: u64,
    bytes: usize,
    started: Instant,
    queued: Instant,
}

pub(crate) struct ScreenWindow {
    pending: VecDeque<Frame>,
    budget: usize,
    fast: u8,
}

impl ScreenWindow {
    pub fn new() -> Self {
        Self {
            pending: VecDeque::new(),
            budget: INITIAL,
            fast: 0,
        }
    }

    pub fn sent(&mut self, id: u64, bytes: usize, started: Instant) {
        self.pending.push_back(Frame {
            id,
            bytes,
            started,
            queued: Instant::now(),
        });
    }

    pub fn full(&self) -> bool {
        self.pending.len() >= MAX_FRAMES
            || self.pending.iter().map(|frame| frame.bytes).sum::<usize>() >= self.budget
    }

    // ACK time includes queueing, transport and viewer decoding. Use the
    // dispatch timestamp so a busy capture thread does not inflate the sample.
    pub fn ack(&mut self, id: u64, received: Instant) {
        let Some(index) = self.pending.iter().position(|frame| frame.id == id) else {
            return;
        };
        let Some(delay) = received.checked_duration_since(self.pending[index].started) else {
            return;
        };
        self.pending.drain(..=index);
        if delay >= Duration::from_millis(180) {
            self.budget = (self.budget / 2).max(MIN);
            self.fast = 0;
        } else if delay <= Duration::from_millis(90) {
            self.fast += 1;
            if self.fast == 4 {
                self.budget = (self.budget + 64 * 1024).min(MAX);
                self.fast = 0;
            }
        } else {
            self.fast = 0;
        }
    }

    pub fn expire(&mut self, now: Instant) {
        while self
            .pending
            .front()
            .is_some_and(|f| now.duration_since(f.queued) >= TIMEOUT)
        {
            self.pending.pop_front();
            self.budget = MIN;
            self.fast = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_then_fast_feedback_controls_admission() {
        let mut window = ScreenWindow::new();
        let mut now = Instant::now();
        for id in 1..=3 {
            window.sent(id, 192 * 1024, now);
        }
        assert!(window.full());
        now += Duration::from_millis(220);
        window.ack(1, now);
        assert!(window.full());
        window.ack(2, now);
        assert!(window.full());
        window.ack(3, now);
        assert_eq!(window.budget, MIN);
        for id in 4..=131 {
            assert!(!window.full());
            window.sent(id, 192 * 1024, now);
            if id == 4 {
                assert!(window.full());
            }
            if id == 12 {
                assert!(!window.full());
            }
            now += Duration::from_millis(35);
            window.ack(id, now);
        }
        assert_eq!(window.budget, MAX);
    }

    #[test]
    fn small_updates_keep_three_slots_and_only_real_acks_release_them() {
        let now = Instant::now();
        let mut window = ScreenWindow::new();
        for id in 8..=10 {
            assert!(!window.full());
            window.sent(id, 512, now);
        }
        for id in [7, 11, u64::MAX] {
            window.ack(id, now);
            assert!(window.full());
        }
        window.ack(9, now);
        assert_eq!(window.pending.len(), 1);
        window.ack(9, now);
        assert_eq!(window.pending.front().unwrap().id, 10);
    }

    #[test]
    fn oversized_frame_can_progress_and_timeout_recovers_conservatively() {
        let now = Instant::now();
        let mut window = ScreenWindow::new();
        window.sent(1, MAX * 2, now);
        window.expire(now + TIMEOUT / 2);
        assert!(window.full());
        window.expire(window.pending[0].queued + TIMEOUT);
        assert!(!window.full());
        window.sent(2, MIN, now + TIMEOUT);
        window.ack(1, now + TIMEOUT);
        assert!(window.full());
    }

    // Simulate a serialized 8 Mbit/s bottleneck and a fixed 40 ms return
    // delay. Capture opportunities every 16 ms, no codec or transport overhead.
    #[test]
    fn compare_fixed_and_adaptive_queue_delay() {
        fn simulate(adaptive: bool, bytes: usize) -> (usize, u64) {
            let start = Instant::now();
            let mut window = ScreenWindow::new();
            let mut sent = 0;
            let mut available = 0;
            let mut feedback = VecDeque::new();
            let mut delays = Vec::new();
            for ms in 0..10_000_u64 {
                let now = start + Duration::from_millis(ms);
                while let Some(&(due, id, delay)) = feedback.front() {
                    if due > ms {
                        break;
                    }
                    feedback.pop_front();
                    window.ack(id, now);
                    delays.push(delay);
                }
                let full = if adaptive {
                    window.full()
                } else {
                    window.pending.len() >= 3
                };
                if ms % 16 == 0 && !full {
                    sent += 1;
                    window.sent(sent, bytes, now);
                    available = available.max(ms) + (bytes as u64).div_ceil(1000);
                    let due = available + 40;
                    feedback.push_back((due, sent, due - ms));
                }
            }
            delays.sort_unstable();
            (delays.len(), delays[delays.len() / 2])
        }
        let fixed = simulate(false, 192 * 1024);
        let adaptive = simulate(true, 192 * 1024);
        println!("192 KiB (completed, median ms): fixed {fixed:?}, adaptive {adaptive:?}");
        assert!(adaptive.1 < fixed.1 / 2);
        assert!(adaptive.0 * 10 >= fixed.0 * 7);
        assert_eq!(simulate(false, 4096), simulate(true, 4096));
    }
}
