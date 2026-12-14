//! What a decoder that gives pictures in decode order (VideoToolbox, `macos.rs`) must read from an H.264 stream to
//! give them in display order: the sequence parameter set's picture-order fields and each picture's order count
//! (ITU-T H.264 7.3.2.1.1, 7.3.3 and 8.2.1). Progressive frames; a field pair's order is its top field's. Built on
//! every target so its tests run on the host.

const IDR: u8 = 5;

/// The fields of a sequence parameter set that the picture order needs.
#[derive(Debug, Default, PartialEq)]
pub struct Sps {
    profile: u64,
    separate_colour_planes: bool,
    frame_num_bits: u32,
    frames_only: bool,
    poc_type: u64,
    poc_lsb_bits: u32,
    delta_always_zero: bool,
    offset_non_ref: i64,
    offsets_ref: Vec<i64>,
    ref_frames: u64,
}

impl Sps {
    /// The most pictures to hold to give them in display order: none for the Baseline profile (it has no B
    /// pictures) and for order type 2 (display order is decode order), else `max_num_ref_frames`, which is at least
    /// the stream's real reordering.
    pub fn reorder_depth(&self) -> usize {
        if self.profile == 66 || self.poc_type == 2 {
            0
        } else {
            self.ref_frames.min(16) as usize
        }
    }

    /// `nal`: the set's NAL unit with its header byte. None when it is cut short.
    pub fn parse(nal: &[u8]) -> Option<Sps> {
        let b = payload(nal);
        let mut r = Bits { b: &b, at: 0 };
        let mut s = Sps {
            profile: r.read(8)?,
            ..Default::default()
        };
        r.read(16)?; // constraints, level
        r.ue()?; // the set's id
        if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&s.profile) {
            let chroma = r.ue()?;
            if chroma == 3 {
                s.separate_colour_planes = r.read(1)? == 1;
            }
            r.ue()?; // bit depths
            r.ue()?;
            r.read(1)?; // transform bypass
            if r.read(1)? == 1 {
                for i in 0..if chroma == 3 { 12 } else { 8 } {
                    if r.read(1)? == 1 {
                        r.skip_scaling_list(if i < 6 { 16 } else { 64 })?;
                    }
                }
            }
        }
        s.frame_num_bits = r.ue()?.min(12) as u32 + 4;
        s.poc_type = r.ue()?;
        match s.poc_type {
            0 => s.poc_lsb_bits = r.ue()?.min(12) as u32 + 4,
            1 => {
                s.delta_always_zero = r.read(1)? == 1;
                s.offset_non_ref = r.se()?;
                r.se()?; // top to bottom field
                for _ in 0..r.ue()?.min(255) {
                    s.offsets_ref.push(r.se()?);
                }
            }
            _ => {}
        }
        s.ref_frames = r.ue()?;
        r.read(1)?; // gaps in frame_num
        r.ue()?; // width in macroblocks
        r.ue()?; // height in map units
        s.frames_only = r.read(1)? == 1;
        Some(s)
    }
}

/// The running state of the order count (8.2.1) between the pictures of a stream.
#[derive(Default)]
pub struct Order {
    msb: i64,
    lsb: i64,
    frame_num: i64,
    frame_num_offset: i64,
    decoded: i64,
}

impl Order {
    /// The order count of the picture whose first slice is `nal`, and whether it starts anew (an IDR: every picture
    /// before it is shown before it).
    pub fn of(&mut self, sps: &Sps, nal: &[u8]) -> Option<(i64, bool)> {
        let header = *nal.first()?;
        let (idr, reference) = (header & 31 == IDR, header & 0x60 != 0);
        let b = payload(&nal[..nal.len().min(64)]);
        let mut r = Bits { b: &b, at: 0 };
        r.ue()?; // first macroblock
        r.ue()?; // slice type
        r.ue()?; // picture parameter set
        if sps.separate_colour_planes {
            r.read(2)?;
        }
        let frame_num = r.read(sps.frame_num_bits)? as i64;
        let mut bottom = false;
        if !sps.frames_only && r.read(1)? == 1 {
            bottom = r.read(1)? == 1;
        }
        if idr {
            r.ue()?; // idr_pic_id
            *self = Order::default();
        }
        self.decoded += 1;
        let poc = match sps.poc_type {
            0 => {
                let lsb = r.read(sps.poc_lsb_bits)? as i64;
                let max = 1i64 << sps.poc_lsb_bits;
                let msb = if lsb < self.lsb && self.lsb - lsb >= max / 2 {
                    self.msb + max
                } else if lsb > self.lsb && lsb - self.lsb > max / 2 {
                    self.msb - max
                } else {
                    self.msb
                };
                if reference && !bottom {
                    (self.msb, self.lsb) = (msb, lsb);
                }
                msb + lsb
            }
            1 => {
                if !idr && self.frame_num > frame_num {
                    self.frame_num_offset += 1 << sps.frame_num_bits;
                }
                self.frame_num = frame_num;
                let cycle = sps.offsets_ref.len() as i64;
                let mut n = if cycle > 0 {
                    self.frame_num_offset + frame_num
                } else {
                    0
                };
                if !reference && n > 0 {
                    n -= 1;
                }
                let mut poc = 0;
                if n > 0 {
                    let whole: i64 = sps.offsets_ref.iter().sum();
                    let part: i64 = sps
                        .offsets_ref
                        .iter()
                        .take(((n - 1) % cycle) as usize + 1)
                        .sum();
                    poc = (n - 1) / cycle * whole + part;
                }
                if !reference {
                    poc += sps.offset_non_ref;
                }
                if !sps.delta_always_zero {
                    poc += r.se()?;
                }
                poc
            }
            _ => self.decoded,
        };
        Some((poc, idr))
    }
}

/// A NAL unit's payload: without its header byte and its emulation prevention bytes (00 00 03).
fn payload(nal: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(nal.len());
    for (i, &x) in nal.iter().enumerate().skip(1) {
        if !(x == 3 && i >= 3 && nal[i - 1] == 0 && nal[i - 2] == 0) {
            b.push(x);
        }
    }
    b
}

struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Option<u64> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.b.get(self.at / 8)?;
            v = (v << 1) | u64::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Some(v)
    }
    /// Exp-Golomb, unsigned.
    fn ue(&mut self) -> Option<u64> {
        let mut zeros = 0;
        while self.read(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u64 << zeros) - 1 + self.read(zeros)?)
    }
    /// Exp-Golomb, signed.
    fn se(&mut self) -> Option<i64> {
        let k = self.ue()? as i64;
        Some(if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) })
    }
    fn skip_scaling_list(&mut self, size: usize) -> Option<()> {
        let (mut last, mut next) = (8i64, 8i64);
        for _ in 0..size {
            if next != 0 {
                next = (last + self.se()? + 256) % 256;
            }
            if next != 0 {
                last = next;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::annexb::units;

    /// The x264 test clip (High, B pictures): between two IDRs every picture has its own order count, and the
    /// counts do not rise in decode order.
    #[test]
    fn h264_order_counts_of_the_test_clip() {
        let clip = include_bytes!("../../testdata/media/clip_h264.h264");
        let mut sps = None;
        let mut order = Order::default();
        let (mut gop, mut counts, mut reordered) = (0, vec![], false);
        for u in units(clip) {
            match u[0] & 31 {
                7 => sps = Sps::parse(u),
                1 | 5 => {
                    let (poc, idr) = order.of(sps.as_ref().unwrap(), u).unwrap();
                    if idr {
                        gop += 1;
                    }
                    reordered |= counts.last().is_some_and(|&(g, p)| g == gop && poc < p);
                    counts.push((gop, poc));
                }
                _ => {}
            }
        }
        assert!((1..=16).contains(&sps.unwrap().reorder_depth()));
        assert_eq!(counts.len(), 72);
        assert!(reordered, "B pictures");
        counts.sort();
        counts.dedup();
        assert_eq!(counts.len(), 72, "no two pictures share a place");
    }

    #[test]
    fn h264_a_cut_parameter_set_is_refused() {
        assert_eq!(Sps::parse(&[0x67, 100]), None);
    }
}
