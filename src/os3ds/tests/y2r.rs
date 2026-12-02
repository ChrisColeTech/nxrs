//! y2r: one converted frame against known pixels (Azahar `hw/y2r.cpp`'s fixed-point formula with
//! ITU Rec. 601 worked by hand: white, black, Rec. 601 red, mid gray), the source and receiving
//! transfer units and gaps, the PICA 8x8 tile order with RGB565, and the transfer-end event with
//! the busy flag. Senran Kagura 2 plays its intro through y2r.

mod common;

use common::{process, staged, HEAP, TLS};
use os3ds::hle::{Request, R_OK};
use os3ds::services::y2r;
use os3ds::Host;

fn request(cmd: u32, params: Vec<u32>, translated: Vec<u32>) -> Request {
    Request { cmd, normal: params.len(), translate: translated.len(), params, translated }
}

const WIDTH: u32 = 16;
const LINES: u32 = 8;
const Y_AT: u32 = HEAP;
const U_AT: u32 = HEAP + 0x200;
const V_AT: u32 = HEAP + 0x300;
const DST: u32 = HEAP + 0x1000;

/// a 16x8 YUV 4:2:2 frame: (0,0) white, (1,0) black, (2,0) Rec. 601 red (Y 76, U 85, V 255;
/// (3,0) shares its chroma), the rest mid gray (128, 128, 128)
fn write_frame(process: &runtime3ds::Process3ds) {
    let mut luma = vec![128u8; (WIDTH * LINES) as usize];
    let mut u = vec![128u8; (WIDTH * LINES / 2) as usize];
    let mut v = u.clone();
    luma[0] = 255;
    luma[1] = 0;
    luma[2] = 76;
    u[1] = 85;
    v[1] = 255;
    process.memory.write_bytes(Y_AT, &luma);
    process.memory.write_bytes(U_AT, &u);
    process.memory.write_bytes(V_AT, &v);
}

fn send(host: &Host, process: &runtime3ds::Process3ds, cmd: u32, params: Vec<u32>) -> Vec<u32> {
    let reply = y2r::command(host, process, TLS, &request(cmd, params, vec![0, 0xFFFF_8001]));
    assert_eq!(reply.words[0], R_OK, "y2r command {cmd:#06x}");
    reply.words
}

fn configure(host: &Host, process: &runtime3ds::Process3ds, output: u32, alignment: u32, dst_unit: u32, dst_gap: u32) {
    send(host, process, y2r::DRIVER_INITIALIZE, vec![]);
    send(host, process, y2r::SET_INPUT_FORMAT, vec![y2r::YUV422_INDIV8 as u32]);
    send(host, process, y2r::SET_OUTPUT_FORMAT, vec![output]);
    send(host, process, y2r::SET_BLOCK_ALIGNMENT, vec![alignment]);
    send(host, process, y2r::SET_INPUT_LINE_WIDTH, vec![WIDTH]);
    send(host, process, y2r::SET_INPUT_LINES, vec![LINES]);
    send(host, process, y2r::SET_STANDARD_COEFFICIENT, vec![0]);
    send(host, process, y2r::SET_ALPHA, vec![0xFF]);
    // Y one line per unit, U and V half lines, no gaps
    send(host, process, y2r::SET_SENDING_Y, vec![Y_AT, WIDTH * LINES, WIDTH, 0]);
    send(host, process, y2r::SET_SENDING_U, vec![U_AT, WIDTH * LINES / 2, WIDTH / 2, 0]);
    send(host, process, y2r::SET_SENDING_V, vec![V_AT, WIDTH * LINES / 2, WIDTH / 2, 0]);
    send(host, process, y2r::SET_RECEIVING, vec![DST, dst_unit * LINES, dst_unit, dst_gap]);
}

#[test]
fn the_fixed_point_formula_gives_the_hand_worked_pixels() {
    let rec601 = y2r::STANDARD_COEFFICIENTS[0];
    assert_eq!(y2r::yuv_to_rgb(255, 128, 128, &rec601), [255, 255, 255]);
    assert_eq!(y2r::yuv_to_rgb(0, 128, 128, &rec601), [0, 1, 0]);
    assert_eq!(y2r::yuv_to_rgb(76, 85, 255, &rec601), [253, 1, 0]);
    assert_eq!(y2r::yuv_to_rgb(128, 128, 128, &rec601), [128, 129, 128]);
}

#[test]
fn a_frame_converts_line_by_line_into_the_receiving_buffer_with_its_gap() {
    let host = Host::new(staged("y2r-linear"), Vec::new());
    let process = process();
    write_frame(&process);
    // RGBA8 lines of 64 bytes, each followed by a 64-byte gap the conversion must skip
    process.memory.write_bytes(DST, &[0xEE; 2048]);
    configure(&host, &process, y2r::RGBA8 as u32, y2r::LINEAR as u32, WIDTH * 4, 64);
    let event = send(&host, &process, y2r::GET_TRANSFER_END_EVENT, vec![])[2];
    send(&host, &process, y2r::SET_TRANSFER_END_INTERRUPT, vec![1]);
    send(&host, &process, y2r::START_CONVERSION, vec![]);
    let pixel = |x: u32, y: u32| {
        let mut p = [0u8; 4];
        process.memory.read_bytes(DST + y * 128 + x * 4, &mut p);
        p
    };
    // RGBA8 is stored A, B, G, R
    assert_eq!(pixel(0, 0), [0xFF, 255, 255, 255], "white");
    assert_eq!(pixel(1, 0), [0xFF, 0, 1, 0], "black");
    assert_eq!(pixel(2, 0), [0xFF, 0, 1, 253], "red");
    // G = (32768 - 46410 - 7480) >> 3 = -2641, (-2641 + 4334 + 24) >> 5 = 53;
    // B = (32768 + 38505) >> 3 = 8909, (8909 - 7259 + 24) >> 5 = 52; R saturates
    assert_eq!(pixel(3, 0), [0xFF, 52, 53, 255], "red's chroma, gray luma");
    assert_eq!(pixel(5, 3), [0xFF, 128, 129, 128], "gray");
    assert_eq!(pixel(15, 7), [0xFF, 128, 129, 128], "the last pixel");
    let mut gap = [0u8; 64];
    process.memory.read_bytes(DST + 64, &mut gap);
    assert!(gap.iter().all(|&b| b == 0xEE), "the receiving gap is left alone");
    // the transfer-end event follows the conversion, and the engine is no longer busy
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(process.try_acquire(event, 0), "the transfer-end event was signaled");
    assert_eq!(send(&host, &process, y2r::IS_BUSY_CONVERSION, vec![])[1], 0);
}

#[test]
fn block_8x8_output_follows_the_pica_tile_order_in_rgb565() {
    let host = Host::new(staged("y2r-tiled"), Vec::new());
    let process = process();
    write_frame(&process);
    configure(&host, &process, y2r::RGB565 as u32, y2r::BLOCK_8X8 as u32, WIDTH * LINES * 2, 0);
    send(&host, &process, y2r::START_CONVERSION, vec![]);
    let texel = |index: u32| process.memory.read16(DST + index * 2);
    assert_eq!(texel(0), 0xFFFF, "(0,0) white at tile 0, slot 0");
    assert_eq!(texel(1), 0x0000, "(1,0) black at slot 1");
    assert_eq!(texel(4), 0xF800, "(2,0) red at Morton slot 4");
    assert_eq!(texel(64), 0x8410, "(8,0) gray opens the second tile");
    std::thread::sleep(std::time::Duration::from_millis(30));
}

#[test]
fn line_counts_and_widths_out_of_range_are_refused_as_the_reference_refuses_them() {
    let host = Host::new(staged("y2r-range"), Vec::new());
    let process = process();
    for width in [0, 12, 1032] {
        let reply = y2r::command(&host, &process, TLS, &request(y2r::SET_INPUT_LINE_WIDTH, vec![width], vec![]));
        assert_eq!(reply.words[0], y2r::R_OUT_OF_RANGE, "width {width}");
    }
    let reply = y2r::command(&host, &process, TLS, &request(y2r::SET_STANDARD_COEFFICIENT, vec![4], vec![]));
    assert_eq!(reply.words[0], y2r::R_INVALID_ENUM);
    let coefficients = y2r::command(&host, &process, TLS, &request(y2r::GET_STANDARD_COEFFICIENT, vec![1], vec![]));
    assert_eq!(coefficients.words[1], 0x0193_0100, "Rec. 709's c0 and c1");
}

/// The transfer unit and the gap are 16-bit (Azahar `ConversionBuffer`): a gap word with garbage
/// in its high half (Senran Kagura 2 sends 0xFFFF0070 and 0xFFFF0A80) is its low half. As u32
/// the receiving units went ~4 GB on (mod 2^32: 52 KB back) and overwrote the title's heap.
#[test]
fn the_high_half_of_a_gap_word_is_ignored() {
    let host = Host::new(staged("y2r-gap16"), Vec::new());
    let process = process();
    write_frame(&process);
    process.memory.write_bytes(DST, &[0xEE; 2048]);
    configure(&host, &process, y2r::RGBA8 as u32, y2r::LINEAR as u32, WIDTH * 4, 0xFFFF_0040);
    send(&host, &process, y2r::START_CONVERSION, vec![]);
    let pixel = |x: u32, y: u32| {
        let mut p = [0u8; 4];
        process.memory.read_bytes(DST + y * 128 + x * 4, &mut p);
        p
    };
    assert_eq!(pixel(0, 0), [0xFF, 255, 255, 255], "line 0 in place");
    assert_eq!(pixel(15, 7), [0xFF, 128, 129, 128], "line 7 one 0x40 gap per line further");
    let mut gap = [0u8; 64];
    process.memory.read_bytes(DST + 64, &mut gap);
    assert!(gap.iter().all(|&b| b == 0xEE), "the 0x40-byte gap is skipped");
    std::thread::sleep(std::time::Duration::from_millis(30));
}

/// GetTransferEndEvent copies the service's event to the title (Azahar `PushCopyObjects`): each
/// call is a new handle, closing an older copy leaves the newer one working, and a conversion
/// signals the event through every copy. Senran Kagura 2 fetches the event again after its intro
/// movie, closes its first copy and then clears the new one (err:f when both were one handle).
#[test]
fn every_transfer_end_event_reply_is_a_new_copy_of_one_event() {
    let host = Host::new(staged("y2r-copies"), Vec::new());
    let process = process();
    write_frame(&process);
    configure(&host, &process, y2r::RGBA8 as u32, y2r::LINEAR as u32, WIDTH * 4, 0);
    let first = send(&host, &process, y2r::GET_TRANSFER_END_EVENT, vec![])[2];
    let second = send(&host, &process, y2r::GET_TRANSFER_END_EVENT, vec![])[2];
    assert_ne!(first, second, "each reply is its own handle");
    assert!(process.close_handle(first));
    assert!(process.clear_event(second), "the newer copy is still an event after the older one closed");
    send(&host, &process, y2r::SET_TRANSFER_END_INTERRUPT, vec![1]);
    send(&host, &process, y2r::START_CONVERSION, vec![]);
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(process.try_acquire(second, 0), "the conversion signaled the event the copy names");
}
