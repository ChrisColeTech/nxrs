//! H.264 and AAC on the web, under the Windows module's name (`mf`) so its users are the same. H.264 is decoded by
//! the browser's WebCodecs `VideoDecoder` in the page's media worker (`src/front/web/page/media-worker.js`, through
//! `os::web::media`, WEB-W10d); pictures come out NV12 in presentation order with the time their unit carried, as
//! Media Foundation's do. AAC is not wired yet: its decoder refuses to open with the reason.

use super::annexb;
use super::yuv::Picture;
use crate::web::media::{self, Req};
use std::time::{Duration, Instant};

const AAC_NOT_YET: &str =
    "AAC decoding in a web build comes through the browser's WebCodecs AudioDecoder, not wired yet (docs/35)";

/// Requests that a healthy worker answers at once wait at most this long (a drain: every held picture).
const LIMIT_MS: f64 = 10_000.0;
/// Pictures owed after the last unit are looked for this long after the last one came out.
const OWED_FOR: Duration = Duration::from_millis(250);

pub fn version() -> String {
    "WebCodecs (the page's media worker)".into()
}

pub struct H264 {
    id: u32,
    /// Parameter-set units held for the next unit with a slice; the last parameter sets, for key units after a reset.
    prefix: Vec<u8>,
    ps: Vec<u8>,
    /// A key unit went in since the open or the last reset or drain (WebCodecs refuses delta chunks before one).
    keyed: bool,
    /// Units sent whose pictures were not all taken yet, and when the last picture came out.
    owed: u64,
    last_out: Instant,
    buf: Vec<u8>,
    pub out: std::collections::VecDeque<Picture>,
    pub errors: u32,
    pub dropped: u32,
}

impl H264 {
    pub fn new() -> Result<H264, String> {
        let a = media::request(
            Req {
                op: media::OP_OPEN_H264,
                ..Default::default()
            },
            LIMIT_MS,
        )
        .ok_or("the page's media worker did not answer")?;
        if a.result <= 0 {
            return Err(format!(
                "the page's media worker could not open an H.264 decoder ({}): {}",
                a.result,
                if a.result == -1 {
                    "this browser has no WebCodecs VideoDecoder"
                } else {
                    "see its log line"
                }
            ));
        }
        Ok(H264 {
            id: a.result as u32,
            prefix: vec![],
            ps: vec![],
            keyed: false,
            owed: 0,
            last_out: Instant::now(),
            buf: vec![],
            out: Default::default(),
            errors: 0,
            dropped: 0,
        })
    }

    fn simple(&self, op: u32) -> Option<i32> {
        media::request(
            Req {
                op,
                id: self.id,
                ..Default::default()
            },
            LIMIT_MS,
        )
        .map(|a| a.result)
    }

    /// One access unit (Annex B), its time in µs; the pictures ready by now queue in `out`.
    pub fn decode(&mut self, au: &[u8], pts_us: i64) -> Result<(), String> {
        if !annexb::has_slice(au) {
            // parameter sets (or a delimiter) alone: they go with the next picture
            self.prefix.extend_from_slice(au);
            if annexb::has_sps(au) {
                self.ps = self.prefix.clone();
            }
            return Ok(());
        }
        let mut data = std::mem::take(&mut self.prefix);
        data.extend_from_slice(au);
        let key = annexb::is_idr(&data);
        if key && !annexb::has_sps(&data) && !self.ps.is_empty() {
            let mut d = self.ps.clone();
            d.extend_from_slice(&data);
            data = d;
        }
        if !self.keyed && !key {
            self.dropped += 1;
            if self.dropped.is_power_of_two() {
                crate::log!("[RED] movie: web H.264: {} delta unit(s) before a key unit not decoded (WebCodecs takes a key chunk first after an open, reset or drain)", self.dropped);
            }
            return Ok(());
        }
        self.keyed = true;
        let a = media::request(
            Req {
                op: media::OP_DECODE,
                id: self.id,
                addr: data.as_ptr() as u64,
                len: data.len() as u32,
                pts: pts_us,
                flags: key as u32,
            },
            LIMIT_MS,
        );
        // the request may have been abandoned to the worker: the unit must outlive it
        let r = match a {
            Some(a) => a.result,
            None => {
                std::mem::forget(data);
                -100
            }
        };
        if r < 0 {
            self.errors += 1;
            return Err(format!(
                "the page's media worker refused the unit ({r}; -3: the decoder failed, see its log line)"
            ));
        }
        if self.owed == 0 {
            self.last_out = Instant::now();
        }
        self.owed += 1;
        self.collect();
        Ok(())
    }

    /// Every picture the worker has ready, into `out`.
    fn collect(&mut self) {
        loop {
            let a = media::request(
                Req {
                    op: media::OP_TAKE,
                    id: self.id,
                    addr: self.buf.as_mut_ptr() as u64,
                    len: self.buf.len() as u32,
                    ..Default::default()
                },
                LIMIT_MS,
            );
            let Some(a) = a else {
                // abandoned: the worker may still write into the buffer
                std::mem::forget(std::mem::take(&mut self.buf));
                self.errors += 1;
                return;
            };
            match a.result {
                1 => {
                    let (w, h) = (a.w as usize, a.h as usize);
                    let stride = (w + 1) & !1;
                    let mut p =
                        Picture::from_nv12(w, h, &self.buf, &self.buf[stride * h..], stride);
                    p.bt709 = (a.colour & 1 != 0).then_some(a.colour & 2 != 0);
                    p.full_range = a.colour & 4 != 0;
                    p.pts = a.pts;
                    self.out.push_back(p);
                    self.owed = self.owed.saturating_sub(1);
                    self.last_out = Instant::now();
                }
                -2 => self.buf.resize(a.need as usize, 0),
                0 => return,
                _ => {
                    self.errors += 1;
                    return;
                }
            }
        }
    }

    /// Whether pictures may still arrive for units already sent (the web decoder is asynchronous).
    pub fn owed(&self) -> bool {
        self.owed > 0 && self.last_out.elapsed() < OWED_FOR
    }

    /// Pictures that arrived since the last call, into `out`.
    pub fn poll(&mut self) {
        self.collect();
    }

    /// End of stream: every picture still held comes out (the next unit must be a key unit again).
    pub fn drain(&mut self) {
        if self.simple(media::OP_DRAIN).is_none_or(|r| r < 0) {
            self.errors += 1;
        }
        self.collect();
        self.owed = 0;
        self.keyed = false;
    }

    /// A seek: pictures held are dropped.
    pub fn flush(&mut self) {
        let _ = self.simple(media::OP_RESET);
        self.out.clear();
        self.prefix.clear();
        self.owed = 0;
        self.keyed = false;
    }
}

impl Drop for H264 {
    fn drop(&mut self) {
        let _ = self.simple(media::OP_CLOSE);
    }
}

pub struct Aac {
    pub channels: u32,
    pub rate: u32,
}

impl Aac {
    pub fn new(_rate: u32, _channels: u32, _asc: &[u8]) -> Result<Aac, String> {
        Err(AAC_NOT_YET.into())
    }
    pub fn decode(&mut self, _frame: &[u8]) -> Result<Vec<u8>, String> {
        Err(AAC_NOT_YET.into())
    }
    pub fn flush(&mut self) {}
}

/// The AudioSpecificConfig for AAC-LC of a rate and channel count (when a stream brings none).
pub fn aac_lc_config(rate: u32, channels: u32) -> [u8; 2] {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let fi = RATES.iter().position(|&r| r == rate).unwrap_or(3) as u8;
    [
        (2 << 3) | (fi >> 1),
        ((fi & 1) << 7) | (((channels & 15) as u8) << 3),
    ]
}
