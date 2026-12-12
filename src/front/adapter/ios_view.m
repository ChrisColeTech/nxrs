// ios_view.m — the CAMetalLayer behind the winit UIKit window on iOS (docs/47 P5). The front's window
// (window_macos.rs, shared with macOS) hands graphics the layer for VK_EXT_metal_surface. winit's own UIView is a
// plain view whose layer class cannot be changed after the fact, so this shim puts a view of its own inside it,
// one whose layer IS a CAMetalLayer (the form nxnative's front end uses, dm/ios/Sources/front_ios.m DmGameView),
// filling its parent and following its size. The same C names as the macOS shim (metal_layer.m), so the Rust side
// is one piece of code.
//
// Every function here is called on the main thread (winit's callbacks), where UIKit wants its views touched.

#import <UIKit/UIKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>

@interface NxrsMetalView : UIView
@end

@implementation NxrsMetalView
+ (Class)layerClass {
    return [CAMetalLayer class];
}
@end

// The drawable size in pixels: the view's points times the scale of the screen it is on.
static CGSize metal_size(UIView *view) {
    CGFloat scale = view.window.screen.nativeScale;
    if (scale <= 0) scale = view.contentScaleFactor > 0 ? view.contentScaleFactor : 1;
    CGSize s = view.bounds.size;
    return CGSizeMake(s.width * scale, s.height * scale);
}

static const NSInteger kMetalTag = 0x6E7872; // "nxr"

// Creates (or returns the existing) CAMetalLayer inside a winit UIView, sized to the view now.
void *nxrs_metal_layer_for_view(void *ui_view) {
    if (ui_view == NULL) return NULL;
    @autoreleasepool {
        UIView *parent = (__bridge UIView *)ui_view;
        NxrsMetalView *metal = (NxrsMetalView *)[parent viewWithTag:kMetalTag];
        if (![metal isKindOfClass:[NxrsMetalView class]]) {
            id<MTLDevice> device = MTLCreateSystemDefaultDevice();
            if (device == nil) return NULL;
            metal = [[NxrsMetalView alloc] initWithFrame:parent.bounds];
            metal.tag = kMetalTag;
            metal.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
            metal.userInteractionEnabled = NO; // touches go to winit's view underneath
            metal.opaque = YES;
            metal.backgroundColor = UIColor.blackColor;
            CAMetalLayer *layer = (CAMetalLayer *)metal.layer;
            layer.device = device;
            layer.opaque = YES;
            layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
            [parent insertSubview:metal atIndex:0];
        }
        CAMetalLayer *layer = (CAMetalLayer *)metal.layer;
        layer.contentsScale = parent.window.screen.nativeScale > 0 ? parent.window.screen.nativeScale : 1;
        layer.drawableSize = metal_size(parent);
        return (__bridge void *)layer;
    }
}

// Keeps the layer's drawable size (pixels) in step with the view after a resize or a rotation.
void nxrs_metal_layer_resize(void *ui_view, void *ca_layer) {
    if (ui_view == NULL || ca_layer == NULL) return;
    @autoreleasepool {
        UIView *parent = (__bridge UIView *)ui_view;
        CAMetalLayer *layer = (__bridge CAMetalLayer *)ca_layer;
        layer.contentsScale = parent.window.screen.nativeScale > 0 ? parent.window.screen.nativeScale : 1;
        layer.drawableSize = metal_size(parent);
    }
}

// The 3DS present (the macOS shim composites an RGBA canvas): no 3DS title is built for iOS (docs/47: Switch
// titles only), so nothing is drawn; the symbol exists because the window module is shared.
void nxrs_ds_present(void *ui_view, const uint8_t *rgba, uint32_t w, uint32_t h) {
    (void)ui_view; (void)rgba; (void)w; (void)h;
}

// ---- the hosted start (docs/48 §3.3): the engine in a view another program's application owns.
//
// winit's view gave the window module its touches and its size; here a view of the engine's own does, filling
// the host's view. The Metal view and the on-screen pad go inside it (the same functions as under winit, given
// this view): the pad takes the touches on its controls, the rest land here and are the game's touch screen.

static void (*g_host_touch)(int, double, double);
static void (*g_host_layout)(double, double);

@interface NxrsHostView : UIView
@end

@implementation NxrsHostView
- (CGFloat)pixelScale {
    CGFloat s = self.window.screen.nativeScale;
    return s > 0 ? s : (self.contentScaleFactor > 0 ? self.contentScaleFactor : 1);
}
- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat s = [self pixelScale];
    if (g_host_layout) g_host_layout(self.bounds.size.width * s, self.bounds.size.height * s);
}
- (void)report:(NSSet<UITouch *> *)touches down:(int)down {
    UITouch *t = touches.anyObject;
    if (t == nil || g_host_touch == NULL) return;
    CGPoint p = [t locationInView:self];
    CGFloat s = [self pixelScale];
    g_host_touch(down, p.x * s, p.y * s);
}
- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { (void)event; [self report:touches down:1]; }
- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { (void)event; [self report:touches down:1]; }
- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { (void)event; [self report:touches down:0]; }
- (void)touchesCancelled:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { (void)event; [self report:touches down:0]; }
@end

// Puts the engine's view inside the host's (filling it, following its size) and returns it. `size`: the view's
// width and height in pixels, then its screen's. Once; main thread. NULL without a host view.
void *nxrs_ios_host_view(void *host_view, void (*touch)(int, double, double), void (*layout)(double, double), double size[4]) {
    if (host_view == NULL) return NULL;
    @autoreleasepool {
        UIView *parent = (__bridge UIView *)host_view;
        g_host_touch = touch;
        g_host_layout = layout;
        NxrsHostView *v = [[NxrsHostView alloc] initWithFrame:parent.bounds];
        v.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
        v.backgroundColor = UIColor.blackColor;
        v.multipleTouchEnabled = NO;
        [parent addSubview:v];
        UIScreen *screen = parent.window.screen ?: UIScreen.mainScreen;
        CGFloat s = screen.nativeScale > 0 ? screen.nativeScale : 1;
        size[0] = v.bounds.size.width * s;
        size[1] = v.bounds.size.height * s;
        size[2] = screen.nativeBounds.size.width;
        size[3] = screen.nativeBounds.size.height;
        // nativeBounds is the panel's portrait size: the game's screen is as the view lies
        if ((size[0] > size[1]) != (size[2] > size[3])) { double t = size[2]; size[2] = size[3]; size[3] = t; }
        return (__bridge void *)v;
    }
}
