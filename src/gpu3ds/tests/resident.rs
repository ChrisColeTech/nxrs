//! GPU-resident colour targets (3DS-W5d): which guest ranges a target owns, when its bytes must be
//! read back (a guest read, a partial write, a transfer reading it, another target over it), and
//! when a pass uploads, clears or keeps the host image.

use gpu3ds::resident::{fast_hash, Start, Table};
use gpu3ds::transfer::{self, DisplayTransfer};

const TOP: (u32, u32, u32, u32) = (0x1837_0800, 0, 240, 400);
/// Sonic's bottom-screen target lies inside the top one's bytes
const BOTTOM: (u32, u32, u32, u32) = (0x1838_3400, 0, 240, 400);

fn range(key: (u32, u32, u32, u32)) -> (u32, u32) {
    Table::range(key, 4)
}

#[test]
fn a_new_target_uploads_then_keeps_and_owns_its_range() {
    let mut t = Table::default();
    let (s, e) = range(TOP);
    assert_eq!(e - s, 240 * 400 * 4);
    assert_eq!(t.begin_pass(TOP, s, e, 1, || 7), Start::Upload, "the first pass loads guest memory");
    assert!(t.targets[&TOP].dirty, "the GPU holds the newer bytes after a pass");
    // the next lists find the same guest bytes: the image is kept, nothing moves
    assert_eq!(t.begin_pass(TOP, s, e, 2, || 7), Start::Keep);
    assert_eq!(t.begin_pass(TOP, s, e, 2, || panic!("checked once a list")), Start::Keep);
    // a guest read anywhere in the range needs the bytes back; outside it, nothing does
    assert_eq!(t.dirty_in(s + 100, s + 104, None), vec![TOP]);
    assert!(t.dirty_in(e, e + 16, None).is_empty());
    assert!(t.dirty_in(s - 16, s, None).is_empty());
    t.synced(TOP, 9);
    assert!(t.dirty_in(s, e, None).is_empty(), "read back: guest memory is current");
    assert_eq!(t.begin_pass(TOP, s, e, 3, || 9), Start::Keep, "the read-back's own bytes are not a CPU write");
}

#[test]
fn a_cpu_write_no_hook_saw_wins_at_the_next_list() {
    let mut t = Table::default();
    let (s, e) = range(TOP);
    t.begin_pass(TOP, s, e, 1, || 1);
    t.synced(TOP, 2);
    assert_eq!(t.begin_pass(TOP, s, e, 2, || 3), Start::Upload, "the guest bytes changed under the image");
}

#[test]
fn writes_make_targets_stale_and_fills_clear_or_stale_them() {
    let mut t = Table::default();
    let (s, e) = range(TOP);
    t.begin_pass(TOP, s, e, 1, || 1);
    // a transfer writing into the range: the next pass uploads
    t.written(s + 0x100, s + 0x200);
    assert!(!t.targets[&TOP].dirty && t.targets[&TOP].stale);
    assert_eq!(t.begin_pass(TOP, s, e, 2, || 1), Start::Upload);
    // a fill over all of it: a clear, no upload, no read-back
    t.filled(s, e, |_| Some([0.0, 0.0, 0.0, 1.0]));
    assert!(t.dirty_in(s, e, None).is_empty());
    assert_eq!(t.begin_pass(TOP, s, e, 3, || 5), Start::Clear([0.0, 0.0, 0.0, 1.0]));
    // a fill over part of it (the caller read the target back first): stale
    t.filled(s, s + 0x1000, |_| Some([1.0; 4]));
    assert_eq!(t.begin_pass(TOP, s, e, 4, || 5), Start::Upload);
    // a whole fill whose pattern is not one colour of the format: stale too
    t.filled(s, e, |_| None);
    assert_eq!(t.begin_pass(TOP, s, e, 5, || 5), Start::Upload);
}

#[test]
fn a_target_drawn_over_another_takes_its_bytes() {
    let mut t = Table::default();
    let (ts, te) = range(TOP);
    let (bs, be) = range(BOTTOM);
    assert!(bs > ts && bs < te, "the two targets alias");
    t.begin_pass(TOP, ts, te, 1, || 1);
    // before the bottom pass the top one's newer bytes must land in guest memory
    assert_eq!(t.dirty_in(bs, be, Some(BOTTOM)), vec![TOP]);
    t.synced(TOP, 2);
    assert_eq!(t.begin_pass(BOTTOM, bs, be, 1, || 3), Start::Upload);
    assert!(t.targets[&TOP].stale && !t.targets[&TOP].dirty, "the bottom pass owns the shared bytes now");
    assert_eq!(t.dirty_in(ts, te, Some(TOP)), vec![BOTTOM], "and drawing the top again reads the bottom back first");
}

#[test]
fn transfer_ranges_cover_what_the_copy_engine_reads_and_writes() {
    // the top screen's display transfer: 240x400 RGBA8 in, RGB8 out
    let t = DisplayTransfer { input: TOP.0, output: 0x1800_0000, input_dims: 240 | (400 << 16), output_dims: 240 | (400 << 16), flags: 0x1000 };
    assert_eq!(t.input_range(), range(TOP));
    assert_eq!(t.output_range(), (0x1800_0000, 0x1800_0000 + 240 * 400 * 3));
    // the 2x2 downscale writes a quarter of its output size register
    let d = DisplayTransfer { input: 0x183c_e400, output: 0x1844_e400, input_dims: 256 | (512 << 16), output_dims: 256 | (512 << 16), flags: 0x200_0020 };
    assert_eq!(d.output_range(), (0x1844_e400, 0x1844_e400 + 128 * 256 * 4));
    // a texture copy with gaps: 3 lines of 32 bytes skipping 16 read 3*32 + 2*16 bytes
    let ((is, ie), (os, oe)) = transfer::texture_copy_ranges(0x1000, 0x2000, 96, 2 | (1 << 16), 6);
    assert_eq!((is, ie), (0x1000, 0x1000 + 96 + 32));
    assert_eq!((os, oe), (0x2000, 0x2000 + 96));
    // Sonic's capture copy reads the whole top target
    let ((is, ie), _) = transfer::texture_copy_ranges(TOP.0, 0x183c_e400, 0x5dc00, 0x5dc00 >> 4, 0x5dc00 >> 4);
    assert_eq!((is, ie), range(TOP));
}

#[test]
fn the_hash_sees_one_changed_byte() {
    let mut bytes = vec![0u8; 240 * 400 * 4];
    let a = fast_hash(&bytes);
    bytes[123_457] = 1;
    assert_ne!(a, fast_hash(&bytes));
    bytes.push(0);
    assert_ne!(fast_hash(&bytes[..bytes.len() - 1]), fast_hash(&bytes), "the length is part of it");
}
