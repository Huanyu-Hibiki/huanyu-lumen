// Shared internal Objective-C helpers for macOS VideoToolbox & AVFoundation bridges.

#ifndef LUMEN_MAC_VT_COMMON_H
#define LUMEN_MAC_VT_COMMON_H

#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static inline void lumen_media_write_err(char *buf, size_t cap, NSString *msg) {
    if (!buf || cap == 0) return;
    const char *utf8 = msg ? [msg UTF8String] : "unknown AVFoundation error";
    if (!utf8) utf8 = "unknown AVFoundation error";
    size_t n = strlen(utf8);
    if (n >= cap) {
        n = cap - 1;
        while (n > 0 && ((unsigned char)utf8[n] & 0xC0) == 0x80) {
            n--;
        }
    }
    memcpy(buf, utf8, n);
    buf[n] = '\0';
}

static inline double lumen_vt_monotonic_secs(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

/// 0 = writer failed (err set), 1 = ready, 2 = not ready within the live-capture
/// budget (only when `realtime`): the caller drops the sample instead of
/// blocking the capture thread for up to 30 s.
static inline int lumen_vt_wait_ready(
    AVAssetWriterInput *input,
    AVAssetWriter *writer,
    AVAssetWriterInput *other,
    const char *tag,
    BOOL realtime,
    char *err,
    size_t cap
) {
    double start_s = lumen_vt_monotonic_secs();
    double budget_s = realtime ? 0.020 : 30.0;
    useconds_t sleep_us = realtime ? 200 : 1000;
    while (!input.readyForMoreMediaData) {
        if (writer.status == AVAssetWriterStatusFailed || writer.status == AVAssetWriterStatusCancelled) {
            lumen_media_write_err(err, cap, writer.error.localizedDescription ?: @"AVAssetWriter failed while waiting for ready");
            return 0;
        }
        if (lumen_vt_monotonic_secs() - start_s >= budget_s) {
            if (realtime) return 2;
            lumen_media_write_err(err, cap, [NSString stringWithFormat:@"timed out waiting for %s readyForMoreMediaData (status=%ld, otherReady=%d)",
                                             tag, (long)writer.status, other ? (int)other.readyForMoreMediaData : -1]);
            return 0;
        }
        usleep(sleep_us);
    }
    return 1;
}

/// `CMTime` → whole microseconds with integer arithmetic (TimeUs 铁律: no f64 seconds).
static inline int64_t lumen_cmtime_to_us(CMTime t) {
    if (!CMTIME_IS_NUMERIC(t)) return 0;
    CMTime us = CMTimeConvertScale(t, 1000000, kCMTimeRoundingMethod_Default);
    if (us.timescale == 1000000 && CMTIME_IS_NUMERIC(us)) return us.value;
    return (int64_t)llround((double)t.value * 1000000.0 / (double)t.timescale);
}

#endif // LUMEN_MAC_VT_COMMON_H
