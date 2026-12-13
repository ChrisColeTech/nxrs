//! Playback-thread wall time, not summed worker time. Only the playback
//! call's own processor interval is nested inside its EXEC interval.
use super::*;
use std::time::Duration;

thread_local! {
    static PROCESSOR: Cell<Option<Duration>> = const { Cell::new(None) };
}

pub(super) fn processed(time: Duration) {
    PROCESSOR.with(|slot| slot.set(Some(time)));
}

pub(super) struct Cadence {
    last: Instant,
    sums: [Duration; 5],
    gaps: [u32; 101],
    blocks: u64,
    fifo: u64,
    empty: u64,
    max: Duration,
}

impl Cadence {
    pub(super) fn new() -> Self {
        Self {
            last: Instant::now(), sums: [Duration::ZERO; 5], gaps: [0; 101],
            blocks: 0, fifo: 0, empty: 0, max: Duration::ZERO,
        }
    }

    fn add(&mut self, ready: Instant, rendered: Instant, end: Instant, inner: Duration) {
        let start = std::mem::replace(&mut self.last, end);
        let gap = end - start;
        let phases = [ready - start, (rendered - ready).saturating_sub(inner),
            inner, end - rendered, gap];
        for (sum, d) in self.sums.iter_mut().zip(phases) {
            *sum += d;
        }
        self.max = self.max.max(gap);
        self.gaps[(gap.as_micros() / 250).min(100) as usize] += 1;
        self.blocks += 1;
    }

    pub(super) fn append(&mut self, ready: Instant, rendered: Instant, fifo: bool, empty: bool, out: &Stream) {
        let inner = PROCESSOR.with(Cell::take).unwrap_or_default();
        self.add(ready, rendered, Instant::now(), inner);
        self.fifo += fifo as u64;
        self.empty += empty as u64;
        if self.blocks % 400 != 0 {
            return;
        }
        let mut count = 0;
        let p99 = self.gaps.iter().position(|n| {
            count += n;
            count >= 396
        }).unwrap_or(100);
        let [release, outer, process, append, total] = self.sums.map(|t| t.as_secs_f64() * 2.5);
        crate::log!(
            "audren cadence: present {} appended {} (last 400: FIFO {}, empty {}), ms/block tag+core {release:.3}, EXEC outside {outer:.3}, processor {process:.3}, append {append:.3}, total {total:.3}, p99 bin {} ms, max {:.3} ms; {}",
            crate::nvn::presents(), self.blocks, self.fifo, self.empty, p99 as f64 / 4.0,
            self.max.as_secs_f64() * 1000.0, out.progress()
        );
        *self = Self { last: self.last, blocks: self.blocks, ..Self::new() };
    }
}

#[test]
fn sum_wall_once_even_when_update_produces_a_queued_block() {
    let mut c = Cadence::new();
    let start = c.last;
    let ms = Duration::from_millis;
    c.add(start + ms(2), start + ms(8), start + ms(9), ms(4));
    c.add(start + ms(10), start + ms(10), start + ms(11), ms(0));
    assert_eq!(c.sums, [ms(3), ms(2), ms(4), ms(2), ms(11)]);
    assert_eq!(c.max, ms(9));
    assert_eq!(c.gaps[36], 1);
}
