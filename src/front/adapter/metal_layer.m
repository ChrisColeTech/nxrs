// metal_layer.m — the CAMetalLayer behind the winit AppKit window on macOS. The front's window
// (window_macos.rs) hands graphics the layer for VK_EXT_metal_surface; winit's own NSView is a plain
// layer-backed view, so this shim sets a CAMetalLayer on it (created once, reused afterward) and keeps
// its drawable size in step with the view (docs/43 §4.4, §7.8).

#import <objc/runtime.h>
#import <Cocoa/Cocoa.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>

static CGSize metal_size(NSView *view) {
    if (view == nil) return CGSizeMake(0, 0);
    NSRect bounds = view.bounds;
    double scale = view.window.backingScaleFactor;
    if (scale <= 0.0) scale = 1.0;
    return CGSizeMake(bounds.size.width * scale, bounds.size.height * scale);
}

// Creates (or returns the existing) CAMetalLayer for a winit NSView, sized to the view now.
void *nxrs_metal_layer_for_view(void *ns_view) {
    if (ns_view == NULL) return NULL;
    @autoreleasepool {
        NSView *view = (__bridge NSView *)ns_view;
        view.wantsLayer = YES;
        CAMetalLayer *layer = (CAMetalLayer *)view.layer;
        if (![layer isKindOfClass:[CAMetalLayer class]]) {
            id<MTLDevice> device = MTLCreateSystemDefaultDevice();
            layer = [CAMetalLayer layer];
            layer.device = device;
            layer.opaque = YES;
            layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
            view.layer = layer;
        }
        layer.drawableSize = metal_size(view);
        return (__bridge void *)layer;
    }
}

// Keeps the layer's drawable size (pixels) in step with the view after a resize.
void nxrs_metal_layer_resize(void *ns_view, void *ns_layer) {
    if (ns_view == NULL || ns_layer == NULL) return;
    @autoreleasepool {
        NSView *view = (__bridge NSView *)ns_view;
        CAMetalLayer *layer = (__bridge CAMetalLayer *)ns_layer;
        layer.drawableSize = metal_size(view);
    }
}

// The 3DS present: one RGBA8 canvas composited onto the window's layer as a CGImage (the software
// present, the GDI blit's equivalent — the window's GPU gets no device in the 3DS lane). The canvas is
// copied here on the caller's thread; the layer is touched on the main thread only, where AppKit wants
// it. contentsGravity aspect-fits the canvas into the client area, black around it (the GDI blit's
// same shape). No-op while the window does not exist or the canvas is empty.
// The 3DS present's software blit: the canvas's bytes are copied here (the caller's buffer dies when
// blit returns), and the image is made and set on the main thread inside one block — every CF/ObjC
// object on the thread AppKit wants it (docs/43 R19). A CAMetalLayer (the Switch lane's window) takes
// no CGImage contents: the canvas goes onto a plain sublayer of it.
void nxrs_ds_present(void *ns_view, const uint8_t *rgba, uint32_t w, uint32_t h) {
    if (ns_view == NULL || rgba == NULL || w == 0 || h == 0) return;
    CFIndex bytes = (CFIndex)w * h * 4;
    CFDataRef data = CFDataCreate(NULL, rgba, bytes);
    if (data == NULL) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            NSView *view = (__bridge NSView *)ns_view;
            CALayer *layer = view.layer;
            if (layer == nil) {
                CFRelease(data);
                return;
            }
            CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
            CGImageRef image = CGImageCreate(w, h, 8, 32, w * 4, space,
                                             kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast,
                                             CGDataProviderCreateWithCFData(data), NULL, false,
                                             kCGRenderingIntentDefault);
            CGColorSpaceRelease(space);
            if (image == NULL) {
                CFRelease(data);
                return;
            }
            double scale = view.window.backingScaleFactor;
            if (scale <= 0.0) scale = 1.0;
            if ([layer isKindOfClass:[CAMetalLayer class]]) {
                CALayer *canvas = [CALayer layer];
                canvas.contentsScale = scale;
                canvas.contentsGravity = kCAGravityResizeAspect;
                canvas.backgroundColor = CGColorGetConstantColor(kCGColorBlack);
                canvas.frame = CGRectMake(0, 0, layer.bounds.size.width, layer.bounds.size.height);
                canvas.contents = (__bridge id)image;
                for (CALayer *s in layer.sublayers) {
                    if ([s isKindOfClass:[CALayer class]] && ![s isKindOfClass:[CAMetalLayer class]]) {
                        [s removeFromSuperlayer];
                    }
                }
                [layer addSublayer:canvas];
            } else {
                layer.contentsScale = scale;
                layer.contentsGravity = kCAGravityResizeAspect;
                layer.backgroundColor = CGColorGetConstantColor(kCGColorBlack);
                layer.contents = (__bridge id)image;
            }
            CGImageRelease(image);
        }
        CFRelease(data);
    });
}

// Marks the app's window-state restoration as secure (macOS 12+): without this selector a run that crashed
// leaves its saved window state behind, and the next launch stops inside NSPersistentUIRestorer's modal
// "ignore persistent state?" alert on the main thread, before applicationDidFinishLaunching — the game's
// window never opens and the boot waits forever (NSMBU on the backed 32-bit map, docs/43 R19). The delegate
// is winit's own class, so the answer is added to it here (once; a second run sees the selector present).
void nxrs_secure_restorable_state(void) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        if (app == nil || app.delegate == nil) return;
        Class cls = [app.delegate class];
        SEL sel = @selector(applicationSupportsSecureRestorableState:);
        if ([cls instancesRespondToSelector:sel]) return;
        IMP imp = imp_implementationWithBlock(^(id _self, id what) {
            return YES;
        });
        class_addMethod(cls, sel, imp, "c@:@");
    }
}
