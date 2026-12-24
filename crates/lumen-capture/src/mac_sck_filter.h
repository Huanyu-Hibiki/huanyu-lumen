// Shared ScreenCaptureKit display / window / region filter helper.
#ifndef LUMEN_MAC_SCK_FILTER_H
#define LUMEN_MAC_SCK_FILTER_H

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

#import "mac_capture_common.h"

static inline SCContentFilter *lumen_sck_build_filter_and_config(
    SCShareableContent *content,
    const uint32_t *excluded_pids,
    size_t excluded_pid_count,
    int32_t target_kind,
    uint32_t target_id,
    int32_t rx,
    int32_t ry,
    uint32_t rw,
    uint32_t rh,
    SCStreamConfiguration *cfg,
    char *err_buf,
    size_t err_cap
) {
    CGDirectDisplayID mainID = CGMainDisplayID();
    SCDisplay *display = content.displays.firstObject;
    BOOL wantsSpecificDisplay = (target_kind == 1 || target_kind == 3) && target_id != 0;
    BOOL displayFound = NO;
    for (SCDisplay *d in content.displays) {
        if (wantsSpecificDisplay && (uint32_t)d.displayID == target_id) {
            display = d;
            displayFound = YES;
            break;
        }
        if (d.displayID == mainID) {
            display = d;
        }
    }
    // Never silently fall back to the main display: the user chose another one
    // (it may have gone to sleep or been unplugged) and would record the wrong screen.
    if (wantsSpecificDisplay && !displayFound) {
        lumen_cap_copy_cstr(err_buf, err_cap, @"selected display is no longer available", "display unavailable");
        return nil;
    }
    if (target_kind == 3 && (rw < 64 || rh < 64)) {
        lumen_cap_copy_cstr(err_buf, err_cap, @"selected region is smaller than 64×64 points", "region too small");
        return nil;
    }

    double logicalW = (double)display.width;
    double logicalH = (double)display.height;
    double scale = 1.0;
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display.displayID);
    if (mode) {
        double mw = (double)CGDisplayModeGetPixelWidth(mode);
        CGDisplayModeRelease(mode);
        if (logicalW > 0.0 && mw > 0.0) scale = mw / logicalW;
    }

    if (target_kind == 2 && target_id != 0) {
        SCWindow *chosen = nil;
        for (SCWindow *w in content.windows) {
            if ((uint32_t)w.windowID == target_id) {
                chosen = w;
                break;
            }
        }
        if (!chosen) {
            lumen_cap_copy_cstr(err_buf, err_cap, @"selected window is no longer available", "window unavailable");
            return nil;
        }
        if (excluded_pids && excluded_pid_count > 0 && chosen.owningApplication) {
            uint32_t ownerPid = (uint32_t)chosen.owningApplication.processID;
            for (size_t i = 0; i < excluded_pid_count; i++) {
                if (ownerPid == excluded_pids[i]) {
                    lumen_cap_copy_cstr(err_buf, err_cap, @"cannot capture an excluded window belonging to this app", "window excluded");
                    return nil;
                }
            }
        }
        double winScale = scale;
        CGPoint center = CGPointMake(CGRectGetMidX(chosen.frame), CGRectGetMidY(chosen.frame));
        for (SCDisplay *d in content.displays) {
            if (CGRectContainsPoint(CGDisplayBounds(d.displayID), center)) {
                CGDisplayModeRef dm = CGDisplayCopyDisplayMode(d.displayID);
                if (dm) {
                    double dmW = (double)CGDisplayModeGetPixelWidth(dm);
                    CGDisplayModeRelease(dm);
                    if (d.width > 0 && dmW > 0.0) winScale = dmW / (double)d.width;
                }
                break;
            }
        }
        uint32_t ww = ((uint32_t)llround(MAX(chosen.frame.size.width, 64.0) * winScale)) & ~1u;
        uint32_t wh = ((uint32_t)llround(MAX(chosen.frame.size.height, 64.0) * winScale)) & ~1u;
        cfg.width = MAX(ww, 64u);
        cfg.height = MAX(wh, 64u);
        cfg.scalesToFit = YES;
        return [[SCContentFilter alloc] initWithDesktopIndependentWindow:chosen];
    }

    NSMutableArray<SCRunningApplication *> *excludedApps = [NSMutableArray array];
    if (excluded_pids && excluded_pid_count > 0) {
        for (SCRunningApplication *app in content.applications) {
            for (size_t i = 0; i < excluded_pid_count; i++) {
                if ((uint32_t)app.processID == excluded_pids[i]) {
                    [excludedApps addObject:app];
                    break;
                }
            }
        }
    }
    // If the caller asked to hide itself (HUD / teleprompter) and it has shareable
    // windows but was not matched in `excludedApps`, refuse to stream rather than
    // risk recording our own overlays (CODING_STANDARDS §2.4). Headless CLI/test
    // processes have no shareable windows at all and may proceed cleanly.
    if (excluded_pid_count > 0 && excludedApps.count == 0) {
        BOOL hasExcludedWindow = NO;
        for (SCWindow *w in content.windows) {
            uint32_t wPid = w.owningApplication ? (uint32_t)w.owningApplication.processID : 0;
            for (size_t i = 0; i < excluded_pid_count; i++) {
                if (wPid == excluded_pids[i]) {
                    hasExcludedWindow = YES;
                    break;
                }
            }
            if (hasExcludedWindow) break;
        }
        if (hasExcludedWindow) {
            lumen_cap_copy_cstr(err_buf, err_cap, @"capture exclusion requested but this app is not among shareable applications", "exclusion unavailable");
            return nil;
        }
    }
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display
                                                 excludingApplications:excludedApps
                                                      exceptingWindows:@[]];
    if (target_kind == 3) {
        double maxW = MAX(logicalW, 64.0);
        double maxH = MAX(logicalH, 64.0);
        double cx = MIN(MAX((double)rx, 0.0), maxW - 64.0);
        double cy = MIN(MAX((double)ry, 0.0), maxH - 64.0);
        double cw = MIN(MAX((double)rw, 64.0), maxW - cx);
        double ch = MIN(MAX((double)rh, 64.0), maxH - cy);
        cfg.sourceRect = CGRectMake(cx, cy, cw, ch);
        uint32_t pw = ((uint32_t)llround(cw * scale)) & ~1u;
        uint32_t ph = ((uint32_t)llround(ch * scale)) & ~1u;
        cfg.width = MAX(pw, 64u);
        cfg.height = MAX(ph, 64u);
        cfg.scalesToFit = YES;
    } else {
        uint32_t physW = ((uint32_t)llround(logicalW * scale)) & ~1u;
        uint32_t physH = ((uint32_t)llround(logicalH * scale)) & ~1u;
        cfg.width = MAX(physW, 64u);
        cfg.height = MAX(physH, 64u);
    }
    return filter;
}

#endif
