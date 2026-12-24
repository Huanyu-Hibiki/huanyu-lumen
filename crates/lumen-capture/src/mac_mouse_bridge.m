// Native macOS display/window queries and ADR-0008 60Hz mouse & input tracker.

#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <mach/mach_time.h>
#include <os/lock.h>
#include <stdatomic.h>
#include <stdint.h>

#import "mac_capture_common.h"
#import "mac_display_bridge.h"

int lumen_mac_primary_display_info(
    int32_t *out_x,
    int32_t *out_y,
    int32_t *out_phys_w,
    int32_t *out_phys_h,
    double *out_logical_w,
    double *out_logical_h,
    double *out_scale_x,
    double *out_scale_y
) {
    @autoreleasepool {
        CGDirectDisplayID mainID = CGMainDisplayID();
        CGRect bounds = CGDisplayBounds(mainID);
        double lw = bounds.size.width > 0 ? bounds.size.width : 1.0;
        double lh = bounds.size.height > 0 ? bounds.size.height : 1.0;
        uint32_t pw = 0;
        uint32_t ph = 0;
        CGDisplayModeRef mode = CGDisplayCopyDisplayMode(mainID);
        if (mode) {
            pw = ((uint32_t)CGDisplayModeGetPixelWidth(mode)) & ~1u;
            ph = ((uint32_t)CGDisplayModeGetPixelHeight(mode)) & ~1u;
            CGDisplayModeRelease(mode);
        }
        if (pw == 0 || ph == 0) {
            pw = ((uint32_t)lw) & ~1u;
            ph = ((uint32_t)lh) & ~1u;
        }
        double sx = (double)pw / lw;
        double sy = (double)ph / lh;
        if (out_x) *out_x = (int32_t)(bounds.origin.x * sx);
        if (out_y) *out_y = (int32_t)(bounds.origin.y * sy);
        if (out_phys_w) *out_phys_w = (int32_t)pw;
        if (out_phys_h) *out_phys_h = (int32_t)ph;
        if (out_logical_w) *out_logical_w = lw;
        if (out_logical_h) *out_logical_h = lh;
        if (out_scale_x) *out_scale_x = sx;
        if (out_scale_y) *out_scale_y = sy;
        return 0;
    }
}

int lumen_mac_foreground_window(int64_t *out_wid, char *name_buf, size_t name_cap) {
    @autoreleasepool {
        NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
        pid_t frontPid = front ? front.processIdentifier : 0;
        CFArrayRef list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        if (!list) return 0;
        NSArray<NSDictionary *> *wins = (__bridge_transfer NSArray<NSDictionary *> *)list;
        NSDictionary *chosen = nil;
        for (NSDictionary *info in wins) {
            NSNumber *layer = info[(__bridge NSString *)kCGWindowLayer];
            if (!layer || layer.integerValue != 0) continue;
            NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];
            if (alpha && alpha.doubleValue <= 0.01) continue;
            if (!chosen) chosen = info;
            NSNumber *pid = info[(__bridge NSString *)kCGWindowOwnerPID];
            if (frontPid > 0 && pid && pid.intValue == frontPid) {
                chosen = info;
                break;
            }
        }
        if (!chosen) return 0;
        NSNumber *wid = chosen[(__bridge NSString *)kCGWindowNumber];
        NSString *owner = chosen[(__bridge NSString *)kCGWindowOwnerName] ?: @"";
        NSString *title = chosen[(__bridge NSString *)kCGWindowName] ?: @"";
        NSString *combined = (title.length > 0) ? [NSString stringWithFormat:@"%@:%@", owner, title] : owner;
        if (out_wid) *out_wid = wid ? wid.longLongValue : 0;
        lumen_cap_copy_cstr(name_buf, name_cap, combined, "");
        return 1;
    }
}

int lumen_mac_window_under_point(
    double lx,
    double ly,
    uint32_t *out_pid,
    double *out_x,
    double *out_y,
    double *out_w,
    double *out_h,
    char *name_buf,
    size_t name_cap
) {
    @autoreleasepool {
        CFArrayRef list = CGWindowListCopyWindowInfo(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID
        );
        if (!list) return 0;
        NSArray<NSDictionary *> *wins = (__bridge_transfer NSArray<NSDictionary *> *)list;
        CGPoint pt = CGPointMake(lx, ly);
        for (NSDictionary *info in wins) {
            NSNumber *layer = info[(__bridge NSString *)kCGWindowLayer];
            if (!layer || layer.integerValue != 0) continue;
            NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];
            if (alpha && alpha.doubleValue <= 0.01) continue;
            NSDictionary *boundsDict = info[(__bridge NSString *)kCGWindowBounds];
            CGRect rect = CGRectZero;
            if (!boundsDict || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &rect)) {
                continue;
            }
            if (!CGRectContainsPoint(rect, pt)) continue;
            NSNumber *pid = info[(__bridge NSString *)kCGWindowOwnerPID];
            NSString *owner = info[(__bridge NSString *)kCGWindowOwnerName] ?: @"";
            NSString *title = info[(__bridge NSString *)kCGWindowName] ?: @"";
            NSString *combined = (title.length > 0) ? title : owner;
            if (out_pid) *out_pid = pid ? (uint32_t)pid.unsignedIntValue : 0;
            if (out_x) *out_x = rect.origin.x;
            if (out_y) *out_y = rect.origin.y;
            if (out_w) *out_w = rect.size.width;
            if (out_h) *out_h = rect.size.height;
            lumen_cap_copy_cstr(name_buf, name_cap, combined, "");
            return 1;
        }
        return 0;
    }
}

typedef void (*LumenMacMouseCb)(
    void *ctx,
    int32_t kind,      // 0=move, 1=down, 2=up
    int32_t button,    // 0=left, 1=right, 2=middle
    int32_t px,
    int32_t py,
    uint64_t ticks
);

@interface LumenMacMouseObj : NSObject {
@public
    LumenMacMouseCb _cb;
    void *_ctx;
    os_unfair_lock _lock;
    _Atomic BOOL _stopped;
    _Atomic BOOL _hasEventMonitor;
    int32_t _lastPx;
    int32_t _lastPy;
    BOOL _hasLastPos;
    NSUInteger _lastButtons;
    double _logicalH;
    double _scaleX;
    double _scaleY;
    NSUInteger _ticks;
}
/// Display table; read on the main thread (NSEvent monitors), refreshed on the timer queue.
@property (atomic, strong) NSArray<NSDictionary *> *displays;
@property (nonatomic, strong) dispatch_queue_t queue;
@property (nonatomic, strong) dispatch_source_t timer;
@property (nonatomic, strong) id globalMonitorToken;
@property (nonatomic, strong) id localMonitorToken;
@end

static void handle_mouse_button_event(LumenMacMouseObj *obj, NSEvent *ev) {
    if (!obj || !ev || atomic_load_explicit(&obj->_stopped, memory_order_acquire)) return;
    int32_t btn = -1;
    int32_t kind = -1;
    switch (ev.type) {
        case NSEventTypeLeftMouseDown: btn = 0; kind = 1; break;
        case NSEventTypeLeftMouseUp: btn = 0; kind = 2; break;
        case NSEventTypeRightMouseDown: btn = 1; kind = 1; break;
        case NSEventTypeRightMouseUp: btn = 1; kind = 2; break;
        case NSEventTypeOtherMouseDown:
            if (ev.buttonNumber == 2) { btn = 2; kind = 1; }
            break;
        case NSEventTypeOtherMouseUp:
            if (ev.buttonNumber == 2) { btn = 2; kind = 2; }
            break;
        default: break;
    }
    if (btn < 0 || kind < 0) return;

    uint64_t ticks = mach_continuous_time();
    NSPoint loc = [NSEvent mouseLocation];
    CGPoint phys = lumen_global_physical(loc, obj.displays, obj->_logicalH, obj->_scaleX, obj->_scaleY);
    int32_t px = (int32_t)phys.x;
    int32_t py = (int32_t)phys.y;
    NSUInteger maskBit = ((NSUInteger)1) << btn;

    // Hold _lock across non-blocking _cb so stop() cannot free _ctx while main thread runs _cb.
    os_unfair_lock_lock(&obj->_lock);
    if (!atomic_load_explicit(&obj->_stopped, memory_order_relaxed) && obj->_cb && obj->_ctx) {
        BOOL wasDown = (obj->_lastButtons & maskBit) != 0;
        if (kind == 1 && !wasDown) {
            obj->_lastButtons |= maskBit;
            obj->_cb(obj->_ctx, 1, btn, px, py, ticks);
        } else if (kind == 2 && wasDown) {
            obj->_lastButtons &= ~maskBit;
            obj->_cb(obj->_ctx, 2, btn, px, py, ticks);
        }
    }
    os_unfair_lock_unlock(&obj->_lock);
}

@implementation LumenMacMouseObj

- (instancetype)init {
    self = [super init];
    if (self) {
        _lock = OS_UNFAIR_LOCK_INIT;
        atomic_init(&_stopped, NO);
        atomic_init(&_hasEventMonitor, NO);
        dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_autorelease_frequency(
            DISPATCH_QUEUE_SERIAL,
            DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM
        );
        _queue = dispatch_queue_create("huanyu.lumen.nsevent_tracker", attr);
    }
    return self;
}

- (void)emitMove:(int32_t)px py:(int32_t)py ticks:(uint64_t)ticks {
    os_unfair_lock_lock(&_lock);
    if (!atomic_load_explicit(&_stopped, memory_order_relaxed) && _cb && _ctx &&
        (!_hasLastPos || px != _lastPx || py != _lastPy)) {
        _hasLastPos = YES;
        _lastPx = px;
        _lastPy = py;
        _cb(_ctx, 0, 0, px, py, ticks);
    }
    os_unfair_lock_unlock(&_lock);
}

- (void)emitButtonMaskFallback:(NSUInteger)buttons px:(int32_t)px py:(int32_t)py ticks:(uint64_t)ticks {
    os_unfair_lock_lock(&_lock);
    if (!atomic_load_explicit(&_stopped, memory_order_relaxed) && _cb && _ctx &&
        !atomic_load_explicit(&_hasEventMonitor, memory_order_acquire)) {
        NSUInteger prev = _lastButtons;
        _lastButtons = buttons;
        if (prev != buttons) {
            for (int b = 0; b < 3; b++) {
                NSUInteger mask = ((NSUInteger)1) << b;
                BOOL wasDown = (prev & mask) != 0;
                BOOL isDown = (buttons & mask) != 0;
                if (!wasDown && isDown) {
                    _cb(_ctx, 1, b, px, py, ticks);
                } else if (wasDown && !isDown) {
                    _cb(_ctx, 2, b, px, py, ticks);
                }
            }
        }
    }
    os_unfair_lock_unlock(&_lock);
}

- (void)onTick {
    if (atomic_load_explicit(&_stopped, memory_order_acquire)) return;
    uint64_t ticks = mach_continuous_time();
    NSPoint pt = [NSEvent mouseLocation];
    // Display topology / scale can change (dock, sleep, external monitor): refresh at 1 Hz.
    if (++_ticks % 60 == 0) self.displays = lumen_query_displays();
    CGPoint phys = lumen_global_physical(pt, _displays, _logicalH, _scaleX, _scaleY);
    int32_t px = (int32_t)phys.x;
    int32_t py = (int32_t)phys.y;
    [self emitMove:px py:py ticks:ticks];
    // Only fall back to polled button edges when NSEvent monitors are not active,
    // eliminating TOCTOU phantom-Up / duplicate-Down races with main-thread monitors.
    if (!atomic_load_explicit(&_hasEventMonitor, memory_order_acquire)) {
        [self emitButtonMaskFallback:[NSEvent pressedMouseButtons] px:px py:py ticks:ticks];
    }
}

@end

void *lumen_mac_mouse_start(LumenMacMouseCb cb, void *ctx) {
    @autoreleasepool {
        if (!cb) return NULL;
        double lw = 0, lh = 0, sx = 1.0, sy = 1.0;
        lumen_mac_primary_display_info(NULL, NULL, NULL, NULL, &lw, &lh, &sx, &sy);
        LumenMacMouseObj *obj = [[LumenMacMouseObj alloc] init];
        obj->_cb = cb;
        obj->_ctx = ctx;
        obj->_logicalH = lh > 0 ? lh : 1.0;
        obj->_scaleX = sx > 0 ? sx : 1.0;
        obj->_scaleY = sy > 0 ? sy : 1.0;
        obj.displays = lumen_query_displays();
        obj->_lastButtons = [NSEvent pressedMouseButtons];

        if (NSApp != nil && [NSApp isRunning]) {
            __weak LumenMacMouseObj *weakObj = obj;
            dispatch_async(dispatch_get_main_queue(), ^{
                LumenMacMouseObj *strongObj = weakObj;
                if (!strongObj || atomic_load_explicit(&strongObj->_stopped, memory_order_acquire)) return;
                NSEventMask mask = NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp
                    | NSEventMaskRightMouseDown | NSEventMaskRightMouseUp
                    | NSEventMaskOtherMouseDown | NSEventMaskOtherMouseUp;
                id globalToken = [NSEvent addGlobalMonitorForEventsMatchingMask:mask handler:^(NSEvent *ev) {
                    handle_mouse_button_event(weakObj, ev);
                }];
                id localToken = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *ev) {
                    handle_mouse_button_event(weakObj, ev);
                    return ev;
                }];
                os_unfair_lock_lock(&strongObj->_lock);
                if (atomic_load_explicit(&strongObj->_stopped, memory_order_relaxed)) {
                    os_unfair_lock_unlock(&strongObj->_lock);
                    if (globalToken) [NSEvent removeMonitor:globalToken];
                    if (localToken) [NSEvent removeMonitor:localToken];
                } else {
                    strongObj.globalMonitorToken = globalToken;
                    strongObj.localMonitorToken = localToken;
                    strongObj->_lastButtons = [NSEvent pressedMouseButtons];
                    atomic_store_explicit(&strongObj->_hasEventMonitor, (globalToken != nil), memory_order_release);
                    os_unfair_lock_unlock(&strongObj->_lock);
                }
            });
        }

        dispatch_source_t timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, DISPATCH_TIMER_STRICT, obj.queue);
        dispatch_source_set_timer(timer, DISPATCH_TIME_NOW, 16666667ULL, 500000ULL);
        __weak LumenMacMouseObj *weakTimerObj = obj;
        dispatch_source_set_event_handler(timer, ^{
            LumenMacMouseObj *s = weakTimerObj;
            if (s) [s onTick];
        });
        obj.timer = timer;
        dispatch_resume(timer);
        return (__bridge_retained void *)obj;
    }
}

void lumen_mac_mouse_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        LumenMacMouseObj *obj = (__bridge_transfer LumenMacMouseObj *)handle;
        atomic_store_explicit(&obj->_stopped, YES, memory_order_release);
        id globalToken = nil;
        id localToken = nil;
        os_unfair_lock_lock(&obj->_lock);
        obj->_cb = NULL;
        obj->_ctx = NULL;
        globalToken = obj.globalMonitorToken;
        localToken = obj.localMonitorToken;
        obj.globalMonitorToken = nil;
        obj.localMonitorToken = nil;
        os_unfair_lock_unlock(&obj->_lock);
        if (obj.timer) {
            dispatch_source_cancel(obj.timer);
            obj.timer = nil;
        }
        dispatch_sync(obj.queue, ^{});
        if (globalToken || localToken) {
            void (^cleanup)(void) = ^{
                if (globalToken) [NSEvent removeMonitor:globalToken];
                if (localToken) [NSEvent removeMonitor:localToken];
            };
            if ([NSThread isMainThread] || !(NSApp != nil && [NSApp isRunning])) {
                cleanup();
            } else {
                dispatch_async(dispatch_get_main_queue(), cleanup);
            }
        }
    }
}
