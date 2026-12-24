// Shared internal Objective-C helpers for macOS capture, input, AX, and Vision bridges.

#ifndef LUMEN_MAC_CAPTURE_COMMON_H
#define LUMEN_MAC_CAPTURE_COMMON_H

#import <Foundation/Foundation.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

static inline void lumen_cap_copy_cstr(char *dst, size_t cap, NSString *src, const char *fallback) {
    if (!dst || cap == 0) return;
    const char *utf8 = src ? [src UTF8String] : fallback;
    if (!utf8) utf8 = fallback ? fallback : "";
    size_t n = strlen(utf8);
    if (n >= cap) {
        n = cap - 1;
        // Back up past UTF-8 continuation bytes (10xxxxxx) so multi-byte CJK text is never split.
        while (n > 0 && ((unsigned char)utf8[n] & 0xC0) == 0x80) {
            n--;
        }
    }
    memcpy(dst, utf8, n);
    dst[n] = '\0';
}

#endif // LUMEN_MAC_CAPTURE_COMMON_H
