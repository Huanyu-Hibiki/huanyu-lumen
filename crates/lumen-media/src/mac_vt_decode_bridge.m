// Native macOS VideoToolbox NV12 BT.709 decoder and AVFoundation lossless
// passthrough MP4 concatenator (split from encoder bridge to stay <= 400 lines).

#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdint.h>
#include <string.h>

#import "mac_vt_common.h"

@interface LumenVtDecoderObj : NSObject
@property (nonatomic, strong) AVURLAsset *asset;
@property (nonatomic, strong) AVAssetTrack *videoTrack;
@property (nonatomic, strong) AVAssetReader *reader;
@property (nonatomic, strong) AVAssetReaderTrackOutput *output;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@property (nonatomic, assign) int64_t durationUs;
@end

@implementation LumenVtDecoderObj
@end

static BOOL start_reader_at(LumenVtDecoderObj *obj, int64_t start_us, char *err_buf, size_t err_cap) {
    if (obj.reader) {
        [obj.reader cancelReading];
        obj.reader = nil;
        obj.output = nil;
    }
    NSError *error = nil;
    AVAssetReader *reader = [AVAssetReader assetReaderWithAsset:obj.asset error:&error];
    if (!reader || error) {
        lumen_media_write_err(err_buf, err_cap, error.localizedDescription ?: @"failed to create AVAssetReader");
        return NO;
    }
    if (start_us > 0) {
        reader.timeRange = CMTimeRangeMake(CMTimeMake(start_us, 1000000), kCMTimePositiveInfinity);
    }
    NSDictionary *outSettings = @{
        (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
    };
    AVAssetReaderTrackOutput *out = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:obj.videoTrack
                                                                               outputSettings:outSettings];
    out.alwaysCopiesSampleData = NO;
    if (![reader canAddOutput:out]) {
        lumen_media_write_err(err_buf, err_cap, @"AVAssetReader cannot add NV12 video track output");
        return NO;
    }
    [reader addOutput:out];
    if (![reader startReading]) {
        lumen_media_write_err(err_buf, err_cap, reader.error.localizedDescription ?: @"AVAssetReader startReading failed");
        return NO;
    }
    obj.reader = reader;
    obj.output = out;
    return YES;
}

void *lumen_vt_decoder_open(
    const char *path_utf8,
    uint32_t *out_width,
    uint32_t *out_height,
    int64_t *out_duration_us,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!path_utf8) {
            lumen_media_write_err(err_buf, err_cap, @"null path");
            return NULL;
        }
        NSString *path = [NSString stringWithUTF8String:path_utf8];
        if (!path || ![[NSFileManager defaultManager] fileExistsAtPath:path]) {
            lumen_media_write_err(err_buf, err_cap, @"file does not exist");
            return NULL;
        }
        NSURL *url = [NSURL fileURLWithPath:path];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url
                                                options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
        NSArray<AVAssetTrack *> *tracks = [asset tracksWithMediaType:AVMediaTypeVideo];
        if (tracks.count == 0) {
            lumen_media_write_err(err_buf, err_cap, @"no video track in asset");
            return NULL;
        }
        AVAssetTrack *track = tracks[0];
        // Use raw naturalSize (unrotated) to match AVAssetReaderTrackOutput's unrotated
        // CVPixelBuffers and Windows IMFSourceReader; avoids failing on 90/270 deg MP4s.
        CGSize nat = track.naturalSize;
        uint32_t w = (uint32_t)llround(fabs(nat.width));
        uint32_t h = (uint32_t)llround(fabs(nat.height));
        if (w == 0 || h == 0) {
            lumen_media_write_err(err_buf, err_cap, @"video track reported zero dimensions");
            return NULL;
        }
        CMTime dur = asset.duration;
        int64_t dur_us = 0;
        if (CMTIME_IS_NUMERIC(dur)) {
            dur_us = (int64_t)llround(CMTimeGetSeconds(dur) * 1000000.0);
        }

        LumenVtDecoderObj *obj = [[LumenVtDecoderObj alloc] init];
        obj.asset = asset;
        obj.videoTrack = track;
        obj.width = w;
        obj.height = h;
        obj.durationUs = dur_us;
        if (!start_reader_at(obj, 0, err_buf, err_cap)) {
            return NULL;
        }
        if (out_width) *out_width = w;
        if (out_height) *out_height = h;
        if (out_duration_us) *out_duration_us = dur_us;
        return (__bridge_retained void *)obj;
    }
}

static int copy_next_frame(
    LumenVtDecoderObj *obj,
    int64_t *out_pts_us,
    uint8_t *y_dst,
    size_t y_cap,
    uint8_t *uv_dst,
    size_t uv_cap,
    char *err_buf,
    size_t err_cap
) {
    CMSampleBufferRef sbuf = [obj.output copyNextSampleBuffer];
    if (!sbuf) {
        if (obj.reader.status == AVAssetReaderStatusFailed) {
            lumen_media_write_err(err_buf, err_cap, obj.reader.error.localizedDescription ?: @"AVAssetReader failed");
            return -1;
        }
        return 0;
    }
    CMTime pts = CMSampleBufferGetPresentationTimeStamp(sbuf);
    int64_t pts_us = CMTIME_IS_NUMERIC(pts) ? (int64_t)llround(CMTimeGetSeconds(pts) * 1000000.0) : 0;

    CVImageBufferRef img = CMSampleBufferGetImageBuffer(sbuf);
    if (!img) {
        CFRelease(sbuf);
        lumen_media_write_err(err_buf, err_cap, @"CMSampleBuffer contained no CVImageBuffer");
        return -1;
    }
    if (CVPixelBufferLockBaseAddress(img, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        CFRelease(sbuf);
        lumen_media_write_err(err_buf, err_cap, @"CVPixelBufferLockBaseAddress(read) failed");
        return -1;
    }
    size_t w = obj.width;
    size_t h = obj.height;
    size_t uv_h = h / 2;
    size_t actualW = (size_t)CVPixelBufferGetWidth(img);
    size_t actualH = (size_t)CVPixelBufferGetHeight(img);
    size_t planes = (size_t)CVPixelBufferGetPlaneCount(img);
    if (actualW < w || actualH < h || planes < 2) {
        CVPixelBufferUnlockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
        CFRelease(sbuf);
        lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"decoded frame is %zux%zu with %zu planes, expected >= %zux%zu bi-planar", actualW, actualH, planes, w, h]);
        return -1;
    }
    if (y_cap < w * h || uv_cap < w * uv_h) {
        CVPixelBufferUnlockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
        CFRelease(sbuf);
        lumen_media_write_err(err_buf, err_cap, @"caller NV12 destination buffer too small");
        return -1;
    }
    const uint8_t *src_y = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(img, 0);
    size_t src_y_stride = CVPixelBufferGetBytesPerRowOfPlane(img, 0);
    const uint8_t *src_uv = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(img, 1);
    size_t src_uv_stride = CVPixelBufferGetBytesPerRowOfPlane(img, 1);
    if (!src_y || !src_uv || src_y_stride < w || src_uv_stride < w) {
        CVPixelBufferUnlockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
        CFRelease(sbuf);
        lumen_media_write_err(err_buf, err_cap, @"decoded frame plane base address or stride invalid");
        return -1;
    }

    if (src_y_stride == w) {
        memcpy(y_dst, src_y, w * h);
    } else {
        for (size_t row = 0; row < h; row++) {
            memcpy(y_dst + row * w, src_y + row * src_y_stride, w);
        }
    }
    if (src_uv_stride == w) {
        memcpy(uv_dst, src_uv, w * uv_h);
    } else {
        for (size_t row = 0; row < uv_h; row++) {
            memcpy(uv_dst + row * w, src_uv + row * src_uv_stride, w);
        }
    }
    CVPixelBufferUnlockBaseAddress(img, kCVPixelBufferLock_ReadOnly);
    CFRelease(sbuf);

    if (out_pts_us) *out_pts_us = pts_us;
    return 1;
}

int lumen_vt_decoder_read_next(
    void *handle,
    int64_t *out_pts_us,
    uint8_t *y_dst,
    size_t y_cap,
    uint8_t *uv_dst,
    size_t uv_cap,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        LumenVtDecoderObj *obj = (__bridge LumenVtDecoderObj *)handle;
        if (!obj || !obj.output) {
            lumen_media_write_err(err_buf, err_cap, @"invalid decoder handle");
            return -1;
        }
        return copy_next_frame(obj, out_pts_us, y_dst, y_cap, uv_dst, uv_cap, err_buf, err_cap);
    }
}

int lumen_vt_decoder_seek_and_read(
    void *handle,
    int64_t target_us,
    int64_t *out_pts_us,
    uint8_t *y_dst,
    size_t y_cap,
    uint8_t *uv_dst,
    size_t uv_cap,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        LumenVtDecoderObj *obj = (__bridge LumenVtDecoderObj *)handle;
        if (!obj) {
            lumen_media_write_err(err_buf, err_cap, @"invalid decoder handle");
            return -1;
        }
        int64_t clamped = target_us < 0 ? 0 : target_us;
        if (obj.durationUs > 0 && clamped >= obj.durationUs) {
            clamped = obj.durationUs > 20000 ? obj.durationUs - 20000 : 0;
        }
        // Exponential step-back on EOF handles VFR recordings with long static tails.
        const int64_t backoffs[4] = { 0, 100000, 1000000, clamped };
        int rc = 0;
        for (int attempt = 0; attempt < 4; attempt++) {
            int64_t pos = clamped > backoffs[attempt] ? (clamped - backoffs[attempt]) : 0;
            if (!start_reader_at(obj, pos, err_buf, err_cap)) {
                return -1;
            }
            rc = copy_next_frame(obj, out_pts_us, y_dst, y_cap, uv_dst, uv_cap, err_buf, err_cap);
            if (rc != 0 || pos == 0) {
                break;
            }
        }
        return rc;
    }
}

void lumen_vt_decoder_destroy(void *handle) {
    @autoreleasepool {
        if (!handle) return;
        LumenVtDecoderObj *obj = (__bridge_transfer LumenVtDecoderObj *)handle;
        if (obj.reader) {
            [obj.reader cancelReading];
        }
    }
}

int lumen_avf_remux_concat(
    const char *const *paths_utf8,
    size_t path_count,
    const char *out_path_utf8,
    int64_t *out_duration_us,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!paths_utf8 || path_count == 0 || !out_path_utf8) {
            lumen_media_write_err(err_buf, err_cap, @"invalid remux arguments");
            return -1;
        }
        AVMutableComposition *comp = [AVMutableComposition composition];
        AVMutableCompositionTrack *compVideo = nil;
        AVMutableCompositionTrack *compAudio = nil;
        CMTime cursor = kCMTimeZero;
        NSError *error = nil;

        for (size_t i = 0; i < path_count; i++) {
            if (!paths_utf8[i]) {
                lumen_media_write_err(err_buf, err_cap, @"null segment path");
                return -1;
            }
            NSString *p = [NSString stringWithUTF8String:paths_utf8[i]];
            if (!p) {
                lumen_media_write_err(err_buf, err_cap, @"invalid UTF-8 segment path");
                return -1;
            }
            AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:p]
                                                    options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
            NSArray<AVAssetTrack *> *vTracks = [asset tracksWithMediaType:AVMediaTypeVideo];
            if (vTracks.count == 0) {
                lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"segment %zu has no video track", i]);
                return -1;
            }
            AVAssetTrack *vt = vTracks[0];
            if (!compVideo) {
                compVideo = [comp addMutableTrackWithMediaType:AVMediaTypeVideo
                                              preferredTrackID:kCMPersistentTrackID_Invalid];
            }
            CMTime segDur = CMTIME_IS_NUMERIC(vt.timeRange.duration) && CMTimeGetSeconds(vt.timeRange.duration) > 0
                ? vt.timeRange.duration
                : asset.duration;
            CMTimeRange vRange = CMTimeRangeMake(kCMTimeZero, segDur);
            if (![compVideo insertTimeRange:vRange ofTrack:vt atTime:cursor error:&error]) {
                lumen_media_write_err(err_buf, err_cap, error.localizedDescription ?: @"failed to insert video segment");
                return -1;
            }
            NSArray<AVAssetTrack *> *aTracks = [asset tracksWithMediaType:AVMediaTypeAudio];
            if (aTracks.count > 0) {
                if (!compAudio) {
                    compAudio = [comp addMutableTrackWithMediaType:AVMediaTypeAudio
                                                  preferredTrackID:kCMPersistentTrackID_Invalid];
                }
                AVAssetTrack *at = aTracks[0];
                CMTime aDur = CMTIME_IS_NUMERIC(at.timeRange.duration) && CMTimeCompare(at.timeRange.duration, segDur) < 0
                    ? at.timeRange.duration
                    : segDur;
                CMTimeRange aRange = CMTimeRangeMake(kCMTimeZero, aDur);
                if (![compAudio insertTimeRange:aRange ofTrack:at atTime:cursor error:&error]) {
                    lumen_media_write_err(err_buf, err_cap, error.localizedDescription ?: @"failed to insert audio segment");
                    return -1;
                }
            }
            cursor = CMTimeAdd(cursor, segDur);
        }

        NSString *outPath = [NSString stringWithUTF8String:out_path_utf8];
        if (!outPath) {
            lumen_media_write_err(err_buf, err_cap, @"invalid UTF-8 remux output path");
            return -1;
        }
        NSURL *outUrl = [NSURL fileURLWithPath:outPath];
        [[NSFileManager defaultManager] removeItemAtURL:outUrl error:nil];

        AVAssetExportSession *session =
            [AVAssetExportSession exportSessionWithAsset:comp presetName:AVAssetExportPresetPassthrough];
        if (!session) {
            lumen_media_write_err(err_buf, err_cap, @"failed to create AVAssetExportSession(Passthrough)");
            return -1;
        }
        session.outputURL = outUrl;
        session.outputFileType = AVFileTypeMPEG4;
        session.shouldOptimizeForNetworkUse = YES;

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [session exportAsynchronouslyWithCompletionHandler:^{
            dispatch_semaphore_signal(sem);
        }];
        // Progress-aware stall detection: tolerates long 2-hour passthrough remuxes while
        // still failing if AVAssetExportSession stops making progress for 120s.
        float lastProgress = -1.0f;
        int stalledTicks = 0;
        while (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC)) != 0) {
            float prog = session.progress;
            if (prog > lastProgress + 1e-4f) {
                lastProgress = prog;
                stalledTicks = 0;
            } else if (++stalledTicks >= 60) {
                [session cancelExport];
                lumen_media_write_err(err_buf, err_cap, @"AVAssetExportSession stalled with no progress for 120s");
                return -1;
            }
        }
        if (session.status != AVAssetExportSessionStatusCompleted) {
            lumen_media_write_err(err_buf, err_cap, session.error.localizedDescription ?: @"AVAssetExportSession failed");
            return -1;
        }
        if (out_duration_us) {
            *out_duration_us = CMTIME_IS_NUMERIC(cursor)
                ? (int64_t)llround(CMTimeGetSeconds(cursor) * 1000000.0)
                : 0;
        }
        return 0;
    }
}
