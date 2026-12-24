// Native macOS Vision OCR (VNRecognizeTextRequest), CoreText test renderer,
// and NSWindow capture exclusion (NSWindowSharingNone / ReadOnly).

#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <Foundation/Foundation.h>
#import <Vision/Vision.h>
#include <stdint.h>

#import "mac_capture_common.h"

int lumen_mac_vision_ocr_gray8(
    uint32_t width,
    uint32_t height,
    const uint8_t *gray,
    void (*on_line)(void *ctx, const char *utf8),
    void *ctx,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!gray || !on_line || width == 0 || height == 0) {
            lumen_cap_copy_cstr(err_buf, err_cap, @"invalid Vision OCR input buffer", "invalid input");
            return -1;
        }
        size_t len = (size_t)width * (size_t)height;
        CFDataRef data = CFDataCreate(NULL, gray, (CFIndex)len);
        if (!data) {
            lumen_cap_copy_cstr(err_buf, err_cap, @"CFDataCreate failed", "CFDataCreate failed");
            return -1;
        }
        CGDataProviderRef provider = CGDataProviderCreateWithCFData(data);
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
        CGImageRef img = CGImageCreate(
            width,
            height,
            8,
            8,
            width,
            cs,
            kCGBitmapByteOrderDefault | kCGImageAlphaNone,
            provider,
            NULL,
            true,
            kCGRenderingIntentDefault
        );
        CGColorSpaceRelease(cs);
        CGDataProviderRelease(provider);
        CFRelease(data);
        if (!img) {
            lumen_cap_copy_cstr(err_buf, err_cap, @"CGImageCreate failed for gray8 buffer", "CGImageCreate failed");
            return -1;
        }

        VNRecognizeTextRequest *req = [[VNRecognizeTextRequest alloc] init];
        req.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
        req.usesLanguageCorrection = YES;
        req.recognitionLanguages = @[@"zh-Hans", @"en-US"];

        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:img options:@{}];
        NSError *err = nil;
        BOOL ok = [handler performRequests:@[req] error:&err];
        CGImageRelease(img);
        if (!ok) {
            lumen_cap_copy_cstr(err_buf, err_cap, err.localizedDescription, "VNImageRequestHandler failed");
            return -1;
        }
        for (VNRecognizedTextObservation *obs in req.results) {
            NSArray<VNRecognizedText *> *cands = [obs topCandidates:1];
            VNRecognizedText *top = cands.firstObject;
            NSString *trimmed = [top.string stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
            if (trimmed.length > 0) {
                const char *utf8 = [trimmed UTF8String];
                if (utf8) on_line(ctx, utf8);
            }
        }
        return 0;
    }
}

int lumen_mac_render_text_gray8(uint32_t width, uint32_t height, const char *utf8_text, uint8_t *out_gray) {
    @autoreleasepool {
        if (!utf8_text || !out_gray || width == 0 || height == 0) return -1;
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
        CGContextRef cg = CGBitmapContextCreate(out_gray, width, height, 8, width, cs, (CGBitmapInfo)kCGImageAlphaNone);
        CGColorSpaceRelease(cs);
        if (!cg) return -1;

        CGContextSetGrayFillColor(cg, 1.0, 1.0);
        CGContextFillRect(cg, CGRectMake(0, 0, width, height));

        NSString *text = [NSString stringWithUTF8String:utf8_text] ?: @"";
        CTFontRef font = CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, 42.0, NULL);
        if (!font) {
            font = CTFontCreateWithName(CFSTR("Helvetica"), 42.0, NULL);
        }
        CGColorRef black = CGColorCreateGenericGray(0.0, 1.0);
        NSDictionary *attrs = @{
            (__bridge NSString *)kCTFontAttributeName: (__bridge id)font,
            (__bridge NSString *)kCTForegroundColorAttributeName: (__bridge id)black,
        };
        NSAttributedString *attrStr = [[NSAttributedString alloc] initWithString:text attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)attrStr);
        CGContextSetTextMatrix(cg, CGAffineTransformIdentity);
        CGContextSetTextPosition(cg, 28.0, (CGFloat)height * 0.38);
        CTLineDraw(line, cg);

        CFRelease(line);
        CGColorRelease(black);
        CFRelease(font);
        CGContextRelease(cg);
        return 0;
    }
}

static BOOL run_win_block_on_main(void (^block)(void)) {
    if ([NSThread isMainThread]) {
        block();
        return YES;
    }
    if (NSApp != nil && [NSApp isRunning]) {
        dispatch_sync(dispatch_get_main_queue(), block);
        return YES;
    }
    // Never touch AppKit NSWindow off the main thread when the runloop is absent.
    return NO;
}

int lumen_mac_set_window_excluded(void *ns_window_ptr, int32_t excluded) {
    if (!ns_window_ptr) return -1;
    @autoreleasepool {
        __block int rc = 0;
        BOOL ran = run_win_block_on_main(^{
            NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
            if (!win) {
                rc = -1;
                return;
            }
            [win setSharingType:(excluded ? NSWindowSharingNone : NSWindowSharingReadOnly)];
        });
        return ran ? rc : -1;
    }
}

int lumen_mac_is_window_excluded(void *ns_window_ptr, int32_t *out_excluded) {
    if (!ns_window_ptr || !out_excluded) return -1;
    @autoreleasepool {
        __block int32_t result = 0;
        BOOL ran = run_win_block_on_main(^{
            NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
            if (win) {
                result = ([win sharingType] == NSWindowSharingNone) ? 1 : 0;
            }
        });
        if (!ran) return -1;
        *out_excluded = result;
        return 0;
    }
}
