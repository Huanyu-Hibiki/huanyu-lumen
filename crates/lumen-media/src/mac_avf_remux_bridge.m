// Native macOS AVFoundation lossless passthrough MP4 concatenator (split from
// `mac_vt_decode_bridge.m` so every source file stays <= 400 lines).

#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <Foundation/Foundation.h>
#include <stdint.h>

#import "mac_vt_common.h"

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
            *out_duration_us = lumen_cmtime_to_us(cursor);
        }
        return 0;
    }
}
