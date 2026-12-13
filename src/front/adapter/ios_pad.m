// ios_pad.m — the on-screen pad of an iOS game and its menu (docs/47 P5).
//
// The pad is a view over winit's view: both sticks, the D-pad, A B X Y in the Switch's places, L ZL ZR R, minus
// and plus, and a gear. Its state is read by the window module each tick (nxrs_ios_pad_state) and handed to the
// input layer as player 1's buttons and sticks, the way the keyboard is (front/src/keys.rs: bit 0 A, 1 B, 2 X,
// 3 Y, 6 L, 7 R, 8 ZL, 9 ZR, 10 Plus, 11 Minus, 12-15 the D-pad left, up, right, down; sticks -32767..32767, up
// positive). It takes only the touches that land on a control (pointInside); every other touch falls through to
// winit's view and is the game's touch screen. Each finger holds the control it began on; a finger on the D-pad
// or a stick steers it as it moves.
//
// Physical controllers are not read here: they are the input layer's (os/src/input/gc_apple.m, the same backend
// as macOS, with slots for several players and rumble). This file only counts them, because the pad's controls
// hide while one is connected (nxnative's rule, dm/ios/Sources/DmGamepad.m). The gear stays: it is the game's
// menu on a device without a menu bar: Frame Rate (the rows and the setter of the macOS menu), the pad's
// visibility, size and opacity, and Quit. What the menu sets for the pad is kept in the app's defaults.
//
// Everything UIKit here runs on the main thread; the state is read from the front end's thread through atomics.

#import <UIKit/UIKit.h>
#import <GameController/GameController.h>
#include <stdatomic.h>

enum { A = 0, B = 1, X = 2, Y = 3, L = 6, R = 7, ZL = 8, ZR = 9, PLUS = 10, MINUS = 11, DL = 12, DU = 13, DR = 14, DD = 15 };
// what a touch holds besides a button's bit
enum { NONE = -1, LSTICK = -2, RSTICK = -3, DPAD = -4 };

// One Frame Rate row as the front end fills it (front/src/menu_macos.rs `Row`).
typedef struct { int32_t target; int32_t checked; char title[24]; } NxFpsRow;
extern int32_t nxrs_ios_display_mode(void);
extern void nxrs_ios_pick_display_mode(int32_t mode);

static _Atomic uint64_t g_touch_buttons;
static _Atomic int32_t g_touch_axes[4];
static _Atomic int g_pads;
// The pad's look: its size and opacity in percent (NXRS_IOS_PAD_SIZE 50..200, NXRS_IOS_PAD_OPACITY 10..100 in
// Documents/env.txt, else what the menu last set, else 100), and whether its controls show: -1 until a
// controller connects (the default), 0 never, 1 always (NXRS_IOS_PAD, else the menu's choice).
static _Atomic int g_size_pct = 100, g_opacity_pct = 100, g_show = -1;
static _Atomic int g_fps_show, g_fps_x10;   // the FPS counter: shown, and the game's frames a second times ten
static int (*g_fps_items)(NxFpsRow *, int);
static void (*g_fps_pick)(int);
static void (*g_quit)(void);

static int clamp_pct(int v, int lo, int hi) { return v < lo ? lo : v > hi ? hi : v; }

// What the front end reads each tick: the on-screen pad's buttons and sticks. Returns the number of controllers
// connected (their own input goes through the input layer).
int nxrs_ios_pad_state(uint64_t *buttons, int32_t axes[4]) {
    *buttons = atomic_load(&g_touch_buttons);
    for (int i = 0; i < 4; i++) axes[i] = atomic_load(&g_touch_axes[i]);
    return atomic_load(&g_pads);
}

// The layout's unit in points: a face button is 1.5 units across, the left stick's base 3.2. 42.7 points (a
// 64-point face button) times the size setting, on any screen (the first form took a tenth of the screen's short
// side, so an iPad's buttons were twice an iPhone's); less only where the safe area cannot hold it: a cluster
// with its shoulder row needs 7.2 units of height, and the two side by side 15.5 units of width.
double nxrs_ios_pad_unit(double short_side, double long_side, int size_pct) {
    double u = 64.0 / 1.5 * clamp_pct(size_pct, 50, 200) / 100.0;
    if (u > short_side / 7.2) u = short_side / 7.2;
    if (u > long_side / 15.5) u = long_side / 15.5;
    return u;
}

@interface NxrsPadView : UIView
- (void)applyLook;
- (void)showFps;
- (void)setFpsShown:(int)on;
@end

@implementation NxrsPadView {
    NSMutableArray<UILabel *> *_buttons;        // tag = the control's bit
    UIView *_base[2], *_knob[2];                // the left and the right stick
    UIView *_dpad;                              // the D-pad's disc under its four arrows
    UIButton *_gear;
    UILabel *_fps;                              // the FPS counter (the menu's row), top left
    NSMapTable<UITouch *, NSNumber *> *_held;   // a touch -> the bit or the control it holds
    uint64_t _dpadBits;
}

- (UIView *)disc:(CGFloat)white alpha:(CGFloat)alpha border:(BOOL)border {
    UIView *v = [UIView new];
    v.userInteractionEnabled = NO;
    v.backgroundColor = [UIColor colorWithWhite:white alpha:alpha];
    if (border) {
        v.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.6].CGColor;
        v.layer.borderWidth = 1.5;
    }
    [self addSubview:v];
    return v;
}

- (instancetype)initWithFrame:(CGRect)f {
    if ((self = [super initWithFrame:f])) {
        self.multipleTouchEnabled = YES;
        self.backgroundColor = UIColor.clearColor;
        self.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        _held = [NSMapTable strongToStrongObjectsMapTable];
        _buttons = [NSMutableArray array];
        _dpad = [self disc:0.25 alpha:0.35 border:YES];
        for (int s = 0; s < 2; s++) _base[s] = [self disc:0.25 alpha:0.35 border:YES];
        static const struct { int bit; const char *label; } k[] = {
            {A, "A"}, {B, "B"}, {X, "X"}, {Y, "Y"}, {L, "L"}, {R, "R"}, {ZL, "ZL"}, {ZR, "ZR"}, {PLUS, "+"}, {MINUS, "-"},
            {DL, "◀"}, {DU, "▲"}, {DR, "▶"}, {DD, "▼"}};
        for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
            UILabel *b = [UILabel new];
            b.tag = k[i].bit;
            b.text = @(k[i].label);
            b.textAlignment = NSTextAlignmentCenter;
            b.textColor = [UIColor colorWithWhite:1 alpha:0.85];
            b.backgroundColor = [UIColor colorWithWhite:0.25 alpha:0.45];
            if (k[i].bit < DL) {
                b.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.6].CGColor;
                b.layer.borderWidth = 1.5;
            }
            b.layer.masksToBounds = YES;
            [self addSubview:b];
            [_buttons addObject:b];
        }
        for (int s = 0; s < 2; s++) _knob[s] = [self disc:1 alpha:0.55 border:NO];
        _gear = [UIButton buttonWithType:UIButtonTypeSystem];
        [_gear setImage:[UIImage systemImageNamed:@"gearshape.fill"] forState:UIControlStateNormal];
        _gear.tintColor = [UIColor colorWithWhite:1 alpha:0.75];
        _gear.backgroundColor = [UIColor colorWithWhite:0.2 alpha:0.4];
        _gear.accessibilityLabel = @"Game menu";
        _gear.showsMenuAsPrimaryAction = YES;
        __weak NxrsPadView *me = self;
        // made again at every open, so the checks are the state of that moment
        _gear.menu = [UIMenu menuWithChildren:@[[UIDeferredMenuElement elementWithUncachedProvider:^(void (^done)(NSArray<UIMenuElement *> *)) {
            done([me menuNow]);
        }]]];
        [self addSubview:_gear];
        // the FPS counter: the game's own frames a second, as the title bar says them on a desktop
        _fps = [UILabel new];
        _fps.userInteractionEnabled = NO;
        _fps.accessibilityIdentifier = @"game-fps-counter";
        _fps.font = [UIFont monospacedDigitSystemFontOfSize:13 weight:UIFontWeightSemibold];
        _fps.textColor = [UIColor colorWithWhite:1 alpha:0.9];
        _fps.backgroundColor = [UIColor colorWithWhite:0 alpha:0.45];
        _fps.textAlignment = NSTextAlignmentCenter;
        _fps.layer.cornerRadius = 6;
        _fps.layer.masksToBounds = YES;
        [self showFps];
        [self addSubview:_fps];
        [self publish];
    }
    return self;
}

// ---------------------------------------------------------------- the menu

- (UIAction *)row:(NSString *)title on:(BOOL)on does:(void (^)(void))f {
    UIAction *a = [UIAction actionWithTitle:title image:nil identifier:nil handler:^(UIAction *x) { (void)x; f(); }];
    a.state = on ? UIMenuElementStateOn : UIMenuElementStateOff;
    return a;
}

- (BOOL)controlsShown {
    int show = atomic_load(&g_show);
    return show == 1 || (show == -1 && atomic_load(&g_pads) == 0);
}

- (NSArray<UIMenuElement *> *)menuNow {
    NSMutableArray<UIMenuElement *> *all = [NSMutableArray array];
    // Frame Rate: the rows and the setter of the macOS menu bar's (none for a title without the rate machinery)
    NxFpsRow rows[8];
    int n = g_fps_items ? g_fps_items(rows, 8) : 0;
    if (n > 0 && g_fps_pick) {
        NSMutableArray<UIMenuElement *> *rate = [NSMutableArray array];
        for (int i = 0; i < n; i++) {
            int target = rows[i].target;
            rows[i].title[23] = 0;
            [rate addObject:[self row:@(rows[i].title) on:rows[i].checked != 0 does:^{ g_fps_pick(target); }]];
        }
        [all addObject:[UIMenu menuWithTitle:@"Frame Rate" children:rate]];
    }
    if (g_fps_items) { // Switch only
        BOOL docked = nxrs_ios_display_mode() == 1;
        UIAction *tv = [self row:@"Docked" on:docked does:^{ nxrs_ios_pick_display_mode(1); }];
        UIAction *portable = [self row:@"Handheld" on:!docked does:^{ nxrs_ios_pick_display_mode(0); }];
        tv.subtitle = @"Sharper picture";
        portable.subtitle = @"Lower GPU load";
        UIMenu *mode = [UIMenu menuWithTitle:@"Display Mode" children:@[tv, portable]];
        mode.subtitle = docked ? @"Docked" : @"Handheld";
        [all addObject:mode];
    }
    // the pad itself
    __weak NxrsPadView *me = self;
    NSMutableArray<UIMenuElement *> *pad = [NSMutableArray array];
    BOOL shown = [self controlsShown];
    [pad addObject:[self row:@"Show the on-screen pad" on:shown does:^{ [me setShow:shown ? 0 : 1]; }]];
    NSMutableArray<UIMenuElement *> *sizes = [NSMutableArray array], *opac = [NSMutableArray array];
    static const struct { int pct; const char *name; } sz[] = {{75, "Small"}, {100, "Normal"}, {130, "Large"}, {160, "Larger"}};
    for (size_t i = 0; i < sizeof sz / sizeof *sz; i++) {
        int pct = sz[i].pct;
        [sizes addObject:[self row:@(sz[i].name) on:atomic_load(&g_size_pct) == pct does:^{ [me setSize:pct opacity:atomic_load(&g_opacity_pct)]; }]];
    }
    static const int op[] = {100, 70, 40, 20};
    for (size_t i = 0; i < sizeof op / sizeof *op; i++) {
        int pct = op[i];
        [opac addObject:[self row:[NSString stringWithFormat:@"%d%%", pct] on:atomic_load(&g_opacity_pct) == pct does:^{ [me setSize:atomic_load(&g_size_pct) opacity:pct]; }]];
    }
    [pad addObject:[UIMenu menuWithTitle:@"Size" children:sizes]];
    [pad addObject:[UIMenu menuWithTitle:@"Opacity" children:opac]];
    [all addObject:[UIMenu menuWithTitle:@"On-Screen Pad" children:pad]];
    BOOL fps = atomic_load(&g_fps_show) != 0;
    [all addObject:[self row:@"FPS Counter" on:fps does:^{ [me setFpsShown:fps ? 0 : 1]; }]];
    if (g_quit) {
        UIAction *q = [UIAction actionWithTitle:@"Quit" image:nil identifier:nil handler:^(UIAction *x) { (void)x; g_quit(); }];
        q.attributes = UIMenuElementAttributesDestructive;
        [all addObject:q];
    }
    return all;
}

- (void)setShow:(int)show {
    atomic_store(&g_show, show);
    [NSUserDefaults.standardUserDefaults setInteger:show forKey:@"nxrs.pad.show"];
    [self applyLook];
    fprintf(stderr, "[front] controls: the on-screen pad is %s (the menu)\n", show ? "shown" : "hidden");
}

- (void)setSize:(int)size opacity:(int)opacity {
    atomic_store(&g_size_pct, clamp_pct(size, 50, 200));
    atomic_store(&g_opacity_pct, clamp_pct(opacity, 10, 100));
    [NSUserDefaults.standardUserDefaults setInteger:atomic_load(&g_size_pct) forKey:@"nxrs.pad.size"];
    [NSUserDefaults.standardUserDefaults setInteger:atomic_load(&g_opacity_pct) forKey:@"nxrs.pad.opacity"];
    [self applyLook];
    fprintf(stderr, "[front] controls: the on-screen pad's size %d%%, opacity %d%% (the menu)\n",
            atomic_load(&g_size_pct), atomic_load(&g_opacity_pct));
}

// ---------------------------------------------------------------- the layout

// Visibility, opacity and places again; hidden controls let go of what they held.
- (void)applyLook {
    BOOL shown = [self controlsShown];
    CGFloat alpha = atomic_load(&g_opacity_pct) / 100.0;
    for (UIView *v in self.subviews) {
        if (v == _gear || v == _fps) continue;
        v.hidden = !shown;
        v.alpha = alpha;
    }
    if (!shown) {
        [_held removeAllObjects];
        _dpadBits = 0;
        for (int i = 0; i < 4; i++) atomic_store(&g_touch_axes[i], 0);
        [self publish];
    }
    [self setNeedsLayout];
}

// Where each control is. Sizes are in points, for a thumb, the same on every device: a face button 64 points
// across, the left stick's base 136, times the size setting. Both clusters sit in the bottom corners of the safe
// area, where the thumbs of two hands holding the device are: the left stick and the face buttons outermost, the
// D-pad and the right stick beside them towards the middle, the shoulders in a row above with minus and plus at
// its inner ends. The gear is at the top, in the middle.
- (void)layoutSubviews {
    [super layoutSubviews];
    CGRect s = UIEdgeInsetsInsetRect(self.bounds, self.safeAreaInsets);
    CGFloat u = nxrs_ios_pad_unit(MIN(s.size.width, s.size.height), MAX(s.size.width, s.size.height), atomic_load(&g_size_pct));
    CGFloat right = CGRectGetMaxX(s), left = CGRectGetMinX(s), bottom = CGRectGetMaxY(s);
    CGFloat m = 0.6 * u, sr = 1.6 * u, rr = 1.2 * u, dr = 1.25 * u;   // the margin; the sticks' and the D-pad's radii
    CGPoint face = CGPointMake(right - m - 2.25 * u, bottom - m - 2.25 * u);   // the centre of the A B X Y diamond
    CGPoint stick[2] = {CGPointMake(left + m + sr, face.y),
                        CGPointMake(right - m - 4.5 * u - 0.5 * u - rr, bottom - m - rr)};
    CGPoint dpad = CGPointMake(left + m + 2 * sr + 0.5 * u + dr, bottom - m - dr);
    CGFloat shoulders = bottom - m - 4.5 * u - 0.9 * u;               // the row above both clusters (the diamond
                                                                      // is 4.5 units high)
    for (UILabel *b in _buttons) {
        CGPoint c; CGFloat r = 0.75 * u;
        switch (b.tag) {
            case A: c = CGPointMake(face.x + 1.5 * u, face.y); break;
            case B: c = CGPointMake(face.x, face.y + 1.5 * u); break;
            case X: c = CGPointMake(face.x, face.y - 1.5 * u); break;
            case Y: c = CGPointMake(face.x - 1.5 * u, face.y); break;
            case L: c = CGPointMake(left + m + 0.65 * u, shoulders); r = 0.65 * u; break;
            case ZL: c = CGPointMake(left + m + 2.35 * u, shoulders); r = 0.65 * u; break;
            case R: c = CGPointMake(right - m - 0.65 * u, shoulders); r = 0.65 * u; break;
            case ZR: c = CGPointMake(right - m - 2.35 * u, shoulders); r = 0.65 * u; break;
            case MINUS: c = CGPointMake(left + m + 4.0 * u, shoulders); r = 0.5 * u; break;
            case PLUS: c = CGPointMake(right - m - 4.0 * u, shoulders); r = 0.5 * u; break;
            case DL: c = CGPointMake(dpad.x - 0.78 * u, dpad.y); r = 0.42 * u; break;
            case DR: c = CGPointMake(dpad.x + 0.78 * u, dpad.y); r = 0.42 * u; break;
            case DU: c = CGPointMake(dpad.x, dpad.y - 0.78 * u); r = 0.42 * u; break;
            default: c = CGPointMake(dpad.x, dpad.y + 0.78 * u); r = 0.42 * u; break;
        }
        b.frame = CGRectMake(c.x - r, c.y - r, 2 * r, 2 * r);
        b.layer.cornerRadius = r;
        b.font = [UIFont boldSystemFontOfSize:MAX(10, (b.tag >= DL ? 0.36 : 0.48) * u)];
    }
    _dpad.frame = CGRectMake(dpad.x - dr, dpad.y - dr, 2 * dr, 2 * dr);
    _dpad.layer.cornerRadius = dr;
    for (int i = 0; i < 2; i++) {
        CGFloat r = i == 0 ? sr : rr;
        _base[i].frame = CGRectMake(stick[i].x - r, stick[i].y - r, 2 * r, 2 * r);
        _base[i].layer.cornerRadius = r;
        if (![[_held objectEnumerator].allObjects containsObject:@(i == 0 ? LSTICK : RSTICK)]) [self knob:i to:stick[i]];
    }
    CGFloat g = 18;   // the gear: a 36-point disc whatever the pad's size
    _gear.frame = CGRectMake(CGRectGetMidX(s) - g, CGRectGetMinY(s) + 6, 2 * g, 2 * g);
    _gear.layer.cornerRadius = g;
    _fps.frame = CGRectMake(CGRectGetMinX(s) + 8, CGRectGetMinY(s) + 8, 84, 24);
}

// The FPS counter's text and whether it shows (the menu's row; `nxrs_ios_pad_set_fps` each second).
- (void)showFps {
    int x10 = atomic_load(&g_fps_x10);
    _fps.hidden = !atomic_load(&g_fps_show);
    _fps.text = x10 > 0 ? [NSString stringWithFormat:@"%d.%d FPS", x10 / 10, x10 % 10] : @"FPS";
}

- (void)setFpsShown:(int)on {
    atomic_store(&g_fps_show, on);
    [NSUserDefaults.standardUserDefaults setInteger:on forKey:@"nxrs.fps.show"];
    [self showFps];
    fprintf(stderr, "[front] the FPS counter is %s (the menu)\n", on ? "shown" : "hidden");
}

- (void)knob:(int)i to:(CGPoint)p {
    CGFloat r = _base[i].bounds.size.width * 0.22;
    _knob[i].frame = CGRectMake(p.x - r, p.y - r, 2 * r, 2 * r);
    _knob[i].layer.cornerRadius = r;
}

static BOOL within(CGPoint p, UIView *v, CGFloat slack) {
    CGFloat dx = p.x - v.center.x, dy = p.y - v.center.y, r = v.bounds.size.width / 2 * slack;
    return dx * dx + dy * dy <= r * r;
}

// The control under a point: a button's bit, a stick, the D-pad, or NONE.
- (int)controlAt:(CGPoint)p {
    if (within(p, _dpad, 1.1)) return DPAD;
    for (UILabel *b in _buttons)
        if (b.tag < DL && within(p, b, 1.25)) return (int)b.tag;
    if (within(p, _base[0], 1.15)) return LSTICK;
    if (within(p, _base[1], 1.15)) return RSTICK;
    return NONE;
}

// Only touches on a control are the pad's; the rest go to the view underneath (the game's touch screen). The gear
// is always the pad's.
- (BOOL)pointInside:(CGPoint)p withEvent:(UIEvent *)e {
    (void)e;
    if (CGRectContainsPoint(CGRectInset(_gear.frame, -6, -6), p)) return YES;
    return [self controlsShown] && [self controlAt:p] != NONE;
}

- (void)publish {
    uint64_t bits = _dpadBits;
    for (NSNumber *n in [_held objectEnumerator]) if (n.intValue >= 0) bits |= 1ull << n.intValue;
    atomic_store(&g_touch_buttons, bits);
    for (UILabel *b in _buttons)
        b.backgroundColor = [UIColor colorWithWhite:(bits >> b.tag & 1) ? 0.9 : 0.25 alpha:b.tag >= DL && !(bits >> b.tag & 1) ? 0 : 0.45];
}

// A finger on a stick: the knob follows it to the rim, the axes are its place in the base.
- (void)stick:(int)i touch:(UITouch *)t {
    CGPoint c = _base[i].center, p = [t locationInView:self];
    CGFloat r = _base[i].bounds.size.width / 2, dx = (p.x - c.x) / r, dy = (p.y - c.y) / r;
    CGFloat len = sqrt(dx * dx + dy * dy);
    if (len > 1) { dx /= len; dy /= len; }
    [self knob:i to:CGPointMake(c.x + dx * r, c.y + dy * r)];
    atomic_store(&g_touch_axes[2 * i], (int32_t)(dx * 32767));
    atomic_store(&g_touch_axes[2 * i + 1], (int32_t)(-dy * 32767));   // up is positive
}

// A finger on the D-pad: the directions under it (two on a diagonal; none in the middle fifth).
- (void)dpad:(UITouch *)t {
    CGPoint c = _dpad.center, p = [t locationInView:self];
    CGFloat r = _dpad.bounds.size.width / 2, dx = (p.x - c.x) / r, dy = (p.y - c.y) / r;
    uint64_t b = 0;
    if (dx < -0.2 && fabs(dx) > fabs(dy) * 0.42) b |= 1ull << DL;
    if (dx > 0.2 && fabs(dx) > fabs(dy) * 0.42) b |= 1ull << DR;
    if (dy < -0.2 && fabs(dy) > fabs(dx) * 0.42) b |= 1ull << DU;
    if (dy > 0.2 && fabs(dy) > fabs(dx) * 0.42) b |= 1ull << DD;
    _dpadBits = b;
}

- (void)touchesBegan:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e {
    (void)e;
    for (UITouch *t in ts) {
        int c = [self controlsShown] ? [self controlAt:[t locationInView:self]] : NONE;
        if (c == NONE) continue;
        [_held setObject:@(c) forKey:t];
        if (c == LSTICK || c == RSTICK) [self stick:c == RSTICK touch:t];
        if (c == DPAD) [self dpad:t];
    }
    [self publish];
}
- (void)touchesMoved:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e {
    (void)e;
    for (UITouch *t in ts) {
        NSNumber *c = [_held objectForKey:t];
        if (c == nil) continue;
        if (c.intValue == LSTICK || c.intValue == RSTICK) [self stick:c.intValue == RSTICK touch:t];
        if (c.intValue == DPAD) [self dpad:t];
    }
    [self publish];
}
- (void)end:(NSSet<UITouch *> *)ts {
    for (UITouch *t in ts) {
        NSNumber *c = [_held objectForKey:t];
        if (c && (c.intValue == LSTICK || c.intValue == RSTICK)) {
            int i = c.intValue == RSTICK;
            atomic_store(&g_touch_axes[2 * i], 0);
            atomic_store(&g_touch_axes[2 * i + 1], 0);
            [self knob:i to:_base[i].center];
        }
        if (c && c.intValue == DPAD) _dpadBits = 0;
        [_held removeObjectForKey:t];
    }
    [self publish];
}
- (void)touchesEnded:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e { (void)e; [self end:ts]; }
- (void)touchesCancelled:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e { (void)e; [self end:ts]; }
@end

static NxrsPadView *g_view;

// The controllers connected now: the pad's controls give way to one unless told to stay or to stay away.
static void pads_changed(void) {
    int n = 0;
    for (GCController *c in GCController.controllers) n += c.extendedGamepad != nil;
    atomic_store(&g_pads, n);
    [g_view applyLook];
    fprintf(stderr, "[front] controls: %d controller(s) connected; the on-screen pad is %s\n", n,
            [g_view controlsShown] ? "shown" : "hidden");
}

// The pad's size and opacity in percent (held to 50..200 and 10..100), laid out again at once. Any thread.
void nxrs_ios_pad_set_look(int size_pct, int opacity_pct) {
    dispatch_async(dispatch_get_main_queue(), ^{ [g_view setSize:size_pct opacity:opacity_pct]; });
}

// The game's frames a second for the FPS counter (the front end, once a second). Any thread.
void nxrs_ios_pad_set_fps(double fps) {
    atomic_store(&g_fps_x10, fps > 0 && fps < 100000 ? (int)(fps * 10 + 0.5) : 0);
    if (!atomic_load(&g_fps_show)) return;
    dispatch_async(dispatch_get_main_queue(), ^{ [g_view showFps]; });
}

// The FPS counter shown or hidden as the menu's row does (the control command `fpscounter`). Any thread.
void nxrs_ios_pad_show_fps(int on) {
    dispatch_async(dispatch_get_main_queue(), ^{ [g_view setFpsShown:on ? 1 : 0]; });
}

// Puts the pad over a winit UIView (above the Metal view) and starts counting controllers. Once; main thread.
// `items` and `pick` are the Frame Rate rows and their setter (NULL: no such rows), `quit` ends the game.
void nxrs_ios_pad_install(void *ui_view, int (*items)(NxFpsRow *, int), void (*pick)(int), void (*quit)(void)) {
    if (ui_view == NULL || g_view != nil) return;
    g_fps_items = items;
    g_fps_pick = pick;
    g_quit = quit;
    // the menu's last choices, then Documents/env.txt over them
    NSUserDefaults *d = NSUserDefaults.standardUserDefaults;
    if ([d objectForKey:@"nxrs.pad.size"]) atomic_store(&g_size_pct, clamp_pct((int)[d integerForKey:@"nxrs.pad.size"], 50, 200));
    if ([d objectForKey:@"nxrs.pad.opacity"]) atomic_store(&g_opacity_pct, clamp_pct((int)[d integerForKey:@"nxrs.pad.opacity"], 10, 100));
    if ([d objectForKey:@"nxrs.pad.show"]) atomic_store(&g_show, [d integerForKey:@"nxrs.pad.show"] ? 1 : 0);
    const char *sz = getenv("NXRS_IOS_PAD_SIZE"), *op = getenv("NXRS_IOS_PAD_OPACITY"), *show = getenv("NXRS_IOS_PAD");
    if (sz && *sz) atomic_store(&g_size_pct, clamp_pct(atoi(sz), 50, 200));
    if (op && *op) atomic_store(&g_opacity_pct, clamp_pct(atoi(op), 10, 100));
    if (show && (*show == '0' || *show == '1')) atomic_store(&g_show, *show == '1');
    // the FPS counter: the menu's last choice, then NXRS_IOS_FPS=0|1 over it
    const char *fc = getenv("NXRS_IOS_FPS");
    if ([d objectForKey:@"nxrs.fps.show"]) atomic_store(&g_fps_show, [d integerForKey:@"nxrs.fps.show"] ? 1 : 0);
    if (fc && (*fc == '0' || *fc == '1')) atomic_store(&g_fps_show, *fc == '1');
    UIView *parent = (__bridge UIView *)ui_view;
    g_view = [[NxrsPadView alloc] initWithFrame:parent.bounds];
    [parent addSubview:g_view];
    NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
    for (NSNotificationName name in @[GCControllerDidConnectNotification, GCControllerDidDisconnectNotification])
        [nc addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *n) { (void)n; pads_changed(); }];
    pads_changed();
    // a game keeps the screen awake (nxnative: front_ios.m idleTimerDisabled)
    UIApplication.sharedApplication.idleTimerDisabled = YES;
}
