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

/// The player's screen layout (`ds_layout`): one of the four arrangements in the game window, or
/// `split`: the top screen in the game window and the bottom screen in a window of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Stacked,
    Side,
    Top,
    Bottom,
    Split,
}

/// The windows a layout presents into: the game window, and the screen window when split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Main,
    Screen,
}

impl Layout {
    /// the F9 cycle's order
    pub const ALL: [Layout; 5] = [Layout::Stacked, Layout::Side, Layout::Top, Layout::Bottom, Layout::Split];

    /// the ini value (`ds_layout = stacked | side | top | bottom | split`)
    pub fn parse(value: &str) -> Option<Layout> {
        match value.trim().to_ascii_lowercase().as_str() {
            "split" => Some(Layout::Split),
            v => Arrangement::parse(v).map(Layout::from),
        }
    }

    /// the ini value
    pub fn name(self) -> &'static str {
        match self {
            Layout::Stacked => "stacked",
            Layout::Side => "side",
            Layout::Top => "top",
            Layout::Bottom => "bottom",
            Layout::Split => "split",
        }
    }

    /// what the F1 page shows
    pub fn label(self) -> &'static str {
        match self {
            Layout::Stacked => "Stacked",
            Layout::Side => "Side by side",
            Layout::Top => "Top screen only",
            Layout::Bottom => "Bottom screen only",
            Layout::Split => "Bottom screen in its own window",
        }
    }

    /// the next layout of the F9 cycle (`step` 1) or the one before (-1); `split` is skipped
    /// where no second window can be made
    pub fn step(self, step: i32, split: bool) -> Layout {
        let all: Vec<Layout> = Layout::ALL.into_iter().filter(|l| split || *l != Layout::Split).collect();
        let at = all.iter().position(|l| *l == self).unwrap_or(0) as i32;
        all[(at + step).rem_euclid(all.len() as i32) as usize]
    }
}

impl From<Arrangement> for Layout {
    fn from(a: Arrangement) -> Layout {
        match a {
            Arrangement::Stacked => Layout::Stacked,
            Arrangement::SideBySide => Layout::Side,
            Arrangement::TopOnly => Layout::Top,
            Arrangement::BottomOnly => Layout::Bottom,
        }
    }
}

/// The surfaces of a layout and the arrangement each shows: `split` is the game window with the
/// top screen and the screen window with the bottom one; every other layout is the game window
/// alone. Geometry, composition and the touch mapping stay per surface.
pub fn windows(layout: Layout) -> Vec<(Surface, Arrangement)> {
    match layout {
        Layout::Stacked => vec![(Surface::Main, Arrangement::Stacked)],
        Layout::Side => vec![(Surface::Main, Arrangement::SideBySide)],
        Layout::Top => vec![(Surface::Main, Arrangement::TopOnly)],
        Layout::Bottom => vec![(Surface::Main, Arrangement::BottomOnly)],
        Layout::Split => vec![(Surface::Main, Arrangement::TopOnly), (Surface::Screen, Arrangement::BottomOnly)],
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
    fn layouts_parse_and_cycle_with_split_only_where_it_exists() {
        for l in Layout::ALL {
            assert_eq!(Layout::parse(l.name()), Some(l));
        }
        assert_eq!(Layout::parse(" Side-by-side "), Some(Layout::Side));
        assert_eq!(Layout::parse("left"), None);
        assert_eq!(Layout::default(), Layout::Stacked);
        assert_eq!(Layout::Stacked.step(1, true), Layout::Side);
        assert_eq!(Layout::Bottom.step(1, true), Layout::Split);
        assert_eq!(Layout::Split.step(1, true), Layout::Stacked);
        assert_eq!(Layout::Stacked.step(-1, true), Layout::Split, "Shift+F9 goes back");
        assert_eq!(Layout::Bottom.step(1, false), Layout::Stacked, "no second window: split skipped");
        assert_eq!(Layout::Stacked.step(-1, false), Layout::Bottom);
    }

    #[test]
    fn split_is_two_surfaces_the_rest_one() {
        assert_eq!(
            windows(Layout::Split),
            vec![(Surface::Main, Arrangement::TopOnly), (Surface::Screen, Arrangement::BottomOnly)]
        );
        for l in [Layout::Stacked, Layout::Side, Layout::Top, Layout::Bottom] {
            let w = windows(l);
            assert_eq!(w.len(), 1);
            assert_eq!(w[0].0, Surface::Main);
            assert_eq!(Layout::from(w[0].1), l);
        }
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
