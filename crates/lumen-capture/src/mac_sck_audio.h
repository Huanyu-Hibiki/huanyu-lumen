// Audio PCM conversion helper for macOS ScreenCaptureKit system audio capture.

#ifndef LUMEN_MAC_SCK_AUDIO_H
#define LUMEN_MAC_SCK_AUDIO_H

#import <CoreAudio/CoreAudio.h>
#import <CoreMedia/CoreMedia.h>
#import <Foundation/Foundation.h>
#include <stdint.h>

static inline int16_t lumen_sck_f32_to_i16(float x) {
    if (!(x >= -1.0f && x <= 1.0f)) {
        if (x > 1.0f) return 32767;
        if (x < -1.0f) return -32767;
        return 0; // NaN -> silence (avoids C float-to-int UB)
    }
    return (int16_t)(x * 32767.0f);
}

// Extracts stereo interleaved s16le PCM into `audioScratch`. Returns frame count (>0 on success).
static inline size_t lumen_sck_extract_audio_s16(
    CMSampleBufferRef sampleBuffer,
    NSMutableData *ablScratch,
    NSMutableData *audioScratch,
    uint32_t *outRate
) {
    CMFormatDescriptionRef fmtDesc = CMSampleBufferGetFormatDescription(sampleBuffer);
    if (!fmtDesc) return 0;
    const AudioStreamBasicDescription *asbd = CMAudioFormatDescriptionGetStreamBasicDescription(fmtDesc);
    if (!asbd || asbd->mSampleRate <= 0) return 0;

    CMItemCount frameCount = CMSampleBufferGetNumSamples(sampleBuffer);
    if (frameCount <= 0) return 0;

    size_t ablSize = 0;
    OSStatus st = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sampleBuffer, &ablSize, NULL, 0, NULL, NULL, 0, NULL
    );
    if (st != noErr || ablSize == 0) return 0;

    if (ablScratch.length < ablSize) {
        [ablScratch setLength:ablSize];
    }
    AudioBufferList *abl = (AudioBufferList *)ablScratch.mutableBytes;
    CMBlockBufferRef blockBuf = NULL;
    st = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
        sampleBuffer, NULL, abl, ablSize, NULL, NULL,
        kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &blockBuf
    );
    if (st != noErr || abl->mNumberBuffers == 0) {
        if (blockBuf) CFRelease(blockBuf);
        return 0;
    }

    size_t outBytes = (size_t)frameCount * 2 * sizeof(int16_t);
    if (audioScratch.length != outBytes) {
        [audioScratch setLength:outBytes];
    }
    int16_t *dst = (int16_t *)audioScratch.mutableBytes;
    BOOL isFloat = (asbd->mFormatFlags & kAudioFormatFlagIsFloat) != 0;
    BOOL isSignedInt = (asbd->mFormatFlags & kAudioFormatFlagIsSignedInteger) != 0;
    BOOL isNonInterleaved = (asbd->mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0;
    UInt32 chPerBuf = abl->mBuffers[0].mNumberChannels;
    size_t produced = 0;

    if (isFloat && asbd->mBitsPerChannel == 32) {
        if (isNonInterleaved && abl->mNumberBuffers >= 2) {
            const float *l = (const float *)abl->mBuffers[0].mData;
            const float *r = (const float *)abl->mBuffers[1].mData;
            if (l && r) {
                size_t capL = abl->mBuffers[0].mDataByteSize / sizeof(float);
                size_t capR = abl->mBuffers[1].mDataByteSize / sizeof(float);
                size_t n = (size_t)frameCount;
                if (n > capL) n = capL;
                if (n > capR) n = capR;
                for (size_t i = 0; i < n; i++) {
                    dst[i * 2] = lumen_sck_f32_to_i16(l[i]);
                    dst[i * 2 + 1] = lumen_sck_f32_to_i16(r[i]);
                }
                produced = n;
            }
        } else if (abl->mBuffers[0].mData && chPerBuf >= 1) {
            const float *src = (const float *)abl->mBuffers[0].mData;
            size_t availFrames = abl->mBuffers[0].mDataByteSize / (sizeof(float) * chPerBuf);
            size_t n = (size_t)frameCount < availFrames ? (size_t)frameCount : availFrames;
            for (size_t i = 0; i < n; i++) {
                float l = src[i * chPerBuf];
                float r = (chPerBuf >= 2) ? src[i * chPerBuf + 1] : l;
                dst[i * 2] = lumen_sck_f32_to_i16(l);
                dst[i * 2 + 1] = lumen_sck_f32_to_i16(r);
            }
            produced = n;
        }
    } else if (isSignedInt && asbd->mBitsPerChannel == 16) {
        if (isNonInterleaved && abl->mNumberBuffers >= 2) {
            const int16_t *l = (const int16_t *)abl->mBuffers[0].mData;
            const int16_t *r = (const int16_t *)abl->mBuffers[1].mData;
            if (l && r) {
                size_t capL = abl->mBuffers[0].mDataByteSize / sizeof(int16_t);
                size_t capR = abl->mBuffers[1].mDataByteSize / sizeof(int16_t);
                size_t n = (size_t)frameCount;
                if (n > capL) n = capL;
                if (n > capR) n = capR;
                for (size_t i = 0; i < n; i++) {
                    dst[i * 2] = l[i];
                    dst[i * 2 + 1] = r[i];
                }
                produced = n;
            }
        } else if (abl->mBuffers[0].mData && chPerBuf >= 1) {
            const int16_t *src = (const int16_t *)abl->mBuffers[0].mData;
            size_t availFrames = abl->mBuffers[0].mDataByteSize / (sizeof(int16_t) * chPerBuf);
            size_t n = (size_t)frameCount < availFrames ? (size_t)frameCount : availFrames;
            for (size_t i = 0; i < n; i++) {
                int16_t l = src[i * chPerBuf];
                int16_t r = (chPerBuf >= 2) ? src[i * chPerBuf + 1] : l;
                dst[i * 2] = l;
                dst[i * 2 + 1] = r;
            }
            produced = n;
        }
    }

    if (blockBuf) CFRelease(blockBuf);
    if (produced > 0 && outRate) {
        *outRate = (uint32_t)(asbd->mSampleRate + 0.5);
    }
    return produced;
}

#endif // LUMEN_MAC_SCK_AUDIO_H
