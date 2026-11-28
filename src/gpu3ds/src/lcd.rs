//! The two LCDs: their framebuffer configuration (from the PDC registers written through
//! `WriteHWRegs`, `SetBufferSwap`, or the GSP shared framebuffer info applied on VBlank) and the
//! read-out of a screen from guest memory into upright RGBA rows. The LCD scans the framebuffer
//! as 240-pixel columns: memory row `x` is screen column `x`, and byte order within a row runs
//! from the screen's bottom to its top (3dbrew `GPU/External Registers`, `GSP Shared Memory`).

use crate::tex::{decode_lcd_pixel, lcd_bpp};
use crate::Guest;

pub const TOP_WIDTH: u32 = 400;
pub const BOTTOM_WIDTH: u32 = 320;
pub const HEIGHT: u32 = 240;

/// the PDC register blocks (offsets of `WriteHWRegs`, relative to 0x1EB00000)
pub const PDC: [u32; 2] = [0x0040_0400, 0x0040_0500];
pub const PDC_LEFT_A: u32 = 0x68;
pub const PDC_LEFT_B: u32 = 0x6C;
pub const PDC_FORMAT: u32 = 0x70;
pub const PDC_SELECT: u32 = 0x78;
pub const PDC_STRIDE: u32 = 0x90;

/// one screen's framebuffer as the LCD sees it (physical address)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub address: u32,
    pub stride: u32,
    pub format: u32,
    /// how many times the configuration was set
    pub updates: u64,
}

/// an upright screen image
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn stride_of(screen: &Screen) -> u32 {
    let bpp = lcd_bpp(screen.format);
    if screen.stride >= HEIGHT * bpp {
        screen.stride
    } else {
        HEIGHT * bpp
    }
}

/// the guest bytes the scan-out of a screen reads: [start, end)
pub fn range(screen: &Screen, width: u32) -> (u32, u32) {
    (screen.address, screen.address.saturating_add(stride_of(screen) * width))
}

/// reads a screen out of guest memory, upright (`width` = 400 top / 320 bottom)
pub fn read_screen(guest: &dyn Guest, screen: &Screen, width: u32) -> Option<Image> {
    if screen.address == 0 {
        return None;
    }
    let bpp = lcd_bpp(screen.format);
    let stride = stride_of(screen);
    let mut raw = vec![0u8; (stride * width) as usize];
    guest.read(screen.address, &mut raw);
    let mut rgba = vec![0u8; (width * HEIGHT * 4) as usize];
    for x in 0..width {
        for y in 0..HEIGHT {
            let at = (x * stride + (HEIGHT - 1 - y) * bpp) as usize;
            let mut px = decode_lcd_pixel(screen.format, &raw[at..at + bpp as usize]);
            px[3] = 255;
            let o = ((y * width + x) * 4) as usize;
            rgba[o..o + 4].copy_from_slice(&px);
        }
    }
    Some(Image { width, height: HEIGHT, rgba })
}
