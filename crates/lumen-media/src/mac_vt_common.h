// Shared internal Objective-C helpers for macOS VideoToolbox & AVFoundation bridges.

#ifndef LUMEN_MAC_VT_COMMON_H
#define LUMEN_MAC_VT_COMMON_H

#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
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

static inline BOOL lumen_vt_wait_ready(
    AVAssetWriterInput *input,
    AVAssetWriter *writer,
    AVAssetWriterInput *other,
    const char *tag,
    char *err,
    size_t cap
) {
    int spins = 0;
    while (!input.readyForMoreMediaData) {
        if (writer.status == AVAssetWriterStatusFailed || writer.status == AVAssetWriterStatusCancelled) {
            lumen_media_write_err(err, cap, writer.error.localizedDescription ?: @"AVAssetWriter failed while waiting for ready");
            return NO;
        }
        if (spins++ > 150000) {
            lumen_media_write_err(err, cap, [NSString stringWithFormat:@"timed out waiting for %s readyForMoreMediaData (status=%ld, otherReady=%d)",
                                             tag, (long)writer.status, other ? (int)other.readyForMoreMediaData : -1]);
            return NO;
        }
        usleep(200);
    }
    return YES;
}

#endif // LUMEN_MAC_VT_COMMON_H
