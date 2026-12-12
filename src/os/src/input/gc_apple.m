// gc_apple.m — physical controllers on macOS and iOS through the GameController framework (docs/47 P5), behind C
// functions for `input/gc_apple.rs`. Four slots; a controller keeps its slot while it is connected. Each slot holds
// the last values its extended gamepad reported (the framework calls the handler on a queue of this file's), read
// by the input thread; rumble goes out through CoreHaptics where the controller has it.
//
// Elements are reported as the framework names them, which is by position (buttonA is the bottom face button on
// every pad it knows): the Rust side turns them into the engine's positional pad.

#import <CoreHaptics/CoreHaptics.h>
#import <Foundation/Foundation.h>
#import <GameController/GameController.h>
#include <os/lock.h>
#include <string.h>

enum { SLOTS = 4 };

// What a slot reports. `buttons`: bit 0 buttonA (bottom), 1 buttonB (right), 2 buttonX (left), 3 buttonY (top),
// 4 left shoulder, 5 right shoulder, 6 menu, 7 options, 8 home, 9 left stick pressed, 10 right stick pressed,
// 11 D-pad up, 12 down, 13 left, 14 right. Triggers 0..1; sticks -1..1, up and right positive.
typedef struct {
    uint32_t buttons;
    float lt, rt, lx, ly, rx, ry;
} NxGcRaw;

typedef struct {
    void *controller;                  // the GCController, retained (CFBridgingRetain); NULL: free
    NxGcRaw raw;
    char name[64];
    void *engine[2];                   // CHHapticEngine for the low (left handle) and high (right handle) motor
    void *player[2];                   // its running continuous event
    float level[2];
    int no_haptics;                    // the controller has none, or an engine could not be made: said once
} Slot;

static Slot g_slot[SLOTS];
static os_unfair_lock g_lock = OS_UNFAIR_LOCK_INIT;
static dispatch_queue_t g_queue;       // the framework's handlers and all haptics work

static void snapshot(int i, GCExtendedGamepad *g) {
    NxGcRaw r = {0};
#define BIT(el, n) if ((el) != nil && (el).pressed) r.buttons |= 1u << (n)
    BIT(g.buttonA, 0); BIT(g.buttonB, 1); BIT(g.buttonX, 2); BIT(g.buttonY, 3);
    BIT(g.leftShoulder, 4); BIT(g.rightShoulder, 5);
    BIT(g.buttonMenu, 6); BIT(g.buttonOptions, 7); BIT(g.buttonHome, 8);
    BIT(g.leftThumbstickButton, 9); BIT(g.rightThumbstickButton, 10);
    BIT(g.dpad.up, 11); BIT(g.dpad.down, 12); BIT(g.dpad.left, 13); BIT(g.dpad.right, 14);
#undef BIT
    r.lt = g.leftTrigger.value;
    r.rt = g.rightTrigger.value;
    r.lx = g.leftThumbstick.xAxis.value;
    r.ly = g.leftThumbstick.yAxis.value;
    r.rx = g.rightThumbstick.xAxis.value;
    r.ry = g.rightThumbstick.yAxis.value;
    os_unfair_lock_lock(&g_lock);
    g_slot[i].raw = r;
    os_unfair_lock_unlock(&g_lock);
}

// Stops and releases a slot's haptics (on g_queue).
static void drop_haptics(void *engine[2], void *player[2]) {
    for (int m = 0; m < 2; m++) {
        if (player[m]) {
            id<CHHapticPatternPlayer> p = CFBridgingRelease(player[m]);
            [p stopAtTime:CHHapticTimeImmediate error:nil];
        }
        if (engine[m]) {
            CHHapticEngine *e = CFBridgingRelease(engine[m]);
            [e stopWithCompletionHandler:nil];
        }
    }
}

// The connected controllers against the slots: a new extended gamepad takes the lowest free slot, a slot whose
// controller is gone is freed. Any thread.
static void reconcile(void) {
    NSArray<GCController *> *now = [GCController controllers];
    os_unfair_lock_lock(&g_lock);
    for (int i = 0; i < SLOTS; i++) {
        GCController *c = (__bridge GCController *)g_slot[i].controller;
        if (c == nil || [now containsObject:c]) continue;
        void *e0 = g_slot[i].engine[0], *e1 = g_slot[i].engine[1];
        void *p0 = g_slot[i].player[0], *p1 = g_slot[i].player[1];
        CFBridgingRelease(g_slot[i].controller);
        memset(&g_slot[i], 0, sizeof g_slot[i]);
        dispatch_async(g_queue, ^{
            void *e[2] = {e0, e1}, *p[2] = {p0, p1};
            drop_haptics(e, p);
        });
    }
    for (GCController *c in now) {
        if (c.extendedGamepad == nil) continue;
        int have = -1, free_slot = -1;
        for (int i = SLOTS - 1; i >= 0; i--) {
            if (g_slot[i].controller == (__bridge void *)c) have = i;
            if (g_slot[i].controller == NULL) free_slot = i;
        }
        if (have >= 0 || free_slot < 0) continue;
        int i = free_slot;
        g_slot[i].controller = (void *)CFBridgingRetain(c);
        NSString *n = c.vendorName ?: c.productCategory ?: @"controller";
        strlcpy(g_slot[i].name, n.UTF8String ?: "controller", sizeof g_slot[i].name);
        c.handlerQueue = g_queue;
        c.extendedGamepad.valueChangedHandler = ^(GCExtendedGamepad *g, GCControllerElement *el) {
            (void)el;
            snapshot(i, g);
        };
        GCExtendedGamepad *g = c.extendedGamepad;
        dispatch_async(g_queue, ^{ snapshot(i, g); });
    }
    os_unfair_lock_unlock(&g_lock);
}

// Starts watching for controllers (once). Any thread.
void nxrs_gc_start(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        g_queue = dispatch_queue_create("nxrs.gc", DISPATCH_QUEUE_SERIAL);
        // the engine has its own rule for input while the window is not in front (NXRS_CONTROLLER_BACKGROUND)
        GCController.shouldMonitorBackgroundEvents = YES;
        NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
        for (NSNotificationName name in @[GCControllerDidConnectNotification, GCControllerDidDisconnectNotification])
            [nc addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *n) { (void)n; reconcile(); }];
        reconcile();
    });
}

// The controllers holding a slot now (the slots are checked against the framework's list first).
int nxrs_gc_count(void) {
    nxrs_gc_start();
    reconcile();
    int n = 0;
    os_unfair_lock_lock(&g_lock);
    for (int i = 0; i < SLOTS; i++) n += g_slot[i].controller != NULL;
    os_unfair_lock_unlock(&g_lock);
    return n;
}

// Slot `i`'s last reported values; 0 when no controller holds it.
int nxrs_gc_state(int i, NxGcRaw *out) {
    if (i < 0 || i >= SLOTS || out == NULL) return 0;
    nxrs_gc_start();
    os_unfair_lock_lock(&g_lock);
    int on = g_slot[i].controller != NULL;
    if (on) *out = g_slot[i].raw;
    os_unfair_lock_unlock(&g_lock);
    return on;
}

// Slot `i`'s name as the framework gives it (NUL-terminated into `out`); 0 when no controller holds it.
int nxrs_gc_name(int i, char *out, int cap) {
    if (i < 0 || i >= SLOTS || out == NULL || cap <= 0) return 0;
    os_unfair_lock_lock(&g_lock);
    int on = g_slot[i].controller != NULL;
    if (on) strlcpy(out, g_slot[i].name, (size_t)cap);
    os_unfair_lock_unlock(&g_lock);
    return on;
}

// One motor of a slot to `level` (0..1), on g_queue: the engine for that handle is made at the first use, a
// continuous event without end plays on it, and its intensity follows `level`; 0 stops the event.
static void set_motor(int i, int m, GCController *c, float level) {
    os_unfair_lock_lock(&g_lock);
    int mine = g_slot[i].controller == (__bridge void *)c && !g_slot[i].no_haptics;
    CHHapticEngine *eng = mine ? (__bridge CHHapticEngine *)g_slot[i].engine[m] : nil;
    id<CHHapticPatternPlayer> player = mine ? (__bridge id<CHHapticPatternPlayer>)g_slot[i].player[m] : nil;
    os_unfair_lock_unlock(&g_lock);
    if (!mine) return;
    NSError *err = nil;
    if (level <= 0) {
        if (player) {
            [player stopAtTime:CHHapticTimeImmediate error:nil];
            os_unfair_lock_lock(&g_lock);
            if (g_slot[i].player[m] == (__bridge void *)player) { CFBridgingRelease(g_slot[i].player[m]); g_slot[i].player[m] = NULL; }
            os_unfair_lock_unlock(&g_lock);
        }
        return;
    }
    if (eng == nil) {
        // a pad with one actuator, or none per handle, answers nil for a handle: the whole pad then
        eng = [c.haptics createEngineWithLocality:m == 0 ? GCHapticsLocalityLeftHandle : GCHapticsLocalityRightHandle]
            ?: [c.haptics createEngineWithLocality:GCHapticsLocalityDefault];
        if (eng == nil || ![eng startAndReturnError:&err]) {
            fprintf(stderr, "[os] controllers: %s: no rumble (%s)\n", g_slot[i].name,
                    err ? err.localizedDescription.UTF8String : "the controller has no haptics engine");
            os_unfair_lock_lock(&g_lock);
            if (g_slot[i].controller == (__bridge void *)c) g_slot[i].no_haptics = 1;
            os_unfair_lock_unlock(&g_lock);
            return;
        }
        // an engine the system stopped or reset has lost its players: they are made again at the next level
        void (^lost)(void) = ^{
            dispatch_async(g_queue, ^{
                os_unfair_lock_lock(&g_lock);
                if (g_slot[i].controller == (__bridge void *)c) {
                    if (g_slot[i].player[m]) { CFBridgingRelease(g_slot[i].player[m]); g_slot[i].player[m] = NULL; }
                    if (g_slot[i].engine[m]) { CFBridgingRelease(g_slot[i].engine[m]); g_slot[i].engine[m] = NULL; }
                }
                os_unfair_lock_unlock(&g_lock);
            });
        };
        eng.stoppedHandler = ^(CHHapticEngineStoppedReason reason) { (void)reason; lost(); };
        eng.resetHandler = lost;
        os_unfair_lock_lock(&g_lock);
        if (g_slot[i].controller == (__bridge void *)c) g_slot[i].engine[m] = (void *)CFBridgingRetain(eng);
        os_unfair_lock_unlock(&g_lock);
    }
    if (player == nil) {
        CHHapticEvent *ev = [[CHHapticEvent alloc]
            initWithEventType:CHHapticEventTypeHapticContinuous
                   parameters:@[[[CHHapticEventParameter alloc] initWithParameterID:CHHapticEventParameterIDHapticIntensity value:1.0]]
                 relativeTime:0
                     duration:GCHapticDurationInfinite];
        CHHapticPattern *pat = [[CHHapticPattern alloc] initWithEvents:@[ev] parameters:@[] error:&err];
        player = pat ? [eng createPlayerWithPattern:pat error:&err] : nil;
        if (player == nil || ![player startAtTime:CHHapticTimeImmediate error:&err]) {
            fprintf(stderr, "[os] controllers: %s: no rumble (%s)\n", g_slot[i].name,
                    err ? err.localizedDescription.UTF8String : "no player");
            os_unfair_lock_lock(&g_lock);
            if (g_slot[i].controller == (__bridge void *)c) g_slot[i].no_haptics = 1;
            os_unfair_lock_unlock(&g_lock);
            return;
        }
        os_unfair_lock_lock(&g_lock);
        if (g_slot[i].controller == (__bridge void *)c) g_slot[i].player[m] = (void *)CFBridgingRetain(player);
        os_unfair_lock_unlock(&g_lock);
    }
    CHHapticDynamicParameter *p = [[CHHapticDynamicParameter alloc]
        initWithParameterID:CHHapticDynamicParameterIDHapticIntensityControl value:level relativeTime:0];
    [player sendParameters:@[p] atTime:CHHapticTimeImmediate error:nil];
}

// Slot `i`'s motors (0..1 each; low: the left handle, high: the right). 0: taken; 1: no controller in the slot;
// 2: the controller has no haptics.
int nxrs_gc_rumble(int i, float low, float high) {
    if (i < 0 || i >= SLOTS) return 1;
    os_unfair_lock_lock(&g_lock);
    GCController *c = (__bridge GCController *)g_slot[i].controller;
    int none = c != nil && (g_slot[i].no_haptics || c.haptics == nil);
    int same = c != nil && g_slot[i].level[0] == low && g_slot[i].level[1] == high;
    if (c != nil) { g_slot[i].level[0] = low; g_slot[i].level[1] = high; }
    os_unfair_lock_unlock(&g_lock);
    if (c == nil) return 1;
    if (none) return 2;
    if (same) return 0;
    dispatch_async(g_queue, ^{
        set_motor(i, 0, c, low);
        set_motor(i, 1, c, high);
    });
    return 0;
}

// Slot `i`'s motion sensors, as the framework gives them in the controller's frame (x to its right, y toward its top,
// z out of its face; lying flat, gravity is 0, 0, -1): out[0..3] the acceleration in G with gravity in it, out[3..6]
// the rotation in rad / s. 0: no controller in the slot or it has no motion; 1: both; 2: acceleration alone. A
// controller whose sensors wait to be switched on (a DualSense, a DualShock 4, a Switch Pro pad) has them on from
// the first call.
int nxrs_gc_motion(int i, float out[6]) {
    if (i < 0 || i >= SLOTS || !out) return 0;
    os_unfair_lock_lock(&g_lock);
    GCController *c = (__bridge GCController *)g_slot[i].controller;
    os_unfair_lock_unlock(&g_lock);
    GCMotion *m = c.motion;
    if (m == nil) return 0;
    if (@available(macOS 11.0, iOS 14.0, tvOS 14.0, *)) {
        if (m.sensorsRequireManualActivation && !m.sensorsActive) m.sensorsActive = YES;
        GCAcceleration a = m.acceleration;
        if (m.hasGravityAndUserAcceleration) {
            GCAcceleration g = m.gravity, u = m.userAcceleration;
            a.x = g.x + u.x;
            a.y = g.y + u.y;
            a.z = g.z + u.z;
        }
        out[0] = (float)a.x;
        out[1] = (float)a.y;
        out[2] = (float)a.z;
        if (!m.hasRotationRate) {
            out[3] = out[4] = out[5] = 0;
            return 2;
        }
        GCRotationRate r = m.rotationRate;
        out[3] = (float)r.x;
        out[4] = (float)r.y;
        out[5] = (float)r.z;
        return 1;
    }
    return 0;
}
