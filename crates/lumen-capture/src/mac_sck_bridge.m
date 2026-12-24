// Native macOS ScreenCaptureKit video + system audio capture bridge (M3-2 slice ④).

#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <mach/mach_time.h>
#include <os/lock.h>
#include <stdatomic.h>
#include <stdint.h>
#include <string.h>

#import "mac_capture_common.h"
#import "mac_sck_audio.h"
#import "mac_sck_filter.h"

static inline void sck_write_err(char *buf, size_t cap, NSString *msg) {
    lumen_cap_copy_cstr(buf, cap, msg, "unknown ScreenCaptureKit error");
}

int lumen_mac_sck_preflight(void) {
    return CGPreflightScreenCaptureAccess() ? 1 : 0;
}

typedef void (*LumenMacVideoCb)(
    void *ctx,
    const uint8_t *data,
    size_t len,
    uint32_t width,
    uint32_t height,
    int32_t is_nv12,
    uint64_t ticks
);

typedef void (*LumenMacAudioCb)(
    void *ctx,
    const int16_t *pcm_stereo,
    size_t frame_count,
    uint32_t sample_rate,
    uint64_t ticks
);

typedef void (*LumenMacErrCb)(void *ctx, const char *utf8_err);

@interface LumenSckStreamObj : NSObject <SCStreamOutput, SCStreamDelegate> {
@public
    os_unfair_lock _cbLock;
    LumenMacVideoCb _videoCb;
    LumenMacAudioCb _audioCb;
    LumenMacErrCb _errCb;
    void *_ctx;
    _Atomic BOOL _stopped;
}
@property (nonatomic, strong) SCStream *stream;
@property (nonatomic, strong) dispatch_queue_t videoQueue;
@property (nonatomic, strong) dispatch_queue_t audioQueue;
@property (nonatomic, strong) NSMutableData *videoScratch;
@property (nonatomic, strong) NSMutableData *audioScratch;
@property (nonatomic, strong) NSMutableData *ablScratch;
@end

@implementation LumenSckStreamObj

- (instancetype)init {
    self = [super init];
    if (self) {
        _cbLock = OS_UNFAIR_LOCK_INIT;
        dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_autorelease_frequency(
            DISPATCH_QUEUE_SERIAL,
            DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM
        );
        _videoQueue = dispatch_queue_create("huanyu.lumen.sck_video", attr);
        _audioQueue = dispatch_queue_create("huanyu.lumen.sck_audio", attr);
        _videoScratch = [[NSMutableData alloc] init];
        _audioScratch = [[NSMutableData alloc] init];
        _ablScratch = [[NSMutableData alloc] init];
        atomic_init(&_stopped, NO);
    }
    return self;
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    (void)stream;
    if (atomic_load_explicit(&_stopped, memory_order_acquire)) return;
    if (!error) return;
    const char *msg = [error.localizedDescription UTF8String] ?: "SCStream stopped with error";
    // Hold _cbLock across the non-blocking Rust callback so stop() cannot free _ctx mid-call.
    os_unfair_lock_lock(&_cbLock);
    if (!atomic_load_explicit(&_stopped, memory_order_relaxed) && _errCb && _ctx) {
        _errCb(_ctx, msg);
    }
    os_unfair_lock_unlock(&_cbLock);
}

- (void)stream:(SCStream *)stream
didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
        ofType:(SCStreamOutputType)type {
    (void)stream;
    if (atomic_load_explicit(&_stopped, memory_order_acquire)) return;
    if (!sampleBuffer || !CMSampleBufferIsValid(sampleBuffer) || !CMSampleBufferDataIsReady(sampleBuffer)) {
        return;
    }
    if (type == SCStreamOutputTypeScreen) {
        [self handleVideoSample:sampleBuffer];
    } else if (type == SCStreamOutputTypeAudio) {
        [self handleAudioSample:sampleBuffer];
    }
}

- (void)dispatchVideo:(const uint8_t *)data len:(size_t)len w:(uint32_t)w h:(uint32_t)h isNv12:(int32_t)isNv12 ticks:(uint64_t)ticks {
    // Safety: handleVideoSample runs exclusively on serial `videoQueue`, and
    // sck_teardown_obj clears `_ctx` and drains `videoQueue` with dispatch_sync
    // before returning to Rust, so invoking outside `_cbLock` cannot UAF `_ctx`
    // and prevents slow frame copies from stalling stop().
    LumenMacVideoCb cb = NULL;
    void *ctx = NULL;
    os_unfair_lock_lock(&_cbLock);
    if (!atomic_load_explicit(&_stopped, memory_order_relaxed)) {
        cb = _videoCb;
        ctx = _ctx;
    }
    os_unfair_lock_unlock(&_cbLock);
    if (cb && ctx) {
        cb(ctx, data, len, w, h, isNv12, ticks);
    }
}

- (void)dispatchAudio:(const int16_t *)pcm frames:(size_t)frames rate:(uint32_t)rate ticks:(uint64_t)ticks {
    // Same lifetime guarantee via serial `audioQueue` drained in sck_teardown_obj.
    LumenMacAudioCb cb = NULL;
    void *ctx = NULL;
    os_unfair_lock_lock(&_cbLock);
    if (!atomic_load_explicit(&_stopped, memory_order_relaxed)) {
        cb = _audioCb;
        ctx = _ctx;
    }
    os_unfair_lock_unlock(&_cbLock);
    if (cb && ctx) {
        cb(ctx, pcm, frames, rate, ticks);
    }
}

- (void)handleVideoSample:(CMSampleBufferRef)sampleBuffer {
    CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, false);
    if (attachments && CFArrayGetCount(attachments) > 0) {
        CFDictionaryRef dict = (CFDictionaryRef)CFArrayGetValueAtIndex(attachments, 0);
        if (dict) {
            NSNumber *status = (__bridge NSNumber *)CFDictionaryGetValue(
                dict,
                (__bridge const void *)SCStreamFrameInfoStatus
            );
            if (status && status.integerValue != SCFrameStatusComplete) {
                return;
            }
        }
    }
    CVPixelBufferRef pb = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (!pb) return;
    uint64_t ticks = mach_continuous_time();
    if (CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        return;
    }
    OSType fmt = CVPixelBufferGetPixelFormatType(pb);
    uint32_t w = ((uint32_t)CVPixelBufferGetWidth(pb)) & ~1u;
    uint32_t h = ((uint32_t)CVPixelBufferGetHeight(pb)) & ~1u;
    if (w == 0 || h == 0) {
        CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        return;
    }
    size_t planes = CVPixelBufferGetPlaneCount(pb);
    if ((fmt == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange ||
         fmt == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) &&
        planes >= 2) {
        const uint8_t *ySrc = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 0);
        size_t yStride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
        const uint8_t *uvSrc = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 1);
        size_t uvStride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
        if (ySrc && uvSrc && yStride >= w && uvStride >= w) {
            size_t yLen = (size_t)w * (size_t)h;
            size_t uvLen = (size_t)w * (size_t)(h / 2);
            size_t total = yLen + uvLen;
            if (_videoScratch.length != total) {
                [_videoScratch setLength:total];
            }
            uint8_t *dst = (uint8_t *)_videoScratch.mutableBytes;
            for (uint32_t row = 0; row < h; row++) {
                memcpy(dst + (size_t)row * w, ySrc + (size_t)row * yStride, w);
            }
            uint8_t *uvDst = dst + yLen;
            for (uint32_t row = 0; row < h / 2; row++) {
                memcpy(uvDst + (size_t)row * w, uvSrc + (size_t)row * uvStride, w);
            }
            [self dispatchVideo:dst len:total w:w h:h isNv12:1 ticks:ticks];
        }
    } else if (fmt == kCVPixelFormatType_32BGRA) {
        const uint8_t *src = (const uint8_t *)CVPixelBufferGetBaseAddress(pb);
        size_t stride = CVPixelBufferGetBytesPerRow(pb);
        size_t rowBytes = (size_t)w * 4;
        if (src && stride >= rowBytes) {
            size_t total = rowBytes * (size_t)h;
            if (_videoScratch.length != total) {
                [_videoScratch setLength:total];
            }
            uint8_t *dst = (uint8_t *)_videoScratch.mutableBytes;
            for (uint32_t row = 0; row < h; row++) {
                memcpy(dst + (size_t)row * rowBytes, src + (size_t)row * stride, rowBytes);
            }
            [self dispatchVideo:dst len:total w:w h:h isNv12:0 ticks:ticks];
        }
    }
    CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
}

- (void)handleAudioSample:(CMSampleBufferRef)sampleBuffer {
    uint64_t ticks = mach_continuous_time();
    uint32_t rate = 0;
    size_t n = lumen_sck_extract_audio_s16(sampleBuffer, _ablScratch, _audioScratch, &rate);
    if (n > 0 && rate > 0) {
        [self dispatchAudio:(const int16_t *)_audioScratch.bytes frames:n rate:rate ticks:ticks];
    }
}

@end

static void sck_teardown_obj(LumenSckStreamObj *obj) {
    atomic_store_explicit(&obj->_stopped, YES, memory_order_release);
    os_unfair_lock_lock(&obj->_cbLock);
    obj->_videoCb = NULL;
    obj->_audioCb = NULL;
    obj->_errCb = NULL;
    obj->_ctx = NULL;
    os_unfair_lock_unlock(&obj->_cbLock);

    SCStream *stream = obj.stream;
    if (stream) {
        dispatch_semaphore_t stopSem = dispatch_semaphore_create(0);
        [stream stopCaptureWithCompletionHandler:^(NSError *err) {
            (void)err;
            dispatch_semaphore_signal(stopSem);
        }];
        dispatch_semaphore_wait(stopSem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
        obj.stream = nil;
    }
    dispatch_sync(obj.videoQueue, ^{});
    dispatch_sync(obj.audioQueue, ^{});
}

void *lumen_mac_sck_start(
    uint32_t fps,
    const uint32_t *excluded_pids,
    size_t excluded_pid_count,
    int32_t capture_audio,
    int32_t target_kind,
    uint32_t target_id,
    int32_t rx,
    int32_t ry,
    uint32_t rw,
    uint32_t rh,
    LumenMacVideoCb video_cb,
    LumenMacAudioCb audio_cb,
    LumenMacErrCb err_cb,
    void *ctx,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!CGPreflightScreenCaptureAccess()) {
            sck_write_err(err_buf, err_cap, @"screen recording permission not granted");
            return NULL;
        }
        __block SCShareableContent *content = nil;
        __block NSError *contentErr = nil;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO
                                                   onScreenWindowsOnly:YES
                                                     completionHandler:^(SCShareableContent *sc, NSError *err) {
            content = sc;
            contentErr = err;
            dispatch_semaphore_signal(sem);
        }];
        if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
            sck_write_err(err_buf, err_cap, @"timed out fetching SCShareableContent");
            return NULL;
        }
        if (!content || content.displays.count == 0) {
            sck_write_err(err_buf, err_cap, contentErr.localizedDescription ?: @"no shareable display found");
            return NULL;
        }

        uint32_t safeFps = fps > 0 ? fps : 30;
        SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
        cfg.minimumFrameInterval = CMTimeMake(1, (int32_t)safeFps);
        cfg.queueDepth = 5;
        cfg.showsCursor = NO;
        cfg.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
        if (capture_audio != 0) {
            cfg.capturesAudio = YES;
            cfg.sampleRate = 48000;
            cfg.channelCount = 2;
            cfg.excludesCurrentProcessAudio = YES;
        }

        SCContentFilter *filter = lumen_sck_build_filter_and_config(
            content, excluded_pids, excluded_pid_count,
            target_kind, target_id, rx, ry, rw, rh,
            cfg, err_buf, err_cap
        );
        if (!filter) {
            return NULL;
        }

        LumenSckStreamObj *obj = [[LumenSckStreamObj alloc] init];
        obj->_videoCb = video_cb;
        obj->_audioCb = audio_cb;
        obj->_errCb = err_cb;
        obj->_ctx = ctx;

        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:obj];
        NSError *addErr = nil;
        if (![stream addStreamOutput:obj type:SCStreamOutputTypeScreen sampleHandlerQueue:obj.videoQueue error:&addErr]) {
            sck_write_err(err_buf, err_cap, addErr.localizedDescription ?: @"failed to add SCStream screen output");
            return NULL;
        }
        if (capture_audio != 0) {
            if (![stream addStreamOutput:obj type:SCStreamOutputTypeAudio sampleHandlerQueue:obj.audioQueue error:&addErr]) {
                sck_write_err(err_buf, err_cap, addErr.localizedDescription ?: @"failed to add SCStream audio output");
                return NULL;
            }
        }
        obj.stream = stream;

        __block NSError *startErr = nil;
        dispatch_semaphore_t startSem = dispatch_semaphore_create(0);
        [stream startCaptureWithCompletionHandler:^(NSError *err) {
            startErr = err;
            dispatch_semaphore_signal(startSem);
        }];
        if (dispatch_semaphore_wait(startSem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
            sck_teardown_obj(obj);
            sck_write_err(err_buf, err_cap, @"timed out starting SCStream capture");
            return NULL;
        }
        if (startErr) {
            sck_teardown_obj(obj);
            sck_write_err(err_buf, err_cap, startErr.localizedDescription ?: @"SCStream start failed");
            return NULL;
        }
        return (__bridge_retained void *)obj;
    }
}

void lumen_mac_sck_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        LumenSckStreamObj *obj = (__bridge_transfer LumenSckStreamObj *)handle;
        sck_teardown_obj(obj);
    }
}
