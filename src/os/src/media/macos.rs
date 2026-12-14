//! H.264 on macOS and iOS: VideoToolbox (docs/43 P2-M10). The same API as Windows' Media Foundation decoder
//! (`mf.rs`): Annex B access units in, pictures out in presentation order, cropped to the stream's display size.
//! VideoToolbox takes one access unit as length-prefixed NAL units and gives its picture back in decode order; the
//! reordering is here, by each picture's order count (`h264.rs`; a packet's time is not the display time for every
//! client), as deep as the stream's parameter set allows.
//!
//! AAC (AudioToolbox) is not wired: `Aac::new` refuses by name, so a client is told, never given silence as sound.

use super::annexb;
use super::h264::{Order, Sps};
use super::yuv::Picture;
use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

type Ref = *const c_void;

/// `'420v'` and `'420f'`: NV12, video and full range.
const NV12_VIDEO: i32 = 0x3432_3076;
const NV12_FULL: i32 = 0x3432_3066;
const CF_NUMBER_SINT32: isize = 3;
const TIME_VALID: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Time {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

const NO_TIME: Time = Time {
    value: 0,
    timescale: 0,
    flags: 0,
    epoch: 0,
};

#[repr(C)]
struct Timing {
    duration: Time,
    presentation: Time,
    decode: Time,
}

type Output = extern "C" fn(*mut c_void, *mut c_void, i32, u32, *mut c_void, Time, Time);

#[repr(C)]
struct Callback {
    output: Output,
    refcon: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorNull: Ref;
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFRelease(o: Ref);
    fn CFEqual(a: Ref, b: Ref) -> u8;
    fn CFNumberCreate(alloc: Ref, kind: isize, value: *const i32) -> Ref;
    fn CFDictionaryCreate(
        alloc: Ref,
        keys: *const Ref,
        values: *const Ref,
        n: isize,
        key_calls: *const u8,
        value_calls: *const u8,
    ) -> Ref;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    static kCMFormatDescriptionExtension_FullRangeVideo: Ref;
    static kCMFormatDescriptionExtension_YCbCrMatrix: Ref;
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        alloc: Ref,
        n: usize,
        sets: *const *const u8,
        sizes: *const usize,
        length_bytes: c_int,
        out: *mut Ref,
    ) -> i32;
    fn CMFormatDescriptionGetExtension(format: Ref, key: Ref) -> Ref;
    fn CMBlockBufferCreateWithMemoryBlock(
        alloc: Ref,
        memory: *mut c_void,
        len: usize,
        block_alloc: Ref,
        source: *const c_void,
        offset: usize,
        data_len: usize,
        flags: u32,
        out: *mut Ref,
    ) -> i32;
    fn CMSampleBufferCreateReady(
        alloc: Ref,
        data: Ref,
        format: Ref,
        samples: isize,
        timings: isize,
        timing: *const Timing,
        sizes: isize,
        size: *const usize,
        out: *mut Ref,
    ) -> i32;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: Ref;
    static kCVImageBufferYCbCrMatrix_ITU_R_709_2: Ref;
    fn CVPixelBufferLockBaseAddress(b: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(b: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetWidth(b: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(b: *mut c_void) -> usize;
    fn CVPixelBufferGetPlaneCount(b: *mut c_void) -> usize;
    fn CVPixelBufferGetBaseAddressOfPlane(b: *mut c_void, plane: usize) -> *const u8;
    fn CVPixelBufferGetBytesPerRowOfPlane(b: *mut c_void, plane: usize) -> usize;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    fn VTDecompressionSessionCreate(
        alloc: Ref,
        format: Ref,
        decoder: Ref,
        attributes: Ref,
        callback: *const Callback,
        out: *mut Ref,
    ) -> i32;
    fn VTDecompressionSessionDecodeFrame(
        session: Ref,
        sample: Ref,
        flags: u32,
        frame: *mut c_void,
        info: *mut u32,
    ) -> i32;
    fn VTDecompressionSessionWaitForAsynchronousFrames(session: Ref) -> i32;
    fn VTDecompressionSessionInvalidate(session: Ref);
}

/// The decoder implementation name (the movie applet reports this).
pub fn version() -> String {
    "VideoToolbox".into()
}

/// What one `DecodeFrame` call leaves for its caller.
struct Frame {
    picture: Option<Picture>,
    status: i32,
}

/// VideoToolbox's output callback, run inside `DecodeFrame` (no asynchronous flag): the picture copied out.
extern "C" fn output(
    _decoder: *mut c_void,
    frame: *mut c_void,
    status: i32,
    _info: u32,
    image: *mut c_void,
    _time: Time,
    _duration: Time,
) {
    // SAFETY: `frame` is the `Frame` on the stack of the `decode` that is waiting for this call
    let frame = unsafe { &mut *frame.cast::<Frame>() };
    frame.status = status;
    if status == 0 && !image.is_null() {
        // SAFETY: a decoded pixel buffer, valid for this call
        frame.picture = unsafe { copy_nv12(image) };
    }
}

/// A bi-planar 4:2:0 pixel buffer's planes, without their row padding.
unsafe fn copy_nv12(image: *mut c_void) -> Option<Picture> {
    const READ_ONLY: u64 = 1;
    if CVPixelBufferLockBaseAddress(image, READ_ONLY) != 0 {
        return None;
    }
    let (w, h) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
    let mut picture = None;
    if CVPixelBufferGetPlaneCount(image) == 2 && w > 0 && h > 0 {
        let mut p = Picture {
            w,
            h,
            ..Default::default()
        };
        let rows = [(w, h), (p.cw() * 2, p.ch())];
        let mut planes = [vec![], vec![]];
        for (i, (out, (len, n))) in planes.iter_mut().zip(rows).enumerate() {
            let base = CVPixelBufferGetBaseAddressOfPlane(image, i);
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, i);
            if base.is_null() || stride < len {
                break;
            }
            out.reserve_exact(len * n);
            for row in 0..n {
                out.extend_from_slice(std::slice::from_raw_parts(base.add(row * stride), len));
            }
        }
        let [y, uv] = planes;
        if !y.is_empty() && !uv.is_empty() {
            p.y = y;
            p.uv = uv;
            picture = Some(p);
        }
    }
    CVPixelBufferUnlockBaseAddress(image, READ_ONLY);
    picture
}

/// A session and the format it was made for, with what that format says about colour.
struct Session {
    session: Ref,
    format: Ref,
    bt709: Option<bool>,
    full_range: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: both were created by `Session::new` and are released once
        unsafe {
            VTDecompressionSessionInvalidate(self.session);
            CFRelease(self.session);
            CFRelease(self.format);
        }
    }
}

impl Session {
    fn new(sps: &[u8], pps: &[u8]) -> Result<Session, String> {
        let sets = [sps.as_ptr(), pps.as_ptr()];
        let sizes = [sps.len(), pps.len()];
        // SAFETY: two parameter sets with their lengths; every created object is checked and released
        unsafe {
            let mut format: Ref = null();
            let r = CMVideoFormatDescriptionCreateFromH264ParameterSets(
                null(),
                2,
                sets.as_ptr(),
                sizes.as_ptr(),
                4,
                &mut format,
            );
            if r != 0 || format.is_null() {
                return Err(format!("VideoToolbox refused the parameter sets ({r})"));
            }
            let full = CMFormatDescriptionGetExtension(
                format,
                kCMFormatDescriptionExtension_FullRangeVideo,
            );
            let full_range = !full.is_null() && full == kCFBooleanTrue;
            let matrix = CMFormatDescriptionGetExtension(
                format,
                kCMFormatDescriptionExtension_YCbCrMatrix,
            );
            let bt709 = (!matrix.is_null())
                .then(|| CFEqual(matrix, kCVImageBufferYCbCrMatrix_ITU_R_709_2) != 0);
            let kind = if full_range { NV12_FULL } else { NV12_VIDEO };
            let number = CFNumberCreate(null(), CF_NUMBER_SINT32, &kind);
            let attributes = CFDictionaryCreate(
                null(),
                &kCVPixelBufferPixelFormatTypeKey,
                &number,
                1,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            let callback = Callback {
                output,
                refcon: null_mut(),
            };
            let mut session: Ref = null();
            let r = VTDecompressionSessionCreate(
                null(),
                format,
                null(),
                attributes,
                &callback,
                &mut session,
            );
            CFRelease(attributes);
            CFRelease(number);
            if r != 0 || session.is_null() {
                CFRelease(format);
                return Err(format!("VideoToolbox made no decoder session ({r})"));
            }
            Ok(Session {
                session,
                format,
                bt709,
                full_range,
            })
        }
    }

    /// One access unit (NAL units behind 4-byte lengths): its picture, or the decoder's status.
    fn decode(&self, unit: &mut [u8], pts_us: i64) -> Result<Option<Picture>, String> {
        let size = unit.len();
        let timing = Timing {
            duration: NO_TIME,
            presentation: Time {
                value: pts_us,
                timescale: 1_000_000,
                flags: TIME_VALID,
                epoch: 0,
            },
            decode: NO_TIME,
        };
        // SAFETY: the block buffer borrows `unit` (kCFAllocatorNull: never freed by it), and the decode is
        // synchronous, so nothing uses the bytes or `frame` after this returns
        unsafe {
            let mut block: Ref = null();
            let r = CMBlockBufferCreateWithMemoryBlock(
                null(),
                unit.as_mut_ptr().cast(),
                size,
                kCFAllocatorNull,
                null(),
                0,
                size,
                0,
                &mut block,
            );
            if r != 0 {
                return Err(format!("no block buffer ({r})"));
            }
            let mut sample: Ref = null();
            let r = CMSampleBufferCreateReady(
                null(),
                block,
                self.format,
                1,
                1,
                &timing,
                1,
                &size,
                &mut sample,
            );
            if r != 0 {
                CFRelease(block);
                return Err(format!("no sample buffer ({r})"));
            }
            let mut frame = Frame {
                picture: None,
                status: 0,
            };
            let r = VTDecompressionSessionDecodeFrame(
                self.session,
                sample,
                0,
                (&mut frame as *mut Frame).cast(),
                null_mut(),
            );
            VTDecompressionSessionWaitForAsynchronousFrames(self.session);
            CFRelease(sample);
            CFRelease(block);
            if r != 0 || frame.status != 0 {
                return Err(format!("VideoToolbox: status {r} / {}", frame.status));
            }
            Ok(frame.picture.map(|mut p| {
                p.pts = pts_us;
                p.bt709 = self.bt709;
                p.full_range = self.full_range;
                p
            }))
        }
    }
}

pub struct H264 {
    pub out: VecDeque<Picture>,
    pub errors: u32,
    session: Option<Session>,
    sps: Vec<u8>,
    pps: Vec<u8>,
    parsed: Sps,
    order: Order,
    /// Decoded pictures that a later unit's may still precede, with their order counts.
    held: Vec<(i64, Picture)>,
}

// SAFETY: the session is used by its owner's thread only (`&mut self`), and VideoToolbox sessions may move threads
unsafe impl Send for H264 {}

impl H264 {
    pub fn new() -> Result<H264, String> {
        Ok(H264 {
            out: VecDeque::new(),
            errors: 0,
            session: None,
            sps: vec![],
            pps: vec![],
            parsed: Sps::default(),
            order: Order::default(),
            held: vec![],
        })
    }

    pub fn decode(&mut self, au: &[u8], pts_us: i64) -> Result<(), String> {
        let mut slices = Vec::with_capacity(au.len() + 16);
        let mut first = None;
        for unit in annexb::units(au) {
            match unit[0] & 31 {
                7 if self.sps != unit => {
                    // a new stream: what the old one still holds comes first
                    self.drain();
                    self.session = None;
                    self.sps = unit.to_vec();
                }
                8 if self.pps != unit => {
                    self.session = None;
                    self.pps = unit.to_vec();
                }
                1..=5 => {
                    first.get_or_insert(unit);
                    slices.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                    slices.extend_from_slice(unit);
                }
                _ => {}
            }
        }
        let Some(first) = first else {
            return Ok(());
        };
        if let Err(e) = self.picture(first, &mut slices, pts_us) {
            self.errors += 1;
            return Err(e);
        }
        Ok(())
    }

    /// One picture's slices (`first` among them), and whatever may be shown after it.
    fn picture(&mut self, first: &[u8], slices: &mut [u8], pts_us: i64) -> Result<(), String> {
        if self.session.is_none() {
            if self.sps.is_empty() || self.pps.is_empty() {
                return Err("a picture before its parameter sets".into());
            }
            self.parsed = Sps::parse(&self.sps).ok_or("a sequence parameter set cut short")?;
            self.session = Some(Session::new(&self.sps, &self.pps)?);
        }
        let (count, anew) = self
            .order
            .of(&self.parsed, first)
            .ok_or("a slice header cut short")?;
        if anew {
            self.drain();
        }
        let Some(session) = &self.session else {
            return Ok(());
        };
        if let Some(picture) = session.decode(slices, pts_us)? {
            self.held.push((count, picture));
        }
        while self.held.len() > self.parsed.reorder_depth() {
            self.give_earliest();
        }
        Ok(())
    }

    fn give_earliest(&mut self) {
        let earliest = self.held.iter().enumerate().min_by_key(|(_, p)| p.0);
        if let Some((i, _)) = earliest {
            let (_, p) = self.held.remove(i);
            self.out.push_back(p);
        }
    }

    pub fn owed(&self) -> bool {
        !self.out.is_empty()
    }

    pub fn poll(&mut self) {}

    /// The end of the stream: every held picture, in order.
    pub fn drain(&mut self) {
        while !self.held.is_empty() {
            self.give_earliest();
        }
    }

    /// A seek: nothing decoded before it comes out.
    pub fn flush(&mut self) {
        self.held.clear();
        self.out.clear();
    }
}

pub struct Aac {
    pub channels: u32,
    pub rate: u32,
}

impl Aac {
    pub fn new(_rate: u32, _channels: u32, _asc: &[u8]) -> Result<Aac, String> {
        Err("macOS AAC decoder (AudioToolbox) is not wired yet (docs/43 P2-M10)".into())
    }

    pub fn decode(&mut self, _frame: &[u8]) -> Result<Vec<u8>, String> {
        Err("macOS AAC decoder is not wired yet".into())
    }

    pub fn flush(&mut self) {}
}

/// The AudioSpecificConfig a movie's AAC stream carries, as the SDK writes it (2 bytes, AAC-LC).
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

#[cfg(test)]
mod tests {
    use crate::services::codec_video::tests::{clip, fnv, h264_access_units, reference, H, W};

    /// The x264 test clip (B pictures: they leave in display order) decodes to ffmpeg's reference pictures.
    #[test]
    fn h264_clip_matches_the_reference() {
        let mut h = super::H264::new().expect("VideoToolbox's H.264 decoder");
        h.decode(&[0, 0, 0, 1, 9, 0xf0], 0).unwrap();
        assert!(
            h.out.is_empty(),
            "a lone access unit delimiter gives no picture"
        );
        let aus = h264_access_units(&clip("clip_h264.h264"));
        let mut got = vec![];
        for (i, au) in aus.iter().enumerate() {
            // times in decode order, as a client without display times gives them
            h.decode(au, i as i64 * 41_666).unwrap();
            got.extend(h.out.drain(..));
        }
        h.drain();
        got.extend(h.out.drain(..));
        assert_eq!(h.errors, 0);
        let want = reference("clip_h264.h264");
        assert_eq!(got.len(), want.len());
        for (i, p) in got.iter().enumerate() {
            assert_eq!((p.w as u32, p.h as u32), (W, H));
            let mut nv12 = p.y.clone();
            nv12.extend_from_slice(&p.uv);
            assert_eq!(fnv(&nv12), want[i], "picture {i}");
        }
    }

    /// A seek drops what was held; the stream's next IDR starts clean.
    #[test]
    fn h264_flush_drops_the_held_pictures() {
        let aus = h264_access_units(&clip("clip_h264.h264"));
        let mut h = super::H264::new().unwrap();
        h.decode(&aus[0], 0).unwrap();
        h.flush();
        h.drain();
        assert!(h.out.is_empty() && h.errors == 0);
    }
}
