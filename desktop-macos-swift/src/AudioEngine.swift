import AudioToolbox
import AVFoundation
import Darwin
import Foundation

// MARK: - Audio Wire Protocol Constants & Header

let audioMagicAUDS: UInt32 = 0x41554453 // "AUDS" (server -> client)
let audioMagicAUDU: UInt32 = 0x41554455 // "AUDU" (client mic uplink -> server)
let audioHeaderSize = 20

let audioCodecPCM16: UInt8 = 0
let audioCodecImaAdpcm: UInt8 = 1

let audioKindMedia: UInt8 = 0
let audioKindCall: UInt8 = 1

let audioFlagSilence: UInt8 = 0x01
let audioFlagSourceMuted: UInt8 = 0x02

struct AudioPacketHeader: Equatable, Sendable {
    var magic: UInt32
    var seq: UInt32
    var ptsMs: UInt32
    var codec: UInt8
    var channels: UInt8
    var sampleRateDiv100: UInt16
    var payloadLen: UInt16
    var streamKind: UInt8
    var flags: UInt8

    var sampleRate: Int { Int(sampleRateDiv100) * 100 }
    var clampedChannels: Int { max(1, min(2, Int(channels))) }

    static func parse(from buf: [UInt8], offset: Int = 0) -> AudioPacketHeader? {
        guard offset >= 0, offset + audioHeaderSize <= buf.count else { return nil }
        let magic = (UInt32(buf[offset]) << 24)
            | (UInt32(buf[offset + 1]) << 16)
            | (UInt32(buf[offset + 2]) << 8)
            | UInt32(buf[offset + 3])
        guard magic == audioMagicAUDS || magic == audioMagicAUDU else { return nil }
        let seq = (UInt32(buf[offset + 4]) << 24)
            | (UInt32(buf[offset + 5]) << 16)
            | (UInt32(buf[offset + 6]) << 8)
            | UInt32(buf[offset + 7])
        let ptsMs = (UInt32(buf[offset + 8]) << 24)
            | (UInt32(buf[offset + 9]) << 16)
            | (UInt32(buf[offset + 10]) << 8)
            | UInt32(buf[offset + 11])
        let codec = buf[offset + 12]
        let channels = buf[offset + 13]
        let rateDiv100 = (UInt16(buf[offset + 14]) << 8) | UInt16(buf[offset + 15])
        let payloadLen = (UInt16(buf[offset + 16]) << 8) | UInt16(buf[offset + 17])
        let streamKind = buf[offset + 18]
        let flags = buf[offset + 19]
        return AudioPacketHeader(
            magic: magic,
            seq: seq,
            ptsMs: ptsMs,
            codec: codec,
            channels: channels,
            sampleRateDiv100: rateDiv100,
            payloadLen: payloadLen,
            streamKind: streamKind,
            flags: flags
        )
    }

    func write(into buf: inout [UInt8], offset: Int = 0) {
        guard offset >= 0, offset + audioHeaderSize <= buf.count else { return }
        buf[offset + 0] = UInt8((magic >> 24) & 0xFF)
        buf[offset + 1] = UInt8((magic >> 16) & 0xFF)
        buf[offset + 2] = UInt8((magic >> 8) & 0xFF)
        buf[offset + 3] = UInt8(magic & 0xFF)

        buf[offset + 4] = UInt8((seq >> 24) & 0xFF)
        buf[offset + 5] = UInt8((seq >> 16) & 0xFF)
        buf[offset + 6] = UInt8((seq >> 8) & 0xFF)
        buf[offset + 7] = UInt8(seq & 0xFF)

        buf[offset + 8] = UInt8((ptsMs >> 24) & 0xFF)
        buf[offset + 9] = UInt8((ptsMs >> 16) & 0xFF)
        buf[offset + 10] = UInt8((ptsMs >> 8) & 0xFF)
        buf[offset + 11] = UInt8(ptsMs & 0xFF)

        buf[offset + 12] = codec
        buf[offset + 13] = channels
        buf[offset + 14] = UInt8((sampleRateDiv100 >> 8) & 0xFF)
        buf[offset + 15] = UInt8(sampleRateDiv100 & 0xFF)

        buf[offset + 16] = UInt8((payloadLen >> 8) & 0xFF)
        buf[offset + 17] = UInt8(payloadLen & 0xFF)
        buf[offset + 18] = streamKind
        buf[offset + 19] = flags
    }
}

// MARK: - Standard DVI/IMA 4-bit ADPCM Codec (Matches ImaAdpcm.java)

enum ImaAdpcmCodec {
    static let stepTable: [Int32] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17,
        19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
        50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
        130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
        337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
        876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
        2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358,
        5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899,
        15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767
    ]

    static let indexTable: [Int32] = [
        -1, -1, -1, -1, 2, 4, 6, 8,
        -1, -1, -1, -1, 2, 4, 6, 8
    ]

    static func maxEncodedBytes(sampleFrames: Int, channels: Int) -> Int {
        guard sampleFrames > 0 else { return 0 }
        let ch = (channels == 2) ? 2 : 1
        let hdr = 4 * ch
        let rem = sampleFrames - 1
        let body = (ch == 2) ? rem : ((rem + 1) >> 1)
        return hdr + body
    }

    @inline(__always)
    private static func clamp16(_ v: Int32) -> Int32 {
        v < -32768 ? -32768 : (v > 32767 ? 32767 : v)
    }

    @inline(__always)
    private static func clampIdx(_ i: Int32) -> Int {
        i < 0 ? 0 : (i > 88 ? 88 : Int(i))
    }

    private static func initialStepIndex(_ s0: Int32, _ s1: Int32) -> Int {
        let d = abs(s1 - s0)
        for i in 0..<88 {
            if stepTable[i] >= d {
                return i
            }
        }
        return 40
    }

    @inline(__always)
    private static func encodeSample(sample: Int32, pred: inout Int32, idx: inout Int) -> Int {
        let step = stepTable[idx]
        var diff = sample - pred
        var nib = 0
        if diff < 0 {
            nib = 8
            diff = -diff
        }
        var delta = step >> 3
        if diff >= step { nib |= 4; diff -= step; delta += step }
        if diff >= (step >> 1) { nib |= 2; diff -= (step >> 1); delta += (step >> 1) }
        if diff >= (step >> 2) { nib |= 1; delta += (step >> 2) }
        if (nib & 8) != 0 { pred -= delta } else { pred += delta }
        pred = clamp16(pred)
        idx = clampIdx(Int32(idx) + indexTable[nib])
        return nib
    }

    @inline(__always)
    private static func decodeStep(pred: Int32, idx: Int, nib: Int) -> Int32 {
        let step = stepTable[idx]
        var delta = step >> 3
        if (nib & 4) != 0 { delta += step }
        if (nib & 2) != 0 { delta += (step >> 1) }
        if (nib & 1) != 0 { delta += (step >> 2) }
        let next = ((nib & 8) != 0) ? (pred - delta) : (pred + delta)
        return clamp16(next)
    }

    static func encodeBlock(
        pcm: [Int16],
        sampleFrames: Int,
        channels: Int,
        out: inout [UInt8],
        outOff: Int = 0
    ) -> Int {
        let ch = (channels == 2) ? 2 : 1
        guard sampleFrames > 0, pcm.count >= sampleFrames * ch else { return 0 }
        let needed = outOff + maxEncodedBytes(sampleFrames: sampleFrames, channels: ch)
        if out.count < needed {
            out = [UInt8](repeating: 0, count: needed)
        }
        var pos = outOff

        if ch == 2 {
            var predL = Int32(pcm[0])
            var predR = Int32(pcm[1])
            var idxL = sampleFrames > 1 ? initialStepIndex(predL, Int32(pcm[2])) : 0
            var idxR = sampleFrames > 1 ? initialStepIndex(predR, Int32(pcm[3])) : 0

            let pL16 = UInt16(bitPattern: Int16(truncatingIfNeeded: predL))
            let pR16 = UInt16(bitPattern: Int16(truncatingIfNeeded: predR))
            out[pos] = UInt8(pL16 & 0xFF); pos += 1
            out[pos] = UInt8((pL16 >> 8) & 0xFF); pos += 1
            out[pos] = UInt8(idxL & 0xFF); pos += 1
            out[pos] = 0; pos += 1

            out[pos] = UInt8(pR16 & 0xFF); pos += 1
            out[pos] = UInt8((pR16 >> 8) & 0xFF); pos += 1
            out[pos] = UInt8(idxR & 0xFF); pos += 1
            out[pos] = 0; pos += 1

            for f in 1..<sampleFrames {
                let base = f * 2
                let nibL = encodeSample(sample: Int32(pcm[base]), pred: &predL, idx: &idxL)
                let nibR = encodeSample(sample: Int32(pcm[base + 1]), pred: &predR, idx: &idxR)
                out[pos] = UInt8((nibL & 0x0F) | ((nibR & 0x0F) << 4))
                pos += 1
            }
            return pos - outOff
        }

        // Mono
        var pred = Int32(pcm[0])
        var idx = sampleFrames > 1 ? initialStepIndex(pred, Int32(pcm[1])) : 0
        let p16 = UInt16(bitPattern: Int16(truncatingIfNeeded: pred))
        out[pos] = UInt8(p16 & 0xFF); pos += 1
        out[pos] = UInt8((p16 >> 8) & 0xFF); pos += 1
        out[pos] = UInt8(idx & 0xFF); pos += 1
        out[pos] = 0; pos += 1

        var pendingNib = -1
        for f in 1..<sampleFrames {
            let nib = encodeSample(sample: Int32(pcm[f]), pred: &pred, idx: &idx)
            if pendingNib < 0 {
                pendingNib = nib & 0x0F
            } else {
                out[pos] = UInt8(pendingNib | ((nib & 0x0F) << 4))
                pos += 1
                pendingNib = -1
            }
        }
        if pendingNib >= 0 {
            out[pos] = UInt8(pendingNib)
            pos += 1
        }
        return pos - outOff
    }

    static func decodeBlock(
        input: [UInt8],
        inOff: Int,
        inLen: Int,
        channels: Int,
        pcmOut: inout [Int16],
        maxFrames: Int? = nil
    ) -> Int {
        let ch = (channels == 2) ? 2 : 1
        let hdr = 4 * ch
        guard inOff >= 0, inOff + inLen <= input.count, inLen >= hdr else { return 0 }

        let bodyBytes = inLen - hdr
        let maxPossibleFrames = (ch == 2) ? (1 + bodyBytes) : (1 + bodyBytes * 2)
        let frameLimit = min(maxPossibleFrames, maxFrames ?? maxPossibleFrames)
        let neededSamples = frameLimit * ch
        if pcmOut.count < neededSamples {
            pcmOut = [Int16](repeating: 0, count: neededSamples)
        }

        if ch == 2 {
            let pLRaw = UInt16(input[inOff]) | (UInt16(input[inOff + 1]) << 8)
            var predL = Int32(Int16(bitPattern: pLRaw))
            var idxL = clampIdx(Int32(input[inOff + 2]))

            let pRRaw = UInt16(input[inOff + 4]) | (UInt16(input[inOff + 5]) << 8)
            var predR = Int32(Int16(bitPattern: pRRaw))
            var idxR = clampIdx(Int32(input[inOff + 6]))

            var frames = 0
            if frameLimit >= 1 {
                pcmOut[0] = Int16(predL)
                pcmOut[1] = Int16(predR)
                frames = 1
            }
            var i = 0
            while i < bodyBytes && frames < frameLimit {
                let packed = Int(input[inOff + hdr + i])
                let nibL = packed & 0x0F
                let nibR = (packed >> 4) & 0x0F

                predL = decodeStep(pred: predL, idx: idxL, nib: nibL)
                idxL = clampIdx(Int32(idxL) + indexTable[nibL])
                predR = decodeStep(pred: predR, idx: idxR, nib: nibR)
                idxR = clampIdx(Int32(idxR) + indexTable[nibR])

                let base = frames * 2
                pcmOut[base] = Int16(predL)
                pcmOut[base + 1] = Int16(predR)
                frames += 1
                i += 1
            }
            return frames
        }

        // Mono
        let pRaw = UInt16(input[inOff]) | (UInt16(input[inOff + 1]) << 8)
        var pred = Int32(Int16(bitPattern: pRaw))
        var idx = clampIdx(Int32(input[inOff + 2]))

        var frames = 0
        if frameLimit >= 1 {
            pcmOut[0] = Int16(pred)
            frames = 1
        }
        var i = 0
        while i < bodyBytes && frames < frameLimit {
            let packed = Int(input[inOff + hdr + i])
            let nib0 = packed & 0x0F
            pred = decodeStep(pred: pred, idx: idx, nib: nib0)
            idx = clampIdx(Int32(idx) + indexTable[nib0])
            pcmOut[frames] = Int16(pred)
            frames += 1

            if frames < frameLimit {
                let nib1 = (packed >> 4) & 0x0F
                pred = decodeStep(pred: pred, idx: idx, nib: nib1)
                idx = clampIdx(Int32(idx) + indexTable[nib1])
                pcmOut[frames] = Int16(pred)
                frames += 1
            }
            i += 1
        }
        return frames
    }
}

// MARK: - Low-Latency Jitter Ring Buffer (os_unfair_lock, Drift Clamp + PLC)

final class AudioJitterRing: @unchecked Sendable {
    private let lockPtr: UnsafeMutablePointer<os_unfair_lock>
    private var ring: [Int16]
    private var capacitySamples: Int
    private var readPos: Int = 0
    private var writePos: Int = 0
    private var countSamples: Int = 0

    private(set) var sampleRate: Int
    private(set) var channels: Int
    private var primed = false
    private var targetFillMs: Int
    private var maxBufferMs: Int

    private var lastTailL: Int16 = 0
    private var lastTailR: Int16 = 0
    private(set) var underruns: UInt64 = 0
    private(set) var overflowDrops: UInt64 = 0

    init(sampleRate: Int = 48000, channels: Int = 2, targetFillMs: Int = 20, maxBufferMs: Int = 75) {
        self.sampleRate = max(8000, sampleRate)
        self.channels = max(1, min(2, channels))
        self.targetFillMs = max(10, min(60, targetFillMs))
        self.maxBufferMs = max(self.targetFillMs + 20, min(150, maxBufferMs))
        self.capacitySamples = 96000 * 2 // 2s stereo @ 48kHz
        self.ring = [Int16](repeating: 0, count: self.capacitySamples)

        let lp = UnsafeMutablePointer<os_unfair_lock>.allocate(capacity: 1)
        lp.initialize(to: os_unfair_lock())
        self.lockPtr = lp
    }

    deinit {
        lockPtr.deinitialize(count: 1)
        lockPtr.deallocate()
    }

    var bufferedMs: Int {
        os_unfair_lock_lock(lockPtr)
        let denom = max(1, (sampleRate * channels) / 1000)
        let ms = countSamples / denom
        os_unfair_lock_unlock(lockPtr)
        return ms
    }

    func reset(sampleRate: Int? = nil, channels: Int? = nil) {
        os_unfair_lock_lock(lockPtr)
        if let sr = sampleRate { self.sampleRate = max(8000, sr) }
        if let ch = channels { self.channels = max(1, min(2, ch)) }
        readPos = 0
        writePos = 0
        countSamples = 0
        primed = false
        lastTailL = 0
        lastTailR = 0
        os_unfair_lock_unlock(lockPtr)
    }

    func updateTargetFillMs(_ ms: Int) {
        os_unfair_lock_lock(lockPtr)
        let clamped = max(10, min(150, ms))
        self.targetFillMs = clamped
        self.maxBufferMs = max(clamped + 25, min(200, maxBufferMs))
        os_unfair_lock_unlock(lockPtr)
    }

    /// Pushes interleaved PCM16 samples; returns `true` if format (rate/ch) changed.
    @discardableResult
    func push(samples: [Int16], sampleCount: Int, sampleRate: Int, channels: Int) -> Bool {
        let validRate = max(8000, sampleRate)
        let validCh = max(1, min(2, channels))
        let n = min(sampleCount, samples.count)
        guard n > 0 else { return false }

        os_unfair_lock_lock(lockPtr)
        var formatChanged = false
        if validRate != self.sampleRate || validCh != self.channels {
            self.sampleRate = validRate
            self.channels = validCh
            readPos = 0
            writePos = 0
            countSamples = 0
            primed = false
            lastTailL = 0
            lastTailR = 0
            formatChanged = true
        }

        let samplesPerMs = max(1, (self.sampleRate * self.channels) / 1000)
        let maxSamples = min(capacitySamples, maxBufferMs * samplesPerMs)
        let trimTargetSamples = min(maxSamples, max(targetFillMs + 5, 25) * samplesPerMs)

        // If single push exceeds ring capacity, take only its tail
        var srcOffset = 0
        var toWrite = n
        if toWrite > capacitySamples {
            srcOffset = toWrite - capacitySamples
            toWrite = capacitySamples
        }

        // Make room if overflowing capacity
        if countSamples + toWrite > capacitySamples {
            let excess = (countSamples + toWrite) - capacitySamples
            readPos = (readPos + excess) % capacitySamples
            countSamples -= excess
            overflowDrops += 1
        }

        // Write into ring
        let firstPart = min(toWrite, capacitySamples - writePos)
        for i in 0..<firstPart {
            ring[writePos + i] = samples[srcOffset + i]
        }
        let secondPart = toWrite - firstPart
        if secondPart > 0 {
            for i in 0..<secondPart {
                ring[i] = samples[srcOffset + firstPart + i]
            }
        }
        writePos = (writePos + toWrite) % capacitySamples
        countSamples += toWrite

        // Drift clamp: keep latency tightly bounded under maxBufferMs
        if countSamples > maxSamples {
            let drop = countSamples - trimTargetSamples
            let alignedDrop = drop - (drop % self.channels)
            if alignedDrop > 0 {
                readPos = (readPos + alignedDrop) % capacitySamples
                countSamples -= alignedDrop
                overflowDrops += 1
            }
        }

        if !primed {
            let primeSamples = targetFillMs * samplesPerMs
            if countSamples >= primeSamples {
                primed = true
            }
        }
        os_unfair_lock_unlock(lockPtr)
        return formatChanged
    }

    func pop(into dst: UnsafeMutablePointer<Int16>, sampleCount: Int) {
        guard sampleCount > 0 else { return }
        os_unfair_lock_lock(lockPtr)

        guard primed && countSamples > 0 else {
            if countSamples > 0 {
                // Still priming — decay smoothly to 0
            } else if primed {
                underruns += 1
                primed = false
            }
            fillPlcDecay(dst: dst, startSample: 0, totalSamples: sampleCount)
            os_unfair_lock_unlock(lockPtr)
            return
        }

        let take = min(sampleCount, countSamples)
        let firstPart = min(take, capacitySamples - readPos)
        for i in 0..<firstPart {
            dst[i] = ring[readPos + i]
        }
        let secondPart = take - firstPart
        if secondPart > 0 {
            for i in 0..<secondPart {
                dst[firstPart + i] = ring[i]
            }
        }
        readPos = (readPos + take) % capacitySamples
        countSamples -= take

        if channels == 2 && take >= 2 {
            lastTailL = dst[take - 2]
            lastTailR = dst[take - 1]
        } else if take >= 1 {
            lastTailL = dst[take - 1]
            lastTailR = dst[take - 1]
        }

        if take < sampleCount {
            underruns += 1
            primed = false
            fillPlcDecay(dst: dst, startSample: take, totalSamples: sampleCount)
        }
        os_unfair_lock_unlock(lockPtr)
    }

    private func fillPlcDecay(dst: UnsafeMutablePointer<Int16>, startSample: Int, totalSamples: Int) {
        let ch = channels
        var l = Int32(lastTailL)
        var r = Int32(lastTailR)
        var idx = startSample
        while idx < totalSamples {
            if ch == 2 && idx + 1 < totalSamples {
                l = (l * 7) / 8
                r = (r * 7) / 8
                dst[idx] = Int16(l)
                dst[idx + 1] = Int16(r)
                idx += 2
            } else {
                l = (l * 7) / 8
                dst[idx] = Int16(l)
                idx += 1
            }
        }
        lastTailL = Int16(l)
        lastTailR = Int16(r)
    }
}

// MARK: - AudioToolbox Output Player (Low-Latency CoreAudio Queue)

final class AudioToolboxPlayer: @unchecked Sendable {
    private let ring: AudioJitterRing
    private let stateLock = NSLock()
    private var queue: AudioQueueRef?
    private var activeSampleRate: Int = 0
    private var activeChannels: Int = 0
    private var isStopping = false
    private let bufferCount = 4

    init(ring: AudioJitterRing) {
        self.ring = ring
    }

    deinit {
        stop()
    }

    func ensureStarted(sampleRate: Int, channels: Int) {
        let rate = max(8000, sampleRate)
        let ch = max(1, min(2, channels))

        stateLock.lock()
        if queue != nil && activeSampleRate == rate && activeChannels == ch && !isStopping {
            stateLock.unlock()
            return
        }
        stateLock.unlock()

        stop()

        stateLock.lock()
        defer { stateLock.unlock() }
        isStopping = false

        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
            mBytesPerPacket: UInt32(ch * 2),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(ch * 2),
            mChannelsPerFrame: UInt32(ch),
            mBitsPerChannel: 16,
            mReserved: 0
        )

        var newQueue: AudioQueueRef?
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        let status = AudioQueueNewOutput(
            &asbd,
            audioQueueOutputCallback,
            selfPtr,
            nil,
            nil,
            0,
            &newQueue
        )
        guard status == noErr, let aq = newQueue else {
            return
        }

        let framesPerBuf = max(80, rate / 100) // 10ms per buffer
        let bytesPerBuf = UInt32(framesPerBuf * ch * 2)

        for _ in 0..<bufferCount {
            var bufRef: AudioQueueBufferRef?
            let allocRes = AudioQueueAllocateBuffer(aq, bytesPerBuf, &bufRef)
            if allocRes == noErr, let buf = bufRef {
                memset(buf.pointee.mAudioData, 0, Int(bytesPerBuf))
                buf.pointee.mAudioDataByteSize = bytesPerBuf
                AudioQueueEnqueueBuffer(aq, buf, 0, nil)
            }
        }

        let startRes = AudioQueueStart(aq, nil)
        if startRes != noErr {
            AudioQueueDispose(aq, true)
            return
        }

        self.queue = aq
        self.activeSampleRate = rate
        self.activeChannels = ch
    }

    func stop() {
        stateLock.lock()
        guard let aq = queue else {
            stateLock.unlock()
            return
        }
        isStopping = true
        queue = nil
        activeSampleRate = 0
        activeChannels = 0
        stateLock.unlock()

        AudioQueueStop(aq, true)
        AudioQueueDispose(aq, true)
    }

    fileprivate func handleOutputCallback(aq: AudioQueueRef, buffer: AudioQueueBufferRef) {
        stateLock.lock()
        let stopping = isStopping || (queue != aq)
        stateLock.unlock()
        if stopping { return }

        let capBytes = Int(buffer.pointee.mAudioDataBytesCapacity)
        let sampleCount = capBytes / 2
        if sampleCount > 0 {
            let ptr = buffer.pointee.mAudioData.assumingMemoryBound(to: Int16.self)
            ring.pop(into: ptr, sampleCount: sampleCount)
            buffer.pointee.mAudioDataByteSize = UInt32(sampleCount * 2)
        } else {
            buffer.pointee.mAudioDataByteSize = 0
        }
        AudioQueueEnqueueBuffer(aq, buffer, 0, nil)
    }
}

private func audioQueueOutputCallback(
    inUserData: UnsafeMutableRawPointer?,
    inAQ: AudioQueueRef,
    inBuffer: AudioQueueBufferRef
) {
    guard let ptr = inUserData else { return }
    let player = Unmanaged<AudioToolboxPlayer>.fromOpaque(ptr).takeUnretainedValue()
    player.handleOutputCallback(aq: inAQ, buffer: inBuffer)
}

// MARK: - Mic Uplink Capture (AudioQueueNewInput 16kHz Mono -> AUDU)

final class AudioMicRecorder: @unchecked Sendable {
    private let stateLock = NSLock()
    private var queue: AudioQueueRef?
    private var isStopping = false
    private var seq: UInt32 = 0
    private let startTimeNs = DispatchTime.now().uptimeNanoseconds
    private let sampleRate = 16000
    private let channels = 1
    private var preferPcm: Bool = false

    private var pcmScratch = [Int16](repeating: 0, count: 512)
    private var txScratch = [UInt8](repeating: 0, count: 1024)

    var onEncodedPacket: (([UInt8], Int) -> Void)?

    deinit {
        stop()
    }

    func start(preferPcm: Bool) -> Bool {
        stateLock.lock()
        self.preferPcm = preferPcm
        if queue != nil && !isStopping {
            stateLock.unlock()
            return true
        }
        isStopping = false

        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
            mBytesPerPacket: 2,
            mFramesPerPacket: 1,
            mBytesPerFrame: 2,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 16,
            mReserved: 0
        )

        var newQueue: AudioQueueRef?
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        let status = AudioQueueNewInput(
            &asbd,
            audioQueueInputCallback,
            selfPtr,
            nil,
            nil,
            0,
            &newQueue
        )
        guard status == noErr, let aq = newQueue else {
            stateLock.unlock()
            return false
        }

        let bytesPerBuf = UInt32((sampleRate / 100) * 2) // 10ms = 160 samples = 320 bytes
        for _ in 0..<4 {
            var bufRef: AudioQueueBufferRef?
            if AudioQueueAllocateBuffer(aq, bytesPerBuf, &bufRef) == noErr, let buf = bufRef {
                AudioQueueEnqueueBuffer(aq, buf, 0, nil)
            }
        }

        let startStatus = AudioQueueStart(aq, nil)
        if startStatus != noErr {
            AudioQueueDispose(aq, true)
            stateLock.unlock()
            return false
        }
        self.queue = aq
        stateLock.unlock()
        return true
    }

    func stop() {
        stateLock.lock()
        guard let aq = queue else {
            stateLock.unlock()
            return
        }
        isStopping = true
        queue = nil
        stateLock.unlock()

        AudioQueueStop(aq, true)
        AudioQueueDispose(aq, true)
    }

    fileprivate func handleInputCallback(aq: AudioQueueRef, buffer: AudioQueueBufferRef) {
        stateLock.lock()
        let stopping = isStopping || (queue != aq)
        let usePcm = preferPcm
        let cb = onEncodedPacket
        stateLock.unlock()

        guard !stopping else { return }

        let byteCount = Int(buffer.pointee.mAudioDataByteSize)
        let sampleCount = byteCount / 2
        if sampleCount > 0, let cb {
            let ptr = buffer.pointee.mAudioData.assumingMemoryBound(to: Int16.self)
            if pcmScratch.count < sampleCount {
                pcmScratch = [Int16](repeating: 0, count: sampleCount)
            }
            for i in 0..<sampleCount {
                pcmScratch[i] = ptr[i]
            }

            let payloadLen: Int
            let codecId: UInt8
            if usePcm {
                codecId = audioCodecPCM16
                payloadLen = sampleCount * 2
                let totalNeeded = audioHeaderSize + payloadLen
                if txScratch.count < totalNeeded {
                    txScratch = [UInt8](repeating: 0, count: totalNeeded)
                }
                for i in 0..<sampleCount {
                    let u = UInt16(bitPattern: pcmScratch[i])
                    txScratch[audioHeaderSize + i * 2] = UInt8(u & 0xFF)
                    txScratch[audioHeaderSize + i * 2 + 1] = UInt8((u >> 8) & 0xFF)
                }
            } else {
                codecId = audioCodecImaAdpcm
                payloadLen = ImaAdpcmCodec.encodeBlock(
                    pcm: pcmScratch,
                    sampleFrames: sampleCount,
                    channels: channels,
                    out: &txScratch,
                    outOff: audioHeaderSize
                )
            }

            seq &+= 1
            let elapsedMs = UInt32((DispatchTime.now().uptimeNanoseconds &- startTimeNs) / 1_000_000)
            let hdr = AudioPacketHeader(
                magic: audioMagicAUDU,
                seq: seq,
                ptsMs: elapsedMs,
                codec: codecId,
                channels: UInt8(channels),
                sampleRateDiv100: UInt16(sampleRate / 100),
                payloadLen: UInt16(payloadLen),
                streamKind: audioKindCall,
                flags: 0
            )
            hdr.write(into: &txScratch, offset: 0)
            cb(txScratch, audioHeaderSize + payloadLen)
        }

        AudioQueueEnqueueBuffer(aq, buffer, 0, nil)
    }
}

private func audioQueueInputCallback(
    inUserData: UnsafeMutableRawPointer?,
    inAQ: AudioQueueRef,
    inBuffer: AudioQueueBufferRef,
    inStartTime: UnsafePointer<AudioTimeStamp>,
    inNumberPacketDescriptions: UInt32,
    inPacketDescs: UnsafePointer<AudioStreamPacketDescription>?
) {
    _ = inStartTime
    _ = inNumberPacketDescriptions
    _ = inPacketDescs
    guard let ptr = inUserData else { return }
    let rec = Unmanaged<AudioMicRecorder>.fromOpaque(ptr).takeUnretainedValue()
    rec.handleInputCallback(aq: inAQ, buffer: inBuffer)
}

// MARK: - Shared Audio Packet Decoder

final class AudioPacketDecoder {
    private var pcmScratch = [Int16](repeating: 0, count: 4096)

    func decodeAndPush(
        header: AudioPacketHeader,
        payload: [UInt8],
        payloadOffset: Int,
        payloadLen: Int,
        into ring: AudioJitterRing,
        player: AudioToolboxPlayer
    ) {
        guard payloadLen > 0,
              payloadOffset >= 0,
              payloadOffset + payloadLen <= payload.count else {
            return
        }
        let ch = header.clampedChannels
        let rate = max(8000, header.sampleRate)

        let decodedSamples: Int
        if header.codec == audioCodecImaAdpcm {
            let maxFrames = (ch == 2) ? max(1, 1 + max(0, payloadLen - 8)) : max(1, 1 + max(0, payloadLen - 4) * 2)
            let expectedFrames = max(80, rate / 100)
            let frameCap = (abs(maxFrames - expectedFrames) <= 2) ? expectedFrames : maxFrames
            let frames = ImaAdpcmCodec.decodeBlock(
                input: payload,
                inOff: payloadOffset,
                inLen: payloadLen,
                channels: ch,
                pcmOut: &pcmScratch,
                maxFrames: frameCap
            )
            decodedSamples = frames * ch
        } else if header.codec == audioCodecPCM16 {
            let samples = payloadLen / 2
            if pcmScratch.count < samples {
                pcmScratch = [Int16](repeating: 0, count: samples)
            }
            for i in 0..<samples {
                let lo = UInt16(payload[payloadOffset + i * 2])
                let hi = UInt16(payload[payloadOffset + i * 2 + 1])
                pcmScratch[i] = Int16(bitPattern: lo | (hi << 8))
            }
            decodedSamples = samples
        } else {
            return
        }

        guard decodedSamples > 0 else { return }
        let formatChanged = ring.push(samples: pcmScratch, sampleCount: decodedSamples, sampleRate: rate, channels: ch)
        if formatChanged || ring.bufferedMs >= 0 {
            player.ensureStarted(sampleRate: rate, channels: ch)
        }
    }
}

// MARK: - UDP Audio Receiver (+ Symmetric AUDU Uplink)

protocol AudioReceiverProtocol: AnyObject {
    func start()
    func stop()
    func sendUplinkPacket(_ data: [UInt8], length: Int)
    func setLocalMuted(_ muted: Bool)
    func setSyncDelayMs(_ delayMs: Int)
}

final class UDPAudioReceiver: AudioReceiverProtocol, @unchecked Sendable {
    let localPort: UInt16
    let isMulticast: Bool
    private let sockFD: Int32
    private var uplinkFD: Int32 = -1
    private let ring: AudioJitterRing
    private let player: AudioToolboxPlayer
    private let decoder = AudioPacketDecoder()

    private let stateLock = NSLock()
    private var running = true
    private var loopStarted = false
    private var localMuted = false
    private var peerAddr: sockaddr_in?
    private let loopDoneSem = DispatchSemaphore(value: 0)

    var onStreamKindChanged: ((UInt8) -> Void)?
    private var lastStreamKind: UInt8 = 255

    init?(smoothMode: Bool = false, port: UInt16 = 0) {
        let fd = socket(AF_INET, SOCK_DGRAM, 0)
        guard fd >= 0 else { return nil }

        var yes: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))

        var rcvBuf: Int32 = 512 * 1024
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size))

        var tv = timeval(tv_sec: 0, tv_usec: 30_000)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        addr.sin_addr = in_addr(s_addr: INADDR_ANY)

        let bindRes = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.bind(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bindRes == 0 else {
            Darwin.close(fd)
            return nil
        }

        var bound = sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        let gsRes = withUnsafeMutablePointer(to: &bound) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                getsockname(fd, sockPtr, &boundLen)
            }
        }
        guard gsRes == 0 else {
            Darwin.close(fd)
            return nil
        }

        self.sockFD = fd
        self.localPort = UInt16(bigEndian: bound.sin_port)
        self.isMulticast = false
        self.ring = AudioJitterRing(targetFillMs: smoothMode ? 30 : 20, maxBufferMs: 80)
        self.player = AudioToolboxPlayer(ring: self.ring)
    }

    init?(
        multicastGroup: String,
        port: UInt16 = defaultMulticastAudioPort,
        ifaceIP: String = "",
        smoothMode: Bool = false
    ) {
        guard let fd = MulticastSocketHelper.bindMulticastUDP(
            groupIP: multicastGroup,
            port: port,
            ifaceIP: ifaceIP,
            rcvBufBytes: 512 * 1024
        ) else {
            return nil
        }

        var tv = timeval(tv_sec: 0, tv_usec: 30_000)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var bound = sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        let gsRes = withUnsafeMutablePointer(to: &bound) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                getsockname(fd, sockPtr, &boundLen)
            }
        }

        self.sockFD = fd
        self.localPort = (gsRes == 0 && bound.sin_port != 0) ? UInt16(bigEndian: bound.sin_port) : port
        self.isMulticast = true
        self.ring = AudioJitterRing(targetFillMs: smoothMode ? 30 : 20, maxBufferMs: 80)
        self.player = AudioToolboxPlayer(ring: self.ring)
    }

    func setLocalMuted(_ muted: Bool) {
        stateLock.lock()
        localMuted = muted
        stateLock.unlock()
        if muted {
            ring.reset()
        }
    }

    func setSyncDelayMs(_ delayMs: Int) {
        ring.updateTargetFillMs(delayMs)
    }

    func setFallbackPeer(host: String, port: UInt16) {
        guard !host.isEmpty, port > 0 else { return }
        var sin = sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = port.bigEndian
        let ok = host.withCString { inet_pton(AF_INET, $0, &sin.sin_addr) }
        guard ok == 1 else { return }
        stateLock.lock()
        if peerAddr == nil {
            peerAddr = sin
        }
        if isMulticast && uplinkFD < 0 {
            let ufd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
            if ufd >= 0 {
                uplinkFD = ufd
            }
        }
        stateLock.unlock()
    }

    func copyPeerAddr(from other: UDPAudioReceiver) {
        other.stateLock.lock()
        let copied = other.peerAddr
        other.stateLock.unlock()
        guard let addr = copied else { return }
        stateLock.lock()
        if peerAddr == nil {
            peerAddr = addr
        }
        if isMulticast && uplinkFD < 0 {
            let ufd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
            if ufd >= 0 {
                uplinkFD = ufd
            }
        }
        stateLock.unlock()
    }

    func start() {
        stateLock.lock()
        loopStarted = true
        stateLock.unlock()
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            self?.receiveLoop()
        }
    }

    func stop() {
        stateLock.lock()
        if !running {
            stateLock.unlock()
            return
        }
        running = false
        let started = loopStarted
        stateLock.unlock()

        Darwin.shutdown(sockFD, SHUT_RDWR)
        if started {
            _ = loopDoneSem.wait(timeout: .now() + .milliseconds(120))
        }
        Darwin.close(sockFD)
        stateLock.lock()
        let ufd = uplinkFD
        uplinkFD = -1
        stateLock.unlock()
        if ufd >= 0 {
            Darwin.close(ufd)
        }
        player.stop()
    }

    func sendUplinkPacket(_ data: [UInt8], length: Int) {
        guard length > 0, length <= data.count else { return }
        stateLock.lock()
        let active = running
        let fd = isMulticast ? uplinkFD : sockFD
        var dest = peerAddr
        stateLock.unlock()
        guard active, fd >= 0, dest != nil else { return }

        data.withUnsafeBufferPointer { raw in
            guard let base = raw.baseAddress else { return }
            withUnsafePointer(to: &dest!) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                    _ = Darwin.sendto(fd, base, length, 0, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }
        }
    }

    private func isRunning() -> Bool {
        stateLock.lock()
        let r = running
        stateLock.unlock()
        return r
    }

    private func processAudioDatagram(_ buf: [UInt8], length n: Int, sender: sockaddr_in) {
        guard n >= audioHeaderSize else { return }
        guard let hdr = AudioPacketHeader.parse(from: buf, offset: 0),
              hdr.magic == audioMagicAUDS else { return }

        stateLock.lock()
        if !isMulticast {
            peerAddr = sender
        }
        let muted = localMuted
        stateLock.unlock()

        if hdr.streamKind != lastStreamKind {
            lastStreamKind = hdr.streamKind
            onStreamKindChanged?(hdr.streamKind)
        }
        guard !muted else { return }

        let plen = Int(hdr.payloadLen)
        if plen > 0 && audioHeaderSize + plen <= n {
            decoder.decodeAndPush(
                header: hdr,
                payload: buf,
                payloadOffset: audioHeaderSize,
                payloadLen: plen,
                into: ring,
                player: player
            )
        }
    }

    private func receiveLoop() {
        defer { loopDoneSem.signal() }
        var buf = [UInt8](repeating: 0, count: 4096)
        var sender = sockaddr_in()
        var senderLen = socklen_t(MemoryLayout<sockaddr_in>.size)

        while isRunning() {
            senderLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                let cap = raw.count
                return withUnsafeMutablePointer(to: &sender) { sPtr in
                    sPtr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                        Darwin.recvfrom(sockFD, base, cap, 0, sockPtr, &senderLen)
                    }
                }
            }
            if n <= 0 { continue }
            processAudioDatagram(buf, length: n, sender: sender)

            var burst = 1
            while isRunning() && burst < 8 {
                senderLen = socklen_t(MemoryLayout<sockaddr_in>.size)
                let bn = buf.withUnsafeMutableBytes { raw -> Int in
                    guard let base = raw.baseAddress else { return -1 }
                    let cap = raw.count
                    return withUnsafeMutablePointer(to: &sender) { sPtr in
                        sPtr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                            Darwin.recvfrom(sockFD, base, cap, MSG_DONTWAIT, sockPtr, &senderLen)
                        }
                    }
                }
                if bn > 0 {
                    burst += 1
                    processAudioDatagram(buf, length: bn, sender: sender)
                } else {
                    if bn < 0 && errno == EINTR { continue }
                    break
                }
            }
        }
    }
}

// MARK: - Local Stream Audio Receiver (ADB Forwarded _aud TCP + AUDU Uplink)

final class StreamAudioReceiver: AudioReceiverProtocol, @unchecked Sendable {
    private let port: UInt16
    private let ring: AudioJitterRing
    private let player: AudioToolboxPlayer
    private let decoder = AudioPacketDecoder()

    private let stateLock = NSLock()
    private let sendLock = NSLock()
    private var sockFD: Int32 = -1
    private var running = true
    private var localMuted = false
    private let loopDoneSem = DispatchSemaphore(value: 0)

    var onStreamKindChanged: ((UInt8) -> Void)?
    private var lastStreamKind: UInt8 = 255

    init(port: UInt16) {
        self.port = port
        self.ring = AudioJitterRing(targetFillMs: 15, maxBufferMs: 65)
        self.player = AudioToolboxPlayer(ring: self.ring)
    }

    func setLocalMuted(_ muted: Bool) {
        stateLock.lock()
        localMuted = muted
        stateLock.unlock()
        if muted {
            ring.reset()
        }
    }

    func setSyncDelayMs(_ delayMs: Int) {
        ring.updateTargetFillMs(delayMs)
    }

    func start() {
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            self?.connectAndLoop()
        }
    }

    func stop() {
        stateLock.lock()
        if !running {
            stateLock.unlock()
            return
        }
        running = false
        let fd = sockFD
        stateLock.unlock()

        if fd >= 0 {
            Darwin.shutdown(fd, SHUT_RDWR)
        }
        _ = loopDoneSem.wait(timeout: .now() + .milliseconds(250))

        stateLock.lock()
        let finalFD = sockFD
        sockFD = -1
        stateLock.unlock()
        if finalFD >= 0 {
            Darwin.close(finalFD)
        }
        player.stop()
    }

    func sendUplinkPacket(_ data: [UInt8], length: Int) {
        guard length > 0, length <= data.count else { return }
        stateLock.lock()
        let fd = running ? sockFD : -1
        stateLock.unlock()
        guard fd >= 0 else { return }

        sendLock.lock()
        defer { sendLock.unlock() }
        data.withUnsafeBufferPointer { raw in
            guard let base = raw.baseAddress else { return }
            var sent = 0
            while sent < length {
                let n = Darwin.send(fd, base + sent, length - sent, 0)
                if n > 0 {
                    sent += n
                } else if n < 0 && errno == EINTR {
                    continue
                } else {
                    break
                }
            }
        }
    }

    private func isRunning() -> Bool {
        stateLock.lock()
        let r = running
        stateLock.unlock()
        return r
    }

    private func connectOnce() -> Int32? {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }

        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &yes, socklen_t(MemoryLayout<Int32>.size))

        var rcvBuf: Int32 = 512 * 1024
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size))

        var tv = timeval(tv_sec: 0, tv_usec: 300_000)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        _ = "127.0.0.1".withCString { inet_pton(AF_INET, $0, &addr.sin_addr) }

        let res = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.connect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard res == 0 else {
            Darwin.close(fd)
            return nil
        }
        return fd
    }

    private func readExact(fd: Int32, into buf: inout [UInt8], count: Int) -> Bool {
        if buf.count < count {
            buf = [UInt8](repeating: 0, count: count)
        }
        var got = 0
        while got < count {
            if !isRunning() { return false }
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.recv(fd, base + got, count - got, 0)
            }
            if n > 0 {
                got += n
            } else if n == 0 {
                return false
            } else {
                let err = errno
                if err == EAGAIN || err == EWOULDBLOCK || err == EINTR {
                    continue
                }
                return false
            }
        }
        return true
    }

    private func connectAndLoop() {
        defer { loopDoneSem.signal() }
        let deadline = Date().addingTimeInterval(5.0)
        var hdrBuf = [UInt8](repeating: 0, count: audioHeaderSize)
        var payloadBuf = [UInt8](repeating: 0, count: 8192)

        while isRunning() && Date() < deadline {
            guard let fd = connectOnce() else {
                Thread.sleep(forTimeInterval: 0.08)
                continue
            }

            stateLock.lock()
            if !running {
                stateLock.unlock()
                Darwin.close(fd)
                return
            }
            sockFD = fd
            stateLock.unlock()

            var gotAnyPacket = false
            while isRunning() {
                guard readExact(fd: fd, into: &hdrBuf, count: audioHeaderSize) else { break }
                guard let hdr = AudioPacketHeader.parse(from: hdrBuf, offset: 0),
                      hdr.magic == audioMagicAUDS else {
                    break
                }
                gotAnyPacket = true
                if hdr.streamKind != lastStreamKind {
                    lastStreamKind = hdr.streamKind
                    onStreamKindChanged?(hdr.streamKind)
                }

                let plen = Int(hdr.payloadLen)
                guard plen <= 32768 else { break }
                if plen > 0 {
                    guard readExact(fd: fd, into: &payloadBuf, count: plen) else { break }
                    stateLock.lock()
                    let muted = localMuted
                    stateLock.unlock()
                    if !muted {
                        decoder.decodeAndPush(
                            header: hdr,
                            payload: payloadBuf,
                            payloadOffset: 0,
                            payloadLen: plen,
                            into: ring,
                            player: player
                        )
                    }
                }
            }

            stateLock.lock()
            if sockFD == fd {
                sockFD = -1
            }
            stateLock.unlock()
            Darwin.close(fd)

            if gotAnyPacket || !isRunning() {
                break
            }
            Thread.sleep(forTimeInterval: 0.08)
        }
    }
}

// MARK: - Self-Check (Header Roundtrip, IMA-ADPCM Stereo/Mono SNR, Jitter Ring)

func runAudioCodecSelfCheck() -> Bool {
    // 1. Header roundtrip (AUDS & AUDU)
    let hdr = AudioPacketHeader(
        magic: audioMagicAUDS,
        seq: 0x1234_5678,
        ptsMs: 98765,
        codec: audioCodecImaAdpcm,
        channels: 2,
        sampleRateDiv100: 480,
        payloadLen: 487,
        streamKind: audioKindCall,
        flags: audioFlagSourceMuted
    )
    var hBuf = [UInt8](repeating: 0, count: audioHeaderSize)
    hdr.write(into: &hBuf)
    guard let parsed = AudioPacketHeader.parse(from: hBuf), parsed == hdr, parsed.sampleRate == 48000 else {
        return false
    }

    func computeSNRDb(orig: [Int16], decoded: [Int16], count: Int) -> Double {
        var sigPow = 0.0
        var errPow = 0.0
        for i in 0..<count {
            let s = Double(orig[i])
            let e = s - Double(decoded[i])
            sigPow += s * s
            errPow += e * e
        }
        guard errPow > 0.0 else { return 99.0 }
        return 10.0 * log10(sigPow / errPow)
    }

    // 2. Stereo 48kHz 480-frame sine wave round-trip
    let stereoFrames = 480
    var stereoIn = [Int16](repeating: 0, count: stereoFrames * 2)
    for f in 0..<stereoFrames {
        let t = Double(f) / 48000.0
        stereoIn[f * 2] = Int16((16000.0 * sin(2.0 * .pi * 440.0 * t)).rounded())
        stereoIn[f * 2 + 1] = Int16((14000.0 * sin(2.0 * .pi * 660.0 * t)).rounded())
    }
    var stereoEnc = [UInt8]()
    let encBytesStereo = ImaAdpcmCodec.encodeBlock(pcm: stereoIn, sampleFrames: stereoFrames, channels: 2, out: &stereoEnc)
    guard encBytesStereo == 8 + (stereoFrames - 1) else { return false }

    var stereoDec = [Int16]()
    let decFramesStereo = ImaAdpcmCodec.decodeBlock(
        input: stereoEnc,
        inOff: 0,
        inLen: encBytesStereo,
        channels: 2,
        pcmOut: &stereoDec,
        maxFrames: stereoFrames
    )
    guard decFramesStereo == stereoFrames else { return false }
    let snrStereo = computeSNRDb(orig: stereoIn, decoded: stereoDec, count: stereoFrames * 2)
    guard snrStereo > 28.0 else { return false }

    // 3. Mono 16kHz 160-frame sine wave round-trip
    let monoFrames = 160
    var monoIn = [Int16](repeating: 0, count: monoFrames)
    for f in 0..<monoFrames {
        let t = Double(f) / 16000.0
        monoIn[f] = Int16((18000.0 * sin(2.0 * .pi * 520.0 * t)).rounded())
    }
    var monoEnc = [UInt8]()
    let encBytesMono = ImaAdpcmCodec.encodeBlock(pcm: monoIn, sampleFrames: monoFrames, channels: 1, out: &monoEnc)
    guard encBytesMono == 4 + ((monoFrames - 1 + 1) / 2) else { return false }

    var monoDec = [Int16]()
    let decFramesMono = ImaAdpcmCodec.decodeBlock(
        input: monoEnc,
        inOff: 0,
        inLen: encBytesMono,
        channels: 1,
        pcmOut: &monoDec,
        maxFrames: monoFrames
    )
    guard decFramesMono == monoFrames else { return false }
    let snrMono = computeSNRDb(orig: monoIn, decoded: monoDec, count: monoFrames)
    guard snrMono > 28.0 else { return false }

    // 4. AudioJitterRing prime + drift clamp + PLC underrun safety
    let ring = AudioJitterRing(sampleRate: 48000, channels: 2, targetFillMs: 20, maxBufferMs: 75)
    for _ in 0..<12 {
        ring.push(samples: stereoIn, sampleCount: stereoIn.count, sampleRate: 48000, channels: 2)
    }
    guard ring.bufferedMs <= 75, ring.overflowDrops >= 1 else { return false }
    var outBuf = [Int16](repeating: 0, count: 960)
    outBuf.withUnsafeMutableBufferPointer { raw in
        guard let base = raw.baseAddress else { return }
        ring.pop(into: base, sampleCount: 960)
        // Drain completely and check PLC underrun safety
        for _ in 0..<20 {
            ring.pop(into: base, sampleCount: 960)
        }
    }
    guard ring.underruns >= 1 else { return false }

    return true
}
