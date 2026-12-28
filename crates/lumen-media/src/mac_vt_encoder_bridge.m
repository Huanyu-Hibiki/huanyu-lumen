// Native macOS VideoToolbox / AVFoundation hardware H.264+AAC encoder (M3-2 slice ②).

#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <VideoToolbox/VideoToolbox.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#import "mac_vt_common.h"

@interface LumenVtEncoderObj : NSObject
@property (nonatomic, strong) AVAssetWriter *writer;
@property (nonatomic, strong) AVAssetWriterInput *videoInput, *audioInput;
@property (nonatomic, strong) AVAssetWriterInputPixelBufferAdaptor *adaptor;
@property (nonatomic, assign) CMAudioFormatDescriptionRef audioFmtDesc;
@property (nonatomic, assign) uint32_t width, height, audioSampleRate;
@property (nonatomic, assign) uint16_t audioChannels;
@property (nonatomic, assign) int64_t audioFramesWritten, audioBasePtsUs;
@property (nonatomic, assign) BOOL hasAudioBasePts, sessionStarted, finalized, realtime, audioFinished;
@end

@implementation LumenVtEncoderObj
- (void)dealloc {
    if (_audioFmtDesc) {
        CFRelease(_audioFmtDesc);
        _audioFmtDesc = NULL;
    }
}
@end

void *lumen_vt_encoder_create(
    const char *path_utf8,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint32_t bitrate_bps,
    int has_audio,
    uint32_t audio_sample_rate,
    uint16_t audio_channels,
    uint32_t audio_bitrate_bps,
    int realtime,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!path_utf8 || width < 2 || height < 2 || (width & 1) != 0 || (height & 1) != 0 || fps == 0)
            return lumen_media_write_err(err_buf, err_cap, @"invalid encoder parameters (even dimensions >= 2x2 and fps > 0 required)"), NULL;
        NSString *path = [NSString stringWithUTF8String:path_utf8];
        if (!path) {
            lumen_media_write_err(err_buf, err_cap, @"invalid UTF-8 output path");
            return NULL;
        }
        NSURL *url = [NSURL fileURLWithPath:path];
        [[NSFileManager defaultManager] removeItemAtURL:url error:nil];

        NSError *error = nil;
        AVAssetWriter *writer = [AVAssetWriter assetWriterWithURL:url fileType:AVFileTypeMPEG4 error:&error];
        if (!writer || error) {
            lumen_media_write_err(err_buf, err_cap, error.localizedDescription ?: @"failed to create AVAssetWriter");
            return NULL;
        }
        writer.shouldOptimizeForNetworkUse = YES;

        NSDictionary *compProps = @{
            AVVideoAverageBitRateKey: @(bitrate_bps),
            AVVideoMaxKeyFrameIntervalKey: @(fps),
            AVVideoAllowFrameReorderingKey: @NO,
            AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
            AVVideoExpectedSourceFrameRateKey: @(fps),
        };
        NSDictionary *colorProps = @{
            AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
            AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
            AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
        };
        NSDictionary *videoSettings = @{
            AVVideoCodecKey: AVVideoCodecTypeH264,
            AVVideoWidthKey: @(width),
            AVVideoHeightKey: @(height),
            AVVideoCompressionPropertiesKey: compProps,
            AVVideoColorPropertiesKey: colorProps,
        };
        AVAssetWriterInput *vInput = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo
                                                                        outputSettings:videoSettings];
        // Synchronous single-thread video+audio push: wait_ready honors hardware backpressure.
        vInput.expectsMediaDataInRealTime = realtime ? YES : NO;
        if (![writer canAddInput:vInput]) {
            lumen_media_write_err(err_buf, err_cap, @"AVAssetWriter cannot add H.264 video input");
            return NULL;
        }
        [writer addInput:vInput];

        NSDictionary *pbAttrs = @{
            (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
            (NSString *)kCVPixelBufferWidthKey: @(width),
            (NSString *)kCVPixelBufferHeightKey: @(height),
            (NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{},
        };
        AVAssetWriterInputPixelBufferAdaptor *adaptor =
            [AVAssetWriterInputPixelBufferAdaptor assetWriterInputPixelBufferAdaptorWithAssetWriterInput:vInput
                                                                             sourcePixelBufferAttributes:pbAttrs];

        AVAssetWriterInput *aInput = nil;
        CMAudioFormatDescriptionRef aFmt = NULL;
        if (has_audio) {
            NSDictionary *audioSettings = @{
                AVFormatIDKey: @(kAudioFormatMPEG4AAC),
                AVSampleRateKey: @(audio_sample_rate),
                AVNumberOfChannelsKey: @(audio_channels),
                AVEncoderBitRateKey: @(audio_bitrate_bps),
            };
            aInput = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeAudio
                                                        outputSettings:audioSettings];
            aInput.expectsMediaDataInRealTime = realtime ? YES : NO;
            if (![writer canAddInput:aInput]) {
                lumen_media_write_err(err_buf, err_cap, @"AVAssetWriter cannot add AAC audio input");
                return NULL;
            }
            [writer addInput:aInput];

            AudioStreamBasicDescription asbd = {0};
            asbd.mSampleRate = (Float64)audio_sample_rate;
            asbd.mFormatID = kAudioFormatLinearPCM;
            asbd.mFormatFlags = kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked;
            asbd.mBitsPerChannel = 16;
            asbd.mChannelsPerFrame = audio_channels;
            asbd.mFramesPerPacket = 1;
            asbd.mBytesPerFrame = (UInt32)(audio_channels * 2);
            asbd.mBytesPerPacket = asbd.mBytesPerFrame;
            OSStatus st = CMAudioFormatDescriptionCreate(
                kCFAllocatorDefault, &asbd, 0, NULL, 0, NULL, NULL, &aFmt);
            if (st != noErr || !aFmt) {
                lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"CMAudioFormatDescriptionCreate failed (%d)", (int)st]);
                return NULL;
            }
        }

        if (![writer startWriting]) {
            if (aFmt) CFRelease(aFmt);
            lumen_media_write_err(err_buf, err_cap, writer.error.localizedDescription ?: @"AVAssetWriter startWriting failed");
            return NULL;
        }
        [writer startSessionAtSourceTime:kCMTimeZero];

        LumenVtEncoderObj *obj = [[LumenVtEncoderObj alloc] init];
        obj.writer = writer; obj.videoInput = vInput; obj.adaptor = adaptor; obj.audioInput = aInput;
        obj.audioFmtDesc = aFmt; obj.width = width; obj.height = height;
        obj.audioSampleRate = audio_sample_rate; obj.audioChannels = audio_channels;
        obj.audioFramesWritten = 0; obj.hasAudioBasePts = NO; obj.audioBasePtsUs = 0;
        obj.sessionStarted = YES; obj.finalized = NO; obj.realtime = realtime ? YES : NO; obj.audioFinished = NO;
        return (__bridge_retained void *)obj;
    }
}

int lumen_vt_encoder_write_frame(
    void *handle,
    int64_t pts_us,
    const uint8_t *nv12,
    size_t nv12_len,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        LumenVtEncoderObj *obj = (__bridge LumenVtEncoderObj *)handle;
        if (!obj || obj.finalized) {
            lumen_media_write_err(err_buf, err_cap, @"encoder handle invalid or finalized");
            return -1;
        }
        if (pts_us < 0) {
            lumen_media_write_err(err_buf, err_cap, @"negative video PTS");
            return -1;
        }
        size_t w = obj.width;
        size_t h = obj.height;
        size_t y_size = w * h;
        size_t uv_h = h / 2;
        size_t expected = y_size + uv_h * w;
        if (!nv12 || nv12_len != expected) {
            lumen_media_write_err(err_buf, err_cap, @"unexpected NV12 frame byte length");
            return -1;
        }
        int vrc = lumen_vt_wait_ready(obj.videoInput, obj.writer, obj.audioInput, "video", obj.realtime, err_buf, err_cap);
        if (vrc != 1) return vrc == 0 ? -1 : 2;   // 0 = writer failed, 2 = dropped (live capture, encoder behind)

        CVPixelBufferRef pb = NULL;
        CVPixelBufferPoolRef pool = obj.adaptor.pixelBufferPool;
        CVReturn cvr = kCVReturnError;
        if (pool) {
            cvr = CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &pb);
        } else {
            NSDictionary *attrs = @{ (NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{} };
            cvr = CVPixelBufferCreate(
                kCFAllocatorDefault,
                obj.width,
                obj.height,
                kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                (__bridge CFDictionaryRef)attrs,
                &pb
            );
        }
        if (cvr != kCVReturnSuccess || !pb) {
            lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"CVPixelBuffer allocation failed (%d)", (int)cvr]);
            return -1;
        }

        CVBufferSetAttachment(pb, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
        CVBufferSetAttachment(pb, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
        CVBufferSetAttachment(pb, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);

        if (CVPixelBufferLockBaseAddress(pb, 0) != kCVReturnSuccess) {
            CVPixelBufferRelease(pb);
            lumen_media_write_err(err_buf, err_cap, @"CVPixelBufferLockBaseAddress failed");
            return -1;
        }
        size_t planes = CVPixelBufferGetPlaneCount(pb);
        uint8_t *dst_y = (planes >= 2) ? (uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 0) : NULL;
        size_t dst_y_stride = (planes >= 2) ? CVPixelBufferGetBytesPerRowOfPlane(pb, 0) : 0;
        size_t dst_y_h = (planes >= 2) ? CVPixelBufferGetHeightOfPlane(pb, 0) : 0;
        uint8_t *dst_uv = (planes >= 2) ? (uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 1) : NULL;
        size_t dst_uv_stride = (planes >= 2) ? CVPixelBufferGetBytesPerRowOfPlane(pb, 1) : 0;
        size_t dst_uv_h = (planes >= 2) ? CVPixelBufferGetHeightOfPlane(pb, 1) : 0;

        if (!dst_y || !dst_uv || dst_y_stride < w || dst_uv_stride < w || dst_y_h < h || dst_uv_h < uv_h) {
            CVPixelBufferUnlockBaseAddress(pb, 0);
            CVPixelBufferRelease(pb);
            lumen_media_write_err(err_buf, err_cap, @"encoder pixel buffer plane geometry invalid");
            return -1;
        }

        const uint8_t *src_y = nv12;
        const uint8_t *src_uv = nv12 + y_size;
        if (dst_y_stride == w) {
            memcpy(dst_y, src_y, y_size);
        } else {
            for (size_t row = 0; row < h; row++) {
                memcpy(dst_y + row * dst_y_stride, src_y + row * w, w);
            }
        }
        if (dst_uv_stride == w) {
            memcpy(dst_uv, src_uv, uv_h * w);
        } else {
            for (size_t row = 0; row < uv_h; row++) {
                memcpy(dst_uv + row * dst_uv_stride, src_uv + row * w, w);
            }
        }
        CVPixelBufferUnlockBaseAddress(pb, 0);

        CMTime pts = CMTimeMake(pts_us, 1000000);
        BOOL ok = [obj.adaptor appendPixelBuffer:pb withPresentationTime:pts];
        CVPixelBufferRelease(pb);
        if (!ok) {
            lumen_media_write_err(err_buf, err_cap, obj.writer.error.localizedDescription ?: @"appendPixelBuffer failed");
            return -1;
        }
        return 0;
    }
}

int lumen_vt_encoder_write_audio(
    void *handle,
    int64_t pts_us,
    const int16_t *pcm_s16,
    size_t sample_count,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        LumenVtEncoderObj *obj = (__bridge LumenVtEncoderObj *)handle;
        if (!obj || obj.finalized || obj.audioFinished || !obj.audioInput || !obj.audioFmtDesc) {
            lumen_media_write_err(err_buf, err_cap, @"audio stream not configured or already finished");
            return -1;
        }
        if (pts_us < 0) {
            lumen_media_write_err(err_buf, err_cap, @"negative audio PTS");
            return -1;
        }
        if (sample_count == 0) return 0;
        if (!pcm_s16 || obj.audioChannels == 0 || (sample_count % obj.audioChannels) != 0) {
            lumen_media_write_err(err_buf, err_cap, @"invalid PCM sample buffer or channel alignment");
            return -1;
        }
        int arc = lumen_vt_wait_ready(obj.audioInput, obj.writer, obj.videoInput, "audio", obj.realtime, err_buf, err_cap);
        if (arc == 2) return 2;   // dropped (live capture, encoder behind)
        if (arc == 0) return -1;

        size_t byte_len = sample_count * sizeof(int16_t);
        CMItemCount num_frames = (CMItemCount)(sample_count / obj.audioChannels);

        CMBlockBufferRef block_buf = NULL;
        OSStatus st = CMBlockBufferCreateWithMemoryBlock(
            kCFAllocatorDefault, NULL, byte_len, kCFAllocatorDefault, NULL,
            0, byte_len, kCMBlockBufferAssureMemoryNowFlag, &block_buf
        );
        if (st != kCMBlockBufferNoErr || !block_buf) {
            lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"CMBlockBufferCreate failed (%d)", (int)st]);
            return -1;
        }
        st = CMBlockBufferReplaceDataBytes(pcm_s16, block_buf, 0, byte_len);
        if (st != kCMBlockBufferNoErr) {
            CFRelease(block_buf);
            lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"CMBlockBufferReplaceDataBytes failed (%d)", (int)st]);
            return -1;
        }

        if (!obj.hasAudioBasePts) {
            obj.hasAudioBasePts = YES;
            obj.audioBasePtsUs = pts_us;
        }
        int64_t expected_us = obj.audioBasePtsUs
            + (int64_t)(((__int128)obj.audioFramesWritten * 1000000 + obj.audioSampleRate / 2) / obj.audioSampleRate);
        CMTime pts;
        if (llabs(pts_us - expected_us) <= 2000) {
            __int128 num = (__int128)obj.audioBasePtsUs * (__int128)obj.audioSampleRate;
            int64_t base_frames = (int64_t)((num >= 0 ? num + 500000 : num - 500000) / 1000000);
            pts = CMTimeMake(base_frames + obj.audioFramesWritten, (int32_t)obj.audioSampleRate);
        } else {
            // Re-anchor sample-rate timescale on explicit gap so subsequent chunks stay drift-free.
            obj.audioBasePtsUs = pts_us;
            obj.audioFramesWritten = 0;
            pts = CMTimeMake(pts_us, 1000000);
        }

        CMSampleBufferRef sbuf = NULL;
        st = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            kCFAllocatorDefault, block_buf, obj.audioFmtDesc, num_frames, pts, NULL, &sbuf
        );
        CFRelease(block_buf);
        if (st != noErr || !sbuf) {
            lumen_media_write_err(err_buf, err_cap, [NSString stringWithFormat:@"CMAudioSampleBufferCreate failed (%d)", (int)st]);
            return -1;
        }
        BOOL ok = [obj.audioInput appendSampleBuffer:sbuf];
        CFRelease(sbuf);
        if (!ok) {
            lumen_media_write_err(err_buf, err_cap, obj.writer.error.localizedDescription ?: @"appendSampleBuffer(audio) failed");
            return -1;
        }
        obj.audioFramesWritten += (int64_t)num_frames;
        return 0;
    }
}

int lumen_vt_encoder_video_ready(void *handle) {
    @autoreleasepool { LumenVtEncoderObj *o = (__bridge LumenVtEncoderObj *)handle; return (o && !o.finalized && o.videoInput.readyForMoreMediaData) ? 1 : 0; }
}
int lumen_vt_encoder_audio_ready(void *handle) {
    @autoreleasepool { LumenVtEncoderObj *o = (__bridge LumenVtEncoderObj *)handle; return (o && !o.finalized && o.audioInput && !o.audioFinished && o.audioInput.readyForMoreMediaData) ? 1 : 0; }
}
int lumen_vt_encoder_finish_audio(void *handle, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        LumenVtEncoderObj *o = (__bridge LumenVtEncoderObj *)handle; (void)err_buf; (void)err_cap;
        if (o && !o.finalized && o.audioInput && !o.audioFinished) { [o.audioInput markAsFinished]; o.audioFinished = YES; }
        return 0;
    }
}

int lumen_vt_encoder_finalize(void *handle, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        if (!handle) return -1;
        LumenVtEncoderObj *obj = (__bridge_transfer LumenVtEncoderObj *)handle;
        if (obj.finalized) return 0;
        obj.finalized = YES;
        [obj.videoInput markAsFinished];
        if (obj.audioInput && !obj.audioFinished) { [obj.audioInput markAsFinished]; obj.audioFinished = YES; }
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [obj.writer finishWritingWithCompletionHandler:^{
            dispatch_semaphore_signal(sem);
        }];
        if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC)) != 0) {
            [obj.writer cancelWriting];
            lumen_media_write_err(err_buf, err_cap, @"AVAssetWriter finishWriting timed out after 30s");
            return -1;
        }
        if (obj.writer.status != AVAssetWriterStatusCompleted) {
            lumen_media_write_err(err_buf, err_cap, obj.writer.error.localizedDescription ?: @"AVAssetWriter finishWriting failed");
            return -1;
        }
        return 0;
    }
}

void lumen_vt_encoder_destroy(void *handle) {
    @autoreleasepool {
        if (!handle) return;
        LumenVtEncoderObj *obj = (__bridge_transfer LumenVtEncoderObj *)handle;
        if (!obj.finalized && obj.writer.status == AVAssetWriterStatusWriting) {
            [obj.writer cancelWriting];
        }
    }
}
