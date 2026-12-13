// The desktop's dialogs on iOS (docs/47 P5; `desk_ios.rs`): one UIKit alert at a time over the game's view, shown and
// answered on the main thread, asked for and polled from the game's threads. An alert has a title, a text, an OK
// button, and by `kind` a Cancel button (bit 0) and a text field (bit 1). Opening one closes the one before it.

#import <UIKit/UIKit.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>

enum { NX_OPEN = -1, NX_CANCEL = 0, NX_OK = 1, NX_NOT_SHOWN = -2 };

static UIAlertController *g_alert; // the alert on screen (main thread only)
static _Atomic unsigned g_gen;     // the ticket of the alert asked for last
static _Atomic int g_answer = NX_CANCEL;
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static char g_text[2048]; // the text field's content at OK (under g_lock)

// The view controller an alert is presented from: the key window's, or the first window's, at the top of what it
// presents already.
static UIViewController *nx_top(void) {
    UIWindow *w = nil;
    for (UIScene *s in UIApplication.sharedApplication.connectedScenes) {
        if (![s isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *x in ((UIWindowScene *)s).windows) {
            if (x.isKeyWindow || !w) w = x;
        }
    }
    UIViewController *c = w.rootViewController;
    while (c.presentedViewController && !c.presentedViewController.isBeingDismissed) c = c.presentedViewController;
    return c;
}

static void nx_answer(unsigned gen, int answer, NSString *text) {
    if (atomic_load(&g_gen) != gen) return;
    if (text) {
        pthread_mutex_lock(&g_lock);
        strlcpy(g_text, text.UTF8String ?: "", sizeof g_text);
        pthread_mutex_unlock(&g_lock);
    }
    g_alert = nil;
    atomic_store(&g_answer, answer);
}

// Asks for an alert. Returns its ticket; 0 when called on the main thread (which could never see the answer: it
// is the thread that shows the alert).
unsigned nx_ios_alert_open(const char *title, const char *text, int kind, const char *deflt) {
    if (pthread_main_np()) return 0;
    NSString *t = [NSString stringWithUTF8String:title ?: ""] ?: @"";
    NSString *m = [NSString stringWithUTF8String:text ?: ""] ?: @"";
    NSString *d = [NSString stringWithUTF8String:deflt ?: ""] ?: @"";
    unsigned gen = atomic_fetch_add(&g_gen, 1) + 1;
    atomic_store(&g_answer, NX_OPEN);
    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&g_gen) != gen) return;
        void (^show)(void) = ^{
            UIViewController *c = nx_top();
            if (!c) {
                nx_answer(gen, NX_NOT_SHOWN, nil);
                return;
            }
            UIAlertController *a = [UIAlertController alertControllerWithTitle:t
                                                                       message:m
                                                                preferredStyle:UIAlertControllerStyleAlert];
            if (kind & 2) {
                [a addTextFieldWithConfigurationHandler:^(UITextField *f) {
                    f.text = d;
                    f.clearButtonMode = UITextFieldViewModeWhileEditing;
                }];
            }
            __weak UIAlertController *wa = a;
            if (kind & 1) {
                [a addAction:[UIAlertAction actionWithTitle:@"Cancel"
                                                      style:UIAlertActionStyleCancel
                                                    handler:^(UIAlertAction *x) {
                                                        nx_answer(gen, NX_CANCEL, nil);
                                                    }]];
            }
            [a addAction:[UIAlertAction actionWithTitle:@"OK"
                                                  style:UIAlertActionStyleDefault
                                                handler:^(UIAlertAction *x) {
                                                    NSString *typed = (kind & 2) ? (wa.textFields.firstObject.text ?: @"") : nil;
                                                    nx_answer(gen, NX_OK, typed);
                                                }]];
            g_alert = a;
            [c presentViewController:a animated:YES completion:nil];
        };
        if (g_alert) {
            UIAlertController *old = g_alert;
            g_alert = nil;
            [old dismissViewControllerAnimated:NO completion:show];
        } else {
            show();
        }
    });
    return gen;
}

// The answer to the alert of `gen`: NX_OPEN while it is up, then NX_OK or NX_CANCEL; NX_NOT_SHOWN when there was
// no window to show it over; NX_CANCEL for a ticket another alert has replaced.
int nx_ios_alert_answer(unsigned gen) {
    if (atomic_load(&g_gen) != gen) return NX_CANCEL;
    return atomic_load(&g_answer);
}

// The text field's content at the last OK, as UTF-8; returns its length (at most n - 1).
size_t nx_ios_alert_text(char *buf, size_t n) {
    if (!buf || n == 0) return 0;
    pthread_mutex_lock(&g_lock);
    size_t len = strlcpy(buf, g_text, n);
    pthread_mutex_unlock(&g_lock);
    return len < n ? len : n - 1;
}

// Answers the alert on screen as a tap on OK (1) or Cancel (0) would (the control command `alert`: a scripted route
// on a device has no finger). Returns 1 when an alert was asked for and is not answered yet.
int nx_ios_alert_tap(int ok) {
    unsigned gen = atomic_load(&g_gen);
    if (gen == 0 || atomic_load(&g_answer) != NX_OPEN) return 0;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&g_gen) != gen || !g_alert) return;
        UIAlertController *a = g_alert;
        NSString *typed = (ok && a.textFields.count) ? (a.textFields.firstObject.text ?: @"") : nil;
        [a dismissViewControllerAnimated:YES completion:nil];
        nx_answer(gen, ok ? NX_OK : NX_CANCEL, typed);
    });
    return 1;
}

// The app's window as UIKit draws it, alerts included, into a PNG (the control command `uishot`: the game's own
// screenshots hold its picture alone). The game's Metal layer may come out black. Returns 1 when written.
int nx_ios_ui_shot(const char *path) {
    if (pthread_main_np() || !path) return 0;
    NSString *p = [NSString stringWithUTF8String:path];
    __block int ok = 0;
    dispatch_sync(dispatch_get_main_queue(), ^{
        UIWindow *w = nil;
        for (UIScene *s in UIApplication.sharedApplication.connectedScenes) {
            if (![s isKindOfClass:UIWindowScene.class]) continue;
            for (UIWindow *x in ((UIWindowScene *)s).windows) {
                if (x.isKeyWindow || !w) w = x;
            }
        }
        if (!w) return;
        UIGraphicsImageRenderer *r = [[UIGraphicsImageRenderer alloc] initWithBounds:w.bounds];
        UIImage *img = [r imageWithActions:^(UIGraphicsImageRendererContext *ctx) {
            for (UIScene *s in UIApplication.sharedApplication.connectedScenes) {
                if (![s isKindOfClass:UIWindowScene.class]) continue;
                for (UIWindow *x in ((UIWindowScene *)s).windows) {
                    [x drawViewHierarchyInRect:w.bounds afterScreenUpdates:NO];
                }
            }
        }];
        ok = [UIImagePNGRepresentation(img) writeToFile:p atomically:YES] ? 1 : 0;
    });
    return ok;
}

// Takes the alert of `gen` off the screen (it was answered elsewhere: the controllers answered the prompt).
void nx_ios_alert_close(unsigned gen) {
    if (atomic_load(&g_gen) != gen) return;
    atomic_store(&g_answer, NX_CANCEL);
    dispatch_async(dispatch_get_main_queue(), ^{
        if (atomic_load(&g_gen) != gen || !g_alert) return;
        UIAlertController *old = g_alert;
        g_alert = nil;
        [old dismissViewControllerAnimated:YES completion:nil];
    });
}
