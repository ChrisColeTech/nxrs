//! Playback-thread wall time, not summed worker time. Only the playback
//! call's own processor interval is nested inside its EXEC interval.
use super::*;
use std::time::Duration;

thread_local! {
    static PROCESSOR: Cell<Option<Processor>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Default)]
pub(super) struct Processor {
    pub total: Duration,
    pub checkpoint: Duration,
    pub mutex: Duration,
    pub resume: Duration,
}

pub(super) fn processed(time: Processor) {
    PROCESSOR.with(|slot| slot.set(Some(time)));
}

pub(super) struct Cadence {
    last: Instant,
    sums: [Duration; 5],
    waits: [Duration; 5],
    tag_waits: u64,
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
            waits: [Duration::ZERO; 5], tag_waits: 0,
            blocks: 0, fifo: 0, empty: 0, max: Duration::ZERO,
        }
    }

    pub(super) fn wait_tag(&mut self, out: &Stream) {
        let entered = Instant::now();
        let awake = without_core(|| {
            out.wait(10);
            Instant::now()
        });
        self.tag_waits += 1;
        self.waits[0] += awake - entered;
        self.waits[1] += awake.elapsed();
    }

    fn add(&mut self, ready: Instant, rendered: Instant, end: Instant, inner: Processor) {
        let start = std::mem::replace(&mut self.last, end);
        let gap = end - start;
        let phases = [ready - start, (rendered - ready).saturating_sub(inner.total),
            inner.total, end - rendered, gap];
        self.waits[2] += inner.checkpoint;
        self.waits[3] += inner.mutex;
        self.waits[4] += inner.resume;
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
        let [tag, back, checkpoint, mutex, resume] = self.waits.map(|t| t.as_secs_f64() * 2.5);
        crate::log!(
            "audren cadence: present {} appended {} (last 400: FIFO {}, empty {}), ms/block tag+core {release:.3}, EXEC outside {outer:.3}, processor {process:.3}, append {append:.3}, total {total:.3}, p99 bin {} ms, max {:.3} ms; {}",
            crate::nvn::presents(), self.blocks, self.fifo, self.empty, p99 as f64 / 4.0,
            self.max.as_secs_f64() * 1000.0, out.progress()
        );
        crate::log!(
            "audren nested ms/append: {} tag waits {tag:.3} + resume {back:.3}; playback processor checkpoint {checkpoint:.3}, mutex incl release {mutex:.3} + resume {resume:.3}",
            self.tag_waits
        );
        *self = Self { last: self.last, blocks: self.blocks, ..Self::new() };
    }
}

#[test]
fn sum_wall_once_even_when_update_produces_a_queued_block() {
    let mut c = Cadence::new();
    let start = c.last;
    let ms = Duration::from_millis;
    let inner = Processor { total: ms(4), checkpoint: ms(1), mutex: ms(1), resume: ms(1) };
    c.add(start + ms(2), start + ms(8), start + ms(9), inner);
    c.add(start + ms(10), start + ms(10), start + ms(11), Processor::default());
    assert_eq!(c.sums, [ms(3), ms(2), ms(4), ms(2), ms(11)]);
    assert_eq!(c.waits, [ms(0), ms(0), ms(1), ms(1), ms(1)]);
    assert_eq!(c.max, ms(9));
    assert_eq!(c.gaps[36], 1);
}
