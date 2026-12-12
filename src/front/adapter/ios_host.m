// ios_host.m — the reference host of an iOS game folder (docs/48 §6.1 N2, docs/LAUNCHER_CONTRACT.md "iOS game
// folders"): a minimal UIKit app that owns its own application, brings one game folder's code into its storage
// and calls the entry of nxrs_mobile.h. It is the proof of the contract that does not depend on the mobile
// launcher, and nothing of the engine is linked into it: `nxrs-build ios-host` compiles this one file.
//
// Which folder: the launch argument `-folder <path>`, else the first line of `Documents/host.txt`; a path that
// is not absolute is taken from `Documents`. The file's other lines, and `-env "A=1;B=2"`, are `KEY=VALUE`
// switches handed to the engine. `-code documents` reads the code into `Documents/Games/` instead of the
// temporary folder. What the host does is written to `Documents/host.log`, one step a line; the run's own files
// are where a launcher puts them: `Documents/games/<program id>/` and `Library/Caches/nxrs/<program id>/`.

#import <CommonCrypto/CommonDigest.h>
#import <UIKit/UIKit.h>
#include <dlfcn.h>
#include "nxrs_mobile.h"

#define FOLDER_FORMAT 1

static NSString *g_log;

static void say(NSString *format, ...) NS_FORMAT_FUNCTION(1, 2);
static void say(NSString *format, ...) {
    va_list ap;
    va_start(ap, format);
    NSString *line = [[[NSString alloc] initWithFormat:format arguments:ap] stringByAppendingString:@"\n"];
    va_end(ap);
    NSLog(@"host: %@", line);
    NSFileHandle *h = [NSFileHandle fileHandleForWritingAtPath:g_log];
    if (!h) {
        [line writeToFile:g_log atomically:NO encoding:NSUTF8StringEncoding error:nil];
        return;
    }
    [h seekToEndOfFile];
    [h writeData:[line dataUsingEncoding:NSUTF8StringEncoding]];
    [h closeFile];
}

static NSString *documents(void) {
    return NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES).firstObject;
}

/// One code file copied in 4 MiB blocks, hashing; nil when it is the file game.json names, else why not.
static NSString *bring(NSString *from, NSString *to, long long bytes, NSString *sha256) {
    NSFileHandle *in = [NSFileHandle fileHandleForReadingAtPath:from];
    if (!in) return @"it cannot be opened";
    [NSFileManager.defaultManager createDirectoryAtPath:to.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:nil];
    [NSFileManager.defaultManager createFileAtPath:to contents:nil attributes:nil];
    NSFileHandle *out = [NSFileHandle fileHandleForWritingAtPath:to];
    if (!out) return @"its copy cannot be created";
    CC_SHA256_CTX ctx;
    CC_SHA256_Init(&ctx);
    long long done = 0;
    for (;;) {
        @autoreleasepool {
            NSData *chunk = [in readDataOfLength:4 << 20];
            if (chunk.length == 0) break;
            CC_SHA256_Update(&ctx, chunk.bytes, (CC_LONG)chunk.length);
            [out writeData:chunk];
            done += (long long)chunk.length;
        }
    }
    [out closeFile];
    unsigned char md[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(md, &ctx);
    NSMutableString *hex = [NSMutableString string];
    for (int i = 0; i < CC_SHA256_DIGEST_LENGTH; i++) [hex appendFormat:@"%02x", md[i]];
    if (done != bytes) return [NSString stringWithFormat:@"%lld bytes of %lld", done, bytes];
    if (![hex isEqualToString:sha256.lowercaseString]) return @"its bytes are not the build's (SHA-256)";
    return nil;
}

static void ended(void *context, int32_t code, const char *reason) {
    (void)context;
    say(@"ended: code %d, %s", code, reason ? reason : "");
    // after `ended` the engine cannot be started again or unloaded: the host ends the process
    exit(0);
}

@interface NxrsHostController : UIViewController
@property(nonatomic) BOOL started;
@end

@implementation NxrsHostController
- (UIInterfaceOrientationMask)supportedInterfaceOrientations { return UIInterfaceOrientationMaskLandscape; }
- (BOOL)prefersStatusBarHidden { return YES; }
- (BOOL)prefersHomeIndicatorAutoHidden { return YES; }
- (UIRectEdge)preferredScreenEdgesDeferringSystemGestures { return UIRectEdgeAll; }

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.blackColor;
}

- (void)viewDidAppear:(BOOL)animated {
    [super viewDidAppear:animated];
    // the engine reads the view's size when it starts: one turn later, so the first layout is in
    dispatch_async(dispatch_get_main_queue(), ^{ [self begin]; });
}

- (void)refuse:(NSString *)why {
    say(@"refused: %@", why);
    UILabel *l = [[UILabel alloc] initWithFrame:CGRectInset(self.view.bounds, 24, 24)];
    l.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    l.numberOfLines = 0;
    l.textAlignment = NSTextAlignmentCenter;
    l.textColor = UIColor.whiteColor;
    l.text = [@"nxrs host\n\n" stringByAppendingString:why];
    l.accessibilityIdentifier = @"host-refused";
    [self.view addSubview:l];
}

- (void)begin {
    if (self.started) return;
    self.started = YES;
    NSUserDefaults *args = NSUserDefaults.standardUserDefaults;
    NSString *docs = documents();
    NSMutableArray<NSString *> *env = [NSMutableArray array];
    NSString *folder = [args stringForKey:@"folder"];
    NSString *text = [NSString stringWithContentsOfFile:[docs stringByAppendingPathComponent:@"host.txt"] encoding:NSUTF8StringEncoding error:nil];
    for (NSString *raw in [text componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet]) {
        NSString *line = [raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if (line.length == 0 || [line hasPrefix:@"#"]) continue;
        if (!folder) folder = line;
        else if ([line containsString:@"="]) [env addObject:line];
    }
    for (NSString *one in [[args stringForKey:@"env"] componentsSeparatedByString:@";"]) {
        if ([one containsString:@"="]) [env addObject:one];
    }
    if (!folder) return [self refuse:@"No game folder is named: write its path as the first line of host.txt in this app's Documents (Files app), or start with -folder <path>."];
    if (!folder.isAbsolutePath) folder = [docs stringByAppendingPathComponent:folder];
    say(@"folder %@", folder);

    NSData *json = [NSData dataWithContentsOfFile:[folder stringByAppendingPathComponent:@"game.json"]];
    NSDictionary *game = json ? [NSJSONSerialization JSONObjectWithData:json options:0 error:nil] : nil;
    if (![game isKindOfClass:NSDictionary.class]) return [self refuse:@"The folder's game.json cannot be read."];
    if ([game[@"format"] intValue] != FOLDER_FORMAT) return [self refuse:[NSString stringWithFormat:@"Folder format %@: this host reads format %d.", game[@"format"], FOLDER_FORMAT]];
    if ([game[@"interface"] intValue] != NXRS_MOBILE_INTERFACE) return [self refuse:[NSString stringWithFormat:@"Engine interface %@: this host speaks interface %d.", game[@"interface"], NXRS_MOBILE_INTERFACE]];
#if TARGET_OS_SIMULATOR
    NSString *platform = @"ios-sim";
#else
    NSString *platform = @"ios";
#endif
    if (![game[@"platform"] isEqual:platform]) return [self refuse:[NSString stringWithFormat:@"Built for %@; this is %@.", game[@"platform"], platform]];
    NSString *titleId = [game[@"titleId"] description], *name = [game[@"name"] description];
    say(@"game %@ (%@), %@, format %@, interface %@", game[@"title"], titleId, game[@"arch"], game[@"format"], game[@"interface"]);

    // the code into the app's own storage (a device runs code from nowhere else), checked as it is read
    BOOL keep = [[args stringForKey:@"code"] isEqual:@"documents"];
    NSString *dest = keep ? [[docs stringByAppendingPathComponent:@"Games"] stringByAppendingPathComponent:titleId]
                          : [[NSTemporaryDirectory() stringByAppendingPathComponent:@"code"] stringByAppendingPathComponent:titleId];
    [NSFileManager.defaultManager removeItemAtPath:dest error:nil];
    NSDate *t0 = NSDate.date;
    long long total = 0;
    for (NSDictionary *file in game[@"code"]) {
        NSString *rel = [file[@"path"] description];
        NSString *why = bring([folder stringByAppendingPathComponent:rel], [dest stringByAppendingPathComponent:rel], [file[@"bytes"] longLongValue], [file[@"sha256"] description]);
        if (why) return [self refuse:[NSString stringWithFormat:@"%@: %@.", rel, why]];
        total += [file[@"bytes"] longLongValue];
    }
    say(@"code: %lld bytes read into %@ in %.2f s, hashes match", total, dest, -t0.timeIntervalSinceNow);

    NSString *entry = [dest stringByAppendingPathComponent:[game[@"entry"] description]];
    void *lib = dlopen(entry.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL);
    if (!lib) return [self refuse:[NSString stringWithFormat:@"The loader refused the engine library: %s", dlerror()]];
    nxrs_mobile_interface_fn interface = (nxrs_mobile_interface_fn)dlsym(lib, "nxrs_mobile_interface");
    nxrs_mobile_start_fn start = (nxrs_mobile_start_fn)dlsym(lib, "nxrs_mobile_start");
    if (!interface || !start || !dlsym(lib, "nxrs_mobile_stop")) return [self refuse:@"The engine library has no nxrs_mobile entry."];
    if (interface() != NXRS_MOBILE_INTERFACE) return [self refuse:[NSString stringWithFormat:@"The engine library speaks interface %u.", interface()]];
    say(@"engine loaded, interface %u", interface());

    NSString *files = [[docs stringByAppendingPathComponent:@"games"] stringByAppendingPathComponent:titleId];
    NSString *cache = [[[NSSearchPathForDirectoriesInDomains(NSCachesDirectory, NSUserDomainMask, YES).firstObject
        stringByAppendingPathComponent:@"nxrs"] stringByAppendingPathComponent:titleId] copy];
    for (NSString *dir in @[files, cache]) [NSFileManager.defaultManager createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
    // the strings live as long as the process (the engine copies them; one start per process)
    const char **envp = calloc(env.count + 1, sizeof *envp);
    for (NSUInteger i = 0; i < env.count; i++) envp[i] = strdup(env[i].UTF8String);
    nxrs_mobile_host h = {0};
    h.size = sizeof h;
    h.interface = NXRS_MOBILE_INTERFACE;
    h.view = (__bridge void *)self.view;
    h.data_dir = strdup([folder stringByAppendingPathComponent:[game[@"data"][@"path"] description] ?: @"data"].fileSystemRepresentation);
    h.code_dir = strdup(entry.stringByDeletingLastPathComponent.fileSystemRepresentation);
    h.home_dir = strdup(docs.fileSystemRepresentation);
    h.settings_file = strdup([files stringByAppendingPathComponent:[name stringByAppendingString:@".ini"]].fileSystemRepresentation);
    h.log_file = strdup([files stringByAppendingPathComponent:@"run.log"].fileSystemRepresentation);
    h.cache_dir = strdup(cache.fileSystemRepresentation);
    h.files_dir = strdup(files.fileSystemRepresentation);
    h.env = envp;
    h.env_count = (uint32_t)env.count;
    h.ended = ended;
    h.context = NULL;
    int32_t code = start(&h);
    if (code != 0) return [self refuse:[NSString stringWithFormat:@"The engine refused to start (%d); its reason is in %s.", code, h.log_file]];
    say(@"started: %@ switches, the view %.0fx%.0f points; the log is %s", @(env.count), self.view.bounds.size.width, self.view.bounds.size.height, h.log_file);
}
@end

@interface NxrsHostDelegate : UIResponder <UIApplicationDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation NxrsHostDelegate
- (BOOL)application:(UIApplication *)application didFinishLaunchingWithOptions:(NSDictionary *)options {
    (void)application; (void)options;
    g_log = [documents() stringByAppendingPathComponent:@"host.log"];
    [NSFileManager.defaultManager removeItemAtPath:g_log error:nil];
    say(@"nxrs host: folder format %d, engine interface %d", FOLDER_FORMAT, NXRS_MOBILE_INTERFACE);
    self.window = [[UIWindow alloc] initWithFrame:UIScreen.mainScreen.bounds];
    self.window.rootViewController = [NxrsHostController new];
    [self.window makeKeyAndVisible];
    return YES;
}
@end

int main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass(NxrsHostDelegate.class));
    }
}
