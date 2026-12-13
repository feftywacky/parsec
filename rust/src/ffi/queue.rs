//! The event queue `pc_poll` drains. Live market data sits in a bounded ring that drops its
//! oldest entry on overflow (a stale tick is worth less than a gap); everything else --
//! account, order, connection and error events, and snapshot runs -- is never dropped.
use super::types::{PcEvent, PC_EV_ASSET_CTX, PC_F_SNAPSHOT};
use crossbeam_queue::{ArrayQueue, SegQueue};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone)]
pub struct EventQueue {
    market: Arc<ArrayQueue<PcEvent>>,
    priority: Arc<SegQueue<PcEvent>>,
    run_lock: Arc<Mutex<()>>,
    wake: Arc<(Mutex<()>, Condvar)>,
}

impl EventQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            market: Arc::new(ArrayQueue::new(capacity.max(64))),
            priority: Arc::new(SegQueue::new()),
            run_lock: Arc::new(Mutex::new(())),
            wake: Arc::new((Mutex::new(()), Condvar::new())),
        }
    }

    pub fn push(&self, event: PcEvent) {
        // Kinds up to PC_EV_ASSET_CTX are market data. A snapshot run (candle history) must
        // arrive whole, so it takes the lossless queue.
        if event.kind <= PC_EV_ASSET_CTX && event.flags & PC_F_SNAPSHOT == 0 {
            if let Err(rejected) = self.market.push(event) {
                let _ = self.market.pop();
                let _ = self.market.push(rejected);
            }
        } else {
            self.priority.push(event);
        }
        self.wake.1.notify_one();
    }

    /// Pushes a BEGIN..END snapshot run contiguously: two runs produced by different tasks
    /// never interleave, so a consumer can rebuild its state from one run at a time.
    pub fn push_run(&self, run: Vec<PcEvent>) {
        let _guard = self.run_lock.lock().unwrap_or_else(|e| e.into_inner());
        for event in run {
            self.push(event);
        }
    }

    /// Lossless events first, so an order update is never stuck behind a burst of ticks.
    pub fn pop(&self) -> Option<PcEvent> {
        self.priority.pop().or_else(|| self.market.pop())
    }

    pub fn wait(&self, duration: std::time::Duration) {
        let guard = self.wake.0.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.wake.1.wait_timeout(guard, duration);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::types::*;

    fn event(kind: u16, flags: u16, tag: u64) -> PcEvent {
        let mut event = PcEvent::rate(0, 0, tag).flagged(flags);
        event.kind = kind;
        event
    }

    #[test]
    fn market_overflow_drops_the_oldest_tick_and_keeps_the_newest() {
        let queue = EventQueue::new(64);
        for tag in 0..70 {
            queue.push(event(PC_EV_L2_BOOK, 0, tag));
        }
        let drained: Vec<u64> = std::iter::from_fn(|| queue.pop()).map(|e| e.req_id).collect();
        assert_eq!(drained.len(), 64);
        assert_eq!(drained.last(), Some(&69));
    }

    #[test]
    fn account_events_and_snapshot_runs_survive_a_market_data_flood() {
        let queue = EventQueue::new(64);
        queue.push_run(
            (0..500)
                .map(|i| event(PC_EV_CANDLE, run_flags(i, 500), i as u64))
                .collect(),
        );
        for tag in 0..1000 {
            queue.push(event(PC_EV_L2_BOOK, 0, tag));
        }
        queue.push(event(PC_EV_ACCOUNT, 0, 7));
        let drained: Vec<PcEvent> = std::iter::from_fn(|| queue.pop()).collect();
        let candles: Vec<u64> = drained
            .iter()
            .filter(|e| e.kind == PC_EV_CANDLE)
            .map(|e| e.req_id)
            .collect();
        assert_eq!(candles, (0..500).collect::<Vec<u64>>());
        assert_eq!(drained.iter().filter(|e| e.kind == PC_EV_ACCOUNT).count(), 1);
        // Lossless events drain ahead of live ticks.
        assert_eq!(drained[0].kind, PC_EV_CANDLE);
        assert_eq!(drained.last().unwrap().kind, PC_EV_L2_BOOK);
    }
}
