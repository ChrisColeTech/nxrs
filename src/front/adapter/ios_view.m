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
