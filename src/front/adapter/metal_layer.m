// metal_layer.m — the CAMetalLayer behind the winit AppKit window on macOS. The front's window
// (window_macos.rs) hands graphics the layer for VK_EXT_metal_surface; winit's own NSView is a plain
// layer-backed view, so this shim sets a CAMetalLayer on it (created once, reused afterward) and keeps
// its drawable size in step with the view (docs/43 §4.4, §7.8).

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