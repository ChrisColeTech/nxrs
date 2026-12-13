// ios_app.m — what an iOS app owes the system besides its window (docs/47 P5): the audio session, the moves to
// the background and back, and the device's thermal state. Each ends in a C callback of the window module
// (front/src/window_macos.rs); nothing here touches the game.
//
// The audio session (nxnative dm/ios front_ios.m:503-529): category Playback (the game's sound plays with the
// ring switch on silent, and stops other apps' music as a game does), a 5 ms I/O buffer asked for (the engine
// renders 5 ms blocks; the system answers with what the route allows), activated before the engine opens its
// output. An interruption (a call, an alarm, Siri) deactivates the session: when it ends the session is
// activated again, and the callback says so, for the log.
//
// The background: UIKit says "did enter background" and gives the app a few seconds before it is suspended; a
// process that submits GPU work in the background is killed (front_ios.m:535), so the callback has the game held
// at its next present before that. "Will enter foreground" is the way back. (winit's own `suspended` / `resumed`
// are "will resign active" / "did become active": the app switcher, the control centre and a system alert too.)
//
// The thermal state: NSProcessInfo's, at start and at every change, as 0 nominal, 1 fair, 2 serious, 3 critical.

#import <AVFoundation/AVFoundation.h>
#import <UIKit/UIKit.h>

static void (*g_on_background)(int);
static void (*g_on_thermal)(int);
static void (*g_on_audio)(int);

static int thermal_now(void) {
    switch (NSProcessInfo.processInfo.thermalState) {
        case NSProcessInfoThermalStateFair: return 1;
        case NSProcessInfoThermalStateSerious: return 2;
        case NSProcessInfoThermalStateCritical: return 3;
        default: return 0;
    }
}

// The session for a game's sound. Returns 1 when it is active; 0 with the reason on stderr.
static int audio_session(void) {
    AVAudioSession *s = AVAudioSession.sharedInstance;
    NSError *e = nil;
    if (![s setCategory:AVAudioSessionCategoryPlayback error:&e]) {
        fprintf(stderr, "[front] [RED] audio session: category Playback refused: %s\n", e.localizedDescription.UTF8String);
        return 0;
    }
    [s setPreferredIOBufferDuration:0.005 error:nil];   // a wish; the route decides
    if (![s setActive:YES error:&e]) {
        fprintf(stderr, "[front] [RED] audio session: not activated: %s\n", e.localizedDescription.UTF8String);
        return 0;
    }
    fprintf(stderr, "[front] audio session: Playback, %.0f Hz, I/O buffer %.1f ms (5 ms asked), output latency %.1f ms\n",
            s.sampleRate, s.IOBufferDuration * 1000, s.outputLatency * 1000);
    return 1;
}

// Sets the audio session up and starts watching the app's state. Once, on the main thread, before the game's
// sound starts. `background(1)` at "did enter background", `background(0)` at "will enter foreground";
// `thermal(state)` now and at every change; `audio(0)` when an interruption begins, `audio(1)` when the session is
// active again after one. Returns 1 when the audio session is active.
int nxrs_ios_app_install(void (*background)(int), void (*thermal)(int), void (*audio)(int)) {
    static int done;
    if (done) return 1;
    done = 1;
    g_on_background = background;
    g_on_thermal = thermal;
    g_on_audio = audio;
    int ok = audio_session();
    NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
    NSOperationQueue *mq = NSOperationQueue.mainQueue;
    [nc addObserverForName:UIApplicationDidEnterBackgroundNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
        (void)n;
        if (g_on_background) g_on_background(1);
    }];
    [nc addObserverForName:UIApplicationWillEnterForegroundNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
        (void)n;
        if (g_on_background) g_on_background(0);
    }];
    [nc addObserverForName:NSProcessInfoThermalStateDidChangeNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
        (void)n;
        if (g_on_thermal) g_on_thermal(thermal_now());
    }];
    [nc addObserverForName:AVAudioSessionInterruptionNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
        NSUInteger type = [n.userInfo[AVAudioSessionInterruptionTypeKey] unsignedIntegerValue];
        if (type == AVAudioSessionInterruptionTypeBegan) {
            if (g_on_audio) g_on_audio(0);
            return;
        }
        NSError *e = nil;
        BOOL on = [AVAudioSession.sharedInstance setActive:YES error:&e];
        if (!on) fprintf(stderr, "[front] [RED] audio session: not active again after the interruption: %s\n", e.localizedDescription.UTF8String);
        if (g_on_audio && on) g_on_audio(1);
    }];
    // the system's media server was restarted: the session is set up again, and the engine opens its output again
    [nc addObserverForName:AVAudioSessionMediaServicesWereResetNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
        (void)n;
        if (audio_session() && g_on_audio) g_on_audio(1);
    }];
    if (g_on_thermal) g_on_thermal(thermal_now());
    return ok;
}

// ---- the hosted start (docs/48 §3.3): what winit's event loop gave, without it.

static void (*g_on_active)(int);

// `active(1)` at "did become active", `active(0)` at "will resign active" (winit's `resumed` / `suspended`).
// Once, on the main thread. Returns 1 when the app is active now.
int nxrs_ios_app_active_install(void (*active)(int)) {
    static int done;
    if (!done) {
        done = 1;
        g_on_active = active;
        NSNotificationCenter *nc = NSNotificationCenter.defaultCenter;
        NSOperationQueue *mq = NSOperationQueue.mainQueue;
        [nc addObserverForName:UIApplicationDidBecomeActiveNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
            (void)n;
            if (g_on_active) g_on_active(1);
        }];
        [nc addObserverForName:UIApplicationWillResignActiveNotification object:nil queue:mq usingBlock:^(NSNotification *n) {
            (void)n;
            if (g_on_active) g_on_active(0);
        }];
    }
    return UIApplication.sharedApplication.applicationState == UIApplicationStateActive;
}

// `f(context)` on the main queue (the engine's threads hand the main thread its work this way when no event
// loop of the engine's own runs). Any thread.
void nxrs_ios_main_async(void (*f)(void *), void *context) {
    dispatch_async(dispatch_get_main_queue(), ^{ f(context); });
}

// The main thread's run loop, for good: after the host was told the game ended from the main thread itself, the
// host's own application goes on until the host ends the process.
void nxrs_ios_run_forever(void) {
    for (;;) CFRunLoopRun();
}
