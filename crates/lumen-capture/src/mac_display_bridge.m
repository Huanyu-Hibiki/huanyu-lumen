// Multi-display metrics and the shared global physical-pixel mapping used by
// both the NSEvent tracker and `screen_map_for_target` (mac_display_map.rs).
// Convention: every display is anchored at `CG origin × main scale` and sized
// with its own backing scale, so mixed-DPI setups never overlap.

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <stdint.h>

#import "mac_display_bridge.h"

// ---- multi-display metrics (shared convention: mac_display_map.rs) ----------------

static CGDirectDisplayID lumen_display_containing(CGPoint pt) {
    CGDirectDisplayID ids[16];
    uint32_t n = 0;
    if (CGGetActiveDisplayList(16, ids, &n) != kCGErrorSuccess) return 0;
    for (uint32_t i = 0; i < n; i++) {
        if (CGRectContainsPoint(CGDisplayBounds(ids[i]), pt)) return ids[i];
    }
    return 0;
}


/// Fills the logical bounds and backing scale of `did` — or of the display
/// containing the Core Graphics point `pt` (top-left origin) when `did == 0`.
static int lumen_display_metrics(
    CGDirectDisplayID did,
    CGPoint pt,
    double *out_x,
    double *out_y,
    double *out_lw,
    double *out_lh,
    double *out_sx,
    double *out_sy
) {
    if (did == 0) did = lumen_display_containing(pt);
    if (did == 0) return 1;
    CGRect b = CGDisplayBounds(did);
    if (b.size.width <= 0 || b.size.height <= 0) return 1;
    double sx = 1.0, sy = 1.0;
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(did);
    if (mode) {
        double pw = (double)CGDisplayModeGetPixelWidth(mode);
        double ph = (double)CGDisplayModeGetPixelHeight(mode);
        CGDisplayModeRelease(mode);
        if (pw > 0 && ph > 0) {
            sx = pw / b.size.width;
            sy = ph / b.size.height;
        }
    }
    if (out_x) *out_x = b.origin.x;
    if (out_y) *out_y = b.origin.y;
    if (out_lw) *out_lw = b.size.width;
    if (out_lh) *out_lh = b.size.height;
    if (out_sx) *out_sx = (sx > 0.5 && sx < 8.0) ? sx : 1.0;
    if (out_sy) *out_sy = (sy > 0.5 && sy < 8.0) ? sy : 1.0;
    return 0;
}


int lumen_mac_display_info(
    uint32_t display_id,
    double *out_x,
    double *out_y,
    double *out_lw,
    double *out_lh,
    double *out_sx,
    double *out_sy
) {
    return lumen_display_metrics((CGDirectDisplayID)display_id, CGPointZero, out_x, out_y, out_lw, out_lh, out_sx, out_sy);
}

int lumen_mac_display_at_point(
    double lx,
    double ly,
    double *out_x,
    double *out_y,
    double *out_lw,
    double *out_lh,
    double *out_sx,
    double *out_sy
) {
    return lumen_display_metrics(0, CGPointMake(lx, ly), out_x, out_y, out_lw, out_lh, out_sx, out_sy);
}

/// Snapshot of every active display: `{x,y,w,h}` logical, `{sx,sy}` backing scale.
NSArray<NSDictionary *> *lumen_query_displays(void) {
    CGDirectDisplayID ids[16];
    uint32_t n = 0;
    if (CGGetActiveDisplayList(16, ids, &n) != kCGErrorSuccess) return @[];
    NSMutableArray<NSDictionary *> *out = [NSMutableArray array];
    for (uint32_t i = 0; i < n; i++) {
        double x = 0, y = 0, lw = 0, lh = 0, sx = 1, sy = 1;
        if (lumen_display_metrics(ids[i], CGPointZero, &x, &y, &lw, &lh, &sx, &sy) == 0) {
            [out addObject:@{@"x": @(x), @"y": @(y), @"w": @(lw), @"h": @(lh), @"sx": @(sx), @"sy": @(sy)}];
        }
    }
    return out;
}

int lumen_mac_active_displays(double *out_flat, size_t max_displays) {
    if (!out_flat || max_displays == 0) return 0;
    CGDirectDisplayID ids[16];
    uint32_t n = 0;
    if (CGGetActiveDisplayList(16, ids, &n) != kCGErrorSuccess) return 0;
    size_t limit = n < max_displays ? (size_t)n : max_displays;
    int written = 0;
    for (size_t i = 0; i < limit; i++) {
        double x = 0, y = 0, lw = 0, lh = 0, sx = 1, sy = 1;
        if (lumen_display_metrics(ids[i], CGPointZero, &x, &y, &lw, &lh, &sx, &sy) == 0) {
            double *dst = out_flat + (size_t)written * 6;
            dst[0] = x;
            dst[1] = y;
            dst[2] = lw;
            dst[3] = lh;
            dst[4] = sx;
            dst[5] = sy;
            written++;
        }
    }
    return written;
}

/// Maps an AppKit mouse location (bottom-left origin) into the shared global
/// physical-pixel space: each display is anchored at `CG origin × max scale`
/// and sized with its own scale — the same rule as `physical_rect` in
/// `mac_display_map.rs`. Using the maximum active scale guarantees displays
/// never overlap even when a 1× external display is primary.
CGPoint lumen_global_physical(
    NSPoint loc,
    NSArray<NSDictionary *> *displays,
    double mainLogicalH,
    double mainSx,
    double mainSy
) {
    double anchorSx = mainSx > 0.1 ? mainSx : 1.0;
    double anchorSy = mainSy > 0.1 ? mainSy : 1.0;
    for (NSDictionary *d in displays) {
        double sx = [d[@"sx"] doubleValue];
        double sy = [d[@"sy"] doubleValue];
        if (sx > anchorSx) anchorSx = sx;
        if (sy > anchorSy) anchorSy = sy;
    }
    CGPoint cg = CGPointMake(loc.x, mainLogicalH - loc.y);
    for (NSDictionary *d in displays) {
        double dx = [d[@"x"] doubleValue];
        double dy = [d[@"y"] doubleValue];
        double dw = [d[@"w"] doubleValue];
        double dh = [d[@"h"] doubleValue];
        if (cg.x < dx || cg.x >= dx + dw || cg.y < dy || cg.y >= dy + dh) continue;
        return CGPointMake(
            dx * anchorSx + (cg.x - dx) * [d[@"sx"] doubleValue],
            dy * anchorSy + (cg.y - dy) * [d[@"sy"] doubleValue]
        );
    }
    return CGPointMake(cg.x * anchorSx, cg.y * anchorSy);
}

