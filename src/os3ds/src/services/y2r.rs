//! y2r: the YUV->RGB conversion engine (3dbrew `Y2R Services`, `CAMU` hardware; Azahar
//! `cam/y2r_u.cpp` for the service and `hw/y2r.cpp` for the conversion). Titles play their movies
//! through it: they set the input/output formats, the coefficients and the sending/receiving DMA
//! buffers, start a conversion and wait on the transfer-end event. The conversion runs on the CPU
//! when StartConversion arrives, one 8-line strip at a time as the hardware does: the strip is
//! taken from the source buffers in transfer units with their gaps, converted with the fixed-point
//! coefficients (bit-exact with hardware as far as Azahar could test), rotated per 8x8 tile,
//! written linearly or in the PICA's 8x8 Morton order, encoded to the output format and sent to
//! the receiving buffer in transfer units with its gap. The transfer-end event is signaled 50,000
//! cycles later (Azahar's measured minimum: earlier, FIFA's intro raced). Dithering weights are
//! kept and read back but not applied, as in the reference. Senran Kagura 2 needs it for its
//! intro (it broke on SetTransferEndInterrupt's refusal).

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

pub const SET_INPUT_FORMAT: u32 = 0x0001;
pub const GET_INPUT_FORMAT: u32 = 0x0002;
pub const SET_OUTPUT_FORMAT: u32 = 0x0003;
pub const GET_OUTPUT_FORMAT: u32 = 0x0004;
pub const SET_ROTATION: u32 = 0x0005;
pub const GET_ROTATION: u32 = 0x0006;
pub const SET_BLOCK_ALIGNMENT: u32 = 0x0007;
pub const GET_BLOCK_ALIGNMENT: u32 = 0x0008;
pub const SET_SPACIAL_DITHERING: u32 = 0x0009;
pub const GET_SPACIAL_DITHERING: u32 = 0x000A;
pub const SET_TEMPORAL_DITHERING: u32 = 0x000B;
pub const GET_TEMPORAL_DITHERING: u32 = 0x000C;
pub const SET_TRANSFER_END_INTERRUPT: u32 = 0x000D;
pub const GET_TRANSFER_END_INTERRUPT: u32 = 0x000E;
pub const GET_TRANSFER_END_EVENT: u32 = 0x000F;
pub const SET_SENDING_Y: u32 = 0x0010;
pub const SET_SENDING_U: u32 = 0x0011;
pub const SET_SENDING_V: u32 = 0x0012;
pub const SET_SENDING_YUYV: u32 = 0x0013;
pub const IS_FINISHED_SENDING_YUV: u32 = 0x0014;
pub const IS_FINISHED_SENDING_V: u32 = 0x0017;
pub const SET_RECEIVING: u32 = 0x0018;
pub const IS_FINISHED_RECEIVING: u32 = 0x0019;
pub const SET_INPUT_LINE_WIDTH: u32 = 0x001A;
pub const GET_INPUT_LINE_WIDTH: u32 = 0x001B;
pub const SET_INPUT_LINES: u32 = 0x001C;
pub const GET_INPUT_LINES: u32 = 0x001D;
pub const SET_COEFFICIENT: u32 = 0x001E;
pub const GET_COEFFICIENT: u32 = 0x001F;
pub const SET_STANDARD_COEFFICIENT: u32 = 0x0020;
pub const GET_STANDARD_COEFFICIENT: u32 = 0x0021;
pub const SET_ALPHA: u32 = 0x0022;
pub const GET_ALPHA: u32 = 0x0023;
pub const SET_DITHERING_WEIGHT_PARAMS: u32 = 0x0024;
pub const GET_DITHERING_WEIGHT_PARAMS: u32 = 0x0025;
pub const START_CONVERSION: u32 = 0x0026;
pub const STOP_CONVERSION: u32 = 0x0027;
pub const IS_BUSY_CONVERSION: u32 = 0x0028;
pub const SET_PACKAGE_PARAMETER: u32 = 0x0029;
pub const PING_PROCESS: u32 = 0x002A;
pub const DRIVER_INITIALIZE: u32 = 0x002B;
pub const DRIVER_FINALIZE: u32 = 0x002C;

/// Result(OutOfRange 1021, CAM 59, InvalidArgument 7, Usage 28): a line width or line count out
/// of range (Azahar's comment: 0xE0E053FD)
pub const R_OUT_OF_RANGE: u32 = 0xE0E0_53FD;
/// Result(InvalidEnumValue 1005, CAM, InvalidArgument, Usage): no such standard coefficient
pub const R_INVALID_ENUM: u32 = 0xE0E0_53ED;

/// input formats (Azahar `InputFormat`)
pub const YUV422_INDIV8: u8 = 0;
pub const YUV420_INDIV8: u8 = 1;
pub const YUV422_INDIV16: u8 = 2;
pub const YUV420_INDIV16: u8 = 3;
pub const YUYV422_INTERLEAVED: u8 = 4;
/// output formats
pub const RGBA8: u8 = 0;
pub const RGB8: u8 = 1;
pub const RGB5A1: u8 = 2;
pub const RGB565: u8 = 3;
/// block alignment: linear lines, or the PICA's 8x8 tiles
pub const LINEAR: u8 = 0;
pub const BLOCK_8X8: u8 = 1;

/// the four standard coefficient sets: ITU Rec. 601, Rec. 709, and both with scaling (Azahar
/// `standard_coefficients`): c0-c4 unsigned 2.8 matrix entries, c5-c7 signed 11.5 offsets
pub const STANDARD_COEFFICIENTS: [[i16; 8]; 4] = [
    [0x100, 0x166, 0xB6, 0x58, 0x1C5, -0x166F, 0x10EE, -0x1C5B],
    [0x100, 0x193, 0x77, 0x2F, 0x1DB, -0x1933, 0xA7C, -0x1D51],
    [0x12A, 0x198, 0xD0, 0x64, 0x204, -0x1BDE, 0x10F2, -0x229B],
    [0x12A, 0x1CA, 0x88, 0x36, 0x21C, -0x1F04, 0x99C, -0x2421],
];

/// the transfer-end delay: 50,000 cycles of the 268,111,856 Hz system clock
const COMPLETION_DELAY_NS: u64 = 50_000 * 1_000_000_000 / 268_111_856;

/// one DMA side of a conversion: where, how much, in what units, skipping what between units
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Buffer {
    pub address: u32,
    pub image_size: u32,
    pub transfer_unit: u32,
    pub gap: u32,
}

impl Buffer {
    /// the transfer unit and the gap are 16-bit (Azahar `ConversionBuffer`: `u16 transfer_unit`,
    /// `u16 gap`, filled from the request's u32 words): titles leave garbage in the high half
    /// (Senran Kagura 2 sends gap 0xFFFF0070, a 0x70-byte gap)
    pub fn from_words(request: &Request) -> Buffer {
        Buffer {
            address: request.word(0),
            image_size: request.word(1),
            transfer_unit: request.word(2) & 0xFFFF,
            gap: request.word(3) & 0xFFFF,
        }
    }
}

/// the conversion's configuration (Azahar `ConversionConfiguration`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conversion {
    pub input_format: u8,
    pub output_format: u8,
    pub rotation: u8,
    pub block_alignment: u8,
    pub input_line_width: u16,
    pub input_lines: u16,
    pub coefficients: [i16; 8],
    pub alpha: u16,
    pub src_y: Buffer,
    pub src_u: Buffer,
    pub src_v: Buffer,
    pub src_yuyv: Buffer,
    pub dst: Buffer,
}

impl Default for Conversion {
    /// DriverInitialize's state
    fn default() -> Conversion {
        Conversion {
            input_format: YUV422_INDIV8,
            output_format: RGBA8,
            rotation: 0,
            block_alignment: LINEAR,
            input_line_width: 1024,
            input_lines: 1024,
            coefficients: [0; 8],
            alpha: 0,
            src_y: Buffer::default(),
            src_u: Buffer::default(),
            src_v: Buffer::default(),
            src_yuyv: Buffer::default(),
            dst: Buffer::default(),
        }
    }
}

impl Conversion {
    pub fn set_input_line_width(&mut self, width: u32) -> u32 {
        if width == 0 || width > 1024 || width % 8 != 0 {
            return R_OUT_OF_RANGE;
        }
        self.input_line_width = width as u16;
        R_OK
    }

    /// 1024 lines leave the previous count (the camera module never writes the register for it)
    pub fn set_input_lines(&mut self, lines: u32) -> u32 {
        if lines == 0 || lines > 1024 {
            return R_OUT_OF_RANGE;
        }
        if lines != 1024 {
            self.input_lines = lines as u16;
        }
        R_OK
    }

    pub fn set_standard_coefficient(&mut self, index: u32) -> u32 {
        match STANDARD_COEFFICIENTS.get(index as usize) {
            Some(set) => {
                self.coefficients = *set;
                R_OK
            }
            None => R_INVALID_ENUM,
        }
    }
}

/// the service's state: the configuration, the flags the title reads back, the transfer-end
/// event and whether a conversion is in flight (its completion not yet signaled)
#[derive(Debug, Default)]
pub struct Y2rState {
    pub conversion: Conversion,
    pub spacial_dithering: bool,
    pub temporal_dithering: bool,
    pub transfer_end_interrupt: bool,
    pub dithering_weights: [u32; 8],
    pub completion_event: Option<u32>,
    /// the last conversion shape the boot log named (buffers left out)
    pub logged_shape: Option<Conversion>,
    pub busy: Arc<AtomicBool>,
    /// bumped by every start and stop, so a stopped conversion's late completion is dropped
    pub generation: Arc<AtomicU64>,
}

fn completion_event(host: &Host, process: &Process3ds) -> u32 {
    let mut state = host.state.lock().unwrap();
    *state.y2r.completion_event.get_or_insert_with(|| process.create_event(0))
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    let value = |reply: u32| Reply::new(vec![R_OK, reply], 0);
    let byte = request.word(0) as u8;
    match request.cmd {
        SET_INPUT_FORMAT | SET_OUTPUT_FORMAT | SET_ROTATION | SET_BLOCK_ALIGNMENT => {
            let mut state = host.state.lock().unwrap();
            let c = &mut state.y2r.conversion;
            match request.cmd {
                SET_INPUT_FORMAT => c.input_format = byte,
                SET_OUTPUT_FORMAT => c.output_format = byte,
                SET_ROTATION => c.rotation = byte,
                _ => c.block_alignment = byte,
            }
            Reply::ok()
        }
        GET_INPUT_FORMAT | GET_OUTPUT_FORMAT | GET_ROTATION | GET_BLOCK_ALIGNMENT => {
            let c = host.state.lock().unwrap().y2r.conversion;
            value(match request.cmd {
                GET_INPUT_FORMAT => c.input_format,
                GET_OUTPUT_FORMAT => c.output_format,
                GET_ROTATION => c.rotation,
                _ => c.block_alignment,
            } as u32)
        }
        SET_SPACIAL_DITHERING | SET_TEMPORAL_DITHERING | SET_TRANSFER_END_INTERRUPT => {
            let mut state = host.state.lock().unwrap();
            let on = byte != 0;
            match request.cmd {
                SET_SPACIAL_DITHERING => state.y2r.spacial_dithering = on,
                SET_TEMPORAL_DITHERING => state.y2r.temporal_dithering = on,
                _ => state.y2r.transfer_end_interrupt = on,
            }
            Reply::ok()
        }
        GET_SPACIAL_DITHERING | GET_TEMPORAL_DITHERING | GET_TRANSFER_END_INTERRUPT => {
            let state = host.state.lock().unwrap();
            value(match request.cmd {
                GET_SPACIAL_DITHERING => state.y2r.spacial_dithering,
                GET_TEMPORAL_DITHERING => state.y2r.temporal_dithering,
                _ => state.y2r.transfer_end_interrupt,
            } as u32)
        }
        GET_TRANSFER_END_EVENT => {
            // the reply copies the service's event to the title (Azahar `PushCopyObjects`): a
            // new handle each call, so the title can close an older copy without losing the
            // event (Senran Kagura 2 fetches it again after its intro movie and closes the first)
            let event = completion_event(host, process);
            let copy = process.duplicate_handle(event, 0).unwrap_or(event);
            Reply::new(vec![R_OK, 0, copy], 2)
        }
        SET_SENDING_Y | SET_SENDING_U | SET_SENDING_V | SET_SENDING_YUYV | SET_RECEIVING => {
            let buffer = Buffer::from_words(request);
            let mut state = host.state.lock().unwrap();
            let c = &mut state.y2r.conversion;
            match request.cmd {
                SET_SENDING_Y => c.src_y = buffer,
                SET_SENDING_U => c.src_u = buffer,
                SET_SENDING_V => c.src_v = buffer,
                SET_SENDING_YUYV => c.src_yuyv = buffer,
                _ => c.dst = buffer,
            }
            Reply::ok()
        }
        // the transfers complete inside StartConversion: always finished
        IS_FINISHED_SENDING_YUV..=IS_FINISHED_SENDING_V | IS_FINISHED_RECEIVING => value(1),
        SET_INPUT_LINE_WIDTH => {
            Reply::err_or_ok(host.state.lock().unwrap().y2r.conversion.set_input_line_width(request.word(0)))
        }
        GET_INPUT_LINE_WIDTH => value(host.state.lock().unwrap().y2r.conversion.input_line_width as u32),
        SET_INPUT_LINES => Reply::err_or_ok(host.state.lock().unwrap().y2r.conversion.set_input_lines(request.word(0))),
        GET_INPUT_LINES => value(host.state.lock().unwrap().y2r.conversion.input_lines as u32),
        SET_COEFFICIENT => {
            let mut coefficients = [0i16; 8];
            for (i, c) in coefficients.iter_mut().enumerate() {
                *c = (request.word(i / 2) >> (16 * (i % 2))) as u16 as i16;
            }
            host.state.lock().unwrap().y2r.conversion.coefficients = coefficients;
            Reply::ok()
        }
        GET_COEFFICIENT => coefficient_reply(&host.state.lock().unwrap().y2r.conversion.coefficients),
        SET_STANDARD_COEFFICIENT => {
            Reply::err_or_ok(host.state.lock().unwrap().y2r.conversion.set_standard_coefficient(request.word(0)))
        }
        GET_STANDARD_COEFFICIENT => match STANDARD_COEFFICIENTS.get(request.word(0) as usize) {
            Some(set) => coefficient_reply(set),
            None => Reply::err(R_INVALID_ENUM),
        },
        SET_ALPHA => {
            host.state.lock().unwrap().y2r.conversion.alpha = request.word(0) as u16;
            Reply::ok()
        }
        GET_ALPHA => value(host.state.lock().unwrap().y2r.conversion.alpha as u32),
        SET_DITHERING_WEIGHT_PARAMS => {
            let mut state = host.state.lock().unwrap();
            for (i, w) in state.y2r.dithering_weights.iter_mut().enumerate() {
                *w = request.word(i);
            }
            Reply::ok()
        }
        GET_DITHERING_WEIGHT_PARAMS => {
            let mut words = vec![R_OK];
            words.extend(host.state.lock().unwrap().y2r.dithering_weights);
            Reply::new(words, 0)
        }
        START_CONVERSION => start_conversion(host, process),
        STOP_CONVERSION => {
            let state = host.state.lock().unwrap();
            if state.y2r.busy.swap(false, Ordering::AcqRel) {
                state.y2r.generation.fetch_add(1, Ordering::AcqRel);
            }
            Reply::ok()
        }
        IS_BUSY_CONVERSION => value(host.state.lock().unwrap().y2r.busy.load(Ordering::Acquire) as u32),
        SET_PACKAGE_PARAMETER => {
            // 12 bytes: formats, rotation, alignment, u16 width, u16 lines, standard coefficient,
            // padding, u16 alpha; the checks stop at the first refusal, as the reference's
            let (w0, w1, w2) = (request.word(0), request.word(1), request.word(2));
            let mut state = host.state.lock().unwrap();
            let c = &mut state.y2r.conversion;
            c.input_format = w0 as u8;
            c.output_format = (w0 >> 8) as u8;
            c.rotation = (w0 >> 16) as u8;
            c.block_alignment = (w0 >> 24) as u8;
            let mut result = c.set_input_line_width(w1 & 0xFFFF);
            if result == R_OK {
                result = c.set_input_lines(w1 >> 16);
            }
            if result == R_OK {
                result = c.set_standard_coefficient(w2 & 0xFF);
            }
            if result == R_OK {
                c.alpha = (w2 >> 16) as u16;
            }
            Reply::err_or_ok(result)
        }
        PING_PROCESS => value(0),
        DRIVER_INITIALIZE => {
            let event = completion_event(host, process);
            host.state.lock().unwrap().y2r.conversion = Conversion::default();
            process.clear_event(event);
            Reply::ok()
        }
        DRIVER_FINALIZE => Reply::ok(),
        other => {
            host.gap(format!("y2r: command {other:#06x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

fn coefficient_reply(set: &[i16; 8]) -> Reply {
    let mut words = vec![R_OK];
    words.extend(set.chunks(2).map(|pair| pair[0] as u16 as u32 | (pair[1] as u16 as u32) << 16));
    Reply::new(words, 0)
}

/// StartConversion: the conversion runs now; the transfer-end event follows after the delay
fn start_conversion(host: &Host, process: &Process3ds) -> Reply {
    let (conversion, busy, generation) = {
        let state = host.state.lock().unwrap();
        (state.y2r.conversion, state.y2r.busy.clone(), state.y2r.generation.clone())
    };
    {
        // the boot log names each new shape of conversion (formats, sizes, buffers) once
        let mut state = host.state.lock().unwrap();
        let none = Buffer::default();
        let shape = Conversion { src_y: none, src_u: none, src_v: none, src_yuyv: none, dst: none, ..conversion };
        if state.y2r.logged_shape != Some(shape) {
            state.y2r.logged_shape = Some(shape);
            drop(state);
            host.say(format!(
                "y2r: StartConversion in {} out {} rotation {} alignment {} {}x{} alpha {:#x}; y {:x?} u {:x?} v {:x?} yuyv {:x?} -> {:x?}",
                conversion.input_format,
                conversion.output_format,
                conversion.rotation,
                conversion.block_alignment,
                conversion.input_line_width,
                conversion.input_lines,
                conversion.alpha,
                conversion.src_y,
                conversion.src_u,
                conversion.src_v,
                conversion.src_yuyv,
                conversion.dst
            ));
        }
    }
    if let Err(why) = convert(process, conversion) {
        host.gap(format!("y2r: StartConversion refused: {why}"));
        return Reply::err(R_OUT_OF_RANGE);
    }
    host.note_serve();
    let event = completion_event(host, process);
    busy.store(true, Ordering::Release);
    let mine = generation.fetch_add(1, Ordering::AcqRel) + 1;
    process.signal_event_after(
        event,
        std::time::Duration::from_nanos(COMPLETION_DELAY_NS),
        Box::new(move || {
            if generation.load(Ordering::Acquire) != mine {
                return false;
            }
            busy.store(false, Ordering::Release);
            true
        }),
    );
    Reply::ok()
}

const LINEAR_MAP: [u8; 64] = {
    let mut map = [0u8; 64];
    let mut i = 0;
    while i < 64 {
        map[i] = i as u8;
        i += 1;
    }
    map
};

/// the PICA's 8x8 tile order: position (x, y) goes to the Morton interleave of x and y
const MORTON_MAP: [u8; 64] = {
    let mut map = [0u8; 64];
    let mut i = 0;
    while i < 64 {
        let (x, y) = (i % 8, i / 8);
        let mut m = 0;
        let mut bit = 0;
        while bit < 3 {
            m |= ((x >> bit) & 1) << (2 * bit);
            m |= ((y >> bit) & 1) << (2 * bit + 1);
            bit += 1;
        }
        map[i] = m as u8;
        i += 1;
    }
    map
};

/// takes `amount` bytes of strip data from a source buffer, a transfer unit at a time (16-bit
/// formats keep each sample's low byte), advancing the buffer past each unit's gap
fn receive(process: &Process3ds, out: &mut [u8], buf: &mut Buffer, amount: usize, sample: usize) -> Result<(), String> {
    let unit = buf.transfer_unit as usize / sample;
    if unit == 0 || amount % unit != 0 {
        return Err(format!("source transfer unit {} does not divide the strip's {amount} bytes", buf.transfer_unit));
    }
    let mut raw = vec![0u8; buf.transfer_unit as usize];
    for chunk in out[..amount].chunks_mut(unit) {
        process.memory.read_bytes(buf.address, &mut raw);
        for (i, b) in chunk.iter_mut().enumerate() {
            *b = raw[i * sample];
        }
        buf.address = buf.address.wrapping_add(buf.transfer_unit + buf.gap);
        buf.image_size = buf.image_size.wrapping_sub(buf.transfer_unit);
    }
    Ok(())
}

/// one pixel: the fixed-point matrix, the offsets and the rounding the hardware applies
pub fn yuv_to_rgb(y: i32, u: i32, v: i32, c: &[i16; 8]) -> [u8; 3] {
    let c: [i32; 8] = c.map(|x| x as i32);
    let cy = c[0] * y;
    let r = cy + c[1] * v;
    let g = cy - c[2] * v - c[3] * u;
    let b = cy + c[4] * u;
    let finish = |x: i32, offset: i32| (((x >> 3) + offset + 0x18) >> 5).clamp(0, 0xFF) as u8;
    [finish(r, c[5]), finish(g, c[6]), finish(b, c[7])]
}

fn encode(rgb: [u8; 3], alpha: u8, format: u8, out: &mut Vec<u8>) {
    let [r, g, b] = rgb;
    match format {
        RGBA8 => out.extend_from_slice(&[alpha, b, g, r]),
        RGB8 => out.extend_from_slice(&[b, g, r]),
        RGB5A1 => {
            let v = (r as u16 >> 3) << 11 | (g as u16 >> 3) << 6 | (b as u16 >> 3) << 1 | (alpha as u16 >> 7);
            out.extend_from_slice(&v.to_le_bytes());
        }
        _ => {
            let v = (r as u16 >> 3) << 11 | (g as u16 >> 2) << 5 | (b as u16 >> 3);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// the conversion (Azahar `HW::Y2R::PerformConversion`)
pub fn convert(process: &Process3ds, mut c: Conversion) -> Result<(), String> {
    let width = c.input_line_width as usize;
    if width == 0 || width % 8 != 0 || width > 1024 {
        return Err(format!("line width {width}"));
    }
    if c.block_alignment == BLOCK_8X8 && c.input_lines % 8 != 0 {
        return Err(format!("8x8 blocks need lines in eights, not {}", c.input_lines));
    }
    if c.input_format > YUYV422_INTERLEAVED || c.output_format > RGB565 || c.rotation > 3 || c.block_alignment > 1 {
        return Err(format!(
            "formats {}/{}, rotation {}, alignment {}",
            c.input_format, c.output_format, c.rotation, c.block_alignment
        ));
    }
    let tiles = width / 8;
    let map = if c.block_alignment == BLOCK_8X8 { &MORTON_MAP } else { &LINEAR_MAP };
    let mut data = vec![0u8; width * 8 * 4];
    let mut strip = vec![[0u32; 64]; tiles];
    let mut out = vec![0u32; width * 8];
    let mut y0 = 0usize;
    while y0 < c.input_lines as usize {
        let rows = (c.input_lines as usize - y0).min(8);
        let size = rows * width;
        // the strip's samples: Y at 0, U after 8 lines, V after that (YUYV: interleaved at 0)
        let (u_at, v_at) = (8 * width, 8 * width + 8 * width / 2);
        match c.input_format {
            YUV422_INDIV8 | YUV422_INDIV16 | YUV420_INDIV8 | YUV420_INDIV16 => {
                let sample = if c.input_format >= YUV422_INDIV16 { 2 } else { 1 };
                let chroma = if c.input_format == YUV422_INDIV8 || c.input_format == YUV422_INDIV16 {
                    size / 2
                } else {
                    size / 4
                };
                receive(process, &mut data[..], &mut c.src_y, size, sample)?;
                receive(process, &mut data[u_at..], &mut c.src_u, chroma, sample)?;
                receive(process, &mut data[v_at..], &mut c.src_v, chroma, sample)?;
            }
            _ => receive(process, &mut data[..], &mut c.src_yuyv, size * 2, 1)?,
        }
        for y in 0..rows {
            for x in 0..width {
                let (luma, u, v) = match c.input_format {
                    YUV422_INDIV8 | YUV422_INDIV16 => {
                        let i = y * width + x;
                        (data[i], data[u_at + i / 2], data[v_at + i / 2])
                    }
                    YUV420_INDIV8 | YUV420_INDIV16 => {
                        let i = ((y / 2) * width + x) / 2;
                        (data[y * width + x], data[u_at + i], data[v_at + i])
                    }
                    _ => {
                        let pair = (y * width + (x / 2) * 2) * 2;
                        (data[(y * width + x) * 2], data[pair + 1], data[pair + 3])
                    }
                };
                let [r, g, b] = yuv_to_rgb(luma as i32, u as i32, v as i32, &c.coefficients);
                strip[x / 8][y * 8 + x % 8] = (r as u32) << 24 | (g as u32) << 16 | (b as u32) << 8;
            }
        }
        // per tile: rotate (180/270 also reverse the tiles' order), remap, place
        let mut at = 0usize;
        for t in 0..tiles {
            let mut tile = [0u32; 64];
            let source = if c.rotation >= 2 { &strip[tiles - 1 - t] } else { &strip[t] };
            let mut n = 0usize;
            match c.rotation {
                0 => {
                    for (i, &p) in source.iter().enumerate().take(rows * 8) {
                        tile[map[i] as usize] = p;
                    }
                }
                1 => {
                    for x in 0..8 {
                        for y in (0..rows).rev() {
                            tile[map[n] as usize] = source[y * 8 + x];
                            n += 1;
                        }
                    }
                }
                2 => {
                    for i in (0..rows * 8).rev() {
                        tile[map[n] as usize] = source[i];
                        n += 1;
                    }
                }
                _ => {
                    for x in (0..8).rev() {
                        for y in 0..rows {
                            tile[map[n] as usize] = source[y * 8 + x];
                            n += 1;
                        }
                    }
                }
            }
            if c.block_alignment == BLOCK_8X8 {
                out[at..at + 64].copy_from_slice(&tile);
                at += 64;
            } else {
                let (stride, advance) = if c.rotation % 2 == 1 { (8, 8 * rows) } else { (width, 8) };
                for y in 0..rows {
                    for x in 0..8 {
                        if let Some(slot) = out.get_mut(at + y * stride + x) {
                            *slot = tile[y * 8 + x];
                        }
                    }
                }
                at += advance;
            }
        }
        // encode and send, a transfer unit at a time with the receiving buffer's gap
        let unit = c.dst.transfer_unit as usize;
        if unit == 0 {
            return Err("receiving transfer unit 0".into());
        }
        let mut bytes = Vec::with_capacity(size * 4);
        for &p in &out[..size] {
            encode([(p >> 24) as u8, (p >> 16) as u8, (p >> 8) as u8], c.alpha as u8, c.output_format, &mut bytes);
        }
        for chunk in bytes.chunks(unit) {
            process.memory.write_bytes(c.dst.address, chunk);
            c.dst.address = c.dst.address.wrapping_add(c.dst.transfer_unit + c.dst.gap);
            c.dst.image_size = c.dst.image_size.wrapping_sub(c.dst.transfer_unit);
        }
        y0 += 8;
    }
    Ok(())
}
