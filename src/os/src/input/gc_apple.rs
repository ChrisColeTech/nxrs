//! Controllers on macOS and iOS: Apple's GameController framework (docs/47 P5), which knows Xbox, PlayStation,
//! Switch and MFi pads over USB and Bluetooth. The shim (`gc_apple.m`) holds four slots and each one's last reported
//! values; this file gives them the surface the input thread already reads XInput's users through
//! (`xinput::state` / `xinput::rumble` on these targets), so slots, the button layout, press-to-join, merge and the
//! rumble settings are the ones every other host has.
//!
//! By position, like every pad here: the framework's `buttonA` is the bottom face button and `buttonB` the right
//! one on any pad, which is XInput's A and B. Rumble: CoreHaptics, the low motor on the left handle and the high
//! one on the right (a pad with a single actuator plays both on it). Not here: motion (GCMotion), lights, the
//! adaptive triggers.

use super::xinput::Gamepad;

/// A slot's values as the shim reports them (`NxGcRaw` in `gc_apple.m`).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Raw {
    /// bit 0 buttonA (bottom), 1 buttonB (right), 2 buttonX (left), 3 buttonY (top), 4 left shoulder, 5 right
    /// shoulder, 6 menu, 7 options, 8 home, 9 left stick pressed, 10 right stick pressed, 11 D-pad up, 12 down,
    /// 13 left, 14 right
    pub buttons: u32,
    pub lt: f32,
    pub rt: f32,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
}

/// The shim's button bits against XInput's `wButtons`.
const TO_XINPUT: [(u32, u16); 15] = [
    (0, 0x1000),  // bottom: A
    (1, 0x2000),  // right: B
    (2, 0x4000),  // left: X
    (3, 0x8000),  // top: Y
    (4, 0x0100),  // left shoulder
    (5, 0x0200),  // right shoulder
    (6, 0x0010),  // menu: Start
    (7, 0x0020),  // options: Back
    (8, 0x0400),  // home: Guide
    (9, 0x0040),  // left stick pressed
    (10, 0x0080), // right stick pressed
    (11, 0x0001), // D-pad up
    (12, 0x0002), // down
    (13, 0x0004), // left
    (14, 0x0008), // right
];

fn unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// The shim's values as an XInput pad: the same buttons by position, triggers 0..255, sticks -32767..32767 (up and
/// right positive in both).
pub fn to_gamepad(r: &Raw) -> Gamepad {
    let mut buttons = 0u16;
    for (bit, mask) in TO_XINPUT {
        if r.buttons >> bit & 1 != 0 {
            buttons |= mask;
        }
    }
    let trigger = |v: f32| (unit(v).max(0.0) * 255.0 + 0.5) as u8;
    let stick = |v: f32| (unit(v) * 32767.0).round() as i16;
    Gamepad {
        buttons,
        lt: trigger(r.lt),
        rt: trigger(r.rt),
        lx: stick(r.lx),
        ly: stick(r.ly),
        rx: stick(r.rx),
        ry: stick(r.ry),
    }
}

/// What `rumble` answers for a slot's motors, as XInput's status: 0 taken (also for a pad without haptics: the
/// shim says so once), 1167 (ERROR_DEVICE_NOT_CONNECTED) when no controller holds the slot.
pub fn rumble_status(shim: i32) -> u32 {
    if shim == 1 {
        1167
    } else {
        0
    }
}

#[cfg(target_vendor = "apple")]
mod shim {
    use super::Raw;
    use std::ffi::{c_char, c_int};
    extern "C" {
        pub fn nxrs_gc_count() -> c_int;
        pub fn nxrs_gc_state(i: c_int, out: *mut Raw) -> c_int;
        pub fn nxrs_gc_name(i: c_int, out: *mut c_char, cap: c_int) -> c_int;
        pub fn nxrs_gc_rumble(i: c_int, low: f32, high: f32) -> c_int;
        pub fn nxrs_gc_motion(i: c_int, out: *mut f32) -> c_int;
    }
}

/// The shim's motion sample (acceleration in G with gravity in it, rotation in rad / s, the controller's frame: x to
/// its right, y toward its top, z out of its face) as a motion stream takes it. The framework's frame is the Switch
/// frame and its units are the stream's, so the values go through; a controller with no gyroscope turns at 0.
pub fn to_switch(raw: &[f32; 6]) -> ([f32; 3], [f32; 3]) {
    ([raw[0], raw[1], raw[2]], [raw[3], raw[4], raw[5]])
}

/// Slot `i`'s motion now: (acceleration, rotation) in the Switch frame; None when the slot is empty or its
/// controller has no motion sensors (an Xbox pad).
#[cfg(target_vendor = "apple")]
pub fn motion(i: u32) -> Option<([f32; 3], [f32; 3])> {
    let mut raw = [0f32; 6];
    // SAFETY: the shim writes six floats
    (unsafe { shim::nxrs_gc_motion(i as i32, raw.as_mut_ptr()) } != 0).then(|| to_switch(&raw))
}

/// Slot `i`'s pad, None when no controller holds it.
#[cfg(target_vendor = "apple")]
pub fn state(i: u32) -> Option<Gamepad> {
    let mut r = Raw::default();
    // SAFETY: the shim writes one `Raw` (the same layout as its `NxGcRaw`) and takes its own lock
    (unsafe { shim::nxrs_gc_state(i as i32, &mut r) } != 0).then(|| to_gamepad(&r))
}

/// Slot `i`'s motors, 0..65535 each as XInput takes them.
#[cfg(target_vendor = "apple")]
pub fn rumble(i: u32, low: u16, high: u16) -> u32 {
    // SAFETY: plain values; the shim does its work on its own queue
    rumble_status(unsafe {
        shim::nxrs_gc_rumble(i as i32, low as f32 / 65535.0, high as f32 / 65535.0)
    })
}

/// Slot `i`'s name as the framework gives it ("Xbox Wireless Controller", "DualSense Wireless Controller").
#[cfg(target_vendor = "apple")]
pub fn name(i: u32) -> Option<String> {
    let mut buf = [0u8; 64];
    // SAFETY: the shim writes at most `cap` bytes, NUL-terminated
    let on = unsafe { shim::nxrs_gc_name(i as i32, buf.as_mut_ptr().cast(), buf.len() as i32) };
    (on != 0).then(|| {
        let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..n]).into_owned()
    })
}

/// How many controllers hold a slot now (the front end's on-screen pad gives way to one).
#[cfg(target_vendor = "apple")]
pub fn count() -> usize {
    // SAFETY: no arguments; the shim starts its watch at the first call
    unsafe { shim::nxrs_gc_count() }.max(0) as usize
}

#[cfg(test)]
mod tests {
    use super::super::xinput;
    use super::*;

    /// The framework's names are positions, and so are the engine's: bottom is the Switch's B place, right its A.
    /// A controller lying flat and still reaches a motion stream as the Switch frame has it (gravity 0, 0, -1, no
    /// rotation), and a turn about its own axes keeps its axis and sign.
    #[test]
    fn motion_goes_through_in_the_switch_frame() {
        let (acc, rad) = to_switch(&[0.0, 0.0, -1.0, 0.0, 0.0, 0.0]);
        assert_eq!((acc, rad), ([0.0, 0.0, -1.0], [0.0; 3]));
        let (acc, rad) = to_switch(&[0.1, -0.2, -0.9, 1.0, 2.0, -3.0]);
        assert_eq!((acc, rad), ([0.1, -0.2, -0.9], [1.0, 2.0, -3.0]));
        let mut s = crate::input::motion::Stream::default();
        s.add(1.0, acc, rad, 1.0);
        assert!(s.fresh(1.0));
    }

    #[test]
    fn face_buttons_keep_their_positions() {
        let pos = |bit: u32| {
            xinput::buttons(&to_gamepad(&Raw {
                buttons: 1 << bit,
                ..Raw::default()
            }))
        };
        // layout.rs order: 0 right (A place), 1 bottom (B place), 2 top (X place), 3 left (Y place)
        assert_eq!(pos(0), 1 << 1, "buttonA is the bottom button");
        assert_eq!(pos(1), 1 << 0, "buttonB is the right button");
        assert_eq!(pos(2), 1 << 3, "buttonX is the left button");
        assert_eq!(pos(3), 1 << 2, "buttonY is the top button");
    }

    #[test]
    fn every_other_button_reaches_its_place() {
        let pos = |bit: u32| {
            xinput::buttons(&to_gamepad(&Raw {
                buttons: 1 << bit,
                ..Raw::default()
            }))
        };
        assert_eq!(pos(4), 1 << 6, "left shoulder: L");
        assert_eq!(pos(5), 1 << 7, "right shoulder: R");
        assert_eq!(pos(6), 1 << 10, "menu: Plus");
        assert_eq!(pos(7), 1 << 11, "options: Minus");
        assert_eq!(pos(9), 1 << 4, "left stick pressed");
        assert_eq!(pos(10), 1 << 5, "right stick pressed");
        assert_eq!(pos(11), 1 << 13, "D-pad up");
        assert_eq!(pos(12), 1 << 15, "D-pad down");
        assert_eq!(pos(13), 1 << 12, "D-pad left");
        assert_eq!(pos(14), 1 << 14, "D-pad right");
        // home is XInput's Guide bit, which the input thread reads apart from the pad's buttons
        let g = to_gamepad(&Raw {
            buttons: 1 << 8,
            ..Raw::default()
        });
        assert_eq!(g.buttons, 0x0400);
        assert_eq!(xinput::buttons(&g), 0);
        // no two of the shim's bits share an XInput bit
        let all = TO_XINPUT.iter().fold(0u16, |a, (_, m)| {
            assert_eq!(a & m, 0);
            a | m
        });
        assert_eq!(all.count_ones(), 15);
    }

    #[test]
    fn triggers_and_sticks_are_scaled_and_held_to_their_range() {
        let g = to_gamepad(&Raw {
            lt: 1.0,
            rt: 0.2,
            lx: 1.0,
            ly: -1.0,
            rx: 0.5,
            ry: 7.0,
            ..Raw::default()
        });
        assert_eq!((g.lt, g.rt), (255, 51));
        assert_eq!((g.lx, g.ly, g.rx, g.ry), (32767, -32767, 16384, 32767));
        // a trigger pressed past XInput's 60 of 255 is ZL / ZR
        assert_eq!(xinput::buttons(&g), 1 << 8);
        let g = to_gamepad(&Raw {
            lt: f32::NAN,
            rt: -3.0,
            lx: f32::INFINITY,
            ..Raw::default()
        });
        assert_eq!((g.lt, g.rt, g.lx), (0, 0, 0));
    }

    #[test]
    fn an_empty_slot_is_xinputs_not_connected_and_a_pad_without_haptics_is_quiet() {
        assert_eq!(rumble_status(0), 0);
        assert_eq!(rumble_status(1), 1167);
        assert_eq!(rumble_status(2), 0);
    }
}
