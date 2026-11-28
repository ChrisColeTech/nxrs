//! The two 3DS screens in one window: the arrangement (a player setting: stacked by default, side
//! by side, or one screen), the two present rectangles for a window size (letterboxed, the way
//! the single present letterboxes), and composition of the two screen images into one frame.
//! Pure: no window, no device (the present path and the captures both use it).

/// the top screen is 400x240, the bottom 320x240
pub const TOP: (u32, u32) = (400, 240);
pub const BOTTOM: (u32, u32) = (320, 240);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Arrangement {
    /// top over bottom, the bottom centred (the console's own shape)
    #[default]
    Stacked,
    SideBySide,
    TopOnly,
    BottomOnly,
}

impl Arrangement {
    /// the ini value (`ds_layout = stacked | side | top | bottom`)
    pub fn parse(value: &str) -> Option<Arrangement> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stacked" => Some(Arrangement::Stacked),
            "side" | "side-by-side" => Some(Arrangement::SideBySide),
            "top" => Some(Arrangement::TopOnly),
            "bottom" => Some(Arrangement::BottomOnly),
            _ => None,
        }
    }

    /// the unscaled canvas the arrangement needs
    pub fn canvas(self) -> (u32, u32) {
        match self {
            Arrangement::Stacked => (TOP.0, TOP.1 + BOTTOM.1),
            Arrangement::SideBySide => (TOP.0 + BOTTOM.0, TOP.1),
            Arrangement::TopOnly => TOP,
            Arrangement::BottomOnly => BOTTOM,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// the [top, bottom] present rectangles in a window, the canvas scaled to fit and centred
pub fn viewports(arrangement: Arrangement, window_w: u32, window_h: u32) -> [Option<Rect>; 2] {
    let (cw, ch) = arrangement.canvas();
    let scale = (window_w as f32 / cw as f32).min(window_h as f32 / ch as f32);
    let (ox, oy) = ((window_w as f32 - cw as f32 * scale) / 2.0, (window_h as f32 - ch as f32 * scale) / 2.0);
    let rect = |x: u32, y: u32, (w, h): (u32, u32)| Rect {
        x: ox + x as f32 * scale,
        y: oy + y as f32 * scale,
        w: w as f32 * scale,
        h: h as f32 * scale,
    };
    match arrangement {
        Arrangement::Stacked => [Some(rect(0, 0, TOP)), Some(rect((TOP.0 - BOTTOM.0) / 2, TOP.1, BOTTOM))],
        Arrangement::SideBySide => [Some(rect(0, 0, TOP)), Some(rect(TOP.0, 0, BOTTOM))],
        Arrangement::TopOnly => [Some(rect(0, 0, TOP)), None],
        Arrangement::BottomOnly => [None, Some(rect(0, 0, BOTTOM))],
    }
}

/// composes the upright RGBA screen images (top 400x240, bottom 320x240; `None` = not shown
/// yet, drawn black) into a `width` x `height` RGBA frame (nearest sampling, black letterbox)
pub fn compose(arrangement: Arrangement, top: Option<&[u8]>, bottom: Option<&[u8]>, width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    for chunk in out.chunks_exact_mut(4) {
        chunk[3] = 255;
    }
    let screens = [(top, TOP), (bottom, BOTTOM)];
    for (rect, (image, (sw, sh))) in viewports(arrangement, width, height).into_iter().zip(screens) {
        let (Some(rect), Some(image)) = (rect, image) else { continue };
        let (x0, y0) = (rect.x.round() as u32, rect.y.round() as u32);
        let (x1, y1) = (((rect.x + rect.w).round() as u32).min(width), ((rect.y + rect.h).round() as u32).min(height));
        for y in y0..y1 {
            let sy = (((y - y0) as f32 + 0.5) * sh as f32 / (y1 - y0) as f32) as u32;
            for x in x0..x1 {
                let sx = (((x - x0) as f32 + 0.5) * sw as f32 / (x1 - x0) as f32) as u32;
                let s = ((sy.min(sh - 1) * sw + sx.min(sw - 1)) * 4) as usize;
                let o = ((y * width + x) * 4) as usize;
                if s + 4 <= image.len() {
                    out[o..o + 4].copy_from_slice(&image[s..s + 4]);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacked_is_the_default_and_centres_the_bottom_screen() {
        assert_eq!(Arrangement::default(), Arrangement::Stacked);
        let [top, bottom] = viewports(Arrangement::Stacked, 400, 480);
        assert_eq!(top, Some(Rect { x: 0.0, y: 0.0, w: 400.0, h: 240.0 }));
        assert_eq!(bottom, Some(Rect { x: 40.0, y: 240.0, w: 320.0, h: 240.0 }));
    }

    #[test]
    fn a_wide_window_letterboxes_and_scales() {
        let [top, bottom] = viewports(Arrangement::Stacked, 1600, 960);
        assert_eq!(top, Some(Rect { x: 400.0, y: 0.0, w: 800.0, h: 480.0 }));
        assert_eq!(bottom.unwrap().y, 480.0);
        let [top, bottom] = viewports(Arrangement::SideBySide, 720, 240);
        assert_eq!(top.unwrap().w, 400.0);
        assert_eq!(bottom.unwrap().x, 400.0);
        assert_eq!(viewports(Arrangement::TopOnly, 400, 240)[1], None);
        assert_eq!(Arrangement::parse("side"), Some(Arrangement::SideBySide));
    }

    #[test]
    fn compose_places_both_screens() {
        let top = vec![255u8; (400 * 240 * 4) as usize];
        let bottom: Vec<u8> = [10u8, 20, 30, 255].repeat((320 * 240) as usize);
        let frame = compose(Arrangement::Stacked, Some(&top), Some(&bottom), 400, 480);
        let px = |x: u32, y: u32| &frame[((y * 400 + x) * 4) as usize..((y * 400 + x) * 4 + 4) as usize];
        assert_eq!(px(0, 0), &[255, 255, 255, 255]);
        assert_eq!(px(200, 300), &[10, 20, 30, 255]);
        assert_eq!(px(10, 300), &[0, 0, 0, 255], "letterbox beside the bottom screen");
    }
}
