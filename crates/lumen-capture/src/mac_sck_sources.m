// Enumerate shareable macOS displays and normal-layer on-screen windows.

#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static BOOL is_ignored_owner(NSString *owner) {
    if (!owner || owner.length == 0) return YES;
    static NSSet<NSString *> *ignored = nil;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        ignored = [NSSet setWithArray:@[
            @"Window Server",
            @"Dock",
            @"Control Center",
            @"Notification Center",
            @"Spotlight",
            @"SystemUIServer",
            @"screencaptureui",
        ]];
    });
    return [ignored containsObject:owner];
}

static double display_scale_factor(CGDirectDisplayID did, double logicalW) {
    if (logicalW <= 0.0) return 1.0;
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(did);
    if (!mode) return 1.0;
    double physW = (double)CGDisplayModeGetPixelWidth(mode);
    CGDisplayModeRelease(mode);
    double scale = physW / logicalW;
    return (scale > 0.5 && scale < 8.0) ? scale : 1.0;
}

static char *serialize_catalog(NSArray *displays, NSArray *windows) {
    NSDictionary *dict = @{
        @"displays": displays ?: @[],
        @"windows": windows ?: @[],
    };
    NSError *err = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:dict options:0 error:&err];
    if (!data || err) return strdup("{\"displays\":[],\"windows\":[]}");
    NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return json ? strdup([json UTF8String]) : strdup("{\"displays\":[],\"windows\":[]}");
}

char *lumen_mac_sck_list_sources(uint32_t exclude_pid) {
    @autoreleasepool {
        NSMutableArray *displays = [NSMutableArray array];
        NSMutableArray *windows = [NSMutableArray array];
        CGDirectDisplayID mainID = CGMainDisplayID();

        if (CGPreflightScreenCaptureAccess()) {
            __block SCShareableContent *content = nil;
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            [SCShareableContent getShareableContentExcludingDesktopWindows:YES
                                                       onScreenWindowsOnly:YES
                                                         completionHandler:^(SCShareableContent *sc, NSError *err) {
                (void)err;
                content = sc;
                dispatch_semaphore_signal(sem);
            }];
            if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC)) == 0 && content) {
                NSUInteger dispIdx = 0;
                for (SCDisplay *d in content.displays) {
                    dispIdx++;
                    CGRect bounds = CGDisplayBounds(d.displayID);
                    double lw = bounds.size.width > 0 ? bounds.size.width : (double)d.width;
                    double lh = bounds.size.height > 0 ? bounds.size.height : (double)d.height;
                    double scale = display_scale_factor(d.displayID, lw);
                    BOOL primary = (d.displayID == mainID);
                    [displays addObject:@{
                        @"display_id": @((uint32_t)d.displayID),
                        @"label": [NSString stringWithFormat:@"Display %lu", (unsigned long)dispIdx],
                        @"x": @((int32_t)llround(bounds.origin.x)),
                        @"y": @((int32_t)llround(bounds.origin.y)),
                        @"width": @((uint32_t)llround(lw)),
                        @"height": @((uint32_t)llround(lh)),
                        @"scale_factor": @(scale),
                        @"is_primary": @(primary),
                    }];
                }
                for (SCWindow *w in content.windows) {
                    if (!w.isOnScreen || w.windowLayer != 0) continue;
                    SCRunningApplication *app = w.owningApplication;
                    uint32_t pid = app ? (uint32_t)app.processID : 0;
                    if (pid == exclude_pid) continue;
                    NSString *owner = app.applicationName ?: @"";
                    if (is_ignored_owner(owner)) continue;
                    CGRect f = w.frame;
                    if (f.size.width < 120.0 || f.size.height < 80.0) continue;
                    NSString *title = w.title ?: @"";
                    if (owner.length == 0 && title.length == 0) continue;
                    [windows addObject:@{
                        @"window_id": @((uint32_t)w.windowID),
                        @"pid": @(pid),
                        @"app_name": owner,
                        @"title": title,
                        @"x": @((int32_t)llround(f.origin.x)),
                        @"y": @((int32_t)llround(f.origin.y)),
                        @"width": @((uint32_t)llround(f.size.width)),
                        @"height": @((uint32_t)llround(f.size.height)),
                    }];
                }
                return serialize_catalog(displays, windows);
            }
        }

        // Fallback via CoreGraphics when Screen Recording permission is not granted yet.
        CGDirectDisplayID active[16];
        uint32_t count = 0;
        if (CGGetActiveDisplayList(16, active, &count) == kCGErrorSuccess) {
            for (uint32_t i = 0; i < count; i++) {
                CGDirectDisplayID did = active[i];
                CGRect bounds = CGDisplayBounds(did);
                double lw = bounds.size.width;
                double lh = bounds.size.height;
                if (lw <= 0.0 || lh <= 0.0) continue;
                [displays addObject:@{
                    @"display_id": @((uint32_t)did),
                    @"label": [NSString stringWithFormat:@"Display %u", i + 1],
                    @"x": @((int32_t)llround(bounds.origin.x)),
                    @"y": @((int32_t)llround(bounds.origin.y)),
                    @"width": @((uint32_t)llround(lw)),
                    @"height": @((uint32_t)llround(lh)),
                    @"scale_factor": @(display_scale_factor(did, lw)),
                    @"is_primary": @(did == mainID),
                }];
            }
        }

        CFArrayRef list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        if (list) {
            NSArray *items = (__bridge_transfer NSArray *)list;
            for (NSDictionary *info in items) {
                NSNumber *layer = info[(id)kCGWindowLayer];
                if (!layer || layer.intValue != 0) continue;
                NSNumber *pidNum = info[(id)kCGWindowOwnerPID];
                uint32_t pid = pidNum ? pidNum.unsignedIntValue : 0;
                if (pid == exclude_pid) continue;
                NSString *owner = info[(id)kCGWindowOwnerName] ?: @"";
                if (is_ignored_owner(owner)) continue;
                NSDictionary *bdict = info[(id)kCGWindowBounds];
                CGRect f = CGRectZero;
                if (!bdict || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bdict, &f)) {
                    continue;
                }
                if (f.size.width < 120.0 || f.size.height < 80.0) continue;
                NSString *title = info[(id)kCGWindowName] ?: @"";
                if (owner.length == 0 && title.length == 0) continue;
                NSNumber *widNum = info[(id)kCGWindowNumber];
                [windows addObject:@{
                    @"window_id": @(widNum ? widNum.unsignedIntValue : 0),
                    @"pid": @(pid),
                    @"app_name": owner,
                    @"title": title,
                    @"x": @((int32_t)llround(f.origin.x)),
                    @"y": @((int32_t)llround(f.origin.y)),
                    @"width": @((uint32_t)llround(f.size.width)),
                    @"height": @((uint32_t)llround(f.size.height)),
                }];
            }
        }

        return serialize_catalog(displays, windows);
    }
}

void lumen_mac_sck_free_str(char *ptr) {
    if (ptr) free(ptr);
}
