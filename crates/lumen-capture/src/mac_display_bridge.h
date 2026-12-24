#ifndef LUMEN_MAC_DISPLAY_BRIDGE_H
#define LUMEN_MAC_DISPLAY_BRIDGE_H

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <stdint.h>

/// Logical bounds (`x`,`y`,`w`,`h`) and backing scale (`sx`,`sy`) of every active display.
NSArray<NSDictionary *> *lumen_query_displays(void);

/// Maps an AppKit mouse location (bottom-left origin) into the shared global
/// physical-pixel space; `displays` comes from `lumen_query_displays`.
CGPoint lumen_global_physical(
    CGPoint loc,
    NSArray<NSDictionary *> *displays,
    double mainLogicalH,
    double mainSx,
    double mainSy
);

/// Logical bounds + backing scale of `display_id`; returns 0 on success.
int lumen_mac_display_info(
    uint32_t display_id,
    double *out_x,
    double *out_y,
    double *out_lw,
    double *out_lh,
    double *out_sx,
    double *out_sy
);

/// Writes up to `max_displays` active displays as 6-tuples `(x, y, lw, lh, sx, sy)`.
/// Returns the number of displays written.
int lumen_mac_active_displays(double *out_flat, size_t max_displays);

/// Same for the display containing the Core Graphics point `(lx, ly)` (top-left origin).
int lumen_mac_display_at_point(
    double lx,
    double ly,
    double *out_x,
    double *out_y,
    double *out_lw,
    double *out_lh,
    double *out_sx,
    double *out_sy
);

#endif
