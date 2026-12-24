// Native macOS AVFoundation camera capture bridge (M3-2 slice ④):
// enumerates attached video devices without prompting TCC, and captures
// compact NV12 ('420v') frames via AVCaptureSession + AVCaptureVideoDataOutput.

#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <stdint.h>
#include <string.h>

#import "mac_vt_common.h"

static NSArray<AVCaptureDevice *> *discover_video_devices(void) {
    NSArray<AVCaptureDeviceType> *types = @[
        AVCaptureDeviceTypeBuiltInWideAngleCamera,
        AVCaptureDeviceTypeExternal,
    ];
    AVCaptureDeviceDiscoverySession *session =
        [AVCaptureDeviceDiscoverySession discoverySessionWithDeviceTypes:types
                                                               mediaType:AVMediaTypeVideo
                                                                position:AVCaptureDevicePositionUnspecified];
    return session.devices ?: @[];
}

int lumen_mac_cam_auth_status(void) {
    @autoreleasepool {
        return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
    }
}

int lumen_mac_cam_list(void (*cb)(void *ctx, const char *uid, const char *name), void *ctx) {
    @autoreleasepool {
        if (!cb) return -1;
        NSArray<AVCaptureDevice *> *devices = discover_video_devices();
        for (AVCaptureDevice *dev in devices) {
            const char *uid = [dev.uniqueID UTF8String] ?: "";
            const char *name = [dev.localizedName UTF8String] ?: "";
            cb(ctx, uid, name);
        }
        return 0;
    }
}

@interface LumenMacCamCapture : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
@property (nonatomic, strong) AVCaptureSession *session;
@property (nonatomic, strong) dispatch_queue_t queue;
@property (nonatomic, strong) NSCondition *cond;
@property (nonatomic, strong) NSMutableData *latestFrame;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@property (nonatomic, assign) uint32_t fps;
@property (nonatomic, assign) uint64_t frameSeq;
@property (nonatomic, assign) uint64_t consumedSeq;
@property (nonatomic, assign) BOOL closed;
@end

@implementation LumenMacCamCapture

- (instancetype)init {
    self = [super init];
    if (self) {
        _cond = [[NSCondition alloc] init];
        dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_autorelease_frequency(
            DISPATCH_QUEUE_SERIAL,
            DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM
        );
        _queue = dispatch_queue_create("huanyu.lumen.avf_camera", attr);
    }
    return self;
}

- (void)captureOutput:(AVCaptureOutput *)output
didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
       fromConnection:(AVCaptureConnection *)connection {
    (void)output;
    (void)connection;
    if (!CMSampleBufferIsValid(sampleBuffer) || !CMSampleBufferDataIsReady(sampleBuffer)) {
        return;
    }
    CVPixelBufferRef pb = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (!pb) return;
    if (CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        return;
    }
    size_t planeCount = CVPixelBufferGetPlaneCount(pb);
    uint32_t w = ((uint32_t)CVPixelBufferGetWidth(pb)) & ~1u;
    uint32_t h = ((uint32_t)CVPixelBufferGetHeight(pb)) & ~1u;
    if (planeCount >= 2 && w >= 2 && h >= 2) {
        size_t p0W = CVPixelBufferGetWidthOfPlane(pb, 0);
        size_t p0H = CVPixelBufferGetHeightOfPlane(pb, 0);
        size_t p1H = CVPixelBufferGetHeightOfPlane(pb, 1);
        const uint8_t *ySrc = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 0);
        size_t yStride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
        const uint8_t *uvSrc = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 1);
        size_t uvStride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
        if (ySrc && uvSrc && p0W >= w && p0H >= h && p1H >= (h / 2) && yStride >= w && uvStride >= w) {
            size_t yLen = (size_t)w * (size_t)h;
            size_t uvLen = (size_t)w * (size_t)(h / 2);
            size_t total = yLen + uvLen;
            NSMutableData *buf = [NSMutableData dataWithLength:total];
            uint8_t *dst = (uint8_t *)buf.mutableBytes;
            for (uint32_t row = 0; row < h; row++) {
                memcpy(dst + (size_t)row * w, ySrc + (size_t)row * yStride, w);
            }
            uint8_t *uvDst = dst + yLen;
            for (uint32_t row = 0; row < h / 2; row++) {
                memcpy(uvDst + (size_t)row * w, uvSrc + (size_t)row * uvStride, w);
            }
            [_cond lock];
            if (!_closed) {
                _latestFrame = buf;
                _width = w;
                _height = h;
                _frameSeq += 1;
                [_cond signal];
            }
            [_cond unlock];
        }
    }
    CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
}

@end

void *lumen_mac_cam_open(
    size_t device_index,
    uint32_t *out_w,
    uint32_t *out_h,
    uint32_t *out_fps,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        AVAuthorizationStatus auth = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
        if (auth == AVAuthorizationStatusDenied || auth == AVAuthorizationStatusRestricted) {
            lumen_media_write_err(err_buf, err_cap, @"camera permission denied or restricted");
            return NULL;
        }
        NSArray<AVCaptureDevice *> *devices = discover_video_devices();
        if (device_index >= devices.count) {
            lumen_media_write_err(err_buf, err_cap, @"no_device");
            return NULL;
        }
        AVCaptureDevice *device = devices[device_index];
        NSError *nsErr = nil;
        AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:&nsErr];
        if (!input) {
            lumen_media_write_err(err_buf, err_cap, nsErr.localizedDescription ?: @"failed to open AVCaptureDeviceInput");
            return NULL;
        }

        LumenMacCamCapture *cap = [[LumenMacCamCapture alloc] init];
        AVCaptureSession *session = [[AVCaptureSession alloc] init];
        if ([session canSetSessionPreset:AVCaptureSessionPreset1920x1080]) {
            session.sessionPreset = AVCaptureSessionPreset1920x1080;
        } else if ([session canSetSessionPreset:AVCaptureSessionPreset1280x720]) {
            session.sessionPreset = AVCaptureSessionPreset1280x720;
        } else if ([session canSetSessionPreset:AVCaptureSessionPreset640x480]) {
            session.sessionPreset = AVCaptureSessionPreset640x480;
        }
        if (![session canAddInput:input]) {
            lumen_media_write_err(err_buf, err_cap, @"AVCaptureSession cannot add camera input");
            return NULL;
        }
        [session addInput:input];

        AVCaptureVideoDataOutput *output = [[AVCaptureVideoDataOutput alloc] init];
        output.alwaysDiscardsLateVideoFrames = YES;
        output.videoSettings = @{
            (id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
        };
        if (![session canAddOutput:output]) {
            lumen_media_write_err(err_buf, err_cap, @"AVCaptureSession cannot add video output");
            return NULL;
        }
        [output setSampleBufferDelegate:cap queue:cap.queue];
        [session addOutput:output];

        uint32_t fps = 30;
        CMTime minDur = device.activeVideoMinFrameDuration;
        if (CMTIME_IS_VALID(minDur) && minDur.value > 0 && minDur.timescale > 0) {
            double calc = (double)minDur.timescale / (double)minDur.value;
            if (calc >= 1.0 && calc <= 120.0) {
                fps = (uint32_t)(calc + 0.5);
            }
        }
        cap.fps = fps;
        cap.session = session;
        [session startRunning];

        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:2.0];
        [cap.cond lock];
        while (cap.frameSeq == 0 && !cap.closed) {
            if (![cap.cond waitUntilDate:deadline]) {
                break;
            }
        }
        uint64_t got = cap.frameSeq;
        uint32_t w = cap.width;
        uint32_t h = cap.height;
        [cap.cond unlock];

        if (got == 0 || w == 0 || h == 0) {
            [cap.cond lock];
            cap.closed = YES;
            [cap.cond unlock];
            [session stopRunning];
            lumen_media_write_err(err_buf, err_cap, @"camera timed out waiting for first NV12 frame");
            return NULL;
        }
        if (out_w) *out_w = w;
        if (out_h) *out_h = h;
        if (out_fps) *out_fps = fps;
        return (__bridge_retained void *)cap;
    }
}

int lumen_mac_cam_read(
    void *handle,
    uint8_t *dst_buf,
    size_t dst_cap,
    uint32_t *out_w,
    uint32_t *out_h,
    uint32_t timeout_ms
) {
    if (!handle || !dst_buf) return -1;
    @autoreleasepool {
        LumenMacCamCapture *cap = (__bridge LumenMacCamCapture *)handle;
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:(double)timeout_ms / 1000.0];
        [cap.cond lock];
        while (cap.frameSeq <= cap.consumedSeq && !cap.closed) {
            if (![cap.cond waitUntilDate:deadline]) {
                [cap.cond unlock];
                return 0;
            }
        }
        if (cap.closed || !cap.latestFrame) {
            [cap.cond unlock];
            return 0;
        }
        NSData *frame = cap.latestFrame;
        uint32_t w = cap.width;
        uint32_t h = cap.height;
        if (frame.length > dst_cap) {
            [cap.cond unlock];
            if (out_w) *out_w = w;
            if (out_h) *out_h = h;
            return -2;
        }
        cap.consumedSeq = cap.frameSeq;
        [cap.cond unlock];

        memcpy(dst_buf, frame.bytes, frame.length);
        if (out_w) *out_w = w;
        if (out_h) *out_h = h;
        return 1;
    }
}

void lumen_mac_cam_close(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        LumenMacCamCapture *cap = (__bridge_transfer LumenMacCamCapture *)handle;
        [cap.cond lock];
        cap.closed = YES;
        [cap.cond broadcast];
        [cap.cond unlock];
        [cap.session stopRunning];
        cap.session = nil;
    }
}
