// ios_pad.m — the controls of an iOS game (docs/47 P5): an on-screen pad over the picture, and physical
// controllers through the GameController framework. Both end in one state the window module reads each tick
// (nxrs_ios_pad_state) and hands to the input layer as player 1's buttons and sticks, the way the keyboard is
// (front/src/keys.rs: bit 0 A, 1 B, 2 X, 3 Y, 6 L, 7 R, 8 ZL, 9 ZR, 10 Plus, 11 Minus, 12-15 the D-pad left, up,
// right, down; sticks -32767..32767, up positive).
//
// The pad is a view over winit's view. It takes only the touches that land on one of its controls (pointInside);
// every other touch falls through to winit's view and is the game's touch screen, as before. It hides itself while
// a controller is connected (nxnative's rule, dm/ios/Sources/DmGamepad.m). Controls: a left stick, A B X Y in the
// Switch's places, L and R, ZL and ZR, minus and plus. No right stick, no D-pad and no menu on screen yet.
//
// Everything UIKit here runs on the main thread; the state is read from the front end's thread through atomics.

#import <UIKit/UIKit.h>
#import <GameController/GameController.h>
#include <stdatomic.h>

enum { A = 0, B = 1, X = 2, Y = 3, L = 6, R = 7, ZL = 8, ZR = 9, PLUS = 10, MINUS = 11, DL = 12, DU = 13, DR = 14, DD = 15 };

static _Atomic uint64_t g_touch_buttons, g_pad_buttons;
static _Atomic int32_t g_touch_axes[4], g_pad_axes[4];
static _Atomic int g_pads;

// What the front end reads each tick: the buttons of the on-screen pad and of every connected controller together,
// the sticks of whichever is deflected (a controller's first). Returns the number of controllers connected.
int nxrs_ios_pad_state(uint64_t *buttons, int32_t axes[4]) {
    *buttons = atomic_load(&g_touch_buttons) | atomic_load(&g_pad_buttons);
    for (int i = 0; i < 4; i++) {
        int32_t p = atomic_load(&g_pad_axes[i]);
        axes[i] = p != 0 ? p : atomic_load(&g_touch_axes[i]);
    }
    return atomic_load(&g_pads);
}

// The pad's look: its size and opacity in percent (NXRS_IOS_PAD_SIZE 50..200, NXRS_IOS_PAD_OPACITY 10..100 in
// Documents/env.txt; nxrs_ios_pad_set_look for a menu).
static _Atomic int g_size_pct = 100, g_opacity_pct = 100;

static int clamp_pct(int v, int lo, int hi) { return v < lo ? lo : v > hi ? hi : v; }

// The layout's unit in points: a face button is 1.5 units across, the stick's base 3.2. 42.7 points (a 64-point
// face button) times the size setting, on any screen; less only where the safe area cannot hold it: both clusters
// with their shoulder rows need 7.2 units of height, and side by side with minus and plus 15.5 units of width.
double nxrs_ios_pad_unit(double short_side, double long_side, int size_pct) {
    double u = 64.0 / 1.5 * clamp_pct(size_pct, 50, 200) / 100.0;
    if (u > short_side / 7.2) u = short_side / 7.2;
    if (u > long_side / 15.5) u = long_side / 15.5;
    return u;
}
@interface NxrsPadView : UIView
@end

@implementation NxrsPadView {
    NSMutableArray<UILabel *> *_buttons;   // tag = the control's bit
    UIView *_stickBase, *_stickKnob;
    NSMapTable<UITouch *, NSNumber *> *_held;   // a touch -> the bit it holds (-1: the stick)
}

- (instancetype)initWithFrame:(CGRect)f {
    if ((self = [super initWithFrame:f])) {
        self.multipleTouchEnabled = YES;
        self.backgroundColor = UIColor.clearColor;
        self.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        _held = [NSMapTable strongToStrongObjectsMapTable];
        _buttons = [NSMutableArray array];
        static const struct { int bit; const char *label; } k[] = {
            {A, "A"}, {B, "B"}, {X, "X"}, {Y, "Y"}, {L, "L"}, {R, "R"}, {ZL, "ZL"}, {ZR, "ZR"}, {PLUS, "+"}, {MINUS, "-"}};
        for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
            UILabel *b = [UILabel new];
            b.tag = k[i].bit;
            b.text = @(k[i].label);
            b.textAlignment = NSTextAlignmentCenter;
            b.textColor = [UIColor colorWithWhite:1 alpha:0.85];
            b.font = [UIFont boldSystemFontOfSize:20];
            b.backgroundColor = [UIColor colorWithWhite:0.25 alpha:0.45];
            b.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.6].CGColor;
            b.layer.borderWidth = 1.5;
            b.layer.masksToBounds = YES;
            [self addSubview:b];
            [_buttons addObject:b];
        }
        _stickBase = [UIView new];
        _stickBase.backgroundColor = [UIColor colorWithWhite:0.25 alpha:0.35];
        _stickBase.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.6].CGColor;
        _stickBase.layer.borderWidth = 1.5;
        _stickKnob = [UIView new];
        _stickKnob.backgroundColor = [UIColor colorWithWhite:1 alpha:0.55];
        [self addSubview:_stickBase];
        [self addSubview:_stickKnob];
    }
    return self;
}

// Where each control is. Sizes are in points, for a thumb, the same on every device (the first form took a tenth
// of the screen's short side as its unit, so an iPad's buttons were twice an iPhone's: 123 points across against
// 59): a face button 64 points across, the stick's base 136, times the size setting. Only a screen too small for
// that (a small phone) shrinks them. Both clusters sit in the bottom corners of the safe area, where the thumbs of
// two hands holding the device are; the shoulders above them, minus and plus beside them at the bottom.
- (void)layoutSubviews {
    [super layoutSubviews];
    UIEdgeInsets in = self.safeAreaInsets;
    CGRect s = UIEdgeInsetsInsetRect(self.bounds, in);
    CGFloat u = nxrs_ios_pad_unit(MIN(s.size.width, s.size.height), MAX(s.size.width, s.size.height), atomic_load(&g_size_pct));
    CGFloat right = CGRectGetMaxX(s), left = CGRectGetMinX(s), bottom = CGRectGetMaxY(s);
    CGFloat m = 0.6 * u, sr = 1.6 * u;                                // the margin to the safe area; the stick's radius
    CGPoint face = CGPointMake(right - m - 2.25 * u, bottom - m - 2.25 * u);   // the centre of the A B X Y diamond
    CGPoint stick = CGPointMake(left + m + sr, face.y);               // level with the diamond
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
            case MINUS: c = CGPointMake(left + m + 2 * sr + 1.1 * u, bottom - m - 0.5 * u); r = 0.5 * u; break;
            default: c = CGPointMake(right - m - 4.5 * u - 1.1 * u, bottom - m - 0.5 * u); r = 0.5 * u; break;
        }
        b.frame = CGRectMake(c.x - r, c.y - r, 2 * r, 2 * r);
        b.layer.cornerRadius = r;
        b.font = [UIFont boldSystemFontOfSize:MAX(11, 0.48 * u)];
    }
    self.alpha = atomic_load(&g_opacity_pct) / 100.0;
    _stickBase.frame = CGRectMake(stick.x - sr, stick.y - sr, 2 * sr, 2 * sr);
    _stickBase.layer.cornerRadius = sr;
    if (![[_held objectEnumerator].allObjects containsObject:@(-1)]) [self knobTo:_stickBase.center];
}

- (void)knobTo:(CGPoint)p {
    CGFloat r = _stickBase.bounds.size.width * 0.22;
    _stickKnob.frame = CGRectMake(p.x - r, p.y - r, 2 * r, 2 * r);
    _stickKnob.layer.cornerRadius = r;
}

// The control under a point: a button's bit, -1 for the stick, -2 for none.
- (int)controlAt:(CGPoint)p {
    for (UILabel *b in _buttons) {
        CGFloat dx = p.x - b.center.x, dy = p.y - b.center.y, r = b.bounds.size.width / 2 * 1.25;
        if (dx * dx + dy * dy <= r * r) return (int)b.tag;
    }
    CGFloat dx = p.x - _stickBase.center.x, dy = p.y - _stickBase.center.y, r = _stickBase.bounds.size.width / 2 * 1.15;
    return dx * dx + dy * dy <= r * r ? -1 : -2;
}

// Only touches on a control are the pad's; the rest go to the view underneath (the game's touch screen).
- (BOOL)pointInside:(CGPoint)p withEvent:(UIEvent *)e {
    (void)e;
    return !self.hidden && [self controlAt:p] != -2;
}

- (void)publish {
    uint64_t bits = 0;
    for (NSNumber *n in [_held objectEnumerator]) if (n.intValue >= 0) bits |= 1ull << n.intValue;
    atomic_store(&g_touch_buttons, bits);
    for (UILabel *b in _buttons)
        b.backgroundColor = [UIColor colorWithWhite:(bits >> b.tag & 1) ? 0.9 : 0.25 alpha:0.45];
}

- (void)stick:(UITouch *)t {
    CGPoint c = _stickBase.center, p = [t locationInView:self];
    CGFloat r = _stickBase.bounds.size.width / 2, dx = (p.x - c.x) / r, dy = (p.y - c.y) / r;
    CGFloat len = sqrt(dx * dx + dy * dy);
    if (len > 1) { dx /= len; dy /= len; }
    [self knobTo:CGPointMake(c.x + dx * r, c.y + dy * r)];
    atomic_store(&g_touch_axes[0], (int32_t)(dx * 32767));
    atomic_store(&g_touch_axes[1], (int32_t)(-dy * 32767));   // up is positive
}

- (void)touchesBegan:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e {
    (void)e;
    for (UITouch *t in ts) {
        int c = [self controlAt:[t locationInView:self]];
        if (c == -2) continue;
        [_held setObject:@(c) forKey:t];
        if (c == -1) [self stick:t];
    }
    [self publish];
}
- (void)touchesMoved:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e {
    (void)e;
    for (UITouch *t in ts) if ([[_held objectForKey:t] intValue] == -1 && [_held objectForKey:t]) [self stick:t];
}
- (void)end:(NSSet<UITouch *> *)ts {
    for (UITouch *t in ts) {
        NSNumber *c = [_held objectForKey:t];
        if (c && c.intValue == -1) {
            atomic_store(&g_touch_axes[0], 0);
            atomic_store(&g_touch_axes[1], 0);
            [self knobTo:_stickBase.center];
        }
        [_held removeObjectForKey:t];
    }
    [self publish];
}
- (void)touchesEnded:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e { (void)e; [self end:ts]; }
- (void)touchesCancelled:(NSSet<UITouch *> *)ts withEvent:(UIEvent *)e { (void)e; [self end:ts]; }
@end

static NxrsPadView *g_view;

// One extended gamepad's state into the shared one (the last controller to change wins: one player).
static void read_pad(GCExtendedGamepad *g) {
    uint64_t b = 0;
#define BIT(el, bit) if ((el).pressed) b |= 1ull << (bit)
    // by position, as a Switch pad: the right face button is A, the bottom one B
    BIT(g.buttonB, A); BIT(g.buttonA, B); BIT(g.buttonY, X); BIT(g.buttonX, Y);
    BIT(g.leftShoulder, L); BIT(g.rightShoulder, R); BIT(g.leftTrigger, ZL); BIT(g.rightTrigger, ZR);
    BIT(g.buttonMenu, PLUS);
    if (g.buttonOptions) BIT(g.buttonOptions, MINUS);
    BIT(g.dpad.left, DL); BIT(g.dpad.up, DU); BIT(g.dpad.right, DR); BIT(g.dpad.down, DD);
#undef BIT
    atomic_store(&g_pad_buttons, b);
    atomic_store(&g_pad_axes[0], (int32_t)(g.leftThumbstick.xAxis.value * 32767));
    atomic_store(&g_pad_axes[1], (int32_t)(g.leftThumbstick.yAxis.value * 32767));
    atomic_store(&g_pad_axes[2], (int32_t)(g.rightThumbstick.xAxis.value * 32767));
    atomic_store(&g_pad_axes[3], (int32_t)(g.rightThumbstick.yAxis.value * 32767));
}

static void pads_changed(void) {
    int n = 0;
    for (GCController *c in GCController.controllers) {
        if (!c.extendedGamepad) continue;
        n++;
        c.extendedGamepad.valueChangedHandler = ^(GCExtendedGamepad *g, GCControllerElement *el) { (void)el; read_pad(g); };
    }
    if (n == 0) {
        atomic_store(&g_pad_buttons, 0);
        for (int i = 0; i < 4; i++) atomic_store(&g_pad_axes[i], 0);
    }
    atomic_store(&g_pads, n);
    // the on-screen pad gives way to a controller; NXRS_IOS_PAD=1 (Documents/env.txt) keeps it on screen whatever is
    // connected, =0 never shows it (the simulator counts a controller of the Mac's as connected)
    const char *e = getenv("NXRS_IOS_PAD");
    g_view.hidden = e && *e == '0' ? YES : e && *e == '1' ? NO : n > 0;
    fprintf(stderr, "[front] controls: %d controller(s) connected; the on-screen pad is %s\n", n, g_view.hidden ? "hidden" : "shown");
}

// The pad's size and opacity in percent (held to 50..200 and 10..100), laid out again at once. Any thread.
void nxrs_ios_pad_set_look(int size_pct, int opacity_pct) {
    atomic_store(&g_size_pct, clamp_pct(size_pct, 50, 200));
    atomic_store(&g_opacity_pct, clamp_pct(opacity_pct, 10, 100));
    dispatch_async(dispatch_get_main_queue(), ^{ [g_view setNeedsLayout]; });
}

// Puts the pad over a winit UIView (above the Metal view) and starts watching for controllers. Once; main thread.
void nxrs_ios_pad_install(void *ui_view) {
    if (ui_view == NULL || g_view != nil) return;
    const char *sz = getenv("NXRS_IOS_PAD_SIZE"), *op = getenv("NXRS_IOS_PAD_OPACITY");
    if (sz && *sz) atomic_store(&g_size_pct, clamp_pct(atoi(sz), 50, 200));
    if (op && *op) atomic_store(&g_opacity_pct, clamp_pct(atoi(op), 10, 100));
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
