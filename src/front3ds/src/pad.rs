//! Player 1 as a 3DS: the engine's player-1 view (keyboard, XInput/HID pads, the control pipe's
//! `press`, the input replay; `nxos::input::peek_player1`, Switch button bits) mapped to the 3DS
//! PAD bits and the circle pad, and a window position mapped to a bottom-screen touch.
//!
//! Switch bits (`nxos::input::script::KEY_NAMES`): A 0, B 1, X 2, Y 3, L 6, R 7, ZL 8, ZR 9,
//! Plus 10, Minus 11, Left 12, Up 13, Right 14, Down 15. 3DS PAD bits (3dbrew `HID Shared
//! Memory`): A 0, B 1, Select 2, Start 3, Right 4, Left 5, Up 6, Down 7, R 8, L 9, X 10, Y 11.

use nxfront::ds::layout::{self, Arrangement};

/// (Switch bit, 3DS bit): face buttons by name (the button layout setting already applied by the
/// input layer), shoulders, Plus/Minus as Start/Select, the d-pad; ZL/ZR also press L/R
const MAP: [(u32, u32); 14] = [
    (0, 0),   // A
    (1, 1),   // B
    (2, 10),  // X
    (3, 11),  // Y
    (6, 9),   // L
    (7, 8),   // R
    (8, 9),   // ZL: L
    (9, 8),   // ZR: R
    (10, 3),  // Plus: Start
    (11, 2),  // Minus: Select
    (12, 5),  // Left
    (13, 6),  // Up
    (14, 4),  // Right
    (15, 7),  // Down
];

/// the circle pad's full deflection in the HID ring (3dbrew: +-0x9C)
pub const CIRCLE: i32 = 0x9C;

/// the 3DS buttons and circle pad for player 1's (buttons, [lx, ly, rx, ry]); the left stick
/// is the circle pad (up positive on both)
pub fn to_3ds(buttons: u64, axes: [i32; 4]) -> (u32, i16, i16) {
    let bits = MAP
        .iter()
        .filter(|(switch, _)| buttons >> switch & 1 != 0)
        .fold(0u32, |bits, (_, ds)| bits | 1 << ds);
    let scale = |v: i32| (v.clamp(-32767, 32767) * CIRCLE / 32767) as i16;
    (bits, scale(axes[0]), scale(axes[1]))
}

/// a window client position to a bottom-screen touch (0..320, 0..240), when it lands on the
/// bottom screen of `arrangement` in a `w` x `h` client area
pub fn touch_at(arrangement: Arrangement, w: u32, h: u32, x: i32, y: i32) -> Option<(u16, u16)> {
    let rect = layout::viewports(arrangement, w, h)[1]?;
    let (fx, fy) = ((x as f32 - rect.x) / rect.w, (y as f32 - rect.y) / rect.h);
    if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
        return None;
    }
    Some(((fx * layout::BOTTOM.0 as f32) as u16, (fy * layout::BOTTOM.1 as f32) as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_buttons_press_their_3ds_counterparts() {
        let switch = |names: &[u32]| names.iter().fold(0u64, |b, n| b | 1 << n);
        assert_eq!(to_3ds(switch(&[0, 1]), [0; 4]).0, 0b11, "A, B");
        assert_eq!(to_3ds(switch(&[10]), [0; 4]).0, 1 << 3, "Plus is Start");
        assert_eq!(to_3ds(switch(&[11]), [0; 4]).0, 1 << 2, "Minus is Select");
        assert_eq!(to_3ds(switch(&[2, 3]), [0; 4]).0, 1 << 10 | 1 << 11, "X, Y");
        assert_eq!(to_3ds(switch(&[6, 7]), [0; 4]).0, 1 << 9 | 1 << 8, "L, R");
        assert_eq!(to_3ds(switch(&[12, 13, 14, 15]), [0; 4]).0, 0b1111 << 4, "the d-pad");
        assert_eq!(to_3ds(switch(&[4, 5]), [0; 4]).0, 0, "stick clicks press nothing");
    }

    #[test]
    fn the_left_stick_is_the_circle_pad() {
        assert_eq!(to_3ds(0, [32767, -32767, 5000, 5000]), (0, 0x9C, -0x9C));
        assert_eq!(to_3ds(0, [0, 16384, 0, 0]).2, 78);
    }

    #[test]
    fn a_click_on_the_bottom_screen_is_a_touch() {
        // stacked at twice the console's size: the bottom screen at (80, 480), 640x480
        assert_eq!(touch_at(Arrangement::Stacked, 800, 960, 80, 480), Some((0, 0)));
        assert_eq!(touch_at(Arrangement::Stacked, 800, 960, 400, 720), Some((160, 120)));
        assert_eq!(touch_at(Arrangement::Stacked, 800, 960, 400, 100), None, "the top screen");
        assert_eq!(touch_at(Arrangement::Stacked, 800, 960, 20, 700), None, "the letterbox");
        assert_eq!(touch_at(Arrangement::TopOnly, 800, 480, 400, 300), None);
    }
}
