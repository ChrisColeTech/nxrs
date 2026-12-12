// menu.m — the game window's "Frame Rate" menu in the macOS menu bar (nxnative front_mac.m's
// DmFpsMenuDelegate, docs/waves/FPS-MENU.md). A submenu appended to the app's main menu (winit's
// default one) on the main thread; its rows are rebuilt at every open from a callback into Rust
// (os fps.rs: the titles, the targets, the check), so the check follows a change made by any route
// (the menu, the control command `fps`, F4), and a click hands the row's target to a second
// callback (the same setter the control command calls). No key equivalents.
//
// AppKit only on the main thread: install must be called there; describe and click hop to it.

#import <Cocoa/Cocoa.h>

typedef struct {
    int32_t target;   // what a click sets: 0 Native, 30, 60, 120
    int32_t checked;  // 1: the rate in effect
    char title[24];   // UTF-8, NUL-terminated
} nxrs_fps_item;

typedef int32_t (*nxrs_fps_items_fn)(nxrs_fps_item *out, int32_t cap);
typedef void (*nxrs_fps_pick_fn)(int32_t target);

static nxrs_fps_items_fn g_items;
static nxrs_fps_pick_fn g_pick;

@interface NxrsFpsMenuDelegate : NSObject <NSMenuDelegate>
@end

@implementation NxrsFpsMenuDelegate
// Rebuilt at every open (AppKit asks before it shows the menu).
- (void)menuNeedsUpdate:(NSMenu *)menu {
    [menu removeAllItems];
    nxrs_fps_item rows[8];
    int32_t n = g_items ? g_items(rows, 8) : 0;
    for (int32_t i = 0; i < n && i < 8; i++) {
        rows[i].title[sizeof rows[i].title - 1] = 0;
        NSString *title = [NSString stringWithUTF8String:rows[i].title];
        if (title == nil) continue;
        NSMenuItem *it = [menu addItemWithTitle:title action:@selector(pick:) keyEquivalent:@""];
        it.target = self;
        it.tag = rows[i].target;
        it.state = rows[i].checked ? NSControlStateValueOn : NSControlStateValueOff;
    }
}

- (void)pick:(NSMenuItem *)it {
    if (g_pick) g_pick((int32_t)it.tag);
}
@end

static NxrsFpsMenuDelegate *g_delegate;  // NSMenu keeps its delegate unretained
static NSMenu *g_menu;

// Appends the Frame Rate menu to the app's main menu. Main thread only. Returns 1: appended to the
// main menu that was there (winit's); 2: there was no main menu, one was made (an app menu with
// Quit, then Frame Rate); 0: not on the main thread, nothing done; -1: already installed.
int32_t nxrs_fps_menu_install(nxrs_fps_items_fn items, nxrs_fps_pick_fn pick) {
    if (![NSThread isMainThread]) return 0;
    if (g_delegate != nil) return -1;
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        NSMenu *bar = app.mainMenu;
        BOOL made = NO;
        if (bar == nil) {
            // the first item of a main menu is the application menu: never Frame Rate itself
            bar = [[NSMenu alloc] initWithTitle:@""];
            NSMenuItem *appItem = [[NSMenuItem alloc] initWithTitle:@"" action:nil keyEquivalent:@""];
            NSMenu *appMenu = [[NSMenu alloc] initWithTitle:@""];
            [appMenu addItemWithTitle:@"Quit" action:@selector(terminate:) keyEquivalent:@""];
            appItem.submenu = appMenu;
            [bar addItem:appItem];
            made = YES;
        }
        g_items = items;
        g_pick = pick;
        g_delegate = [NxrsFpsMenuDelegate new];
        g_menu = [[NSMenu alloc] initWithTitle:@"Frame Rate"];
        g_menu.delegate = g_delegate;
        g_menu.autoenablesItems = NO;
        NSMenuItem *top = [[NSMenuItem alloc] initWithTitle:@"Frame Rate" action:nil keyEquivalent:@""];
        top.submenu = g_menu;
        [bar addItem:top];
        if (made) app.mainMenu = bar;
        return made ? 2 : 1;
    }
}

static void on_main(void (^block)(void)) {
    if ([NSThread isMainThread]) {
        block();
    } else {
        dispatch_sync(dispatch_get_main_queue(), block);
    }
}

// The menu bar as AppKit holds it now, for the control command `menu`: one line with the main
// menu's titles, then the Frame Rate rows as an open would show them (rebuilt through the delegate):
// "<target> <0|1 checked> <title>". Written NUL-terminated into out; returns the length.
int32_t nxrs_fps_menu_describe(char *out, int32_t cap) {
    if (out == NULL || cap <= 0) return 0;
    __block NSMutableString *s = [NSMutableString string];
    on_main(^{
        @autoreleasepool {
            NSMenu *bar = [NSApplication sharedApplication].mainMenu;
            [s appendString:@"bar:"];
            NSInteger k = 0;
            for (NSMenuItem *it in bar.itemArray) {
                // the first item is the application menu, shown under the app's name whatever its title
                NSString *t = it.submenu.title.length ? it.submenu.title : it.title;
                [s appendFormat:@" [%@]", k++ == 0 ? @"(app menu)" : t];
            }
            [s appendString:@"\n"];
            if (g_menu == nil) {
                [s appendString:@"frame rate menu: not installed\n"];
                return;
            }
            [g_delegate menuNeedsUpdate:g_menu];
            for (NSMenuItem *it in g_menu.itemArray) {
                [s appendFormat:@"%ld %d %@\n", (long)it.tag, it.state == NSControlStateValueOn ? 1 : 0,
                                it.title];
            }
        }
    });
    const char *u = s.UTF8String;
    size_t n = u ? strlen(u) : 0;
    if (n > (size_t)cap - 1) n = (size_t)cap - 1;
    if (u) memcpy(out, u, n);
    out[n] = 0;
    return (int32_t)n;
}

// Opens the Frame Rate menu for `seconds` and closes it again, for the control command `menu hold`:
// the menu is popped up on the main thread (AppKit asks the delegate for the rows and runs its menu
// tracking loop there, as it does for a menu opened from the menu bar), and a timer on the main
// queue cancels the tracking. Returns at once; 1 when the menu exists. What it shows: whether the
// game goes on presenting while the main thread sits in a menu.
int32_t nxrs_fps_menu_hold(double seconds) {
    if (g_menu == nil) return 0;
    if (seconds < 0.1) seconds = 0.1;
    if (seconds > 30.0) seconds = 30.0;
    // A run-loop block, not a main-queue block: the main queue is serial, so a menu popped up from one of its
    // blocks would keep every later block (the timer's cancel, describe, click) waiting until the menu closed,
    // which nothing would then do (seen 2026-12-11: the menu stayed open for the rest of the run).
    CFRunLoopPerformBlock(CFRunLoopGetMain(), kCFRunLoopCommonModes, ^{
        @autoreleasepool {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC)),
                           dispatch_get_main_queue(), ^{
                               [g_menu cancelTrackingWithoutAnimation];
                           });
            NSPoint at = NSMakePoint(40, [NSScreen mainScreen].frame.size.height - 40);
            [g_menu popUpMenuPositioningItem:nil atLocation:at inView:nil];
        }
    });
    CFRunLoopWakeUp(CFRunLoopGetMain());
    return 1;
}

// Chooses the Frame Rate row whose target is `target` the way a click does (AppKit sends the row's
// action to its target), for the control command `menu click`. Returns 1 when the row exists.
int32_t nxrs_fps_menu_click(int32_t target) {
    __block int32_t done = 0;
    on_main(^{
        @autoreleasepool {
            if (g_menu == nil) return;
            [g_delegate menuNeedsUpdate:g_menu];
            NSInteger i = [g_menu indexOfItemWithTag:target];
            if (i < 0) return;
            [g_menu performActionForItemAtIndex:i];
            done = 1;
        }
    });
    return done;
}
