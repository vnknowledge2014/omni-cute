import AppKit
import AVFoundation
import CoreMedia
import Darwin
import Foundation
import GameController
import QuartzCore

// MARK: - Protocol Constants

let udpMagicVideo: UInt32 = 0x5544504D // "UDPM"
private let udpStreamMagicVideo: UInt32 = 0x55445056 // "UDPV"
let udpMagicCtrl: UInt32 = 0x55445043  // "UDPC"
private let replyMagicHello: UInt32 = 0x55445041     // "UDPA"
private let replyMagicClipboard: UInt32 = 0x55445052 // "UDPR"
private let replyMagicPong: UInt32 = 0x55445050      // "UDPP"
private let replyMagicAudioStatus: UInt32 = 0x55445045 // "UDPE"
private let replyMagicHaptic: UInt32 = 0x55445048      // "UDPH"
private let replyMagicDeviceHealth: UInt32 = 0x55445042 // "UDPB"

let headerSize = 20
private let streamVideoHeaderSize = 18
let maxChunkSize = 1340
let flagConfig: UInt8 = 0x01
let flagKeyFrame: UInt8 = 0x02
let flagFEC: UInt8 = 0x04

let cmdDown: UInt32 = 1
let cmdMove: UInt32 = 2
let cmdUp: UInt32 = 3
let cmdScroll: UInt32 = 4
let cmdKey: UInt32 = 5
private let cmdRequestIDR: UInt32 = 6
private let cmdScreenPower: UInt32 = 7
private let cmdKeepalive: UInt32 = 8
private let cmdPaste: UInt32 = 9
private let cmdStop: UInt32 = 10
let cmdPinchDown: UInt32 = 11
let cmdPinchMove: UInt32 = 12
let cmdPinchUp: UInt32 = 13
private let cmdRotate: UInt32 = 14
private let cmdCopySync: UInt32 = 15
private let cmdGetClipboard: UInt32 = 16
private let cmdPing: UInt32 = 17
private let cmdSetClipboard: UInt32 = 18
private let cmdSetAudioConfig: UInt32 = 20
private let cmdSetAudioSyncOffset: UInt32 = 21
private let cmdSetOrientation: UInt32 = 22
private let cmdInjectLocation: UInt32 = 26
private let cmdLaunchPackage: UInt32 = 27
private let cmdDismissNotif: UInt32 = 29
private let cmdCommitText: UInt32 = 30
private let cmdWakeUnlock: UInt32 = 31
private let cmdTypeSecret: UInt32 = 32
private let cmdSetBitrate: UInt32 = 33

private func isVarLenTextCommand(_ cmd: UInt32) -> Bool {
    cmd == cmdPaste
        || cmd == cmdSetClipboard
        || cmd == cmdLaunchPackage
        || cmd == cmdDismissNotif
        || cmd == cmdCommitText
        || cmd == cmdTypeSecret
        || cmd == cmdSetVirtualDisplay
}

// MARK: - Video-Rect Coordinate Mapping + Rotation + Check

func displayedVideoAspect(rawAspect: CGFloat, rotQuarter: Int) -> CGFloat {
    let safe = max(0.2, rawAspect)
    return ((rotQuarter & 1) == 1) ? (1.0 / safe) : safe
}

func computeVideoRect(in bounds: CGRect, videoAspect: CGFloat) -> CGRect {
    let w = bounds.width
    let h = bounds.height
    guard w > 0, h > 0, videoAspect > 0 else { return bounds }
    let boundsAspect = w / h
    if boundsAspect > videoAspect {
        let vidW = h * videoAspect
        let x = bounds.minX + (w - vidW) * 0.5
        return CGRect(x: x, y: bounds.minY, width: vidW, height: h)
    } else {
        let vidH = w / videoAspect
        let y = bounds.minY + (h - vidH) * 0.5
        return CGRect(x: bounds.minX, y: y, width: w, height: vidH)
    }
}

func mapViewPointToNormalized(
    _ pt: CGPoint,
    in bounds: CGRect,
    videoAspect: CGFloat,
    rotQuarter: Int = 0
) -> (nx: Int, ny: Int, inside: Bool) {
    let vRect = computeVideoRect(in: bounds, videoAspect: videoAspect)
    let inside = vRect.width > 0
        && vRect.height > 0
        && pt.x >= vRect.minX
        && pt.x <= vRect.maxX
        && pt.y >= vRect.minY
        && pt.y <= vRect.maxY
    let vw = max(1.0, vRect.width)
    let vh = max(1.0, vRect.height)
    let u = min(max((pt.x - vRect.minX) / vw, 0.0), 1.0)
    let v = min(max((vRect.maxY - pt.y) / vh, 0.0), 1.0)

    let tx: CGFloat
    let ty: CGFloat
    switch rotQuarter & 3 {
    case 1: // 90° CW: inverse is (v, 1 - u)
        tx = v
        ty = 1.0 - u
    case 2: // 180°: inverse is (1 - u, 1 - v)
        tx = 1.0 - u
        ty = 1.0 - v
    case 3: // 270° CW: inverse is (1 - v, u)
        tx = 1.0 - v
        ty = u
    default: // 0°
        tx = u
        ty = v
    }

    let nx = Int((tx * 65535.0).rounded())
    let ny = Int((ty * 65535.0).rounded())
    return (nx, ny, inside)
}

func forwardRotateNormalized(nx: Int, ny: Int, rotQuarter: Int) -> (u: CGFloat, v: CGFloat) {
    let tx = min(max(CGFloat(nx) / 65535.0, 0.0), 1.0)
    let ty = min(max(CGFloat(ny) / 65535.0, 0.0), 1.0)
    switch rotQuarter & 3 {
    case 1: return (1.0 - ty, tx)
    case 2: return (1.0 - tx, 1.0 - ty)
    case 3: return (ty, 1.0 - tx)
    default: return (tx, ty)
    }
}

func rotateScrollDelta(hMilli: Int32, vMilli: Int32, rotQuarter: Int) -> (hMilli: Int32, vMilli: Int32) {
    @inline(__always)
    func neg(_ x: Int32) -> Int32 { x == Int32.min ? Int32.max : -x }
    switch rotQuarter & 3 {
    case 1: return (neg(vMilli), hMilli)
    case 2: return (neg(hMilli), neg(vMilli))
    case 3: return (vMilli, neg(hMilli))
    default: return (hMilli, vMilli)
    }
}

func runCoordinateMappingCheck() -> Bool {
    let portraitBounds = CGRect(x: 0, y: 0, width: 1536, height: 960)
    let portraitAspect: CGFloat = 1440.0 / 2960.0
    let pRect = computeVideoRect(in: portraitBounds, videoAspect: portraitAspect)

    let center = mapViewPointToNormalized(CGPoint(x: 768, y: 480), in: portraitBounds, videoAspect: portraitAspect)
    guard center.inside, abs(center.nx - 32768) <= 1, abs(center.ny - 32768) <= 1 else { return false }

    let leftBar = mapViewPointToNormalized(CGPoint(x: 100, y: 480), in: portraitBounds, videoAspect: portraitAspect)
    guard !leftBar.inside else { return false }

    let topLeft = mapViewPointToNormalized(CGPoint(x: pRect.minX, y: pRect.maxY), in: portraitBounds, videoAspect: portraitAspect)
    guard topLeft.inside, topLeft.nx == 0, topLeft.ny == 0 else { return false }

    let bottomRight = mapViewPointToNormalized(CGPoint(x: pRect.maxX, y: pRect.minY), in: portraitBounds, videoAspect: portraitAspect)
    guard bottomRight.inside, bottomRight.nx == 65535, bottomRight.ny == 65535 else { return false }

    let landscapeBounds = CGRect(x: 0, y: 0, width: 1000, height: 800)
    let landscapeAspect: CGFloat = 2960.0 / 1440.0
    let lCenter = mapViewPointToNormalized(CGPoint(x: 500, y: 400), in: landscapeBounds, videoAspect: landscapeAspect)
    guard lCenter.inside, abs(lCenter.nx - 32768) <= 1, abs(lCenter.ny - 32768) <= 1 else { return false }

    let topBar = mapViewPointToNormalized(CGPoint(x: 500, y: 750), in: landscapeBounds, videoAspect: landscapeAspect)
    guard !topBar.inside else { return false }

    // Verify all 4 independent rotation angles (0=0°, 1=90°CW, 2=180°, 3=270°CW)
    let sqBounds = CGRect(x: 0, y: 0, width: 1200, height: 1200)
    let expectedTopLeft: [(Int, Int)] = [(0, 0), (0, 65535), (65535, 65535), (65535, 0)]
    let expectedTopRight: [(Int, Int)] = [(65535, 0), (0, 0), (0, 65535), (65535, 65535)]
    let expectedBottomLeft: [(Int, Int)] = [(0, 65535), (65535, 65535), (65535, 0), (0, 0)]
    let expectedBottomRight: [(Int, Int)] = [(65535, 65535), (65535, 0), (0, 0), (0, 65535)]

    for rot in 0..<4 {
        let dispAsp = displayedVideoAspect(rawAspect: portraitAspect, rotQuarter: rot)
        if (rot & 1) == 1 {
            guard abs(dispAsp - landscapeAspect) < 0.001 else { return false }
        } else {
            guard abs(dispAsp - portraitAspect) < 0.001 else { return false }
        }
        let vr = computeVideoRect(in: sqBounds, videoAspect: dispAsp)
        let c = mapViewPointToNormalized(CGPoint(x: 600, y: 600), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)
        guard c.inside, abs(c.nx - 32768) <= 1, abs(c.ny - 32768) <= 1 else { return false }

        let tl = mapViewPointToNormalized(CGPoint(x: vr.minX, y: vr.maxY), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)
        let tr = mapViewPointToNormalized(CGPoint(x: vr.maxX, y: vr.maxY), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)
        let bl = mapViewPointToNormalized(CGPoint(x: vr.minX, y: vr.minY), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)
        let br = mapViewPointToNormalized(CGPoint(x: vr.maxX, y: vr.minY), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)

        guard tl.inside, tl.nx == expectedTopLeft[rot].0, tl.ny == expectedTopLeft[rot].1 else { return false }
        guard tr.inside, tr.nx == expectedTopRight[rot].0, tr.ny == expectedTopRight[rot].1 else { return false }
        guard bl.inside, bl.nx == expectedBottomLeft[rot].0, bl.ny == expectedBottomLeft[rot].1 else { return false }
        guard br.inside, br.nx == expectedBottomRight[rot].0, br.ny == expectedBottomRight[rot].1 else { return false }

        // Forward-inverse roundtrip at arbitrary interior point
        let probe = mapViewPointToNormalized(CGPoint(x: vr.minX + vr.width * 0.25, y: vr.maxY - vr.height * 0.70), in: sqBounds, videoAspect: dispAsp, rotQuarter: rot)
        let fwd = forwardRotateNormalized(nx: probe.nx, ny: probe.ny, rotQuarter: rot)
        guard abs(fwd.u - 0.25) < 0.002, abs(fwd.v - 0.70) < 0.002 else { return false }
    }

    // Verify scroll delta rotation across all 4 angles
    let s0 = rotateScrollDelta(hMilli: 120, vMilli: 340, rotQuarter: 0)
    let s1 = rotateScrollDelta(hMilli: 120, vMilli: 340, rotQuarter: 1)
    let s2 = rotateScrollDelta(hMilli: 120, vMilli: 340, rotQuarter: 2)
    let s3 = rotateScrollDelta(hMilli: 120, vMilli: 340, rotQuarter: 3)
    guard s0 == (120, 340), s1 == (-340, 120), s2 == (-120, -340), s3 == (340, -120) else { return false }

    return true
}

// MARK: - LMAX Pre-Allocated Video Reassembly Slot & Ring Buffer + Unit Check

enum SlotState: UInt8 {
    case empty = 0
    case assembling = 1
    case readyWaitingOrder = 2
}

final class VideoReassemblySlot {
    static let initialMaxChunks = 64

    private var maxChunks: Int = initialMaxChunks
    var dataBuf: [UInt8] = [UInt8](repeating: 0, count: initialMaxChunks * maxChunkSize)
    var chunkLens: [UInt16] = [UInt16](repeating: 0, count: initialMaxChunks)
    var chunkPresent: [UInt8] = [UInt8](repeating: 0, count: initialMaxChunks)

    var fecBuf: [UInt8] = [UInt8](repeating: 0, count: 4 * maxRsFecPayloadSize)
    var fecRawLens: [UInt16] = [UInt16](repeating: 0, count: 4)
    var fecLenXors: [UInt16] = [UInt16](repeating: 0, count: 4)
    var fecPresentMask: UInt8 = 0

    var state: SlotState = .empty
    var frameSeq: UInt32 = 0
    var dataCount: Int = 0
    var fecCount: Int = 1
    var flags: UInt8 = 0
    var videoWidth: Int = 0
    var videoHeight: Int = 0
    var createdAt: UInt64 = 0
    var dataReceivedCount: Int = 0
    var nackCount: Int = 0
    var lastNackNs: UInt64 = 0
    var hadRetransmit: Bool = false

    private func ensureCapacity(chunks: Int) {
        guard chunks > maxChunks else { return }
        let newCap = max(chunks, maxChunks * 2)
        chunkLens = [UInt16](repeating: 0, count: newCap)
        chunkPresent = [UInt8](repeating: 0, count: newCap)
        dataBuf = [UInt8](repeating: 0, count: newCap * maxChunkSize)
        maxChunks = newCap
    }

    func reset() {
        let limit = min(dataCount, maxChunks)
        if limit > 0 {
            chunkPresent.withUnsafeMutableBufferPointer { ptr in
                if let base = ptr.baseAddress {
                    memset(base, 0, limit)
                }
            }
            chunkLens.withUnsafeMutableBufferPointer { ptr in
                if let base = ptr.baseAddress {
                    memset(base, 0, limit * MemoryLayout<UInt16>.stride)
                }
            }
        }
        state = .empty
        frameSeq = 0
        dataCount = 0
        fecCount = 1
        flags = 0
        videoWidth = 0
        videoHeight = 0
        createdAt = 0
        dataReceivedCount = 0
        fecPresentMask = 0
        nackCount = 0
        lastNackNs = 0
        hadRetransmit = false
    }

    func begin(
        frameSeq: UInt32,
        dataCount: Int,
        fecCount: Int,
        flags: UInt8,
        videoWidth: Int,
        videoHeight: Int,
        createdAt: UInt64
    ) {
        ensureCapacity(chunks: dataCount)
        if dataCount > 0 {
            chunkPresent.withUnsafeMutableBufferPointer { ptr in
                if let base = ptr.baseAddress {
                    memset(base, 0, dataCount)
                }
            }
            chunkLens.withUnsafeMutableBufferPointer { ptr in
                if let base = ptr.baseAddress {
                    memset(base, 0, dataCount * MemoryLayout<UInt16>.stride)
                }
            }
        }
        self.frameSeq = frameSeq
        self.dataCount = dataCount
        self.fecCount = max(1, min(4, fecCount))
        self.flags = flags
        self.videoWidth = videoWidth
        self.videoHeight = videoHeight
        self.createdAt = createdAt
        self.dataReceivedCount = 0
        self.fecPresentMask = 0
        self.nackCount = 0
        self.lastNackNs = 0
        self.hadRetransmit = false
        self.state = .assembling
    }

    func storeDataChunk(fragIdx: Int, from packetBuf: [UInt8], offset: Int, length: Int, isRetransmit: Bool = false) {
        guard fragIdx >= 0, fragIdx < dataCount, length > 0, length <= maxChunkSize else { return }
        guard offset >= 0, offset + length <= packetBuf.count else { return }
        let dstOff = fragIdx * maxChunkSize
        dataBuf.withUnsafeMutableBufferPointer { dstRaw in
            packetBuf.withUnsafeBufferPointer { srcRaw in
                guard let dstBase = dstRaw.baseAddress, let srcBase = srcRaw.baseAddress else { return }
                memcpy(dstBase + dstOff, srcBase + offset, length)
            }
        }
        chunkLens[fragIdx] = UInt16(length)
        if chunkPresent[fragIdx] == 0 {
            chunkPresent[fragIdx] = 1
            dataReceivedCount += 1
            if isRetransmit {
                hadRetransmit = true
            }
        }
    }

    func canFinishViaFec() -> Bool {
        let missingTotal = dataCount - dataReceivedCount
        if missingTotal <= 0 { return true }
        if (flags & flagRsFec) != 0 && dataCount <= ReedSolomonGF256.maxDataShards {
            return missingTotal <= fecCount
        }
        return canFinishViaXorFec()
    }

    func canFinishViaXorFec() -> Bool {
        let missingTotal = dataCount - dataReceivedCount
        if missingTotal <= 0 { return true }
        let groups = max(1, min(4, fecCount))
        if missingTotal > groups { return false }
        for g in 0..<groups {
            var missingInGroup = 0
            var idx = g
            while idx < dataCount {
                if chunkPresent[idx] == 0 {
                    missingInGroup += 1
                    if missingInGroup > 1 { return false }
                }
                idx += groups
            }
        }
        return true
    }

    func firstMissingBitmap32() -> (baseFragIdx: UInt32, mask: UInt32, missingCount: Int)? {
        let missingTotal = dataCount - dataReceivedCount
        guard missingTotal >= 1 else { return nil }
        var firstMissing = -1
        for i in 0..<dataCount {
            if chunkPresent[i] == 0 {
                firstMissing = i
                break
            }
        }
        guard firstMissing >= 0 else { return nil }
        var mask: UInt32 = 0
        let limit = min(32, dataCount - firstMissing)
        for k in 0..<limit {
            if chunkPresent[firstMissing + k] == 0 {
                mask |= (UInt32(1) << k)
            }
        }
        guard mask != 0 else { return nil }
        return (UInt32(firstMissing), mask, missingTotal)
    }

    func storeFecChunk(groupIdx: Int, lenXor: Int, from packetBuf: [UInt8], offset: Int, length: Int) {
        guard groupIdx >= 0, groupIdx < fecCount, length > 0, length <= maxRsFecPayloadSize else { return }
        guard offset >= 0, offset + length <= packetBuf.count else { return }
        let dstOff = groupIdx * maxRsFecPayloadSize
        fecBuf.withUnsafeMutableBufferPointer { dstRaw in
            packetBuf.withUnsafeBufferPointer { srcRaw in
                guard let dstBase = dstRaw.baseAddress, let srcBase = srcRaw.baseAddress else { return }
                memcpy(dstBase + dstOff, srcBase + offset, length)
            }
        }
        fecRawLens[groupIdx] = UInt16(length)
        fecLenXors[groupIdx] = UInt16(max(0, min(65535, lenXor)))
        fecPresentMask |= UInt8(1 << groupIdx)
    }

    func tryCompleteInPlace() -> (complete: Bool, fecRecovered: Bool) {
        guard dataCount > 0 else { return (false, false) }
        if dataReceivedCount == dataCount {
            return (true, false)
        }

        if (flags & flagRsFec) != 0 && dataCount <= ReedSolomonGF256.maxDataShards {
            if let recovered = ReedSolomonGF256.decodeSlotInPlace(
                dataCount: dataCount,
                fecCount: fecCount,
                maxChunkSize: maxChunkSize,
                maxFecPayload: maxRsFecPayloadSize,
                dataBuf: &dataBuf,
                chunkLens: &chunkLens,
                chunkPresent: &chunkPresent,
                fecBuf: fecBuf,
                fecRawLens: fecRawLens,
                fecPresentMask: fecPresentMask
            ) {
                dataReceivedCount += recovered
                return (true, recovered > 0)
            }
            return (false, false)
        }

        let groups = max(1, min(4, fecCount))
        if dataCount - dataReceivedCount > groups {
            return (false, false)
        }

        // Stack-only pre-check for all interleaved FEC groups before mutating dataBuf
        var m0 = -1, m1 = -1, m2 = -1, m3 = -1
        var rLen0 = 0, rLen1 = 0, rLen2 = 0, rLen3 = 0
        var c0 = 0, c1 = 0, c2 = 0, c3 = 0

        for g in 0..<groups {
            var members = 0
            var missingIdx = -1
            var lenXorAcc = 0
            var idx = g
            while idx < dataCount {
                members += 1
                if chunkPresent[idx] == 0 {
                    if missingIdx != -1 {
                        return (false, false)
                    }
                    missingIdx = idx
                } else {
                    lenXorAcc ^= Int(chunkLens[idx])
                }
                idx += groups
            }

            if missingIdx == -1 { continue }
            guard (fecPresentMask & UInt8(1 << g)) != 0 else { return (false, false) }

            let fLenXor = Int(fecLenXors[g])
            let recoveredLen = (members == 1) ? fLenXor : (fLenXor ^ lenXorAcc)
            guard recoveredLen > 0, recoveredLen <= maxChunkSize else { return (false, false) }
            if members == 1 && recoveredLen > Int(fecRawLens[g]) {
                return (false, false)
            }

            switch g {
            case 0: m0 = missingIdx; rLen0 = recoveredLen; c0 = members
            case 1: m1 = missingIdx; rLen1 = recoveredLen; c1 = members
            case 2: m2 = missingIdx; rLen2 = recoveredLen; c2 = members
            default: m3 = missingIdx; rLen3 = recoveredLen; c3 = members
            }
        }

        // All missing chunks are recoverable: reconstruct in-place with zero heap allocations
        for g in 0..<groups {
            let missingIdx: Int
            let recoveredLen: Int
            let members: Int
            switch g {
            case 0: missingIdx = m0; recoveredLen = rLen0; members = c0
            case 1: missingIdx = m1; recoveredLen = rLen1; members = c1
            case 2: missingIdx = m2; recoveredLen = rLen2; members = c2
            default: missingIdx = m3; recoveredLen = rLen3; members = c3
            }
            if missingIdx < 0 { continue }

            let dstOff = missingIdx * maxChunkSize
            let fecOff = g * maxRsFecPayloadSize
            let fecCopyCap = min(recoveredLen, Int(fecRawLens[g]))

            dataBuf.withUnsafeMutableBufferPointer { dstRaw in
                fecBuf.withUnsafeBufferPointer { fecRaw in
                    guard let dstBase = dstRaw.baseAddress, let fecBase = fecRaw.baseAddress else { return }
                    let dstPtr = dstBase + dstOff
                    if fecCopyCap < recoveredLen {
                        memset(dstPtr + fecCopyCap, 0, recoveredLen - fecCopyCap)
                    }
                    if fecCopyCap > 0 {
                        memcpy(dstPtr, fecBase + fecOff, fecCopyCap)
                    }
                    if members > 1 {
                        var idx = g
                        while idx < dataCount {
                            if idx != missingIdx {
                                let mOff = idx * maxChunkSize
                                let limit = min(recoveredLen, Int(chunkLens[idx]))
                                let mPtr = dstBase + mOff
                                for b in 0..<limit {
                                    dstPtr[b] ^= mPtr[b]
                                }
                            }
                            idx += groups
                        }
                    }
                }
            }

            chunkLens[missingIdx] = UInt16(recoveredLen)
            chunkPresent[missingIdx] = 1
            dataReceivedCount += 1
        }

        return (true, true)
    }

    func copyAssembledBytes(into dest: inout [UInt8]) -> Int {
        var totalLen = 0
        for idx in 0..<dataCount {
            totalLen += Int(chunkLens[idx])
        }
        guard totalLen > 0 else { return 0 }
        if dest.count < totalLen {
            dest = [UInt8](repeating: 0, count: max(totalLen, dest.count * 2))
        }
        var writePos = 0
        dest.withUnsafeMutableBufferPointer { dstRaw in
            dataBuf.withUnsafeBufferPointer { srcRaw in
                guard let dstBase = dstRaw.baseAddress, let srcBase = srcRaw.baseAddress else { return }
                for idx in 0..<dataCount {
                    let len = Int(chunkLens[idx])
                    if len > 0 {
                        memcpy(dstBase + writePos, srcBase + (idx * maxChunkSize), len)
                        writePos += len
                    }
                }
            }
        }
        return totalLen
    }
}

private func makeSyntheticUDPPacket(
    seq: UInt32,
    fragIdx: UInt16,
    dataCount: UInt16,
    flags: UInt8,
    fecCount: UInt8,
    payloadLen: UInt16,
    vidW: UInt16 = 928,
    vidH: UInt16 = 1920,
    body: [UInt8]
) -> [UInt8] {
    var pkt = [UInt8](repeating: 0, count: headerSize + body.count)
    func putU32(_ val: UInt32, at off: Int) {
        pkt[off] = UInt8((val >> 24) & 0xFF)
        pkt[off + 1] = UInt8((val >> 16) & 0xFF)
        pkt[off + 2] = UInt8((val >> 8) & 0xFF)
        pkt[off + 3] = UInt8(val & 0xFF)
    }
    func putU16(_ val: UInt16, at off: Int) {
        pkt[off] = UInt8((val >> 8) & 0xFF)
        pkt[off + 1] = UInt8(val & 0xFF)
    }
    putU32(udpMagicVideo, at: 0)
    putU32(seq, at: 4)
    putU16(fragIdx, at: 8)
    putU16(dataCount, at: 10)
    pkt[12] = flags
    pkt[13] = (fecCount & 0x0F) << 4
    putU16(payloadLen, at: 14)
    putU16(vidW, at: 16)
    putU16(vidH, at: 18)
    for i in 0..<body.count {
        pkt[headerSize + i] = body[i]
    }
    return pkt
}

func runXORFECCheck() -> Bool {
    let slot = VideoReassemblySlot()
    var outScratch = [UInt8](repeating: 0, count: 64 * maxChunkSize)

    func verifyBurstCase(seq: UInt32, lengths: [Int], fecCount: Int, dropIndices: [Int]) -> Bool {
        var orig: [UInt8] = []
        orig.reserveCapacity(lengths.reduce(0, +))
        var chunkSlices: [[UInt8]] = []
        for (cIdx, len) in lengths.enumerated() {
            var c = [UInt8](repeating: 0, count: len)
            for b in 0..<len {
                c[b] = UInt8((b * 31 + cIdx * 17 + 7) & 0xFF)
            }
            orig.append(contentsOf: c)
            chunkSlices.append(c)
        }

        var fecBufs = [[UInt8]](repeating: [UInt8](repeating: 0, count: maxChunkSize), count: fecCount)
        var fecLenXors = [Int](repeating: 0, count: fecCount)
        var fecMaxLens = [Int](repeating: 0, count: fecCount)
        for (idx, c) in chunkSlices.enumerated() {
            let g = idx % fecCount
            for b in 0..<c.count { fecBufs[g][b] ^= c[b] }
            fecLenXors[g] ^= c.count
            fecMaxLens[g] = max(fecMaxLens[g], c.count)
        }

        slot.begin(
            frameSeq: seq,
            dataCount: lengths.count,
            fecCount: fecCount,
            flags: 0,
            videoWidth: 928,
            videoHeight: 1920,
            createdAt: 0
        )
        let dropSet = Set(dropIndices)
        for idx in 0..<chunkSlices.count where !dropSet.contains(idx) {
            slot.storeDataChunk(fragIdx: idx, from: chunkSlices[idx], offset: 0, length: chunkSlices[idx].count)
        }
        for g in 0..<fecCount where fecMaxLens[g] > 0 {
            slot.storeFecChunk(groupIdx: g, lenXor: fecLenXors[g], from: fecBufs[g], offset: 0, length: fecMaxLens[g])
        }

        let res = slot.tryCompleteInPlace()
        guard res.complete, res.fecRecovered else { return false }
        let outLen = slot.copyAssembledBytes(into: &outScratch)
        guard outLen == orig.count else { return false }
        for i in 0..<outLen {
            if outScratch[i] != orig[i] { return false }
        }
        slot.reset()
        return true
    }

    // 1. Single-chunk duplicate FEC
    guard verifyBurstCase(seq: 42, lengths: [777], fecCount: 1, dropIndices: [0]) else { return false }
    // 2. 4-chunk 2-group FEC: drop 2 consecutive chunks & short tail (reusing same slot!)
    guard verifyBurstCase(seq: 43, lengths: [1340, 1340, 1340, 517], fecCount: 2, dropIndices: [1, 2]) else { return false }
    guard verifyBurstCase(seq: 44, lengths: [1340, 1340, 1340, 517], fecCount: 2, dropIndices: [2, 3]) else { return false }
    // 3. 16-chunk 4-group burst FEC: drop 4 consecutive chunks in middle and at tail
    let bigLens = [Int](repeating: 1340, count: 15) + [433]
    guard verifyBurstCase(seq: 45, lengths: bigLens, fecCount: 4, dropIndices: [5, 6, 7, 8]) else { return false }
    guard verifyBurstCase(seq: 46, lengths: bigLens, fecCount: 4, dropIndices: [12, 13, 14, 15]) else { return false }
    return true
}

func runSequenceIntegrityCheck() -> Bool {
    guard let rx = UDPVideoReceiver(bindSocket: false) else { return false }
    var emittedCount = 0
    var idrRequests = 0
    rx.onSampleBuffer = { _, _, _ in
        emittedCount += 1
    }
    rx.onRequestIDR = {
        idrRequests += 1
    }

    let sps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x80, 0x0A, 0xDA, 0x03, 0xA0, 0x3C, 0x68, 0x06, 0xD0, 0xA1, 0x35]
    let pps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x06, 0xE2]
    let idrSlice: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21, 0xA0]
    let pSlice: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x41, 0x9A, 0x22, 0x11]

    var tNs: UInt64 = 1_000_000_000
    // seq 1: IDR + config -> emitted #1
    let p1 = makeSyntheticUDPPacket(seq: 1, fragIdx: 0, dataCount: 1, flags: flagConfig | flagKeyFrame, fecCount: 1, payloadLen: UInt16(sps.count + pps.count + idrSlice.count), body: sps + pps + idrSlice)
    rx.feedRawPacketForTest(p1, nowNs: tNs)
    guard emittedCount == 1 else { return false }

    // seq 2: consecutive P-frame -> emitted #2
    tNs += 16_000_000
    let p2 = makeSyntheticUDPPacket(seq: 2, fragIdx: 0, dataCount: 1, flags: 0, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
    rx.feedRawPacketForTest(p2, nowNs: tNs)
    guard emittedCount == 2 else { return false }

    // seq 3 LOST (only 1 of 4 chunks arrives)
    tNs += 16_000_000
    let p3Partial = makeSyntheticUDPPacket(seq: 3, fragIdx: 0, dataCount: 4, flags: 0, fecCount: 2, payloadLen: 10, body: [UInt8](repeating: 1, count: 10))
    rx.feedRawPacketForTest(p3Partial, nowNs: tNs)

    // seq 4: P-frame after gap MUST NOT be emitted into VideoToolbox!
    tNs += 5_000_000
    let p4 = makeSyntheticUDPPacket(seq: 4, fragIdx: 0, dataCount: 1, flags: 0, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
    rx.feedRawPacketForTest(p4, nowNs: tNs)
    guard emittedCount == 2 else { return false }

    // Feed trailing FEC packet for buffered seq 4 first -> MUST NOT create zombie slot!
    let p4Fec = makeSyntheticUDPPacket(seq: 4, fragIdx: 1, dataCount: 1, flags: flagFEC, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
    rx.feedRawPacketForTest(p4Fec, nowNs: tNs)
    // Advance 110ms (> 100ms prune cutoff) -> pruneStaleBuckets triggers IDR request & prevents corruption
    tNs += 110_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard emittedCount == 2, idrRequests >= 1, rx.corruptGapsPrevented >= 1 else { return false }

    // seq 5: another P-frame (+ trailing FEC) while unsynced MUST NOT be emitted or create zombie slot
    tNs += 16_000_000
    let p5 = makeSyntheticUDPPacket(seq: 5, fragIdx: 0, dataCount: 1, flags: 0, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
    let p5Fec = makeSyntheticUDPPacket(seq: 5, fragIdx: 1, dataCount: 1, flags: flagFEC, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
    rx.feedRawPacketForTest(p5, nowNs: tNs)
    rx.feedRawPacketForTest(p5Fec, nowNs: tNs)
    guard emittedCount == 2 else { return false }

    // seq 6: 2-chunk fresh IDR starting at tNs; prune at +30ms MUST preserve fresh IDR!
    tNs += 20_000_000
    let half1 = Array(idrSlice.prefix(4))
    let half2 = Array(idrSlice.dropFirst(4))
    let p6Chunk0 = makeSyntheticUDPPacket(seq: 6, fragIdx: 0, dataCount: 2, flags: flagKeyFrame, fecCount: 1, payloadLen: UInt16(half1.count), body: half1)
    rx.feedRawPacketForTest(p6Chunk0, nowNs: tNs)
    tNs += 30_000_000
    rx.feedRawPacketForTest([], nowNs: tNs) // runs prune at 30ms < 100ms
    tNs += 5_000_000
    let p6Chunk1 = makeSyntheticUDPPacket(seq: 6, fragIdx: 1, dataCount: 2, flags: flagKeyFrame, fecCount: 1, payloadLen: UInt16(half2.count), body: half2)
    rx.feedRawPacketForTest(p6Chunk1, nowNs: tNs)
    guard emittedCount == 3 else { return false }

    // seq 7...26: 20 consecutive P-frames wrapping across the 16-slot ring buffer
    for seq in UInt32(7)...UInt32(26) {
        tNs += 16_000_000
        let pkt = makeSyntheticUDPPacket(seq: seq, fragIdx: 0, dataCount: 1, flags: 0, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice)
        rx.feedRawPacketForTest(pkt, nowNs: tNs)
    }
    guard emittedCount == 23 else { return false }

    return true
}

// MARK: - H.264 Annex-B -> AVCC + AVSampleBufferDisplayLayer Decoder

private func parseAnnexBNALURanges(_ buf: [UInt8], count: Int, into ranges: inout [(start: Int, length: Int)]) {
    ranges.removeAll(keepingCapacity: true)
    if count < 4 { return }

    buf.withUnsafeBufferPointer { raw in
        guard let bytes = raw.baseAddress else { return }
        var i = 0
        var naluStart = -1

        while i < count {
            var scLen = 0
            if i + 3 < count && bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 0 && bytes[i + 3] == 1 {
                scLen = 4
            } else if i + 2 < count && bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 1 {
                scLen = 3
            }

            if scLen > 0 {
                if naluStart >= 0 && i > naluStart {
                    ranges.append((start: naluStart, length: i - naluStart))
                }
                i += scLen
                naluStart = i
            } else {
                i += 1
            }
        }
        if naluStart >= 0 && count > naluStart {
            ranges.append((start: naluStart, length: count - naluStart))
        }
    }
}

private func byteRangeEqualsArray(_ buf: [UInt8], start: Int, len: Int, to existing: [UInt8]) -> Bool {
    guard len == existing.count else { return false }
    for i in 0..<len {
        if buf[start + i] != existing[i] { return false }
    }
    return true
}

private func copyByteRange(_ buf: [UInt8], start: Int, len: Int, into dst: inout [UInt8]) {
    dst.removeAll(keepingCapacity: true)
    dst.reserveCapacity(len)
    for i in 0..<len {
        dst.append(buf[start + i])
    }
}

// MARK: - Video Receivers (Shared H.264/HEVC Annex-B -> AVCC/HVCC + UDP/Stream)

struct UDPTelemetry: Sendable {
    let fps: Int
    let mbps: Double
    let fecRecovered: UInt64
    let nackRecovered: UInt64
    let droppedFrames: UInt64
    let corruptGaps: UInt64
    let deliveredFrames: UInt64
    let videoWidth: Int
    let videoHeight: Int
    let jitterMs: Int
    let activeCodec: VideoCodec
    let isCameraStream: Bool

    init(
        fps: Int,
        mbps: Double,
        fecRecovered: UInt64,
        nackRecovered: UInt64,
        droppedFrames: UInt64,
        corruptGaps: UInt64,
        deliveredFrames: UInt64,
        videoWidth: Int,
        videoHeight: Int,
        jitterMs: Int,
        activeCodec: VideoCodec = .h264,
        isCameraStream: Bool = false
    ) {
        self.fps = fps
        self.mbps = mbps
        self.fecRecovered = fecRecovered
        self.nackRecovered = nackRecovered
        self.droppedFrames = droppedFrames
        self.corruptGaps = corruptGaps
        self.deliveredFrames = deliveredFrames
        self.videoWidth = videoWidth
        self.videoHeight = videoHeight
        self.jitterMs = jitterMs
        self.activeCodec = activeCodec
        self.isCameraStream = isCameraStream
    }
}

protocol VideoReceiverProtocol: AnyObject {
    var onSampleBuffer: ((CMSampleBuffer, Int, Int) -> Void)? { get set }
    var onRequestIDR: (() -> Void)? { get set }
    var onTelemetry: ((UDPTelemetry) -> Void)? { get set }
    func start()
    func stop()
    func invalidateSync()
}

final class H264SampleAssembler {
    private var cachedVPS: [UInt8] = []
    private var cachedSPS: [UInt8] = []
    private var cachedPPS: [UInt8] = []
    private var formatDesc: CMVideoFormatDescription?
    private(set) var activeCodec: VideoCodec = .h264
    var hasSyncedFirstIDR = false
    private var lastPTS: CMTime = .invalid
    private var lastPLIRequestNs: UInt64 = 0

    private var avccScratch = [UInt8](repeating: 0, count: 256 * 1024)
    private var naluRanges: [(start: Int, length: Int)] = {
        var r: [(start: Int, length: Int)] = []
        r.reserveCapacity(16)
        return r
    }()
    private var sliceNaluRanges: [(start: Int, length: Int)] = {
        var r: [(start: Int, length: Int)] = []
        r.reserveCapacity(16)
        return r
    }()

    var onSampleBuffer: ((CMSampleBuffer, Int, Int) -> Void)?
    var onRequestIDR: (() -> Void)?
    var onCodecChanged: ((VideoCodec) -> Void)?

    func invalidateSync() {
        hasSyncedFirstIDR = false
    }

    func requestIDRLimited(nowNs: UInt64) {
        if nowNs &- lastPLIRequestNs > 250_000_000 { // max once per 250ms to avoid IDR storms on slow links
            lastPLIRequestNs = nowNs
            onRequestIDR?()
        }
    }

    private func resetDecoderStateForCodec(_ newCodec: VideoCodec) {
        activeCodec = newCodec
        cachedVPS.removeAll(keepingCapacity: true)
        cachedSPS.removeAll(keepingCapacity: true)
        cachedPPS.removeAll(keepingCapacity: true)
        formatDesc = nil
        hasSyncedFirstIDR = false
        onCodecChanged?(newCodec)
    }

    @discardableResult
    func processAnnexBFrame(
        _ frameBuf: [UInt8],
        length: Int,
        vidW: Int,
        vidH: Int,
        isKeyHint: Bool,
        codec: VideoCodec = .h264
    ) -> Bool {
        let effectiveCodec: VideoCodec = (codec == .auto) ? .h264 : codec
        if effectiveCodec != activeCodec {
            resetDecoderStateForCodec(effectiveCodec)
        }

        if effectiveCodec == .av1 {
            requestIDRLimited(nowNs: DispatchTime.now().uptimeNanoseconds)
            return false
        }

        parseAnnexBNALURanges(frameBuf, count: length, into: &naluRanges)
        guard !naluRanges.isEmpty else { return false }

        var newParamSets = false
        sliceNaluRanges.removeAll(keepingCapacity: true)
        var containsIDR = isKeyHint

        if effectiveCodec == .hevc {
            for range in naluRanges where range.length > 0 {
                let naluType = (frameBuf[range.start] >> 1) & 0x3F
                if naluType == 32 { // VPS
                    if !byteRangeEqualsArray(frameBuf, start: range.start, len: range.length, to: cachedVPS) {
                        copyByteRange(frameBuf, start: range.start, len: range.length, into: &cachedVPS)
                        newParamSets = true
                    }
                } else if naluType == 33 { // SPS
                    if !byteRangeEqualsArray(frameBuf, start: range.start, len: range.length, to: cachedSPS) {
                        copyByteRange(frameBuf, start: range.start, len: range.length, into: &cachedSPS)
                        newParamSets = true
                    }
                } else if naluType == 34 { // PPS
                    if !byteRangeEqualsArray(frameBuf, start: range.start, len: range.length, to: cachedPPS) {
                        copyByteRange(frameBuf, start: range.start, len: range.length, into: &cachedPPS)
                        newParamSets = true
                    }
                } else {
                    if naluType >= 16 && naluType <= 21 { containsIDR = true }
                    sliceNaluRanges.append(range)
                }
            }

            if (newParamSets || formatDesc == nil), !cachedVPS.isEmpty, !cachedSPS.isEmpty, !cachedPPS.isEmpty {
                var newDesc: CMVideoFormatDescription?
                let vpsCount = cachedVPS.count
                let spsCount = cachedSPS.count
                let ppsCount = cachedPPS.count
                let st = cachedVPS.withUnsafeBufferPointer { vpsRaw in
                    cachedSPS.withUnsafeBufferPointer { spsRaw in
                        cachedPPS.withUnsafeBufferPointer { ppsRaw -> OSStatus in
                            guard let vpsPtr = vpsRaw.baseAddress,
                                  let spsPtr = spsRaw.baseAddress,
                                  let ppsPtr = ppsRaw.baseAddress else {
                                return kCMFormatDescriptionError_InvalidParameter
                            }
                            var ptrs: [UnsafePointer<UInt8>] = [vpsPtr, spsPtr, ppsPtr]
                            var sizes: [Int] = [vpsCount, spsCount, ppsCount]
                            return CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                                allocator: kCFAllocatorDefault,
                                parameterSetCount: 3,
                                parameterSetPointers: &ptrs,
                                parameterSetSizes: &sizes,
                                nalUnitHeaderLength: 4,
                                extensions: nil,
                                formatDescriptionOut: &newDesc
                            )
                        }
                    }
                }
                if st == noErr, let desc = newDesc {
                    formatDesc = desc
                    if newParamSets {
                        hasSyncedFirstIDR = false
                    }
                }
            }
        } else {
            for range in naluRanges where range.length > 0 {
                let naluType = frameBuf[range.start] & 0x1F
                if naluType == 7 { // SPS
                    if !byteRangeEqualsArray(frameBuf, start: range.start, len: range.length, to: cachedSPS) {
                        copyByteRange(frameBuf, start: range.start, len: range.length, into: &cachedSPS)
                        newParamSets = true
                    }
                } else if naluType == 8 { // PPS
                    if !byteRangeEqualsArray(frameBuf, start: range.start, len: range.length, to: cachedPPS) {
                        copyByteRange(frameBuf, start: range.start, len: range.length, into: &cachedPPS)
                        newParamSets = true
                    }
                } else {
                    if naluType == 5 { containsIDR = true }
                    sliceNaluRanges.append(range)
                }
            }

            if (newParamSets || formatDesc == nil), !cachedSPS.isEmpty, !cachedPPS.isEmpty {
                var newDesc: CMVideoFormatDescription?
                let spsCount = cachedSPS.count
                let ppsCount = cachedPPS.count
                let st = cachedSPS.withUnsafeBufferPointer { spsRaw in
                    cachedPPS.withUnsafeBufferPointer { ppsRaw -> OSStatus in
                        guard let spsPtr = spsRaw.baseAddress, let ppsPtr = ppsRaw.baseAddress else {
                            return kCMFormatDescriptionError_InvalidParameter
                        }
                        var ptrs: [UnsafePointer<UInt8>] = [spsPtr, ppsPtr]
                        var sizes: [Int] = [spsCount, ppsCount]
                        return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                            allocator: kCFAllocatorDefault,
                            parameterSetCount: 2,
                            parameterSetPointers: &ptrs,
                            parameterSetSizes: &sizes,
                            nalUnitHeaderLength: 4,
                            formatDescriptionOut: &newDesc
                        )
                    }
                }
                if st == noErr, let desc = newDesc {
                    formatDesc = desc
                    if newParamSets {
                        hasSyncedFirstIDR = false
                    }
                }
            }
        }

        guard !sliceNaluRanges.isEmpty, let desc = formatDesc else { return false }

        if !hasSyncedFirstIDR {
            if !containsIDR {
                requestIDRLimited(nowNs: DispatchTime.now().uptimeNanoseconds)
                return false
            }
            hasSyncedFirstIDR = true
        }

        var totalBytes = 0
        for r in sliceNaluRanges {
            totalBytes += 4 + r.length
        }
        if avccScratch.count < totalBytes {
            avccScratch = [UInt8](repeating: 0, count: max(totalBytes, avccScratch.count * 2))
        }

        var writePos = 0
        avccScratch.withUnsafeMutableBufferPointer { dstRaw in
            frameBuf.withUnsafeBufferPointer { srcRaw in
                guard let dstBase = dstRaw.baseAddress, let srcBase = srcRaw.baseAddress else { return }
                for r in sliceNaluRanges {
                    let uLen = UInt32(r.length)
                    dstBase[writePos] = UInt8((uLen >> 24) & 0xFF)
                    dstBase[writePos + 1] = UInt8((uLen >> 16) & 0xFF)
                    dstBase[writePos + 2] = UInt8((uLen >> 8) & 0xFF)
                    dstBase[writePos + 3] = UInt8(uLen & 0xFF)
                    writePos += 4
                    memcpy(dstBase + writePos, srcBase + r.start, r.length)
                    writePos += r.length
                }
            }
        }

        var blockBuf: CMBlockBuffer?
        let bStatus = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: totalBytes,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: totalBytes,
            flags: kCMBlockBufferAssureMemoryNowFlag,
            blockBufferOut: &blockBuf
        )
        guard bStatus == kCMBlockBufferNoErr, let blockBuf else { return false }

        let copyStatus = avccScratch.withUnsafeBufferPointer { raw -> OSStatus in
            guard let base = raw.baseAddress else { return -1 }
            return CMBlockBufferReplaceDataBytes(with: base, blockBuffer: blockBuf, offsetIntoDestination: 0, dataLength: totalBytes)
        }
        guard copyStatus == kCMBlockBufferNoErr else { return false }

        var pts = CMClockGetTime(CMClockGetHostTimeClock())
        if lastPTS.isValid && CMTimeCompare(pts, lastPTS) <= 0 {
            pts = CMTimeAdd(lastPTS, CMTime(value: 1, timescale: 1_000_000))
        }
        lastPTS = pts
        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: pts,
            decodeTimeStamp: .invalid
        )

        var sampleBuf: CMSampleBuffer?
        var sampleSize = totalBytes
        let sStatus = CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: blockBuf,
            formatDescription: desc,
            sampleCount: 1,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sampleSize,
            sampleBufferOut: &sampleBuf
        )
        guard sStatus == noErr, let sampleBuf else { return false }

        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuf, createIfNecessary: true) {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(
                dict,
                Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
            )
            if !containsIDR {
                CFDictionarySetValue(
                    dict,
                    Unmanaged.passUnretained(kCMSampleAttachmentKey_NotSync).toOpaque(),
                    Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
                )
            }
        }

        let dims = CMVideoFormatDescriptionGetDimensions(desc)
        let outW = vidW > 0 ? vidW : Int(dims.width)
        let outH = vidH > 0 ? vidH : Int(dims.height)
        onSampleBuffer?(sampleBuf, outW, outH)
        return true
    }
}

final class UDPVideoReceiver: VideoReceiverProtocol, @unchecked Sendable {
    private static let ringSize = 16
    private static let ringMask: UInt32 = 15

    let localPort: UInt16
    let isMulticast: Bool
    private let sockFD: Int32
    private let stateLock = NSLock()
    private var running = true
    private var loopStarted = false
    private let loopDoneSem = DispatchSemaphore(value: 0)
    private let assembler = H264SampleAssembler()

    // Pre-allocated 16-slot ring buffer + zero-alloc scratch buffers
    private let slots: [VideoReassemblySlot] = (0..<ringSize).map { _ in VideoReassemblySlot() }
    private var frameScratch = [UInt8](repeating: 0, count: 256 * 1024)

    private var lastDeliveredSeq: UInt32 = 0

    // Telemetry & Aeron Status SM
    private var framesInWindow = 0
    private var bytesInWindow = 0
    private var deliveredTotal: UInt64 = 0
    private var fecTotal: UInt64 = 0
    private var droppedTotal: UInt64 = 0
    private(set) var nackRecoveredTotal: UInt64 = 0
    private(set) var corruptGapsPrevented: UInt64 = 0
    private var lastStatsNs: UInt64 = DispatchTime.now().uptimeNanoseconds
    private var lastVidW = 0
    private var lastVidH = 0

    // 200ms Receiver Status Metrics + EWMA Jitter
    private var deliveredInStatusWin: UInt64 = 0
    private var droppedInStatusWin: UInt64 = 0
    private var fecInStatusWin: UInt64 = 0
    private var nackSentInStatusWin: Int = 0
    private var lastStatusReportNs: UInt64 = 0
    private var highestSeenFrameSeq: UInt32 = 0
    private var lastFrameFirstSeenNs: UInt64 = 0
    private var lastFrameIntervalNs: UInt64 = 0
    private var ewmaJitterNs: Double = 0.0
    private var lastSourceRot: Int = -1
    private var currentCodec: VideoCodec = .h264
    private var currentCameraStream: Bool = false

    var fecRecoveredTotal: UInt64 { fecTotal }
    var deliveredTotalCount: UInt64 { deliveredTotal }

    var onSampleBuffer: ((CMSampleBuffer, Int, Int) -> Void)? {
        didSet { assembler.onSampleBuffer = onSampleBuffer }
    }
    var onRequestIDR: (() -> Void)? {
        didSet { assembler.onRequestIDR = onRequestIDR }
    }
    var onTelemetry: ((UDPTelemetry) -> Void)?
    var onNackIDR: ((_ frameSeq: UInt32, _ baseFragIdx: UInt32, _ missingMask32: UInt32) -> Void)?
    var onStatusReport: ((_ lossPermille: Int, _ fecPermille: Int, _ jitterMs: Int, _ nackDelta: Int) -> Void)?
    var onRotationChanged: ((Int) -> Void)?
    var onCodecChanged: ((VideoCodec) -> Void)? {
        didSet { assembler.onCodecChanged = onCodecChanged }
    }
    var onCameraStreamChanged: ((Bool) -> Void)?

    init?(bindSocket: Bool = true, port: UInt16 = 0) {
        if !bindSocket {
            self.sockFD = -1
            self.localPort = 0
            self.isMulticast = false
            return
        }

        let fd = socket(AF_INET, SOCK_DGRAM, 0)
        guard fd >= 0 else { return nil }
        DscpSocketHelper.applyVideoQoS(fd: fd)

        var yes: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))

        var rcvBuf: Int32 = 4 * 1024 * 1024
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size))

        var tv = timeval(tv_sec: 0, tv_usec: 10_000)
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
            close(fd)
            return nil
        }

        var boundAddr = sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        let gsRes = withUnsafeMutablePointer(to: &boundAddr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                getsockname(fd, sockPtr, &boundLen)
            }
        }
        guard gsRes == 0 else {
            close(fd)
            return nil
        }

        self.sockFD = fd
        self.localPort = UInt16(bigEndian: boundAddr.sin_port)
        self.isMulticast = false
    }

    init?(multicastGroup: String, port: UInt16 = defaultMulticastVideoPort, ifaceIP: String = "") {
        guard let fd = MulticastSocketHelper.bindMulticastUDP(
            groupIP: multicastGroup,
            port: port,
            ifaceIP: ifaceIP,
            rcvBufBytes: 4 * 1024 * 1024
        ) else {
            return nil
        }

        var tv = timeval(tv_sec: 0, tv_usec: 10_000)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var boundAddr = sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        let gsRes = withUnsafeMutablePointer(to: &boundAddr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                getsockname(fd, sockPtr, &boundLen)
            }
        }

        self.sockFD = fd
        self.localPort = (gsRes == 0 && boundAddr.sin_port != 0) ? UInt16(bigEndian: boundAddr.sin_port) : port
        self.isMulticast = true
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

        if sockFD >= 0 {
            Darwin.shutdown(sockFD, SHUT_RDWR)
            if started {
                _ = loopDoneSem.wait(timeout: .now() + .milliseconds(120))
            }
            close(sockFD)
        }
    }

    func invalidateSync() {
        assembler.invalidateSync()
    }

    func feedRawPacketForTest(_ packet: [UInt8], nowNs: UInt64) {
        if packet.count > headerSize {
            processDatagramPacket(packet, length: packet.count, nowNs: nowNs)
        }
        pruneStaleBuckets(nowNs: nowNs)
        emitStatusReportIfDue(nowNs: nowNs)
    }

    private func isRunning() -> Bool {
        stateLock.lock()
        let r = running
        stateLock.unlock()
        return r
    }

    private func processDatagramPacket(_ packet: [UInt8], length n: Int, nowNs: UInt64) {
        guard n > headerSize else { return }
        let magic = readUInt32BE(packet, 0)
        guard magic == udpMagicVideo else { return }

        let frameSeq = readUInt32BE(packet, 4)
        let fragIdx = Int(readUInt16BE(packet, 8))
        let dataCount = Int(readUInt16BE(packet, 10))
        let flags = packet[12]
        let fecCount = max(1, min(4, Int((packet[13] >> 4) & 0x0F)))
        let srcRot = Int(packet[13] & 0x03)
        if srcRot != lastSourceRot {
            lastSourceRot = srcRot
            onRotationChanged?(srcRot)
        }
        let payloadLen = Int(readUInt16BE(packet, 14))
        let vidW = Int(readUInt16BE(packet, 16))
        let vidH = Int(readUInt16BE(packet, 18))

        bytesInWindow += n
        handlePacket(
            frameSeq: frameSeq,
            fragIdx: fragIdx,
            dataCount: dataCount,
            fecCount: fecCount,
            flags: flags,
            payloadLen: payloadLen,
            vidW: vidW,
            vidH: vidH,
            packetBuf: packet,
            packetLen: n,
            nowNs: nowNs
        )
    }

    private func receiveLoop() {
        defer { loopDoneSem.signal() }
        var buf = [UInt8](repeating: 0, count: 2048)

        while isRunning() {
            let n = recv(sockFD, &buf, buf.count, 0)
            let nowNs = DispatchTime.now().uptimeNanoseconds

            if n > 0 {
                processDatagramPacket(buf, length: n, nowNs: nowNs)

                var burst = 1
                while isRunning() && burst < aeronBurstDrainMax {
                    let bn = recv(sockFD, &buf, buf.count, MSG_DONTWAIT)
                    if bn > 0 {
                        burst += 1
                        let bNowNs = DispatchTime.now().uptimeNanoseconds
                        processDatagramPacket(buf, length: bn, nowNs: bNowNs)
                    } else {
                        if bn < 0 && errno == EINTR { continue }
                        break
                    }
                }
            }

            let tickNowNs = DispatchTime.now().uptimeNanoseconds
            pruneStaleBuckets(nowNs: tickNowNs)
            emitStatusReportIfDue(nowNs: tickNowNs)
            emitTelemetryIfDue(nowNs: tickNowNs)
        }
    }

    private func recordFrameArrivalJitter(frameSeq: UInt32, nowNs: UInt64) {
        guard frameSeq > highestSeenFrameSeq else { return }
        if highestSeenFrameSeq != 0 && frameSeq == highestSeenFrameSeq &+ 1 && nowNs >= lastFrameFirstSeenNs {
            let intervalNs = nowNs &- lastFrameFirstSeenNs
            if intervalNs > 0 && intervalNs < 80_000_000 {
                if lastFrameIntervalNs != 0 {
                    let diffNs = intervalNs >= lastFrameIntervalNs
                        ? (intervalNs &- lastFrameIntervalNs)
                        : (lastFrameIntervalNs &- intervalNs)
                    ewmaJitterNs += (Double(diffNs) - ewmaJitterNs) * 0.25
                }
                lastFrameIntervalNs = intervalNs
            }
        }
        lastFrameFirstSeenNs = nowNs
        highestSeenFrameSeq = frameSeq
    }

    private func handlePacket(
        frameSeq: UInt32,
        fragIdx: Int,
        dataCount: Int,
        fecCount: Int,
        flags: UInt8,
        payloadLen: Int,
        vidW: Int,
        vidH: Int,
        packetBuf: [UInt8],
        packetLen: Int,
        nowNs: UInt64
    ) {
        if frameSeq <= lastDeliveredSeq && lastDeliveredSeq != 0 {
            return
        }
        let slot = slots[Int(frameSeq & Self.ringMask)]
        if slot.state == .readyWaitingOrder && slot.frameSeq == frameSeq {
            return
        }
        if !assembler.hasSyncedFirstIDR && (flags & flagKeyFrame) == 0 && (flags & flagConfig) == 0 {
            assembler.requestIDRLimited(nowNs: nowNs)
            return
        }
        guard dataCount > 0, dataCount <= 1024 else { return }

        recordFrameArrivalJitter(frameSeq: frameSeq, nowNs: nowNs)

        let preservedMask: UInt8 = flagConfig | flagKeyFrame | flagCodecHevc | flagCodecAv1 | flagRsFec | flagCameraStream

        if slot.state == .empty {
            slot.begin(
                frameSeq: frameSeq,
                dataCount: dataCount,
                fecCount: fecCount,
                flags: flags & preservedMask,
                videoWidth: vidW,
                videoHeight: vidH,
                createdAt: nowNs
            )
        } else if slot.frameSeq != frameSeq {
            if frameSeq < slot.frameSeq {
                return
            }
            if (flags & flagKeyFrame) != 0 {
                droppedTotal += 1
                droppedInStatusWin += 1
                slot.begin(
                    frameSeq: frameSeq,
                    dataCount: dataCount,
                    fecCount: fecCount,
                    flags: flags & preservedMask,
                    videoWidth: vidW,
                    videoHeight: vidH,
                    createdAt: nowNs
                )
            } else {
                triggerGapRecovery(nowNs: nowNs, preserveFreshIDRs: true)
                return
            }
        } else {
            slot.flags |= (flags & preservedMask)
            if vidW > 0 && vidH > 0 {
                slot.videoWidth = vidW
                slot.videoHeight = vidH
            }
        }

        let bodyAvailable = packetLen - headerSize
        let isFecPacket = (flags & flagFEC) != 0
        let isRetransmit = (flags & flagRetransmit) != 0
        if isFecPacket {
            let groupIdx = fragIdx - dataCount
            let isRs = (flags & flagRsFec) != 0
            let maxAllowed = isRs ? maxRsFecPayloadSize : maxChunkSize
            let fecLen = (isRs && payloadLen > 0) ? min(payloadLen, min(bodyAvailable, maxAllowed)) : min(bodyAvailable, maxAllowed)
            if groupIdx >= 0 && groupIdx < slot.fecCount && fecLen > 0 {
                slot.storeFecChunk(
                    groupIdx: groupIdx,
                    lenXor: payloadLen,
                    from: packetBuf,
                    offset: headerSize,
                    length: fecLen
                )
            }
        } else if fragIdx >= 0 && fragIdx < dataCount {
            let takeLen = min(payloadLen, bodyAvailable)
            if takeLen > 0 {
                slot.storeDataChunk(
                    fragIdx: fragIdx,
                    from: packetBuf,
                    offset: headerSize,
                    length: takeLen,
                    isRetransmit: isRetransmit
                )
            }
        }

        let res = slot.tryCompleteInPlace()
        if res.complete {
            if res.fecRecovered {
                fecTotal += 1
                fecInStatusWin += 1
            }
            if slot.hadRetransmit {
                nackRecoveredTotal += 1
            }

            let frameFlags = slot.flags
            let isKey = (frameFlags & flagKeyFrame) != 0
            let isStrictlyNext = (lastDeliveredSeq == 0) || (frameSeq == lastDeliveredSeq &+ 1)

            if isKey || isStrictlyNext {
                let totalLen = slot.copyAssembledBytes(into: &frameScratch)
                let frameW = slot.videoWidth
                let frameH = slot.videoHeight
                slot.reset()

                if isKey {
                    var clearedOlder = 0
                    for s in slots where s.state != .empty && s.frameSeq < frameSeq {
                        s.reset()
                        clearedOlder += 1
                    }
                    if clearedOlder > 0 {
                        droppedTotal += UInt64(clearedOlder)
                        droppedInStatusWin += UInt64(clearedOlder)
                    }
                }

                deliverAssembledFrame(totalLen: totalLen, vidW: frameW, vidH: frameH, flags: frameFlags)
                lastDeliveredSeq = frameSeq
                drainConsecutiveReadyFrames()
            } else {
                // Out-of-order P-frame: NEVER skip across a missing reference frame!
                if !assembler.hasSyncedFirstIDR {
                    slot.reset()
                    assembler.requestIDRLimited(nowNs: nowNs)
                } else {
                    slot.state = .readyWaitingOrder
                    slot.createdAt = nowNs
                }
            }
        } else if (slot.flags & flagKeyFrame) != 0 {
            let triggerOnFecOrLast: Bool
            if isFecPacket {
                let isLastFec = (fragIdx == dataCount + slot.fecCount - 1)
                triggerOnFecOrLast = isLastFec || !slot.canFinishViaFec()
            } else if fragIdx == dataCount - 1 {
                triggerOnFecOrLast = !slot.canFinishViaFec()
            } else {
                triggerOnFecOrLast = false
            }
            maybeSendSelectiveIdrNak(for: slot, nowNs: nowNs, triggerOnFecOrLast: triggerOnFecOrLast)
        }
    }

    private func maybeSendSelectiveIdrNak(for slot: VideoReassemblySlot, nowNs: UInt64, triggerOnFecOrLast: Bool) {
        guard slot.state == .assembling, (slot.flags & flagKeyFrame) != 0 else { return }
        guard slot.nackCount < aeronIdrNakMaxRetries else { return }
        if slot.lastNackNs != 0 && (nowNs < slot.lastNackNs || (nowNs &- slot.lastNackNs) < aeronIdrNakCooldownNs) {
            return
        }
        let ageTrigger = (nowNs >= slot.createdAt) && ((nowNs &- slot.createdAt) >= aeronIdrNakDelayNs)
        guard ageTrigger || triggerOnFecOrLast else { return }
        guard let info = slot.firstMissingBitmap32() else { return }

        slot.nackCount += 1
        slot.lastNackNs = nowNs
        nackSentInStatusWin += 1
        onNackIDR?(slot.frameSeq, info.baseFragIdx, info.mask)
    }

    private func deliverAssembledFrame(totalLen: Int, vidW: Int, vidH: Int, flags: UInt8) {
        guard totalLen > 0 else { return }
        if vidW > 0 && vidH > 0 {
            lastVidW = vidW
            lastVidH = vidH
        }
        let isKeyHint = (flags & flagKeyFrame) != 0
        let codec = VideoCodec.fromPacketFlags(flags)
        let isCamera = (flags & flagCameraStream) != 0
        if codec != currentCodec {
            currentCodec = codec
        }
        if isCamera != currentCameraStream {
            currentCameraStream = isCamera
            onCameraStreamChanged?(isCamera)
        }
        if assembler.processAnnexBFrame(frameScratch, length: totalLen, vidW: vidW, vidH: vidH, isKeyHint: isKeyHint, codec: codec) {
            framesInWindow += 1
            deliveredTotal += 1
            deliveredInStatusWin += 1
        }
    }

    private func drainConsecutiveReadyFrames() {
        while true {
            let nextSeq = lastDeliveredSeq &+ 1
            let nextSlot = slots[Int(nextSeq & Self.ringMask)]
            guard nextSlot.state == .readyWaitingOrder, nextSlot.frameSeq == nextSeq else {
                break
            }
            let totalLen = nextSlot.copyAssembledBytes(into: &frameScratch)
            let frameFlags = nextSlot.flags
            let frameW = nextSlot.videoWidth
            let frameH = nextSlot.videoHeight
            nextSlot.reset()
            deliverAssembledFrame(totalLen: totalLen, vidW: frameW, vidH: frameH, flags: frameFlags)
            lastDeliveredSeq = nextSeq
        }
    }

    private func triggerGapRecovery(nowNs: UInt64, preserveFreshIDRs: Bool) {
        let staleCutoffNs: UInt64 = 100_000_000
        var clearedCount = 0
        for s in slots where s.state != .empty {
            let isStale = (nowNs &- s.createdAt) > staleCutoffNs
            if s.state == .readyWaitingOrder || isStale || !preserveFreshIDRs || (s.flags & flagKeyFrame) == 0 {
                s.reset()
                clearedCount += 1
            }
        }
        let d = UInt64(max(1, clearedCount))
        droppedTotal += d
        droppedInStatusWin += d
        corruptGapsPrevented += 1
        assembler.hasSyncedFirstIDR = false
        assembler.requestIDRLimited(nowNs: nowNs)
    }

    private func pruneStaleBuckets(nowNs: UInt64) {
        let staleCutoffNs: UInt64 = 100_000_000 // 100ms max wait before halting P-frames & requesting fresh IDR
        var hasStale = false
        var readyCount = 0
        for s in slots where s.state != .empty {
            if (s.flags & flagKeyFrame) != 0 && s.state == .assembling && (nowNs &- s.createdAt) < staleCutoffNs {
                maybeSendSelectiveIdrNak(for: s, nowNs: nowNs, triggerOnFecOrLast: false)
            }
            if nowNs &- s.createdAt > staleCutoffNs {
                hasStale = true
            }
            if s.state == .readyWaitingOrder {
                readyCount += 1
            }
        }
        guard hasStale || readyCount > 8 else { return }
        triggerGapRecovery(nowNs: nowNs, preserveFreshIDRs: true)
    }

    private func emitStatusReportIfDue(nowNs: UInt64) {
        if lastStatusReportNs == 0 || nowNs < lastStatusReportNs {
            lastStatusReportNs = nowNs
            return
        }
        let elapsed = nowNs &- lastStatusReportNs
        guard elapsed >= aeronStatusIntervalNs else { return }
        lastStatusReportNs = nowNs

        let total = deliveredInStatusWin + droppedInStatusWin
        let lossPermille = total > 0 ? min(1000, Int((droppedInStatusWin * 1000) / total)) : 0
        let fecPermille = total > 0 ? min(1000, Int((fecInStatusWin * 1000) / total)) : 0
        let jitterMs = max(0, min(65535, Int((ewmaJitterNs / 1_000_000.0).rounded())))
        let nackDelta = max(0, min(65535, nackSentInStatusWin))
        if total == 0 {
            ewmaJitterNs *= 0.8
        }

        deliveredInStatusWin = 0
        droppedInStatusWin = 0
        fecInStatusWin = 0
        nackSentInStatusWin = 0

        onStatusReport?(lossPermille, fecPermille, jitterMs, nackDelta)
    }

    private func emitTelemetryIfDue(nowNs: UInt64) {
        if lastStatsNs == 0 || nowNs < lastStatsNs {
            lastStatsNs = nowNs
            return
        }
        let elapsed = nowNs &- lastStatsNs
        guard elapsed >= 1_000_000_000 else { return }
        let secs = Double(elapsed) / 1_000_000_000.0
        let fps = Int((Double(framesInWindow) / secs).rounded())
        let mbps = (Double(bytesInWindow) * 8.0) / (secs * 1_000_000.0)
        let jitterMs = max(0, min(65535, Int((ewmaJitterNs / 1_000_000.0).rounded())))
        framesInWindow = 0
        bytesInWindow = 0
        lastStatsNs = nowNs

        let telem = UDPTelemetry(
            fps: fps,
            mbps: mbps,
            fecRecovered: fecTotal,
            nackRecovered: nackRecoveredTotal,
            droppedFrames: droppedTotal,
            corruptGaps: corruptGapsPrevented,
            deliveredFrames: deliveredTotal,
            videoWidth: lastVidW,
            videoHeight: lastVidH,
            jitterMs: jitterMs,
            activeCodec: currentCodec,
            isCameraStream: currentCameraStream
        )
        onTelemetry?(telem)
    }
}

// MARK: - Local Stream Video Receiver (UDPV 18B BE over Forwarded TCP _vid)

struct StreamVideoFrameHeader: Equatable {
    let frameSeq: UInt32
    let flags: UInt8
    let rot: Int
    let vidW: Int
    let vidH: Int
    let payloadLen: Int

    static func parse(from hdr: [UInt8]) -> StreamVideoFrameHeader? {
        guard hdr.count >= streamVideoHeaderSize else { return nil }
        guard readUInt32BE(hdr, 0) == udpStreamMagicVideo else { return nil }
        let frameSeq = readUInt32BE(hdr, 4)
        let flags = hdr[8]
        let rot = Int(hdr[9] & 0x03)
        let vidW = Int(readUInt16BE(hdr, 10))
        let vidH = Int(readUInt16BE(hdr, 12))
        let payloadLen = Int(readUInt32BE(hdr, 14))
        return StreamVideoFrameHeader(
            frameSeq: frameSeq,
            flags: flags,
            rot: rot,
            vidW: vidW,
            vidH: vidH,
            payloadLen: payloadLen
        )
    }
}

func parseUDPEAudioStatus(payload16 payload: [UInt8]) -> RemoteAudioStatus? {
    guard payload.count >= 16 else { return nil }
    let w0 = readUInt32BE(payload, 0)
    let w1 = readUInt32BE(payload, 4)
    let w2 = readUInt32BE(payload, 8)
    return RemoteAudioStatus(
        mediaMode: Int(w0 & 0xFF),
        callMode: Int((w0 >> 8) & 0xFF),
        inCallDetected: ((w0 >> 16) & 0xFF) != 0,
        micUplinkState: Int((w0 >> 24) & 0xFF),
        feedbackTripped: (w1 & 0x01) != 0,
        captureBackend: Int((w1 >> 8) & 0xFF),
        syncDelayMs: Int((w1 >> 16) & 0xFFFF),
        sourceRotation: Int(w2 & 0x03)
    )
}

final class StreamVideoReceiver: VideoReceiverProtocol, @unchecked Sendable {
    private let port: UInt16
    private let assembler = H264SampleAssembler()
    private let stateLock = NSLock()
    private var sockFD: Int32 = -1
    private var running = true
    private let loopDoneSem = DispatchSemaphore(value: 0)

    private var frameScratch = [UInt8](repeating: 0, count: 512 * 1024)
    private var framesInWindow = 0
    private var bytesInWindow = 0
    private var deliveredTotal: UInt64 = 0
    private var lastStatsNs: UInt64 = DispatchTime.now().uptimeNanoseconds
    private var lastVidW = 0
    private var lastVidH = 0
    private var lastSrcRot = -1
    private var currentCodec: VideoCodec = .h264
    private var currentCameraStream: Bool = false

    var onSampleBuffer: ((CMSampleBuffer, Int, Int) -> Void)? {
        didSet { assembler.onSampleBuffer = onSampleBuffer }
    }
    var onRequestIDR: (() -> Void)? {
        didSet { assembler.onRequestIDR = onRequestIDR }
    }
    var onTelemetry: ((UDPTelemetry) -> Void)?
    var onRotationChanged: ((Int) -> Void)?
    var onCodecChanged: ((VideoCodec) -> Void)? {
        didSet { assembler.onCodecChanged = onCodecChanged }
    }
    var onCameraStreamChanged: ((Bool) -> Void)?

    init(port: UInt16) {
        self.port = port
    }

    func start() {
        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            self?.connectAndReceiveLoop()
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
    }

    func invalidateSync() {
        assembler.invalidateSync()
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

        var rcvBuf: Int32 = 4 * 1024 * 1024
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size))

        var tv = timeval(tv_sec: 0, tv_usec: 300_000)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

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
            buf = [UInt8](repeating: 0, count: max(count, buf.count * 2))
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

    private func connectAndReceiveLoop() {
        defer { loopDoneSem.signal() }
        let deadline = Date().addingTimeInterval(5.0)
        var hdr = [UInt8](repeating: 0, count: streamVideoHeaderSize)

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

            var gotAnyFrame = false
            while isRunning() {
                guard readExact(fd: fd, into: &hdr, count: streamVideoHeaderSize) else { break }
                guard let vHdr = StreamVideoFrameHeader.parse(from: hdr) else { break }
                let payloadLen = vHdr.payloadLen
                guard payloadLen > 0, payloadLen <= 16 * 1024 * 1024 else { break }

                guard readExact(fd: fd, into: &frameScratch, count: payloadLen) else { break }
                gotAnyFrame = true
                bytesInWindow += streamVideoHeaderSize + payloadLen
                if vHdr.vidW > 0 && vHdr.vidH > 0 {
                    lastVidW = vHdr.vidW
                    lastVidH = vHdr.vidH
                }
                if vHdr.rot != lastSrcRot {
                    lastSrcRot = vHdr.rot
                    onRotationChanged?(vHdr.rot)
                }

                let isKey = (vHdr.flags & flagKeyFrame) != 0
                let codec = VideoCodec.fromPacketFlags(vHdr.flags)
                let isCam = (vHdr.flags & flagCameraStream) != 0
                if codec != currentCodec {
                    currentCodec = codec
                }
                if isCam != currentCameraStream {
                    currentCameraStream = isCam
                    onCameraStreamChanged?(isCam)
                }
                if assembler.processAnnexBFrame(frameScratch, length: payloadLen, vidW: vHdr.vidW, vidH: vHdr.vidH, isKeyHint: isKey, codec: codec) {
                    framesInWindow += 1
                    deliveredTotal += 1
                }

                let nowNs = DispatchTime.now().uptimeNanoseconds
                let elapsed = nowNs &- lastStatsNs
                if elapsed >= 1_000_000_000 {
                    let secs = Double(elapsed) / 1_000_000_000.0
                    let fps = Int((Double(framesInWindow) / secs).rounded())
                    let mbps = (Double(bytesInWindow) * 8.0) / (secs * 1_000_000.0)
                    framesInWindow = 0
                    bytesInWindow = 0
                    lastStatsNs = nowNs
                    onTelemetry?(UDPTelemetry(
                        fps: fps,
                        mbps: mbps,
                        fecRecovered: 0,
                        nackRecovered: 0,
                        droppedFrames: 0,
                        corruptGaps: 0,
                        deliveredFrames: deliveredTotal,
                        videoWidth: lastVidW,
                        videoHeight: lastVidH,
                        jitterMs: 0,
                        activeCodec: currentCodec,
                        isCameraStream: currentCameraStream
                    ))
                }
            }

            stateLock.lock()
            if sockFD == fd {
                sockFD = -1
            }
            stateLock.unlock()
            Darwin.close(fd)

            if gotAnyFrame || !isRunning() {
                break
            }
            Thread.sleep(forTimeInterval: 0.08)
        }
    }
}

private func readUInt32BE(_ b: [UInt8], _ off: Int) -> UInt32 {
    (UInt32(b[off]) << 24) | (UInt32(b[off + 1]) << 16) | (UInt32(b[off + 2]) << 8) | UInt32(b[off + 3])
}

private func readUInt16BE(_ b: [UInt8], _ off: Int) -> UInt16 {
    (UInt16(b[off]) << 8) | UInt16(b[off + 1])
}

// MARK: - LMAX Pre-Allocated Control Ring Buffer + Smart Conflation

struct ControlEvent: Sendable {
    var seq: UInt32 = 0
    var cmd: UInt32 = 0
    var p1: UInt32 = 0
    var p2: UInt32 = 0
    var p3: UInt32 = 0
    var textBytes: [UInt8]? = nil
}

final class ControlEventRing {
    static let capacity = 256
    private static let mask = capacity - 1

    private var slots = ContiguousArray<ControlEvent>(repeating: ControlEvent(), count: capacity)
    private var readIdx: Int = 0
    private var writeIdx: Int = 0

    var isEmpty: Bool { readIdx == writeIdx }
    var count: Int { writeIdx - readIdx }

    func push(_ ev: ControlEvent) {
        if writeIdx - readIdx >= Self.capacity {
            if (ev.cmd == cmdMove || ev.cmd == cmdPinchMove) && writeIdx > readIdx {
                let lastPos = (writeIdx - 1) & Self.mask
                if slots[lastPos].cmd == ev.cmd {
                    slots[lastPos] = ev
                    return
                }
            }
            if ev.cmd == cmdKeepalive {
                return
            }
            // Drop oldest queued event so newer touch/key events always enter immediately
            slots[readIdx & Self.mask].textBytes = nil
            readIdx += 1
        }
        slots[writeIdx & Self.mask] = ev
        writeIdx += 1
    }

    func drain(into out: inout ContiguousArray<ControlEvent>) {
        while readIdx < writeIdx {
            let pos = readIdx & Self.mask
            out.append(slots[pos])
            slots[pos].textBytes = nil
            readIdx += 1
        }
    }

    static func coalesce(_ input: ContiguousArray<ControlEvent>, into out: inout ContiguousArray<ControlEvent>) {
        out.removeAll(keepingCapacity: true)
        for ev in input {
            if let last = out.last {
                if ev.cmd == cmdMove && last.cmd == cmdMove {
                    let idx = out.count - 1
                    out[idx].seq = ev.seq
                    out[idx].p1 = ev.p1
                    out[idx].p2 = ev.p2
                    continue
                }
                if ev.cmd == cmdPinchMove && last.cmd == cmdPinchMove {
                    let idx = out.count - 1
                    out[idx].seq = ev.seq
                    out[idx].p1 = ev.p1
                    out[idx].p2 = ev.p2
                    continue
                }
                if ev.cmd == cmdScroll && last.cmd == cmdScroll {
                    let idx = out.count - 1
                    let vSum = Int64(Int32(bitPattern: last.p2)) + Int64(Int32(bitPattern: ev.p2))
                    let hSum = Int64(Int32(bitPattern: last.p3)) + Int64(Int32(bitPattern: ev.p3))
                    let vClamped = Int32(max(Int64(Int32.min), min(Int64(Int32.max), vSum)))
                    let hClamped = Int32(max(Int64(Int32.min), min(Int64(Int32.max), hSum)))
                    out[idx].seq = ev.seq
                    out[idx].p1 = ev.p1
                    out[idx].p2 = UInt32(bitPattern: vClamped)
                    out[idx].p3 = UInt32(bitPattern: hClamped)
                    continue
                }
                if (ev.cmd == cmdKeepalive || ev.cmd == cmdRequestIDR || ev.cmd == cmdReceiverStatus) && last.cmd == ev.cmd {
                    out[out.count - 1] = ev
                    continue
                }
            }
            out.append(ev)
        }
    }

    static func serialize(_ events: ContiguousArray<ControlEvent>, into txBuf: inout [UInt8]) -> Int {
        var needed = 0
        for ev in events {
            if isVarLenTextCommand(ev.cmd), let tb = ev.textBytes {
                needed += 16 + min(tb.count, 16384)
            } else {
                needed += 24
            }
        }
        guard needed > 0 else { return 0 }
        if txBuf.count < needed {
            txBuf = [UInt8](repeating: 0, count: max(needed, txBuf.count * 2))
        }

        var pos = 0
        @inline(__always)
        func putU32(_ val: UInt32) {
            txBuf[pos] = UInt8((val >> 24) & 0xFF)
            txBuf[pos + 1] = UInt8((val >> 16) & 0xFF)
            txBuf[pos + 2] = UInt8((val >> 8) & 0xFF)
            txBuf[pos + 3] = UInt8(val & 0xFF)
            pos += 4
        }

        for ev in events {
            putU32(udpMagicCtrl)
            putU32(ev.seq)
            putU32(ev.cmd)
            if isVarLenTextCommand(ev.cmd), let tb = ev.textBytes {
                let takeLen = min(tb.count, 16384)
                putU32(UInt32(takeLen))
                if takeLen > 0 {
                    txBuf.withUnsafeMutableBufferPointer { dstRaw in
                        tb.withUnsafeBufferPointer { srcRaw in
                            guard let dst = dstRaw.baseAddress, let src = srcRaw.baseAddress else { return }
                            memcpy(dst + pos, src, takeLen)
                        }
                    }
                    pos += takeLen
                }
            } else {
                putU32(ev.p1)
                putU32(ev.p2)
                putU32(ev.p3)
            }
        }
        return pos
    }
}

func runInputCoalescingCheck() -> Bool {
    var drained = ContiguousArray<ControlEvent>()
    var coalesced = ContiguousArray<ControlEvent>()
    var txBuf = [UInt8](repeating: 0, count: 4096)

    // 1. Touch drag conflation: [DOWN, MOVE(1), MOVE(2), MOVE(3), UP] -> [DOWN, MOVE(3), UP]
    let seq1 = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 1, cmd: cmdDown, p1: 1000, p2: 2000, p3: 0),
        ControlEvent(seq: 2, cmd: cmdMove, p1: 1100, p2: 2100, p3: 0),
        ControlEvent(seq: 3, cmd: cmdMove, p1: 1200, p2: 2200, p3: 0),
        ControlEvent(seq: 4, cmd: cmdMove, p1: 1300, p2: 2300, p3: 0),
        ControlEvent(seq: 5, cmd: cmdUp, p1: 1300, p2: 2300, p3: 0),
    ])
    ControlEventRing.coalesce(seq1, into: &coalesced)
    guard coalesced.count == 3,
          coalesced[0].cmd == cmdDown,
          coalesced[1].cmd == cmdMove, coalesced[1].p1 == 1300, coalesced[1].p2 == 2300, coalesced[1].seq == 4,
          coalesced[2].cmd == cmdUp else { return false }

    // 2. Scroll delta summation around discrete KEY barrier
    let seq2 = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 10, cmd: cmdScroll, p1: 0x1000_1000, p2: UInt32(bitPattern: Int32(100)), p3: UInt32(bitPattern: Int32(-50))),
        ControlEvent(seq: 11, cmd: cmdScroll, p1: 0x2000_2000, p2: UInt32(bitPattern: Int32(250)), p3: UInt32(bitPattern: Int32(20))),
        ControlEvent(seq: 12, cmd: cmdKey, p1: 4, p2: 2, p3: 0),
        ControlEvent(seq: 13, cmd: cmdScroll, p1: 0x3000_3000, p2: UInt32(bitPattern: Int32(-40)), p3: 0),
    ])
    ControlEventRing.coalesce(seq2, into: &coalesced)
    guard coalesced.count == 3,
          coalesced[0].cmd == cmdScroll,
          coalesced[0].p1 == 0x2000_2000,
          Int32(bitPattern: coalesced[0].p2) == 350,
          Int32(bitPattern: coalesced[0].p3) == -30,
          coalesced[1].cmd == cmdKey, coalesced[1].p1 == 4,
          coalesced[2].cmd == cmdScroll, Int32(bitPattern: coalesced[2].p2) == -40 else { return false }

    // 3. Pinch conflation: [PINCH_DOWN, PINCH_MOVE(a), PINCH_MOVE(b), PINCH_UP] -> [PINCH_DOWN, PINCH_MOVE(b), PINCH_UP]
    let seq3 = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 20, cmd: cmdPinchDown, p1: 1, p2: 2, p3: 0),
        ControlEvent(seq: 21, cmd: cmdPinchMove, p1: 3, p2: 4, p3: 0),
        ControlEvent(seq: 22, cmd: cmdPinchMove, p1: 5, p2: 6, p3: 0),
        ControlEvent(seq: 23, cmd: cmdPinchUp, p1: 5, p2: 6, p3: 0),
    ])
    ControlEventRing.coalesce(seq3, into: &coalesced)
    guard coalesced.count == 3,
          coalesced[0].cmd == cmdPinchDown,
          coalesced[1].cmd == cmdPinchMove, coalesced[1].p1 == 5, coalesced[1].p2 == 6,
          coalesced[2].cmd == cmdPinchUp else { return false }

    // 4. Ring buffer 300-event wrap-around + wire serialization sizes
    let ring = ControlEventRing()
    for i in 1...150 {
        ring.push(ControlEvent(seq: UInt32(i), cmd: cmdMove, p1: UInt32(i), p2: UInt32(i), p3: 0))
    }
    ring.drain(into: &drained)
    guard drained.count == 150 else { return false }
    ControlEventRing.coalesce(drained, into: &coalesced)
    guard coalesced.count == 1, coalesced[0].p1 == 150 else { return false }

    drained.removeAll(keepingCapacity: true)
    for i in 151...300 {
        ring.push(ControlEvent(seq: UInt32(i), cmd: cmdKey, p1: UInt32(i), p2: 2, p3: 0))
    }
    ring.drain(into: &drained)
    guard drained.count == 150, drained[0].seq == 151, drained[149].seq == 300 else { return false }

    let mixed = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 301, cmd: cmdKey, p1: 3, p2: 2, p3: 0),
        ControlEvent(seq: 302, cmd: cmdSetClipboard, p1: 3, p2: 0, p3: 0, textBytes: [0x61, 0x62, 0x63]),
    ])
    let wireLen = ControlEventRing.serialize(mixed, into: &txBuf)
    guard wireLen == 24 + 16 + 3 else { return false }

    return true
}

func runProtocolV4Check() -> Bool {
    // 1. UDPV 18B header parse + H264SampleAssembler check
    let sps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x80, 0x0A, 0xDA, 0x03, 0xA0, 0x3C, 0x68, 0x06, 0xD0, 0xA1, 0x35]
    let pps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x06, 0xE2]
    let idr: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21, 0xA0]
    let frameBytes = sps + pps + idr
    let plen = UInt32(frameBytes.count)
    let udpvHdr: [UInt8] = [
        0x55, 0x44, 0x50, 0x56, // "UDPV"
        0x00, 0x00, 0x00, 0x07, // seq = 7
        0x03,                   // flags = CONFIG | KEY
        0x02,                   // rot = 2
        0x05, 0xA0,             // vidW = 1440
        0x0B, 0x90,             // vidH = 2960
        UInt8((plen >> 24) & 0xFF), UInt8((plen >> 16) & 0xFF), UInt8((plen >> 8) & 0xFF), UInt8(plen & 0xFF),
    ]
    guard let vHdr = StreamVideoFrameHeader.parse(from: udpvHdr),
          vHdr.frameSeq == 7,
          vHdr.flags == 0x03,
          vHdr.rot == 2,
          vHdr.vidW == 1440,
          vHdr.vidH == 2960,
          vHdr.payloadLen == frameBytes.count else {
        return false
    }
    let assembler = H264SampleAssembler()
    var emitted = 0
    assembler.onSampleBuffer = { _, w, h in
        if w == 1440 && h == 2960 { emitted += 1 }
    }
    guard assembler.processAnnexBFrame(frameBytes, length: frameBytes.count, vidW: vHdr.vidW, vidH: vHdr.vidH, isKeyHint: true),
          emitted == 1 else {
        return false
    }

    // 2. Control cmds 20/21/22 wire serialization (24B BE each)
    let delayMs: UInt32 = 45
    let flags: UInt32 = 0x01 | 0x02 | 0x04 | 0x08 // 0x0F
    let p3Audio = (delayMs & 0xFFFF) | ((flags & 0xFFFF) << 16)
    let cmds = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 1, cmd: cmdSetAudioConfig, p1: 1, p2: 2, p3: p3Audio),
        ControlEvent(seq: 2, cmd: cmdSetAudioSyncOffset, p1: 60, p2: 0, p3: 0),
        ControlEvent(seq: 3, cmd: cmdSetOrientation, p1: 3, p2: 1, p3: 0),
    ])
    var txBuf = [UInt8](repeating: 0, count: 128)
    let txLen = ControlEventRing.serialize(cmds, into: &txBuf)
    guard txLen == 72,
          readUInt32BE(txBuf, 0) == udpMagicCtrl,
          readUInt32BE(txBuf, 8) == 20,
          readUInt32BE(txBuf, 12) == 1,
          readUInt32BE(txBuf, 16) == 2,
          readUInt32BE(txBuf, 20) == 0x000F_002D,
          readUInt32BE(txBuf, 32) == 21,
          readUInt32BE(txBuf, 36) == 60,
          readUInt32BE(txBuf, 56) == 22,
          readUInt32BE(txBuf, 60) == 3,
          readUInt32BE(txBuf, 64) == 1 else {
        return false
    }

    // 3. REPLY_AUDIO_STATUS (UDPE 16B payload after magic) parse
    let w0: UInt32 = 1 | (2 << 8) | (1 << 16) | (3 << 24)
    let w1: UInt32 = 1 | (2 << 8) | (45 << 16)
    let w2: UInt32 = 3
    let udpePayload: [UInt8] = [
        UInt8((w0 >> 24) & 0xFF), UInt8((w0 >> 16) & 0xFF), UInt8((w0 >> 8) & 0xFF), UInt8(w0 & 0xFF),
        UInt8((w1 >> 24) & 0xFF), UInt8((w1 >> 16) & 0xFF), UInt8((w1 >> 8) & 0xFF), UInt8(w1 & 0xFF),
        UInt8((w2 >> 24) & 0xFF), UInt8((w2 >> 16) & 0xFF), UInt8((w2 >> 8) & 0xFF), UInt8(w2 & 0xFF),
        0, 0, 0, 0,
    ]
    guard let status = parseUDPEAudioStatus(payload16: udpePayload),
          status.mediaMode == 1,
          status.callMode == 2,
          status.inCallDetected,
          status.micUplinkState == 3,
          status.feedbackTripped,
          status.captureBackend == 2,
          status.syncDelayMs == 45,
          status.sourceRotation == 3 else {
        return false
    }

    // 4. Backward-compatible MirrorPreferences decode from v3.8 JSON
    let v38Json = #"{"engine":"usb","turnScreenOff":true,"smoothMode":false,"alwaysOnTop":true,"enableAudio":true,"autoSyncClipboard":true}"#
    guard let jsonData = v38Json.data(using: .utf8),
          let decoded = try? JSONDecoder().decode(MirrorPreferences.self, from: jsonData),
          decoded.resolvedMode == .usb,
          decoded.mediaAudioMode == 2,
          decoded.callAudioMode == 0,
          decoded.audioSyncDelayMs == 25,
          !decoded.usbUseScrcpyFallback,
          !decoded.wifiFullUseScrcpy else {
        return false
    }

    return true
}

func runProtocolV6Check() -> Bool {
    // 1. REPLY_HAPTIC (UDPH: 8B payload after magic = [kind:4][w2:4])
    let hapticW2: UInt32 = UInt32(45) | (UInt32(210) << 16)
    let hapticPayload: [UInt8] = [
        0x00, 0x00, 0x00, 0x05, // kind = 5 (NOTIF)
        UInt8((hapticW2 >> 24) & 0xFF), UInt8((hapticW2 >> 16) & 0xFF), UInt8((hapticW2 >> 8) & 0xFF), UInt8(hapticW2 & 0xFF),
    ]
    guard let haptic = RemoteHapticEvent.parse(payload8: hapticPayload),
          haptic.kind == 5,
          haptic.durationMs == 45,
          haptic.intensity == 210,
          haptic.isActive else {
        return false
    }
    let hapticOffPayload: [UInt8] = [0, 0, 0, 0, 0, 0, 0, 0]
    guard let hapticOff = RemoteHapticEvent.parse(payload8: hapticOffPayload),
          hapticOff.kind == 0,
          !hapticOff.isActive else {
        return false
    }

    // 2. REPLY_DEVICE_HEALTH (UDPB: 12B payload after magic = [w0:4][w1:4][w2:4])
    let tempPos = UInt32(UInt16(bitPattern: Int16(365))) // 36.5 C
    let hw0: UInt32 = UInt32(87) | (UInt32(1) << 8) | (tempPos << 16)
    let rssiByte = UInt32(UInt8(bitPattern: Int8(-62)))
    let hw1: UInt32 = rssiByte
        | (UInt32(4) << 8)
        | (UInt32(1) << 12)
        | (UInt32(1) << 13)
        | (UInt32(1) << 14)
        | (UInt32(1) << 15)
        | (UInt32(35) << 16)
    let hw2: UInt32 = 1920
    let healthPayload: [UInt8] = [
        UInt8((hw0 >> 24) & 0xFF), UInt8((hw0 >> 16) & 0xFF), UInt8((hw0 >> 8) & 0xFF), UInt8(hw0 & 0xFF),
        UInt8((hw1 >> 24) & 0xFF), UInt8((hw1 >> 16) & 0xFF), UInt8((hw1 >> 8) & 0xFF), UInt8(hw1 & 0xFF),
        UInt8((hw2 >> 24) & 0xFF), UInt8((hw2 >> 16) & 0xFF), UInt8((hw2 >> 8) & 0xFF), UInt8(hw2 & 0xFF),
    ]
    guard let health = RemoteDeviceHealth.parse(payload12: healthPayload),
          health.batteryPct == 87,
          health.isCharging,
          health.tempTenthsC == 365,
          abs(health.tempCelsius - 36.5) < 0.01,
          health.wifiRssi == -62,
          health.signalLevel == 4,
          health.screenOn,
          health.keyguardLocked,
          health.secureScreen,
          health.interactive,
          health.androidSdk == 35,
          health.freeRamMb == 1920 else {
        return false
    }

    // Verify signed negative battery temp tenths C
    let negTemp = UInt32(UInt16(bitPattern: Int16(-50)))
    let nw0: UInt32 = UInt32(15) | (negTemp << 16)
    let negPayload: [UInt8] = [
        UInt8((nw0 >> 24) & 0xFF), UInt8((nw0 >> 16) & 0xFF), UInt8((nw0 >> 8) & 0xFF), UInt8(nw0 & 0xFF),
        0, 0, 0, 0,
        0, 0, 0x02, 0x00,
    ]
    guard let negHealth = RemoteDeviceHealth.parse(payload12: negPayload),
          negHealth.tempTenthsC == -50,
          abs(negHealth.tempCelsius + 5.0) < 0.01,
          !negHealth.isCharging,
          negHealth.freeRamMb == 512 else {
        return false
    }

    // 3. Commands 26 / 27 / 29 / 30 + CMD_SET_AUDIO_CONFIG flag 0x10 serialization
    let latE6 = Int32(10_776_889)
    let lonE6 = Int32(106_700_806)
    let p3Gps: UInt32 = UInt32(12) | (UInt32(270) << 16) | (UInt32(1) << 31)
    let launchBytes = Array("com.vng.zalo\nnotif_42".utf8)
    let dismissBytes = Array("notif_42".utf8)
    let commitBytes = Array("Tiếng Việt".utf8)

    var prefsKeep = MirrorPreferences.default
    let flagsDefault = prefsKeep.audioModeFlags(preferPcm: false)
    prefsKeep.keepSystemAudioOnSource = true
    let flagsKeep = prefsKeep.audioModeFlags(preferPcm: false)
    guard (flagsDefault & 0x10) == 0, (flagsKeep & 0x10) == 0x10 else {
        return false
    }

    let secretBytes = Array("pin4321\n".utf8)
    let cmds = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 1, cmd: cmdInjectLocation, p1: UInt32(bitPattern: latE6), p2: UInt32(bitPattern: lonE6), p3: p3Gps),
        ControlEvent(seq: 2, cmd: cmdLaunchPackage, p1: UInt32(launchBytes.count), p2: 0, p3: 0, textBytes: launchBytes),
        ControlEvent(seq: 3, cmd: cmdDismissNotif, p1: UInt32(dismissBytes.count), p2: 0, p3: 0, textBytes: dismissBytes),
        ControlEvent(seq: 4, cmd: cmdCommitText, p1: UInt32(commitBytes.count), p2: 0, p3: 0, textBytes: commitBytes),
        ControlEvent(seq: 5, cmd: cmdSetAudioConfig, p1: 2, p2: 0, p3: 25 | (UInt32(flagsKeep) << 16)),
        ControlEvent(seq: 6, cmd: cmdWakeUnlock, p1: 0, p2: 0, p3: 0),
        ControlEvent(seq: 7, cmd: cmdTypeSecret, p1: UInt32(secretBytes.count), p2: 0, p3: 0, textBytes: secretBytes),
    ])
    var txBuf = [UInt8](repeating: 0, count: 512)
    let expectedBytes = 24 + (16 + launchBytes.count) + (16 + dismissBytes.count) + (16 + commitBytes.count) + 24 + 24 + (16 + secretBytes.count)
    let txLen = ControlEventRing.serialize(cmds, into: &txBuf)
    guard txLen == expectedBytes,
          readUInt32BE(txBuf, 8) == cmdInjectLocation,
          Int32(bitPattern: readUInt32BE(txBuf, 12)) == latE6,
          Int32(bitPattern: readUInt32BE(txBuf, 16)) == lonE6,
          readUInt32BE(txBuf, 20) == p3Gps,
          readUInt32BE(txBuf, 32) == cmdLaunchPackage,
          readUInt32BE(txBuf, 36) == UInt32(launchBytes.count),
          Array(txBuf[40..<(40 + launchBytes.count)]) == launchBytes,
          let uiData = #"{"secure":true,"locked":true,"pkg":"com.android.systemui","title":"Keyguard","w":1440,"h":2960,"seq":5,"nodes":[{"id":0,"k":"password","t":"","h":"PIN","r":"pinEntry","f":true,"c":true,"e":true,"ck":false,"b":[10,20,300,90]}]}"#.data(using: .utf8),
          let uiSnap = try? JSONDecoder().decode(SecureUiSnapshot.self, from: uiData),
          uiSnap.secure,
          uiSnap.locked,
          uiSnap.nodes.count == 1,
          uiSnap.nodes[0].k == "password" else {
        return false
    }

    // 4. Backward-compatible MirrorPreferences decode for v6 fields
    let v5Json = #"{"engine":"udp","turnScreenOff":true,"smoothMode":false,"alwaysOnTop":true,"enableAudio":true,"adaptiveBitrate":true}"#
    guard let v5Data = v5Json.data(using: .utf8),
          let dec = try? JSONDecoder().decode(MirrorPreferences.self, from: v5Data),
          dec.keepSystemAudioOnSource == false,
          dec.autoCopyOtp == true else {
        return false
    }

    return true
}

func runProtocolV7Check() -> Bool {
    // 1. HEVC (H.265) Annex-B -> HVCC CMSampleBuffer & dynamic codec switch H.264 <-> HEVC
    let vps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x96, 0x15, 0xC0, 0x90]
    let hevcSps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x96, 0xA0, 0x02, 0x80, 0x80, 0x2D, 0x16, 0x20, 0x57, 0xB9, 0x16, 0x54, 0x40]
    let hevcPps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xC0, 0x2C, 0xBC, 0x14, 0xC9]
    let hevcIdr: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x26, 0x01, 0xAF, 0x08, 0x11, 0x22, 0x33]
    let hevcTrailP: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x02, 0x01, 0xD0, 0x11, 0x22]

    let h264Sps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x80, 0x0A, 0xDA, 0x03, 0xA0, 0x3C, 0x68, 0x06, 0xD0, 0xA1, 0x35]
    let h264Pps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x06, 0xE2]
    let h264Idr: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21, 0xA0]

    let assembler = H264SampleAssembler()
    var subTypes: [CMVideoCodecType] = []
    var codecSwitches: [VideoCodec] = []
    assembler.onSampleBuffer = { sb, _, _ in
        if let desc = CMSampleBufferGetFormatDescription(sb) {
            subTypes.append(CMFormatDescriptionGetMediaSubType(desc))
        }
    }
    assembler.onCodecChanged = { c in
        codecSwitches.append(c)
    }

    let h264Frame = h264Sps + h264Pps + h264Idr
    guard assembler.processAnnexBFrame(h264Frame, length: h264Frame.count, vidW: 1280, vidH: 720, isKeyHint: true, codec: .h264),
          subTypes.last == kCMVideoCodecType_H264 else {
        fputs("ProtocolV7Check: initial H.264 decode failed\n", stderr)
        return false
    }

    // Switching to HEVC P-frame without IDR must request IDR & reject until IRAP arrives
    guard !assembler.processAnnexBFrame(vps + hevcSps + hevcPps + hevcTrailP, length: vps.count + hevcSps.count + hevcPps.count + hevcTrailP.count, vidW: 1280, vidH: 720, isKeyHint: false, codec: .hevc) else {
        fputs("ProtocolV7Check: HEVC P-frame before IDR should be gated\n", stderr)
        return false
    }

    let hevcFrame = vps + hevcSps + hevcPps + hevcIdr
    guard assembler.processAnnexBFrame(hevcFrame, length: hevcFrame.count, vidW: 1280, vidH: 720, isKeyHint: true, codec: .hevc),
          subTypes.last == kCMVideoCodecType_HEVC,
          assembler.processAnnexBFrame(hevcTrailP, length: hevcTrailP.count, vidW: 1280, vidH: 720, isKeyHint: false, codec: .hevc),
          subTypes.count == 3,
          codecSwitches == [.hevc] else {
        fputs("ProtocolV7Check: HEVC decode/switch failed subTypes=\(subTypes) switches=\(codecSwitches)\n", stderr)
        return false
    }

    // 2. Backward-compatible MirrorPreferences decode for v7 fields
    let v6Json = #"{"engine":"udp","turnScreenOff":true,"smoothMode":false,"alwaysOnTop":true,"enableAudio":true,"keepSystemAudioOnSource":false,"autoCopyOtp":true}"#
    guard let v6Data = v6Json.data(using: .utf8),
          let v7Dec = try? JSONDecoder().decode(MirrorPreferences.self, from: v6Data),
          v7Dec.videoCodecMode == VideoCodec.auto.rawValue,
          v7Dec.rsFecEnabled == true,
          v7Dec.vrrIdleEnabled == true,
          v7Dec.thermalCapTenthsC == 400,
          v7Dec.gapSafetyProfile == GapSafetyProfile.standard.rawValue else {
        fputs("ProtocolV7Check: v7 MirrorPreferences backward decode failed\n", stderr)
        return false
    }

    return true
}

final class ADBControlClient: @unchecked Sendable {
    private let sockFD: Int32
    private let ringLock: UnsafeMutablePointer<os_unfair_lock>
    private let ring = ControlEventRing()
    private let wakeSem = DispatchSemaphore(value: 0)
    private let writerDoneSem = DispatchSemaphore(value: 0)
    private var writerWakePending = false
    private var seq: UInt32 = 0
    private var closed = false

    var onClipboardReceived: ((String) -> Void)?
    var onPongReceived: ((UInt32) -> Void)?
    var onAudioStatusReceived: ((RemoteAudioStatus) -> Void)?
    var onTransportStatsReceived: ((AeronTransportStats) -> Void)?
    var onHapticReceived: ((RemoteHapticEvent) -> Void)?
    var onDeviceHealthReceived: ((RemoteDeviceHealth) -> Void)?

    private init(sockFD: Int32) {
        self.sockFD = sockFD
        let lp = UnsafeMutablePointer<os_unfair_lock>.allocate(capacity: 1)
        lp.initialize(to: os_unfair_lock())
        self.ringLock = lp

        DispatchQueue.global(qos: .userInteractive).async { [weak self] in
            self?.writerLoop()
        }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            self?.readLoop()
        }
    }

    deinit {
        ringLock.deinitialize(count: 1)
        ringLock.deallocate()
    }

    static func connectWithHandshake(port: UInt16, timeoutSeconds: Double = 5.0) -> ADBControlClient? {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let fd = socket(AF_INET, SOCK_STREAM, 0)
            if fd < 0 {
                Thread.sleep(forTimeInterval: 0.08)
                continue
            }

            var yes: Int32 = 1
            setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &yes, socklen_t(MemoryLayout<Int32>.size))

            var tv = timeval(tv_sec: 0, tv_usec: 600_000)
            setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
            setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

            var addr = sockaddr_in()
            addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            addr.sin_family = sa_family_t(AF_INET)
            addr.sin_port = port.bigEndian
            _ = "127.0.0.1".withCString { inet_pton(AF_INET, $0, &addr.sin_addr) }

            let connRes = withUnsafePointer(to: &addr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                    Darwin.connect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }

            if connRes == 0,
               let magicBuf = readExactHandshake(fd: fd, count: 4),
               readUInt32BE(magicBuf, 0) == replyMagicHello {
                var loopTV = timeval(tv_sec: 0, tv_usec: 500_000)
                setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &loopTV, socklen_t(MemoryLayout<timeval>.size))
                return ADBControlClient(sockFD: fd)
            }

            Darwin.close(fd)
            Thread.sleep(forTimeInterval: 0.08)
        }
        return nil
    }

    private static func readExactHandshake(fd: Int32, count: Int) -> [UInt8]? {
        var buf = [UInt8](repeating: 0, count: count)
        var got = 0
        while got < count {
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.recv(fd, base + got, count - got, 0)
            }
            if n > 0 {
                got += n
            } else {
                return nil
            }
        }
        return buf
    }

    private func isClosed() -> Bool {
        os_unfair_lock_lock(ringLock)
        let c = closed
        os_unfair_lock_unlock(ringLock)
        return c
    }

    private func readExact(count: Int) -> [UInt8]? {
        var buf = [UInt8](repeating: 0, count: count)
        var got = 0
        while got < count {
            if isClosed() { return nil }
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.recv(sockFD, base + got, count - got, 0)
            }
            if n > 0 {
                got += n
            } else if n == 0 {
                return nil
            } else {
                let err = errno
                if err == EAGAIN || err == EWOULDBLOCK || err == EINTR {
                    continue
                }
                return nil
            }
        }
        return buf
    }

    private func readLoop() {
        while !isClosed() {
            guard let magicBuf = readExact(count: 4) else { break }
            let magic = readUInt32BE(magicBuf, 0)
            if magic == replyMagicClipboard {
                guard let lenBuf = readExact(count: 4) else { break }
                let len = Int(readUInt32BE(lenBuf, 0))
                guard len >= 0, len <= 65536 else { break }
                if len == 0 {
                    onClipboardReceived?("")
                } else {
                    guard let payload = readExact(count: len) else { break }
                    if let text = String(data: Data(payload), encoding: .utf8) {
                        onClipboardReceived?(text)
                    }
                }
            } else if magic == replyMagicPong {
                guard let seqBuf = readExact(count: 4) else { break }
                let pongSeq = readUInt32BE(seqBuf, 0)
                onPongReceived?(pongSeq)
            } else if magic == replyMagicAudioStatus {
                guard let payload = readExact(count: 16),
                      let status = parseUDPEAudioStatus(payload16: payload) else { break }
                onAudioStatusReceived?(status)
            } else if magic == replyMagicTransportStats {
                guard let payload = readExact(count: 16),
                      let stats = AeronTransportStats.parse(payload16: payload) else { break }
                onTransportStatsReceived?(stats)
            } else if magic == replyMagicHaptic {
                guard let payload = readExact(count: 8),
                      let haptic = RemoteHapticEvent.parse(payload8: payload) else { break }
                onHapticReceived?(haptic)
            } else if magic == replyMagicDeviceHealth {
                guard let payload = readExact(count: 12),
                      let health = RemoteDeviceHealth.parse(payload12: payload) else { break }
                onDeviceHealthReceived?(health)
            } else {
                break
            }
        }
    }

    private func writerLoop() {
        defer { writerDoneSem.signal() }
        var drainScratch = ContiguousArray<ControlEvent>()
        drainScratch.reserveCapacity(ControlEventRing.capacity)
        var coalescedScratch = ContiguousArray<ControlEvent>()
        coalescedScratch.reserveCapacity(ControlEventRing.capacity)
        var txBuf = [UInt8](repeating: 0, count: 32 * 1024)

        while true {
            wakeSem.wait()

            var shouldExitAfterDrain = false
            while true {
                drainScratch.removeAll(keepingCapacity: true)
                os_unfair_lock_lock(ringLock)
                ring.drain(into: &drainScratch)
                let closedNow = closed
                if drainScratch.isEmpty {
                    if closedNow {
                        shouldExitAfterDrain = true
                    } else {
                        writerWakePending = false
                    }
                    os_unfair_lock_unlock(ringLock)
                    break
                }
                os_unfair_lock_unlock(ringLock)

                ControlEventRing.coalesce(drainScratch, into: &coalescedScratch)
                let txLen = ControlEventRing.serialize(coalescedScratch, into: &txBuf)
                if txLen > 0 {
                    sendRawBytes(txBuf, count: txLen)
                }

                // Loop immediately to check for events pushed while sendRawBytes was in flight;
                // only clears writerWakePending when ring is observed empty under ringLock.
            }

            if shouldExitAfterDrain {
                break
            }
        }
    }

    func closeSocket() {
        os_unfair_lock_lock(ringLock)
        if closed {
            os_unfair_lock_unlock(ringLock)
            return
        }
        closed = true
        let shouldWake = !writerWakePending
        if shouldWake {
            writerWakePending = true
        }
        os_unfair_lock_unlock(ringLock)

        if shouldWake {
            wakeSem.signal()
        }

        let waitRes = writerDoneSem.wait(timeout: .now() + .milliseconds(80))
        Darwin.shutdown(sockFD, SHUT_RDWR)
        if waitRes == .timedOut {
            _ = writerDoneSem.wait(timeout: .now() + .milliseconds(50))
        }
        Darwin.close(sockFD)
    }

    private func clampNorm(_ v: Int) -> Int {
        max(0, min(65535, v))
    }

    func sendTouch(cmd: UInt32, normX: Int, normY: Int, duplicate: Int = 1) {
        _ = duplicate
        sendPacket(
            cmd: cmd,
            p1: UInt32(clampNorm(normX)),
            p2: UInt32(clampNorm(normY)),
            p3: 0
        )
    }

    func sendScroll(normX: Int, normY: Int, vDeltaMilli: Int32, hDeltaMilli: Int32) {
        let nx = clampNorm(normX)
        let ny = clampNorm(normY)
        let packedXY = UInt32((nx & 0xFFFF) | ((ny & 0xFFFF) << 16))
        sendPacket(cmd: cmdScroll, p1: packedXY, p2: UInt32(bitPattern: vDeltaMilli), p3: UInt32(bitPattern: hDeltaMilli))
    }

    func sendPinch(cmd: UInt32, nx0: Int, ny0: Int, nx1: Int, ny1: Int, duplicate: Int = 1) {
        _ = duplicate
        let x0 = clampNorm(nx0)
        let y0 = clampNorm(ny0)
        let x1 = clampNorm(nx1)
        let y1 = clampNorm(ny1)
        let p1 = UInt32((x0 & 0xFFFF) | ((y0 & 0xFFFF) << 16))
        let p2 = UInt32((x1 & 0xFFFF) | ((y1 & 0xFFFF) << 16))
        sendPacket(cmd: cmd, p1: p1, p2: p2, p3: 0)
    }

    func sendRotate() {
        sendPacket(cmd: cmdRotate, p1: 0, p2: 0, p3: 0)
    }

    func sendKey(keyCode: Int32, actionMode: Int32 = 2, metaState: Int32 = 0, duplicate: Int = 1) {
        _ = duplicate
        sendPacket(cmd: cmdKey, p1: UInt32(bitPattern: keyCode), p2: UInt32(bitPattern: actionMode), p3: UInt32(bitPattern: metaState))
    }

    func sendScreenPower(on: Bool) {
        sendPacket(cmd: cmdScreenPower, p1: on ? 1 : 0, p2: 0, p3: 0)
    }

    func sendRequestIDR() {
        sendPacket(cmd: cmdRequestIDR, p1: 0, p2: 0, p3: 0)
    }

    func sendKeepalive() {
        sendPacket(cmd: cmdKeepalive, p1: 0, p2: 0, p3: 0)
    }

    func sendStop() {
        sendPacket(cmd: cmdStop, p1: 0, p2: 0, p3: 0)
    }

    func sendCopySync() {
        sendPacket(cmd: cmdCopySync, p1: 0, p2: 0, p3: 0)
    }

    func sendGetClipboard() {
        sendPacket(cmd: cmdGetClipboard, p1: 0, p2: 0, p3: 0)
    }

    @discardableResult
    func sendPing() -> UInt32 {
        sendPacket(cmd: cmdPing, p1: 0, p2: 0, p3: 0)
    }

    func sendPasteText(_ text: String) {
        sendTextPacket(cmd: cmdPaste, text: text)
    }

    func sendSetClipboard(_ text: String) {
        sendTextPacket(cmd: cmdSetClipboard, text: text)
    }

    func sendAudioConfig(
        mediaMode: Int,
        callMode: Int,
        syncDelayMs: Int,
        micUplink: Bool,
        preferPcm: Bool,
        autoCallDetect: Bool = true,
        preferBtHfp: Bool,
        keepSystemAudioOnSource: Bool = false
    ) {
        let m = UInt32(max(0, min(2, mediaMode)))
        let c = UInt32(max(0, min(2, callMode)))
        let d = UInt32(max(0, min(150, syncDelayMs))) & 0xFFFF
        var flags: UInt32 = 0
        if micUplink { flags |= 0x01 }
        if preferPcm { flags |= 0x02 }
        if autoCallDetect { flags |= 0x04 }
        if preferBtHfp { flags |= 0x08 }
        if keepSystemAudioOnSource { flags |= 0x10 }
        let p3 = d | (flags << 16)
        sendPacket(cmd: cmdSetAudioConfig, p1: m, p2: c, p3: p3)
    }

    func sendInjectLocation(lat: Double, lon: Double, accMeters: Int, bearingDeg: Int, enabled: Bool) {
        let latE6 = Int32((lat * 1_000_000.0).rounded())
        let lonE6 = Int32((lon * 1_000_000.0).rounded())
        let acc = UInt32(max(0, min(65535, accMeters))) & 0xFFFF
        let brg = UInt32(max(0, min(360, bearingDeg))) & 0x1FF
        let en: UInt32 = enabled ? (UInt32(1) << 31) : 0
        let p3 = acc | (brg << 16) | en
        sendPacket(cmd: cmdInjectLocation, p1: UInt32(bitPattern: latE6), p2: UInt32(bitPattern: lonE6), p3: p3)
    }

    func sendLaunchPackage(_ pkg: String, notifKey: String? = nil) {
        let trimmedPkg = pkg.trimmingCharacters(in: .whitespacesAndNewlines)
        let payload: String
        if let key = notifKey?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty {
            payload = trimmedPkg.isEmpty ? "\n\(key)" : "\(trimmedPkg)\n\(key)"
        } else {
            payload = trimmedPkg
        }
        guard !payload.isEmpty else { return }
        sendTextPacket(cmd: cmdLaunchPackage, text: payload)
    }

    func sendDismissNotif(_ notifKey: String) {
        let trimmed = notifKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        sendTextPacket(cmd: cmdDismissNotif, text: trimmed)
    }

    func sendCommitText(_ text: String) {
        guard !text.isEmpty else { return }
        sendTextPacket(cmd: cmdCommitText, text: text)
    }

    func sendWakeUnlock(dismissKeyguard: Bool) {
        sendPacket(cmd: cmdWakeUnlock, p1: dismissKeyguard ? 0 : 1, p2: 0, p3: 0)
    }

    func sendTypeSecret(_ secret: String) {
        guard !secret.isEmpty else { return }
        sendTextPacket(cmd: cmdTypeSecret, text: secret)
    }

    func sendAudioSyncOffset(syncDelayMs: Int) {
        let d = UInt32(max(0, min(150, syncDelayMs)))
        sendPacket(cmd: cmdSetAudioSyncOffset, p1: d, p2: 0, p3: 0)
    }

    func sendOrientationMode(mode: Int, forceIgnoreApp: Bool) {
        let m = UInt32(max(0, min(5, mode)))
        let p2: UInt32 = forceIgnoreApp ? 1 : 0
        sendPacket(cmd: cmdSetOrientation, p1: m, p2: p2, p3: 0)
    }

    func sendSetBitrate(_ bitrateBps: Int) {
        let clamped = UInt32(max(500_000, min(50_000_000, bitrateBps)))
        sendPacket(cmd: cmdSetBitrate, p1: clamped, p2: 0, p3: 0)
    }

    func sendReceiverStatus(
        lossPermille: Int,
        fecPermille: Int,
        jitterMs: Int,
        rttMs: Int,
        nackDelta: Int,
        adaptiveEnabled: Bool
    ) {
        let loss = UInt32(max(0, min(65535, lossPermille)))
        let fec = UInt32(max(0, min(65535, fecPermille)))
        let jit = UInt32(max(0, min(65535, jitterMs)))
        let rtt = UInt32(max(0, min(65535, rttMs)))
        let nack = UInt32(max(0, min(65535, nackDelta)))
        let abr: UInt32 = adaptiveEnabled ? 1 : 0
        let p1 = loss | (fec << 16)
        let p2 = jit | (rtt << 16)
        let p3 = nack | (abr << 16)
        sendPacket(cmd: cmdReceiverStatus, p1: p1, p2: p2, p3: p3)
    }

    func sendNackIDR(frameSeq: UInt32, baseFragIdx: UInt32, missingMask32: UInt32) {
        guard missingMask32 != 0 else { return }
        sendPacket(cmd: cmdNackIDR, p1: frameSeq, p2: baseFragIdx, p3: missingMask32)
    }

    func sendSetMulticast(enabled: Bool, groupIPv4BE: UInt32 = 0, videoPort: Int = 0, audioPort: Int = 0) {
        let p1: UInt32 = enabled ? 1 : 0
        let p2: UInt32 = groupIPv4BE
        let vp = UInt32(max(0, min(65535, videoPort)))
        let ap = UInt32(max(0, min(65535, audioPort)))
        let p3: UInt32 = vp | (ap << 16)
        sendPacket(cmd: cmdSetMulticast, p1: p1, p2: p2, p3: p3)
    }

    func sendSetVideoCodec(
        codec: VideoCodec,
        intraRefresh: Bool = true,
        lowLatency: Bool = true,
        idleZeroVrr: Bool,
        thermalAbr: Bool,
        rsFec: Bool
    ) {
        var mask: UInt32 = 0
        if intraRefresh { mask |= codecFeatureIntraRefresh }
        if lowLatency { mask |= codecFeatureLowLatency }
        if idleZeroVrr { mask |= codecFeatureIdleZeroVrr }
        if thermalAbr { mask |= codecFeatureThermalAbr }
        if rsFec { mask |= codecFeatureRsFec }
        sendPacket(cmd: cmdSetVideoCodec, p1: UInt32(codec.rawValue), p2: mask, p3: 0)
    }

    func sendSetVirtualDisplay(
        active: Bool,
        width: Int = 1080,
        height: Int = 2160,
        dpi: Int = 420,
        packageName: String = ""
    ) {
        let pkgClean = packageName.trimmingCharacters(in: .whitespacesAndNewlines)
        let payload = active
            ? "1|\(max(320, width))|\(max(320, height))|\(max(120, dpi))|\(pkgClean)"
            : "0|0|0|0|"
        sendTextPacket(cmd: cmdSetVirtualDisplay, text: payload)
    }

    func sendSetCameraStream(mode: VirtualCameraMode, width: Int = 1280, height: Int = 720, fps: Int = 30) {
        let w = UInt32(max(0, min(65535, width)))
        let h = UInt32(max(0, min(65535, height)))
        let p2 = (w & 0xFFFF) | ((h & 0xFFFF) << 16)
        sendPacket(cmd: cmdSetCameraStream, p1: UInt32(mode.rawValue), p2: p2, p3: UInt32(max(1, min(120, fps))))
    }

    func sendGamepadButton(down: Bool, androidKeyCode: Int32, flags: UInt32 = 0) {
        sendPacket(
            cmd: cmdGamepadEvent,
            p1: down ? gamepadKindBtnDown : gamepadKindBtnUp,
            p2: UInt32(bitPattern: androidKeyCode),
            p3: flags
        )
    }

    func sendGamepadAxes(lx: Int16, ly: Int16, rx: Int16, ry: Int16) {
        let p2 = UInt32(bitPattern: (Int32(lx) << 16) | (Int32(ly) & 0xFFFF))
        let p3 = UInt32(bitPattern: (Int32(rx) << 16) | (Int32(ry) & 0xFFFF))
        sendPacket(cmd: cmdGamepadEvent, p1: gamepadKindAxes, p2: p2, p3: p3)
    }

    func sendGamepadTriggers(lt: UInt16, rt: UInt16, hatX: Int8, hatY: Int8) {
        let p2 = (UInt32(lt) << 16) | UInt32(rt)
        let p3 = UInt32(UInt8(bitPattern: hatX)) | (UInt32(UInt8(bitPattern: hatY)) << 8)
        sendPacket(cmd: cmdGamepadEvent, p1: gamepadKindTriggers, p2: p2, p3: p3)
    }

    func sendSetThermalPolicy(maxTempTenthsC: Int, vrrIdleEnabled: Bool) {
        let temp = UInt32(max(0, min(1000, maxTempTenthsC)))
        let vrr: UInt32 = vrrIdleEnabled ? 1 : 0
        sendPacket(cmd: cmdSetThermalPolicy, p1: temp, p2: vrr, p3: 0)
    }

    func sendSetRelayTarget(ipv4BE: UInt32, port: UInt16) {
        sendPacket(cmd: cmdSetRelayTarget, p1: ipv4BE, p2: UInt32(port), p3: 0)
    }

    private func sendTextPacket(cmd: UInt32, text: String) {
        let utf8 = Array(text.utf8.prefix(16384))
        guard !utf8.isEmpty else { return }
        _ = enqueue(cmd: cmd, p1: UInt32(utf8.count), p2: 0, p3: 0, textBytes: utf8)
    }

    @discardableResult
    private func sendPacket(cmd: UInt32, p1: UInt32, p2: UInt32, p3: UInt32) -> UInt32 {
        enqueue(cmd: cmd, p1: p1, p2: p2, p3: p3, textBytes: nil)
    }

    @discardableResult
    private func enqueue(cmd: UInt32, p1: UInt32, p2: UInt32, p3: UInt32, textBytes: [UInt8]?) -> UInt32 {
        os_unfair_lock_lock(ringLock)
        guard !closed else {
            os_unfair_lock_unlock(ringLock)
            return 0
        }
        seq &+= 1
        let curSeq = seq
        let ev = ControlEvent(seq: curSeq, cmd: cmd, p1: p1, p2: p2, p3: p3, textBytes: textBytes)
        ring.push(ev)
        let shouldWake = !writerWakePending
        if shouldWake {
            writerWakePending = true
        }
        os_unfair_lock_unlock(ringLock)

        if shouldWake {
            wakeSem.signal()
        }
        return curSeq
    }

    private func sendRawBytes(_ buf: [UInt8], count: Int) {
        guard count > 0 else { return }
        buf.withUnsafeBufferPointer { raw in
            guard let base = raw.baseAddress else { return }
            var sentTotal = 0
            while sentTotal < count {
                let n = Darwin.send(sockFD, base + sentTotal, count - sentTotal, 0)
                if n > 0 {
                    sentTotal += n
                } else if n < 0 && errno == EINTR {
                    continue
                } else {
                    break
                }
            }
        }
    }
}

// MARK: - Mirror Window & Toast

private final class MirrorWindow: NSWindow {
    var onRequestToggleFullScreen: (() -> Void)?

    override func toggleFullScreen(_ sender: Any?) {
        if let handler = onRequestToggleFullScreen {
            handler()
        } else {
            super.toggleFullScreen(sender)
        }
    }

    func performNativeToggleFullScreen(_ sender: Any?) {
        super.toggleFullScreen(sender)
    }
}

private final class ToastView: NSView {
    private let label = NSTextField(labelWithString: "")

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.withAlphaComponent(0.78).cgColor
        layer?.cornerRadius = 14
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.white.withAlphaComponent(0.18).cgColor
        alphaValue = 0
        isHidden = true

        label.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        label.textColor = .white
        label.alignment = .center
        label.usesSingleLineMode = true
        label.maximumNumberOfLines = 1
        label.lineBreakMode = .byTruncatingMiddle
        label.cell?.truncatesLastVisibleLine = true
        label.setContentHuggingPriority(.defaultLow, for: .horizontal)
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        label.translatesAutoresizingMaskIntoConstraints = false
        addSubview(label)

        NSLayoutConstraint.activate([
            label.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            label.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6),
            label.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
        ])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func setText(_ text: String) {
        label.stringValue = text
    }
}

// MARK: - Video Canvas View + Multi-Touch + Drag & Drop

private final class VideoCanvasView: NSView, NSTextInputClient {
    let displayLayer = AVSampleBufferDisplayLayer()
    var videoAspect: CGFloat = 1440.0 / 2960.0
    var rotQuarter: Int = 0 {
        didSet {
            applyRotationLayout()
        }
    }

    var onPointerEvent: ((UInt32, Int, Int) -> Void)?
    var onPinchEvent: ((UInt32, Int, Int, Int, Int) -> Void)?
    var onScrollEvent: ((Int, Int, Int32, Int32) -> Void)?
    var onRightClick: (() -> Void)?
    var onMiddleClick: (() -> Void)?
    var onKeyEvent: ((NSEvent) -> Void)?
    var onCommitText: ((String) -> Void)?
    var onKeyEquivalent: ((NSEvent) -> Bool)?
    var onHoverChanged: ((Bool) -> Void)?
    var onFilesDropped: (([URL]) -> Void)?
    var onImageDropped: ((Data, Int, Int) -> Void)?

    private let pinchDot0 = CAShapeLayer()
    private let pinchDot1 = CAShapeLayer()

    private var trackingArea: NSTrackingArea?
    private var isDragging = false
    private var isCtrlPinching = false
    private var lastNormX = 32768
    private var lastNormY = 32768
    private var trackpadPinchActive = false
    private var trackpadPinchAnchor: (Int, Int) = (32768, 32768)
    private var trackpadPinchSpread: CGFloat = 0.14
    private var markedTextStorage = ""
    private var handledByIME = false

    override var acceptsFirstResponder: Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor(srgbRed: 0.05, green: 0.05, blue: 0.06, alpha: 1.0).cgColor
        layer?.cornerRadius = 22
        layer?.masksToBounds = true

        displayLayer.videoGravity = .resizeAspect
        displayLayer.backgroundColor = NSColor.black.cgColor
        configureRealTimeTimebase()
        syncBackingScale()
        layer?.addSublayer(displayLayer)

        for dot in [pinchDot0, pinchDot1] {
            dot.bounds = CGRect(x: 0, y: 0, width: 26, height: 26)
            dot.path = CGPath(ellipseIn: dot.bounds, transform: nil)
            dot.fillColor = NSColor.systemCyan.withAlphaComponent(0.32).cgColor
            dot.strokeColor = NSColor.white.withAlphaComponent(0.9).cgColor
            dot.lineWidth = 2.0
            dot.isHidden = true
            layer?.addSublayer(dot)
        }

        registerForDraggedTypes([.fileURL, .png, .tiff])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func setFullScreenStyle(_ fullScreen: Bool) {
        layer?.cornerRadius = fullScreen ? 0 : 22
        layer?.backgroundColor = fullScreen
            ? NSColor.black.cgColor
            : NSColor(srgbRed: 0.05, green: 0.05, blue: 0.06, alpha: 1.0).cgColor
    }

    private func configureRealTimeTimebase() {
        var tb: CMTimebase?
        if CMTimebaseCreateWithSourceClock(
            allocator: kCFAllocatorDefault,
            sourceClock: CMClockGetHostTimeClock(),
            timebaseOut: &tb
        ) == noErr, let tb {
            CMTimebaseSetTime(tb, time: CMClockGetTime(CMClockGetHostTimeClock()))
            CMTimebaseSetRate(tb, rate: 1.0)
            displayLayer.controlTimebase = tb
        }
    }

    private func syncBackingScale() {
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2.0
        layer?.contentsScale = scale
        displayLayer.contentsScale = scale
        displayLayer.minificationFilter = .trilinear
        displayLayer.magnificationFilter = .linear
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        syncBackingScale()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        syncBackingScale()
    }

    override func layout() {
        super.layout()
        syncBackingScale()
        applyRotationLayout()
    }

    func applyRotationLayout() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let r = rotQuarter & 3
        let isOdd = (r & 1) == 1
        let layerW = isOdd ? bounds.height : bounds.width
        let layerH = isOdd ? bounds.width : bounds.height
        displayLayer.bounds = CGRect(x: 0, y: 0, width: max(0, layerW), height: max(0, layerH))
        displayLayer.position = CGPoint(x: bounds.midX, y: bounds.midY)
        displayLayer.transform = (r == 0)
            ? CATransform3DIdentity
            : CATransform3DMakeRotation(-CGFloat(r) * (.pi * 0.5), 0, 0, 1)
        CATransaction.commit()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        onHoverChanged?(true)
    }

    override func mouseExited(with event: NSEvent) {
        onHoverChanged?(false)
    }

    private func mappedPoint(from event: NSEvent) -> (nx: Int, ny: Int, inside: Bool) {
        let pt = convert(event.locationInWindow, from: nil)
        return mapViewPointToNormalized(pt, in: bounds, videoAspect: videoAspect, rotQuarter: rotQuarter)
    }

    private func updatePinchDots(nx0: Int, ny0: Int, nx1: Int, ny1: Int, visible: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        pinchDot0.isHidden = !visible
        pinchDot1.isHidden = !visible
        if visible {
            let vRect = computeVideoRect(in: bounds, videoAspect: videoAspect)
            let p0 = forwardRotateNormalized(nx: nx0, ny: ny0, rotQuarter: rotQuarter)
            let p1 = forwardRotateNormalized(nx: nx1, ny: ny1, rotQuarter: rotQuarter)
            pinchDot0.position = CGPoint(
                x: vRect.minX + p0.u * vRect.width,
                y: vRect.maxY - p0.v * vRect.height
            )
            pinchDot1.position = CGPoint(
                x: vRect.minX + p1.u * vRect.width,
                y: vRect.maxY - p1.v * vRect.height
            )
        }
        CATransaction.commit()
    }

    private func trackpadPinchPoints(anchor: (Int, Int), spread: CGFloat) -> (Int, Int, Int, Int) {
        let delta = Int((spread * 65535.0).rounded())
        let x0 = max(0, min(65535, anchor.0 - delta))
        let y0 = max(0, min(65535, anchor.1 - delta))
        let x1 = max(0, min(65535, anchor.0 + delta))
        let y1 = max(0, min(65535, anchor.1 + delta))
        return (x0, y0, x1, y1)
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let mapped = mappedPoint(from: event)
        guard mapped.inside else { return }

        if event.modifierFlags.contains(.control) {
            isCtrlPinching = true
            isDragging = false
            let nx1 = 65535 - mapped.nx
            let ny1 = 65535 - mapped.ny
            updatePinchDots(nx0: mapped.nx, ny0: mapped.ny, nx1: nx1, ny1: ny1, visible: true)
            onPinchEvent?(cmdPinchDown, mapped.nx, mapped.ny, nx1, ny1)
        } else {
            isDragging = true
            isCtrlPinching = false
            lastNormX = max(0, min(65535, mapped.nx))
            lastNormY = max(0, min(65535, mapped.ny))
            onPointerEvent?(cmdDown, lastNormX, lastNormY)
        }
    }

    override func mouseDragged(with event: NSEvent) {
        let mapped = mappedPoint(from: event)
        if isCtrlPinching {
            let nx1 = 65535 - mapped.nx
            let ny1 = 65535 - mapped.ny
            updatePinchDots(nx0: mapped.nx, ny0: mapped.ny, nx1: nx1, ny1: ny1, visible: true)
            onPinchEvent?(cmdPinchMove, mapped.nx, mapped.ny, nx1, ny1)
        } else if isDragging {
            lastNormX = max(0, min(65535, mapped.nx))
            lastNormY = max(0, min(65535, mapped.ny))
            onPointerEvent?(cmdMove, lastNormX, lastNormY)
        }
    }

    override func mouseUp(with event: NSEvent) {
        let mapped = mappedPoint(from: event)
        if isCtrlPinching {
            isCtrlPinching = false
            let nx1 = 65535 - mapped.nx
            let ny1 = 65535 - mapped.ny
            updatePinchDots(nx0: mapped.nx, ny0: mapped.ny, nx1: nx1, ny1: ny1, visible: false)
            onPinchEvent?(cmdPinchUp, mapped.nx, mapped.ny, nx1, ny1)
        } else if isDragging {
            isDragging = false
            let ux = mapped.inside ? max(0, min(65535, mapped.nx)) : lastNormX
            let uy = mapped.inside ? max(0, min(65535, mapped.ny)) : lastNormY
            onPointerEvent?(cmdUp, ux, uy)
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        onRightClick?()
    }

    override func otherMouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        onMiddleClick?()
    }

    override func scrollWheel(with event: NSEvent) {
        let mapped = mappedPoint(from: event)
        guard mapped.inside else { return }
        let scale: Double = event.hasPreciseScrollingDeltas ? 0.08 : 1.0
        let vRaw = Int32((event.scrollingDeltaY * scale * 1000.0).rounded())
        let hRaw = Int32((-event.scrollingDeltaX * scale * 1000.0).rounded())
        let rotated = rotateScrollDelta(hMilli: hRaw, vMilli: vRaw, rotQuarter: rotQuarter)
        if rotated.vMilli != 0 || rotated.hMilli != 0 {
            onScrollEvent?(mapped.nx, mapped.ny, rotated.vMilli, rotated.hMilli)
        }
    }

    override func magnify(with event: NSEvent) {
        switch event.phase {
        case .began:
            let mapped = mappedPoint(from: event)
            guard mapped.inside else { return }
            trackpadPinchActive = true
            trackpadPinchAnchor = (mapped.nx, mapped.ny)
            trackpadPinchSpread = 0.14
            let (x0, y0, x1, y1) = trackpadPinchPoints(anchor: trackpadPinchAnchor, spread: trackpadPinchSpread)
            updatePinchDots(nx0: x0, ny0: y0, nx1: x1, ny1: y1, visible: true)
            onPinchEvent?(cmdPinchDown, x0, y0, x1, y1)
        case .changed:
            guard trackpadPinchActive else { return }
            trackpadPinchSpread = min(max(trackpadPinchSpread * (1.0 + event.magnification), 0.03), 0.46)
            let (x0, y0, x1, y1) = trackpadPinchPoints(anchor: trackpadPinchAnchor, spread: trackpadPinchSpread)
            updatePinchDots(nx0: x0, ny0: y0, nx1: x1, ny1: y1, visible: true)
            onPinchEvent?(cmdPinchMove, x0, y0, x1, y1)
        case .ended, .cancelled:
            guard trackpadPinchActive else { return }
            trackpadPinchActive = false
            let (x0, y0, x1, y1) = trackpadPinchPoints(anchor: trackpadPinchAnchor, spread: trackpadPinchSpread)
            updatePinchDots(nx0: x0, ny0: y0, nx1: x1, ny1: y1, visible: false)
            onPinchEvent?(cmdPinchUp, x0, y0, x1, y1)
        default:
            break
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if window?.firstResponder is NSTextView {
            return super.performKeyEquivalent(with: event)
        }
        if window?.isKeyWindow == true, let handler = onKeyEquivalent, handler(event) {
            return true
        }
        return super.performKeyEquivalent(with: event)
    }

    override func keyDown(with event: NSEvent) {
        if window?.firstResponder is NSTextView {
            super.keyDown(with: event)
            return
        }
        let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let specialKeyCodes: Set<UInt16> = [103, 36, 76, 51, 117, 53, 48, 123, 124, 125, 126, 115, 116, 119, 121]
        if mods.contains(.command) || mods.contains(.control) || specialKeyCodes.contains(event.keyCode) {
            if !markedTextStorage.isEmpty {
                inputContext?.discardMarkedText()
                markedTextStorage = ""
            }
            onKeyEvent?(event)
            return
        }
        handledByIME = false
        interpretKeyEvents([event])
        if !handledByIME {
            onKeyEvent?(event)
        }
    }

    func cancelActiveGestures() {
        if isCtrlPinching {
            isCtrlPinching = false
            let nx1 = 65535 - lastNormX
            let ny1 = 65535 - lastNormY
            updatePinchDots(nx0: lastNormX, ny0: lastNormY, nx1: nx1, ny1: ny1, visible: false)
            onPinchEvent?(cmdPinchUp, lastNormX, lastNormY, nx1, ny1)
        }
        if trackpadPinchActive {
            trackpadPinchActive = false
            let (x0, y0, x1, y1) = trackpadPinchPoints(anchor: trackpadPinchAnchor, spread: trackpadPinchSpread)
            updatePinchDots(nx0: x0, ny0: y0, nx1: x1, ny1: y1, visible: false)
            onPinchEvent?(cmdPinchUp, x0, y0, x1, y1)
        }
        if isDragging {
            isDragging = false
            onPointerEvent?(cmdUp, lastNormX, lastNormY)
        }
    }

    // MARK: NSTextInputClient (macOS Vietnamese Telex/VNI & CJK IME)

    func insertText(_ string: Any, replacementRange: NSRange) {
        _ = replacementRange
        handledByIME = true
        markedTextStorage = ""
        let text: String
        if let attr = string as? NSAttributedString {
            text = attr.string
        } else if let s = string as? String {
            text = s
        } else {
            return
        }
        if !text.isEmpty {
            onCommitText?(text)
        }
    }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        _ = selectedRange
        _ = replacementRange
        handledByIME = true
        if let attr = string as? NSAttributedString {
            markedTextStorage = attr.string
        } else if let s = string as? String {
            markedTextStorage = s
        } else {
            markedTextStorage = ""
        }
    }

    func unmarkText() {
        handledByIME = true
        if !markedTextStorage.isEmpty {
            let committed = markedTextStorage
            markedTextStorage = ""
            onCommitText?(committed)
        }
    }

    func hasMarkedText() -> Bool {
        !markedTextStorage.isEmpty
    }

    func selectedRange() -> NSRange {
        NSRange(location: 0, length: 0)
    }

    func markedRange() -> NSRange {
        if markedTextStorage.isEmpty {
            return NSRange(location: NSNotFound, length: 0)
        }
        return NSRange(location: 0, length: (markedTextStorage as NSString).length)
    }

    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
        _ = range
        _ = actualRange
        return nil
    }

    func validAttributesForMarkedText() -> [NSAttributedString.Key] {
        []
    }

    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        _ = range
        _ = actualRange
        guard let win = window else { return .zero }
        let localRect = NSRect(x: bounds.midX - 40, y: 36, width: 80, height: 22)
        let winRect = convert(localRect, to: nil)
        return win.convertToScreen(winRect)
    }

    func characterIndex(for point: NSPoint) -> Int {
        _ = point
        return 0
    }

    override func doCommand(by selector: Selector) {
        _ = selector
        handledByIME = true
    }

    private func extractFileURLs(from info: NSDraggingInfo) -> [URL]? {
        let objs = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
        return objs?.filter { !$0.path.isEmpty }
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        let hasFiles = !(extractFileURLs(from: sender)?.isEmpty ?? true)
        let hasImage = PasteboardImageHelper.extractPNG(from: sender.draggingPasteboard) != nil
        guard hasFiles || hasImage else { return [] }
        layer?.borderWidth = 2.5
        layer?.borderColor = NSColor.controlAccentColor.cgColor
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        layer?.borderWidth = 0
        layer?.borderColor = nil
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        layer?.borderWidth = 0
        layer?.borderColor = nil
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        layer?.borderWidth = 0
        layer?.borderColor = nil
        if let urls = extractFileURLs(from: sender), !urls.isEmpty {
            onFilesDropped?(urls)
            return true
        }
        if let img = PasteboardImageHelper.extractPNG(from: sender.draggingPasteboard) {
            onImageDropped?(img.data, img.width, img.height)
            return true
        }
        return false
    }
}

// MARK: - Toolbar Popover Controllers (Audio 3-Mode & Independent Rotation)

private final class AudioControlPopoverController: NSViewController {
    private var prefs: MirrorPreferences
    private var remoteStatus: RemoteAudioStatus

    var onConfigChanged: ((Int, Int, Int, Bool, Bool, Bool) -> Void)? // media, call, delay, mic, btHfp, keepSourceSys
    var onDelayChanged: ((Int) -> Void)?
    var onResetFeedbackGuard: (() -> Void)?

    private var statusBadge: NSTextField!
    private var mediaSegment: NSSegmentedControl!
    private var callSegment: NSSegmentedControl!
    private var delaySlider: NSSlider!
    private var delayValueLabel: NSTextField!
    private var micCheck: NSButton!
    private var btHfpCheck: NSButton!
    private var keepSystemAudioCheck: NSButton!
    private var micStatusLabel: NSTextField!
    private var backendStatusLabel: NSTextField!
    private var feedbackBox: NSView!
    private var feedbackLabel: NSTextField!

    init(prefs: MirrorPreferences, remoteStatus: RemoteAudioStatus) {
        self.prefs = prefs
        self.remoteStatus = remoteStatus
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 328, height: 300))
        self.view = root

        let titleLabel = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "volume-2",
            text: "Âm thanh 3 chế độ",
            size: 14,
            font: NSFont.systemFont(ofSize: 13.5, weight: .bold),
            textColor: .labelColor
        ))
        titleLabel.usesSingleLineMode = true
        titleLabel.maximumNumberOfLines = 1
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        titleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        statusBadge = NSTextField(labelWithString: "")
        statusBadge.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        statusBadge.alignment = .right
        statusBadge.usesSingleLineMode = true
        statusBadge.maximumNumberOfLines = 1
        statusBadge.setContentHuggingPriority(.required, for: .horizontal)
        statusBadge.setContentCompressionResistancePriority(.required, for: .horizontal)

        let hdrSpacer = NSView()
        hdrSpacer.setContentHuggingPriority(.init(1), for: .horizontal)
        hdrSpacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)

        let hdrRow = NSStackView(views: [titleLabel, hdrSpacer, statusBadge])
        hdrRow.orientation = .horizontal
        hdrRow.alignment = .centerY
        hdrRow.spacing = 6

        let mediaLbl = NSTextField(labelWithString: "Media (Nhạc / Video / Game)")
        mediaLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        mediaLbl.textColor = .secondaryLabelColor

        mediaSegment = NSSegmentedControl(
            labels: ["Máy gốc", "Đồng bộ 2 máy", "Chỉ Mac"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onMediaModeChanged)
        )
        mediaSegment.controlSize = .small
        mediaSegment.segmentStyle = .rounded

        let callLbl = NSTextField(labelWithString: "Đàm thoại (Cuộc gọi / Zalo / Meet)")
        callLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        callLbl.textColor = .secondaryLabelColor

        callSegment = NSSegmentedControl(
            labels: ["Máy gốc", "Đồng bộ 2 máy", "Chỉ Mac"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onCallModeChanged)
        )
        callSegment.controlSize = .small
        callSegment.segmentStyle = .rounded

        let delayTitle = NSTextField(labelWithString: "Đồng bộ loa máy (Android 11–12):")
        delayTitle.font = NSFont.systemFont(ofSize: 11)
        delayTitle.textColor = .secondaryLabelColor
        delayTitle.usesSingleLineMode = true
        delayTitle.lineBreakMode = .byTruncatingTail
        delayTitle.setContentHuggingPriority(.defaultLow, for: .horizontal)
        delayTitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        delayValueLabel = NSTextField(labelWithString: "25 ms")
        delayValueLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .semibold)
        delayValueLabel.alignment = .right
        delayValueLabel.usesSingleLineMode = true
        delayValueLabel.setContentHuggingPriority(.required, for: .horizontal)
        delayValueLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        let delaySpacer = NSView()
        delaySpacer.setContentHuggingPriority(.init(1), for: .horizontal)
        delaySpacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)

        let delayHdr = NSStackView(views: [delayTitle, delaySpacer, delayValueLabel])
        delayHdr.orientation = .horizontal
        delayHdr.spacing = 6

        delaySlider = NSSlider(value: Double(prefs.audioSyncDelayMs), minValue: 0, maxValue: 150, target: self, action: #selector(onDelaySliderChanged))
        delaySlider.isContinuous = true
        delaySlider.controlSize = .small

        micCheck = NSButton(checkboxWithTitle: "Gửi Mic Mac lên điện thoại (Uplink)", target: self, action: #selector(onMicOrBtToggled))
        micCheck.controlSize = .small
        SvgIcons.setCheckbox(micCheck, icon: "mic", title: "Gửi Mic Mac lên điện thoại (Uplink)", size: 12)

        btHfpCheck = NSButton(checkboxWithTitle: "Ưu tiên Bluetooth HFP (không cần root)", target: self, action: #selector(onMicOrBtToggled))
        btHfpCheck.controlSize = .small
        SvgIcons.setCheckbox(btHfpCheck, icon: "headphones", title: "Ưu tiên Bluetooth HFP (không cần root)", size: 12)

        keepSystemAudioCheck = NSButton(checkboxWithTitle: "Giữ âm hệ thống/bàn phím trên máy gốc", target: self, action: #selector(onMicOrBtToggled))
        keepSystemAudioCheck.controlSize = .small
        SvgIcons.setCheckbox(keepSystemAudioCheck, icon: "bell", title: "Giữ âm hệ thống/bàn phím trên máy gốc", size: 12)
        keepSystemAudioCheck.toolTip = "Mặc định tắt: tự tắt âm bàn phím, thông báo & chuông trên máy gốc khi phát qua Mac"

        micStatusLabel = NSTextField(wrappingLabelWithString: "")
        micStatusLabel.font = NSFont.systemFont(ofSize: 10.5)
        micStatusLabel.textColor = .secondaryLabelColor

        backendStatusLabel = NSTextField(labelWithString: "")
        backendStatusLabel.font = NSFont.systemFont(ofSize: 10.5)
        backendStatusLabel.textColor = .tertiaryLabelColor
        backendStatusLabel.usesSingleLineMode = true
        backendStatusLabel.maximumNumberOfLines = 1
        backendStatusLabel.lineBreakMode = .byTruncatingTail
        backendStatusLabel.cell?.truncatesLastVisibleLine = true
        backendStatusLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        backendStatusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        feedbackBox = NSView()
        feedbackBox.wantsLayer = true
        feedbackBox.layer?.backgroundColor = NSColor.systemOrange.withAlphaComponent(0.16).cgColor
        feedbackBox.layer?.borderColor = NSColor.systemOrange.withAlphaComponent(0.6).cgColor
        feedbackBox.layer?.borderWidth = 1
        feedbackBox.layer?.cornerRadius = 8

        feedbackLabel = NSTextField(wrappingLabelWithString: "")
        feedbackLabel.attributedStringValue = SvgIcons.attributed(
            icon: "alert-triangle",
            text: "Feedback Safety Guard: đã ngắt loa máy gốc để chống hú âm!",
            size: 12,
            font: NSFont.systemFont(ofSize: 10.5, weight: .medium),
            tint: .systemOrange,
            textColor: .systemOrange
        )
        feedbackLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let resetBtn = NSButton(title: "Đặt lại", target: self, action: #selector(onResetGuardClicked))
        resetBtn.bezelStyle = .rounded
        resetBtn.controlSize = .mini
        resetBtn.setContentHuggingPriority(.required, for: .horizontal)
        resetBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        let fbRow = NSStackView(views: [feedbackLabel, resetBtn])
        fbRow.orientation = .horizontal
        fbRow.alignment = .centerY
        fbRow.spacing = 6
        fbRow.translatesAutoresizingMaskIntoConstraints = false
        feedbackBox.addSubview(fbRow)
        NSLayoutConstraint.activate([
            fbRow.topAnchor.constraint(equalTo: feedbackBox.topAnchor, constant: 6),
            fbRow.bottomAnchor.constraint(equalTo: feedbackBox.bottomAnchor, constant: -6),
            fbRow.leadingAnchor.constraint(equalTo: feedbackBox.leadingAnchor, constant: 8),
            fbRow.trailingAnchor.constraint(equalTo: feedbackBox.trailingAnchor, constant: -8),
        ])

        let sep1 = NSBox(); sep1.boxType = .separator
        let sep2 = NSBox(); sep2.boxType = .separator

        let stack = NSStackView(views: [
            hdrRow, sep1,
            mediaLbl, mediaSegment,
            callLbl, callSegment,
            delayHdr, delaySlider,
            sep2,
            micCheck, btHfpCheck, keepSystemAudioCheck, micStatusLabel, backendStatusLabel,
            feedbackBox
        ])
        stack.orientation = .vertical
        stack.alignment = .width
        stack.spacing = 7
        stack.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            stack.widthAnchor.constraint(equalToConstant: 316),
        ])

        syncUI()
    }

    func updateState(prefs: MirrorPreferences, remoteStatus: RemoteAudioStatus) {
        self.prefs = prefs
        self.remoteStatus = remoteStatus
        if isViewLoaded {
            syncUI()
        }
    }

    private func syncUI() {
        let effMedia = prefs.enableAudio ? max(0, min(2, prefs.mediaAudioMode)) : 0
        let effCall = prefs.enableAudio ? max(0, min(2, prefs.callAudioMode)) : 0
        mediaSegment.selectedSegment = effMedia
        callSegment.selectedSegment = effCall
        delaySlider.integerValue = prefs.audioSyncDelayMs
        delayValueLabel.stringValue = "\(prefs.audioSyncDelayMs) ms"
        micCheck.state = prefs.micUplinkEnabled ? .on : .off
        btHfpCheck.state = prefs.preferBtHfp ? .on : .off
        keepSystemAudioCheck.state = prefs.keepSystemAudioOnSource ? .on : .off

        if remoteStatus.inCallDetected {
            statusBadge.attributedStringValue = SvgIcons.attributed(
                icon: "phone",
                text: "Đang đàm thoại",
                size: 11.5,
                font: NSFont.systemFont(ofSize: 11, weight: .semibold),
                tint: .systemGreen,
                textColor: .systemGreen
            )
        } else if effMedia > 0 {
            statusBadge.attributedStringValue = SvgIcons.attributed(
                icon: "music",
                text: "Media",
                size: 11.5,
                font: NSFont.systemFont(ofSize: 11, weight: .semibold),
                tint: .systemCyan,
                textColor: .systemCyan
            )
        } else {
            statusBadge.stringValue = "Tắt"
            statusBadge.textColor = .secondaryLabelColor
        }

        micStatusLabel.stringValue = remoteStatus.micStateLabel
        micStatusLabel.textColor = (remoteStatus.micUplinkState == 3) ? .systemOrange : .secondaryLabelColor
        let backendLine = "Nguồn thu: \(remoteStatus.backendLabel) • Trễ: \(remoteStatus.syncDelayMs) ms"
        backendStatusLabel.stringValue = backendLine
        backendStatusLabel.toolTip = backendLine
        feedbackBox.isHidden = !remoteStatus.feedbackTripped
    }

    @objc private func onMediaModeChanged() {
        let m = max(0, min(2, mediaSegment.selectedSegment))
        let c = max(0, min(2, callSegment.selectedSegment))
        onConfigChanged?(m, c, delaySlider.integerValue, micCheck.state == .on, btHfpCheck.state == .on, keepSystemAudioCheck.state == .on)
    }

    @objc private func onCallModeChanged() {
        let m = max(0, min(2, mediaSegment.selectedSegment))
        let c = max(0, min(2, callSegment.selectedSegment))
        onConfigChanged?(m, c, delaySlider.integerValue, micCheck.state == .on, btHfpCheck.state == .on, keepSystemAudioCheck.state == .on)
    }

    @objc private func onDelaySliderChanged() {
        let val = max(0, min(150, delaySlider.integerValue))
        delayValueLabel.stringValue = "\(val) ms"
        onDelayChanged?(val)
    }

    @objc private func onMicOrBtToggled() {
        let m = max(0, min(2, mediaSegment.selectedSegment))
        let c = max(0, min(2, callSegment.selectedSegment))
        onConfigChanged?(m, c, delaySlider.integerValue, micCheck.state == .on, btHfpCheck.state == .on, keepSystemAudioCheck.state == .on)
    }

    @objc private func onResetGuardClicked() {
        onResetFeedbackGuard?()
    }
}

private final class OrientationControlPopoverController: NSViewController {
    private var prefs: MirrorPreferences
    private var sourceRotation: Int
    private let watchOnly: Bool

    var onModeSelected: ((Int, Bool) -> Void)?
    var onLocalRotateDelta: ((Int) -> Void)?
    var onLocalRotateReset: (() -> Void)?

    private var sourceLabel: NSTextField!
    private var mainSegment: NSSegmentedControl!
    private var revPortraitBtn: NSButton!
    private var revLandscapeBtn: NSButton!
    private var localAngleLabel: NSTextField!
    private var forceIgnoreCheck: NSButton!

    init(prefs: MirrorPreferences, sourceRotation: Int, watchOnly: Bool = false) {
        self.prefs = prefs
        self.sourceRotation = sourceRotation
        self.watchOnly = watchOnly
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 360, height: 214))
        self.view = root

        let titleLabel = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "refresh-cw",
            text: "Chế độ xoay màn hình",
            size: 14,
            font: NSFont.systemFont(ofSize: 13.5, weight: .bold),
            textColor: .labelColor
        ))
        titleLabel.usesSingleLineMode = true
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        titleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        sourceLabel = NSTextField(labelWithString: "")
        sourceLabel.font = NSFont.systemFont(ofSize: 11)
        sourceLabel.textColor = .secondaryLabelColor
        sourceLabel.alignment = .right
        sourceLabel.usesSingleLineMode = true
        sourceLabel.maximumNumberOfLines = 1
        sourceLabel.lineBreakMode = .byTruncatingTail
        sourceLabel.cell?.truncatesLastVisibleLine = true
        sourceLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        sourceLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let hdrSpacer = NSView()
        hdrSpacer.setContentHuggingPriority(.init(1), for: .horizontal)
        hdrSpacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)

        let hdrRow = NSStackView(views: [titleLabel, hdrSpacer, sourceLabel])
        hdrRow.orientation = .horizontal
        hdrRow.spacing = 6

        mainSegment = NSSegmentedControl(
            labels: ["Theo gốc", "Độc lập", "Dọc", "Ngang"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onMainSegmentChanged)
        )
        mainSegment.controlSize = .small
        mainSegment.segmentStyle = .rounded

        revPortraitBtn = NSButton(title: "Dọc ngược (180°)", target: self, action: #selector(onRevPortrait))
        revPortraitBtn.bezelStyle = .rounded
        revPortraitBtn.controlSize = .small
        revPortraitBtn.setContentHuggingPriority(.required, for: .horizontal)
        revPortraitBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        revLandscapeBtn = NSButton(title: "Ngang ngược (270°)", target: self, action: #selector(onRevLandscape))
        revLandscapeBtn.bezelStyle = .rounded
        revLandscapeBtn.controlSize = .small
        revLandscapeBtn.setContentHuggingPriority(.required, for: .horizontal)
        revLandscapeBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        let revRow = NSStackView(views: [revPortraitBtn, revLandscapeBtn])
        revRow.orientation = .horizontal
        revRow.spacing = 6

        let localTitle = NSTextField(labelWithString: "Xoay khung Mac:")
        localTitle.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        localTitle.setContentHuggingPriority(.defaultLow, for: .horizontal)
        localTitle.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let ccwBtn = NSButton(title: "-90°", target: self, action: #selector(onRotateCCW))
        ccwBtn.bezelStyle = .rounded
        ccwBtn.controlSize = .small
        ccwBtn.setContentHuggingPriority(.required, for: .horizontal)
        ccwBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(ccwBtn, icon: "rotate-ccw", title: "-90°", size: 11.5)

        let cwBtn = NSButton(title: "+90°", target: self, action: #selector(onRotateCW))
        cwBtn.bezelStyle = .rounded
        cwBtn.controlSize = .small
        cwBtn.setContentHuggingPriority(.required, for: .horizontal)
        cwBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(cwBtn, icon: "rotate-cw", title: "+90°", size: 11.5)

        let zeroBtn = NSButton(title: "0°", target: self, action: #selector(onRotateReset))
        zeroBtn.bezelStyle = .rounded
        zeroBtn.controlSize = .small
        zeroBtn.setContentHuggingPriority(.required, for: .horizontal)
        zeroBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        localAngleLabel = NSTextField(labelWithString: "0°")
        localAngleLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .semibold)
        localAngleLabel.textColor = .secondaryLabelColor
        localAngleLabel.setContentHuggingPriority(.required, for: .horizontal)
        localAngleLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        let localRow = NSStackView(views: [localTitle, ccwBtn, cwBtn, zeroBtn, localAngleLabel])
        localRow.orientation = .horizontal
        localRow.alignment = .centerY
        localRow.spacing = 5

        forceIgnoreCheck = NSButton(checkboxWithTitle: "Ép app cứng đầu (bỏ qua khóa xoay của app)", target: self, action: #selector(onForceIgnoreToggled))
        forceIgnoreCheck.controlSize = .small

        let sep1 = NSBox(); sep1.boxType = .separator
        let sep2 = NSBox(); sep2.boxType = .separator

        let stack = NSStackView(views: [
            hdrRow, sep1,
            mainSegment, revRow,
            sep2,
            localRow, forceIgnoreCheck
        ])
        stack.orientation = .vertical
        stack.alignment = .width
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            stack.widthAnchor.constraint(equalToConstant: 332),
        ])

        syncUI()
    }

    func updateState(prefs: MirrorPreferences, sourceRotation: Int) {
        self.prefs = prefs
        self.sourceRotation = sourceRotation
        if isViewLoaded {
            syncUI()
        }
    }

    private func syncUI() {
        let mode = watchOnly ? OrientationMode.independentRemote.rawValue : prefs.orientationMode
        if mode >= 0 && mode <= 3 {
            mainSegment.selectedSegment = mode
        } else {
            mainSegment.selectedSegment = -1
        }
        mainSegment.isEnabled = !watchOnly
        revPortraitBtn.isEnabled = !watchOnly
        revLandscapeBtn.isEnabled = !watchOnly
        forceIgnoreCheck.isEnabled = !watchOnly

        revPortraitBtn.bezelColor = (mode == OrientationMode.forceReversePortrait.rawValue) ? .controlAccentColor : nil
        revLandscapeBtn.bezelColor = (mode == OrientationMode.forceReverseLandscape.rawValue) ? .controlAccentColor : nil

        let srcDeg = (sourceRotation & 3) * 90
        sourceLabel.stringValue = watchOnly ? "Xem Multicast (cục bộ)" : "Gốc máy: \(srcDeg)°"

        let localDeg = (watchOnly ? (prefs.remoteLocalRot & 3) : prefs.effectiveLocalRot) * 90
        localAngleLabel.stringValue = "\(localDeg)°"
        forceIgnoreCheck.state = prefs.forceIgnoreAppOrient ? .on : .off
    }

    @objc private func onMainSegmentChanged() {
        let idx = mainSegment.selectedSegment
        guard idx >= 0 && idx <= 3 else { return }
        onModeSelected?(idx, forceIgnoreCheck.state == .on)
    }

    @objc private func onRevPortrait() {
        onModeSelected?(OrientationMode.forceReversePortrait.rawValue, forceIgnoreCheck.state == .on)
    }

    @objc private func onRevLandscape() {
        onModeSelected?(OrientationMode.forceReverseLandscape.rawValue, forceIgnoreCheck.state == .on)
    }

    @objc private func onRotateCCW() { onLocalRotateDelta?(-1) }
    @objc private func onRotateCW() { onLocalRotateDelta?(1) }
    @objc private func onRotateReset() { onLocalRotateReset?() }

    @objc private func onForceIgnoreToggled() {
        onModeSelected?(prefs.orientationMode, forceIgnoreCheck.state == .on)
    }
}

private final class ChassisTrackingView: NSView {
    var onMouseMovedInChassis: ((NSPoint) -> Void)?
    var onMouseExitedChassis: (() -> Void)?
    private var trackingArea: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        onMouseMovedInChassis?(pt)
    }

    override func mouseEntered(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        onMouseMovedInChassis?(pt)
    }

    override func mouseExited(with event: NSEvent) {
        onMouseExitedChassis?()
    }
}

// MARK: - Gamepad Passthrough (Apple GameController -> CMD_GAMEPAD_EVENT 37)

private final class GamepadBridge: @unchecked Sendable {
    private struct Snapshot {
        var buttons: [Int32: Bool] = [:]
        var lx: Int16 = 0
        var ly: Int16 = 0
        var rx: Int16 = 0
        var ry: Int16 = 0
        var lt: UInt16 = 0
        var rt: UInt16 = 0
        var hatX: Int8 = 0
        var hatY: Int8 = 0
    }

    private let lock = NSLock()
    private var snapshots: [ObjectIdentifier: Snapshot] = [:]
    private var observers: [NSObjectProtocol] = []
    private var started = false

    var isForwardingActive: (() -> Bool)?
    var onButton: ((Bool, Int32) -> Void)?
    var onAxes: ((Int16, Int16, Int16, Int16) -> Void)?
    var onTriggers: ((UInt16, UInt16, Int8, Int8) -> Void)?
    var onConnectedCountChanged: ((Int) -> Void)?

    var connectedCount: Int {
        GCController.controllers().count
    }

    func start() {
        lock.lock()
        if started {
            lock.unlock()
            return
        }
        started = true
        lock.unlock()

        let nc = NotificationCenter.default
        let obs1 = nc.addObserver(forName: .GCControllerDidConnect, object: nil, queue: .main) { [weak self] note in
            if let ctrl = note.object as? GCController {
                self?.attach(ctrl)
            }
            self?.notifyCount()
        }
        let obs2 = nc.addObserver(forName: .GCControllerDidDisconnect, object: nil, queue: .main) { [weak self] note in
            if let ctrl = note.object as? GCController {
                self?.detach(ctrl)
            }
            self?.notifyCount()
        }
        lock.lock()
        observers = [obs1, obs2]
        lock.unlock()

        for ctrl in GCController.controllers() {
            attach(ctrl)
        }
        notifyCount()
    }

    func stop() {
        lock.lock()
        started = false
        let obs = observers
        observers.removeAll()
        snapshots.removeAll()
        lock.unlock()

        for o in obs {
            NotificationCenter.default.removeObserver(o)
        }
        for ctrl in GCController.controllers() {
            ctrl.extendedGamepad?.valueChangedHandler = nil
        }
    }

    private func notifyCount() {
        onConnectedCountChanged?(GCController.controllers().count)
    }

    private func attach(_ ctrl: GCController) {
        let key = ObjectIdentifier(ctrl)
        lock.lock()
        if snapshots[key] == nil {
            snapshots[key] = Snapshot()
        }
        lock.unlock()

        ctrl.extendedGamepad?.valueChangedHandler = { [weak self] pad, _ in
            self?.handleExtendedGamepad(key: key, pad: pad)
        }
    }

    private func detach(_ ctrl: GCController) {
        ctrl.extendedGamepad?.valueChangedHandler = nil
        lock.lock()
        snapshots.removeValue(forKey: ObjectIdentifier(ctrl))
        lock.unlock()
    }

    private func quantizeAxis(_ v: Float) -> Int16 {
        if abs(v) < 0.06 { return 0 }
        let clamped = max(-1.0, min(1.0, v))
        return Int16((clamped * 32767.0).rounded())
    }

    private func quantizeTrigger(_ v: Float) -> UInt16 {
        if v < 0.02 { return 0 }
        let clamped = max(0.0, min(1.0, v))
        return UInt16((clamped * 65535.0).rounded())
    }

    private func handleExtendedGamepad(key: ObjectIdentifier, pad: GCExtendedGamepad) {
        guard isForwardingActive?() ?? false else { return }

        let buttonMap: [(GCControllerButtonInput?, Int32)] = [
            (pad.buttonA, 96),               // KEYCODE_BUTTON_A
            (pad.buttonB, 97),               // KEYCODE_BUTTON_B
            (pad.buttonX, 99),               // KEYCODE_BUTTON_X
            (pad.buttonY, 100),              // KEYCODE_BUTTON_Y
            (pad.leftShoulder, 102),         // KEYCODE_BUTTON_L1
            (pad.rightShoulder, 103),        // KEYCODE_BUTTON_R1
            (pad.leftThumbstickButton, 106), // KEYCODE_BUTTON_THUMBL
            (pad.rightThumbstickButton, 107),// KEYCODE_BUTTON_THUMBR
            (pad.buttonMenu, 108),           // KEYCODE_BUTTON_START
            (pad.buttonOptions, 109),        // KEYCODE_BUTTON_SELECT
            (pad.buttonHome, 110),           // KEYCODE_BUTTON_MODE
        ]

        var btnEvents: [(Bool, Int32)] = []
        let lx = quantizeAxis(pad.leftThumbstick.xAxis.value)
        let ly = quantizeAxis(-pad.leftThumbstick.yAxis.value)
        let rx = quantizeAxis(pad.rightThumbstick.xAxis.value)
        let ry = quantizeAxis(-pad.rightThumbstick.yAxis.value)
        let lt = quantizeTrigger(pad.leftTrigger.value)
        let rt = quantizeTrigger(pad.rightTrigger.value)
        let hatX: Int8 = pad.dpad.xAxis.value < -0.5 ? -1 : (pad.dpad.xAxis.value > 0.5 ? 1 : 0)
        let hatY: Int8 = pad.dpad.yAxis.value > 0.5 ? -1 : (pad.dpad.yAxis.value < -0.5 ? 1 : 0)

        var axesChanged = false
        var triggersChanged = false

        lock.lock()
        var snap = snapshots[key] ?? Snapshot()
        for (btnOpt, code) in buttonMap {
            guard let btn = btnOpt else { continue }
            let pressed = btn.isPressed
            let prev = snap.buttons[code] ?? false
            if pressed != prev {
                snap.buttons[code] = pressed
                btnEvents.append((pressed, code))
            }
        }
        if abs(Int(lx) - Int(snap.lx)) >= 192
            || abs(Int(ly) - Int(snap.ly)) >= 192
            || abs(Int(rx) - Int(snap.rx)) >= 192
            || abs(Int(ry) - Int(snap.ry)) >= 192
            || ((lx == 0 && snap.lx != 0) || (ly == 0 && snap.ly != 0) || (rx == 0 && snap.rx != 0) || (ry == 0 && snap.ry != 0)) {
            snap.lx = lx
            snap.ly = ly
            snap.rx = rx
            snap.ry = ry
            axesChanged = true
        }
        if abs(Int(lt) - Int(snap.lt)) >= 256
            || abs(Int(rt) - Int(snap.rt)) >= 256
            || ((lt == 0 && snap.lt != 0) || (rt == 0 && snap.rt != 0))
            || hatX != snap.hatX
            || hatY != snap.hatY {
            snap.lt = lt
            snap.rt = rt
            snap.hatX = hatX
            snap.hatY = hatY
            triggersChanged = true
        }
        snapshots[key] = snap
        lock.unlock()

        for (down, code) in btnEvents {
            onButton?(down, code)
        }
        if axesChanged {
            onAxes?(lx, ly, rx, ry)
        }
        if triggersChanged {
            onTriggers?(lt, rt, hatX, hatY)
        }
    }
}

private final class FlippedPopoverDocView: NSView {
    override var isFlipped: Bool { true }
}

private final class MirrorSettingsPopoverController: NSViewController {
    private var prefs: MirrorPreferences
    private var stats: AeronTransportStats
    private var lastTelemetry: UDPTelemetry?
    private var health: RemoteDeviceHealth?
    private var remoteStatus: RemoteAudioStatus
    private var jitterMs: Int
    private var rttMs: Int
    private var nackRecovered: UInt64
    private var fecRecovered: UInt64
    private var multicastActive: Bool
    private var isScreenOn: Bool
    private var virtualDisplayActive: Bool
    private var virtualDisplayPkg: String
    private var virtualCameraMode: VirtualCameraMode
    private var gamepadCount: Int
    private let watchOnly: Bool
    private let isUdpMode: Bool

    var onToggleScreenPower: (() -> Void)?
    var onPasteClipboard: (() -> Void)?
    var onOpenFiles: (() -> Void)?
    var onScreenshot: (() -> Void)?
    var onMediaModeChanged: ((Int) -> Void)?
    var onKeepSourceSysChanged: ((Bool) -> Void)?
    var onOpenAudioMixer: (() -> Void)?
    var onOrientationModeSelected: ((Int) -> Void)?
    var onCodecModeSelected: ((VideoCodec) -> Void)?
    var onRsFecToggled: ((Bool) -> Void)?
    var onVrrIdleToggled: ((Bool) -> Void)?
    var onThermalCapSelected: ((Int) -> Void)?
    var onVirtualDisplayChanged: ((Bool, String) -> Void)?
    var onVirtualCameraSelected: ((VirtualCameraMode) -> Void)?
    var onAbrToggled: ((Bool) -> Void)?
    var onMulticastApply: ((Bool, String, Int, Int) -> Void)?

    private var screenBtn: NSButton!
    private var pasteBtn: NSButton!
    private var filesBtn: NSButton!
    private var shotBtn: NSButton!
    private var codecSegment: NSSegmentedControl!
    private var rsFecCheck: NSButton!
    private var vrrCheck: NSButton!
    private var thermalSegment: NSSegmentedControl!
    private var virtualDisplayCheck: NSButton!
    private var vdPkgField: NSTextField!
    private var vdLaunchBtn: NSButton!
    private var cameraSegment: NSSegmentedControl!
    private var mediaSegment: NSSegmentedControl!
    private var keepSourceSysCheck: NSButton!
    private var orientSegment: NSSegmentedControl!
    private var abrCheck: NSButton!
    private var multicastCheck: NSButton!
    private var groupField: NSTextField!
    private var vidPortField: NSTextField!
    private var audPortField: NSTextField!
    private var applyMcastBtn: NSButton!
    private var statsLabel: NSTextField!
    private var healthLabel: NSTextField!

    init(
        prefs: MirrorPreferences,
        stats: AeronTransportStats,
        lastTelemetry: UDPTelemetry?,
        health: RemoteDeviceHealth?,
        remoteStatus: RemoteAudioStatus,
        jitterMs: Int,
        rttMs: Int,
        nackRecovered: UInt64,
        fecRecovered: UInt64,
        multicastActive: Bool,
        isScreenOn: Bool,
        virtualDisplayActive: Bool,
        virtualDisplayPkg: String,
        virtualCameraMode: VirtualCameraMode,
        gamepadCount: Int,
        watchOnly: Bool,
        isUdpMode: Bool
    ) {
        self.prefs = prefs
        self.stats = stats
        self.lastTelemetry = lastTelemetry
        self.health = health
        self.remoteStatus = remoteStatus
        self.jitterMs = jitterMs
        self.rttMs = rttMs
        self.nackRecovered = nackRecovered
        self.fecRecovered = fecRecovered
        self.multicastActive = multicastActive
        self.isScreenOn = isScreenOn
        self.virtualDisplayActive = virtualDisplayActive
        self.virtualDisplayPkg = virtualDisplayPkg
        self.virtualCameraMode = virtualCameraMode
        self.gamepadCount = gamepadCount
        self.watchOnly = watchOnly
        self.isUdpMode = isUdpMode
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let popSize = NSSize(width: 396, height: 530)
        self.preferredContentSize = popSize
        let root = NSView(frame: NSRect(origin: .zero, size: popSize))
        self.view = root

        let scroll = NSScrollView(frame: root.bounds)
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.translatesAutoresizingMaskIntoConstraints = false

        let doc = FlippedPopoverDocView(frame: NSRect(x: 0, y: 0, width: popSize.width, height: 640))
        doc.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = doc
        root.addSubview(scroll)

        let titleLbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "settings",
            text: "Cài đặt & Thao tác Omni-Cute v7",
            size: 14,
            font: NSFont.systemFont(ofSize: 13.5, weight: .bold),
            textColor: .labelColor
        ))

        screenBtn = NSButton(title: "Màn hình", target: self, action: #selector(onScreenClicked))
        pasteBtn = NSButton(title: "Dán", target: self, action: #selector(onPasteClicked))
        filesBtn = NSButton(title: "Tệp", target: self, action: #selector(onFilesClicked))
        filesBtn.toolTip = "Trình quản lý tệp 2 chiều (Kéo thả / APK)"
        shotBtn = NSButton(title: "Chụp", target: self, action: #selector(onShotClicked))
        SvgIcons.configureButton(screenBtn, icon: "smartphone", title: "Màn hình", size: 12)
        SvgIcons.configureButton(pasteBtn, icon: "clipboard", title: "Dán", size: 12)
        SvgIcons.configureButton(filesBtn, icon: "folder", title: "Tệp", size: 12)
        SvgIcons.configureButton(shotBtn, icon: "camera", title: "Chụp", size: 12)
        for b in [screenBtn!, pasteBtn!, filesBtn!, shotBtn!] {
            b.bezelStyle = .rounded
            b.controlSize = .small
            b.setContentHuggingPriority(.required, for: .horizontal)
            b.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let toolsRow = NSStackView(views: [screenBtn, pasteBtn, filesBtn, shotBtn])
        toolsRow.orientation = .horizontal
        toolsRow.distribution = .fillProportionally
        toolsRow.spacing = 5

        let videoHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "film",
            text: "Video Codec, RS-FEC, VRR & Nhiệt độ",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            textColor: .secondaryLabelColor
        ))

        codecSegment = NSSegmentedControl(
            labels: ["Auto", "H.264", "HEVC"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onCodecChanged)
        )
        codecSegment.controlSize = .small
        codecSegment.segmentStyle = .rounded

        rsFecCheck = NSButton(checkboxWithTitle: "Cauchy RS-FEC (Chống mất gói burst)", target: self, action: #selector(onRsFecClicked))
        rsFecCheck.controlSize = .small
        SvgIcons.setCheckbox(rsFecCheck, icon: "shield", title: "Cauchy RS-FEC (Chống mất gói burst)", size: 12)

        vrrCheck = NSButton(checkboxWithTitle: "Idle-Zero VRR (Tiết kiệm pin khi tĩnh)", target: self, action: #selector(onVrrClicked))
        vrrCheck.controlSize = .small
        SvgIcons.setCheckbox(vrrCheck, icon: "zap", title: "Idle-Zero VRR (Tiết kiệm pin khi tĩnh)", size: 12)

        let thermalLbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "activity",
            text: "Thermal Cap:",
            size: 11.5,
            font: NSFont.systemFont(ofSize: 11, weight: .medium),
            textColor: .secondaryLabelColor
        ))
        thermalSegment = NSSegmentedControl(
            labels: ["Off", "38°C", "40°C", "42°C"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onThermalChanged)
        )
        thermalSegment.controlSize = .small
        thermalSegment.segmentStyle = .rounded
        let thermalRow = NSStackView(views: [thermalLbl, thermalSegment])
        thermalRow.orientation = .horizontal
        thermalRow.alignment = .centerY
        thermalRow.spacing = 6

        let vdHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "monitor",
            text: "Virtual Secondary Display & Virtual Webcam",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            textColor: .secondaryLabelColor
        ))

        virtualDisplayCheck = NSButton(checkboxWithTitle: "Virtual Secondary Display (App Streaming)", target: self, action: #selector(onVirtualDisplayToggled))
        virtualDisplayCheck.controlSize = .small
        SvgIcons.setCheckbox(virtualDisplayCheck, icon: "monitor", title: "Virtual Secondary Display (App Streaming)", size: 12)

        vdPkgField = NSTextField(string: virtualDisplayPkg)
        vdPkgField.placeholderString = "Package (vd: com.android.chrome)"
        vdPkgField.controlSize = .small
        vdPkgField.font = NSFont.systemFont(ofSize: 11)
        vdPkgField.usesSingleLineMode = true
        vdPkgField.cell?.isScrollable = true
        vdPkgField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        vdPkgField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        vdLaunchBtn = NSButton(title: "Mở App", target: self, action: #selector(onLaunchVirtualDisplayApp))
        vdLaunchBtn.bezelStyle = .rounded
        vdLaunchBtn.controlSize = .small
        vdLaunchBtn.setContentHuggingPriority(.required, for: .horizontal)
        vdLaunchBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(vdLaunchBtn, icon: "rocket", title: "Mở App", size: 11.5)
        let vdRow = NSStackView(views: [vdPkgField, vdLaunchBtn])
        vdRow.orientation = .horizontal
        vdRow.alignment = .centerY
        vdRow.spacing = 5

        let camLbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "video",
            text: "Webcam:",
            size: 11.5,
            font: NSFont.systemFont(ofSize: 11, weight: .medium),
            textColor: .secondaryLabelColor
        ))
        cameraSegment = NSSegmentedControl(
            labels: ["Screen", "Rear", "Front"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onCameraModeChanged)
        )
        cameraSegment.controlSize = .small
        cameraSegment.segmentStyle = .rounded
        let camRow = NSStackView(views: [camLbl, cameraSegment])
        camRow.orientation = .horizontal
        camRow.alignment = .centerY
        camRow.spacing = 6

        let audioHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "volume-2",
            text: "Âm thanh Media & Máy gốc",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            textColor: .secondaryLabelColor
        ))

        mediaSegment = NSSegmentedControl(
            labels: ["Máy gốc", "Đồng bộ 2 máy", "Chỉ Mac"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onMediaChanged)
        )
        mediaSegment.controlSize = .small
        mediaSegment.segmentStyle = .rounded

        keepSourceSysCheck = NSButton(
            checkboxWithTitle: "Giữ âm bàn phím/thông báo trên máy gốc (Chỉ Mac)",
            target: self,
            action: #selector(onKeepSysToggled)
        )
        keepSourceSysCheck.controlSize = .small
        SvgIcons.setCheckbox(keepSourceSysCheck, icon: "bell", title: "Giữ âm bàn phím/thông báo trên máy gốc (Chỉ Mac)", size: 12)
        keepSourceSysCheck.toolTip = "Mặc định tắt: tự tắt âm hệ thống/thông báo/chuông trên điện thoại khi phát qua Mac"

        let mixerBtn = NSButton(title: "Bộ trộn Đàm thoại / Mic / Delay...", target: self, action: #selector(onMixerClicked))
        mixerBtn.bezelStyle = .rounded
        mixerBtn.controlSize = .small
        mixerBtn.isEnabled = !watchOnly

        let orientHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "refresh-cw",
            text: "Xoay màn hình",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            textColor: .secondaryLabelColor
        ))

        orientSegment = NSSegmentedControl(
            labels: ["Theo gốc", "Độc lập", "Dọc", "Ngang"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onOrientChanged)
        )
        orientSegment.controlSize = .small
        orientSegment.segmentStyle = .rounded

        let transHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "rocket",
            text: "Bitrate, Aeron & Multicast 1→N",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            textColor: .secondaryLabelColor
        ))

        abrCheck = NSButton(checkboxWithTitle: "ABR/FEC Tự động (Điều chỉnh Bitrate linh hoạt)", target: self, action: #selector(onAbrToggledClicked))
        abrCheck.controlSize = .small
        SvgIcons.setCheckbox(abrCheck, icon: "rocket", title: "ABR/FEC Tự động (Điều chỉnh Bitrate linh hoạt)", size: 12)

        multicastCheck = NSButton(checkboxWithTitle: "Multicast 1→N (Phát LAN nhiều máy)", target: self, action: #selector(onMulticastClicked))
        multicastCheck.controlSize = .small
        SvgIcons.setCheckbox(multicastCheck, icon: "radio", title: "Multicast 1→N (Phát LAN nhiều máy)", size: 12)

        let gLbl = NSTextField(labelWithString: "Group:")
        gLbl.font = NSFont.systemFont(ofSize: 11)
        gLbl.textColor = .secondaryLabelColor
        groupField = NSTextField(string: prefs.multicastGroup)
        groupField.controlSize = .small
        groupField.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        groupField.widthAnchor.constraint(equalToConstant: 96).isActive = true

        let vLbl = NSTextField(labelWithString: "V:")
        vLbl.font = NSFont.systemFont(ofSize: 11)
        vLbl.textColor = .secondaryLabelColor
        vidPortField = NSTextField(string: "\(prefs.multicastVideoPort)")
        vidPortField.controlSize = .small
        vidPortField.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        vidPortField.widthAnchor.constraint(equalToConstant: 44).isActive = true

        let aLbl = NSTextField(labelWithString: "A:")
        aLbl.font = NSFont.systemFont(ofSize: 11)
        aLbl.textColor = .secondaryLabelColor
        audPortField = NSTextField(string: "\(prefs.multicastAudioPort)")
        audPortField.controlSize = .small
        audPortField.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        audPortField.widthAnchor.constraint(equalToConstant: 44).isActive = true

        applyMcastBtn = NSButton(title: "Áp dụng", target: self, action: #selector(onApplyMcastClicked))
        applyMcastBtn.bezelStyle = .rounded
        applyMcastBtn.controlSize = .small
        applyMcastBtn.setContentHuggingPriority(.required, for: .horizontal)
        applyMcastBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        let mcastRow = NSStackView(views: [gLbl, groupField, vLbl, vidPortField, aLbl, audPortField, applyMcastBtn])
        mcastRow.orientation = .horizontal
        mcastRow.alignment = .centerY
        mcastRow.spacing = 4

        statsLabel = NSTextField(wrappingLabelWithString: "")
        statsLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        statsLabel.textColor = .secondaryLabelColor

        healthLabel = NSTextField(wrappingLabelWithString: "")
        healthLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        healthLabel.textColor = .tertiaryLabelColor

        let sep1 = NSBox(); sep1.boxType = .separator
        let sep2 = NSBox(); sep2.boxType = .separator
        let sep3 = NSBox(); sep3.boxType = .separator
        let sep4 = NSBox(); sep4.boxType = .separator
        let sep5 = NSBox(); sep5.boxType = .separator
        let sep6 = NSBox(); sep6.boxType = .separator

        let stack = NSStackView(views: [
            titleLbl, toolsRow, sep1,
            videoHdr, codecSegment, rsFecCheck, vrrCheck, thermalRow, sep2,
            vdHdr, virtualDisplayCheck, vdRow, camRow, sep3,
            audioHdr, mediaSegment, keepSourceSysCheck, mixerBtn, sep4,
            orientHdr, orientSegment, sep5,
            transHdr, abrCheck, multicastCheck, mcastRow, sep6,
            statsLabel, healthLabel
        ])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6.5
        stack.translatesAutoresizingMaskIntoConstraints = false
        doc.addSubview(stack)

        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: root.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor),

            doc.topAnchor.constraint(equalTo: scroll.contentView.topAnchor),
            doc.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            doc.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),

            stack.topAnchor.constraint(equalTo: doc.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: doc.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: doc.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: doc.trailingAnchor, constant: -14),

            toolsRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
            codecSegment.widthAnchor.constraint(equalTo: stack.widthAnchor),
            thermalRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
            vdRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
            camRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
            mediaSegment.widthAnchor.constraint(equalTo: stack.widthAnchor),
            orientSegment.widthAnchor.constraint(equalTo: stack.widthAnchor),
            mcastRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
            statsLabel.widthAnchor.constraint(equalTo: stack.widthAnchor),
            healthLabel.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep1.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep2.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep3.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep4.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep5.widthAnchor.constraint(equalTo: stack.widthAnchor),
            sep6.widthAnchor.constraint(equalTo: stack.widthAnchor),
        ])

        syncUI()
    }

    func updateState(
        prefs: MirrorPreferences,
        stats: AeronTransportStats,
        lastTelemetry: UDPTelemetry?,
        health: RemoteDeviceHealth?,
        remoteStatus: RemoteAudioStatus,
        jitterMs: Int,
        rttMs: Int,
        nackRecovered: UInt64,
        fecRecovered: UInt64,
        multicastActive: Bool,
        isScreenOn: Bool,
        virtualDisplayActive: Bool,
        virtualDisplayPkg: String,
        virtualCameraMode: VirtualCameraMode,
        gamepadCount: Int
    ) {
        self.prefs = prefs
        self.stats = stats
        self.lastTelemetry = lastTelemetry
        self.health = health
        self.remoteStatus = remoteStatus
        self.jitterMs = jitterMs
        self.rttMs = rttMs
        self.nackRecovered = nackRecovered
        self.fecRecovered = fecRecovered
        self.multicastActive = multicastActive
        self.isScreenOn = isScreenOn
        self.virtualDisplayActive = virtualDisplayActive
        self.virtualDisplayPkg = virtualDisplayPkg
        self.virtualCameraMode = virtualCameraMode
        self.gamepadCount = gamepadCount
        if isViewLoaded {
            syncUI()
        }
    }

    private func syncUI() {
        SvgIcons.configureButton(screenBtn, icon: isScreenOn ? "sun" : "moon", title: isScreenOn ? "Tắt màn" : "Bật màn", size: 12)
        for b in [screenBtn!, pasteBtn!, filesBtn!, shotBtn!] {
            b.isEnabled = !watchOnly
        }

        let codecSeg: Int
        switch prefs.resolvedVideoCodec {
        case .h264: codecSeg = 1
        case .hevc: codecSeg = 2
        default: codecSeg = 0
        }
        codecSegment.selectedSegment = codecSeg
        codecSegment.isEnabled = !watchOnly

        rsFecCheck.state = prefs.rsFecEnabled ? .on : .off
        rsFecCheck.isEnabled = !watchOnly && isUdpMode
        vrrCheck.state = prefs.vrrIdleEnabled ? .on : .off
        vrrCheck.isEnabled = !watchOnly

        let tSeg: Int
        switch prefs.thermalCapTenthsC {
        case 0: tSeg = 0
        case ...385: tSeg = 1
        case ...405: tSeg = 2
        default: tSeg = 3
        }
        thermalSegment.selectedSegment = tSeg
        thermalSegment.isEnabled = !watchOnly

        virtualDisplayCheck.state = (virtualDisplayActive || stats.virtualDisplayActive) ? .on : .off
        virtualDisplayCheck.isEnabled = !watchOnly
        if !vdPkgField.hasFocusOrEditing && vdPkgField.stringValue.isEmpty && !virtualDisplayPkg.isEmpty {
            vdPkgField.stringValue = virtualDisplayPkg
        }
        vdPkgField.isEnabled = !watchOnly
        vdLaunchBtn.isEnabled = !watchOnly

        cameraSegment.selectedSegment = max(0, min(2, virtualCameraMode.rawValue))
        cameraSegment.isEnabled = !watchOnly

        mediaSegment.selectedSegment = prefs.enableAudio ? max(0, min(2, prefs.mediaAudioMode)) : 0
        mediaSegment.isEnabled = !watchOnly
        keepSourceSysCheck.state = prefs.keepSystemAudioOnSource ? .on : .off
        keepSourceSysCheck.isEnabled = !watchOnly

        let oMode = watchOnly ? OrientationMode.independentRemote.rawValue : prefs.orientationMode
        orientSegment.selectedSegment = (oMode >= 0 && oMode <= 3) ? oMode : -1
        orientSegment.isEnabled = !watchOnly

        let mActive = watchOnly || multicastActive || stats.multicastActive
        abrCheck.state = prefs.adaptiveBitrate ? .on : .off
        abrCheck.isEnabled = !watchOnly && isUdpMode
        multicastCheck.state = mActive ? .on : .off
        multicastCheck.isEnabled = !watchOnly && isUdpMode
        groupField.isEnabled = isUdpMode
        vidPortField.isEnabled = isUdpMode
        audPortField.isEnabled = isUdpMode
        applyMcastBtn.isEnabled = isUdpMode

        let fps = lastTelemetry?.fps ?? 0
        let rxMbps = lastTelemetry?.mbps ?? stats.mbps
        let abrText = stats.appliedBitrateKbps > 0 ? String(format: "%.2f Mbps", stats.mbps) : String(format: "%.2f Mbps", rxMbps)
        let codecTag = lastTelemetry?.activeCodec.shortLabel ?? stats.codecLabel
        let fecKind = stats.rsFecActive ? "RS-FEC" : "FEC \(stats.fecLabel)"
        var v7Flags: [String] = [codecTag, fecKind]
        if stats.vrrIdle { v7Flags.append("VRR-Idle") }
        if stats.thermalThrottled { v7Flags.append("Thermal-Cap") }
        if virtualDisplayActive || stats.virtualDisplayActive { v7Flags.append("VD") }
        if gamepadCount > 0 { v7Flags.append("Gamepad:\(gamepadCount)") }
        statsLabel.stringValue = "Stats: \(fps) fps • \(abrText) • \(v7Flags.joined(separator: " • ")) • +\(fecRecovered) • NAK \(nackRecovered) • Jitter \(jitterMs)ms • RTT \(rttMs)ms"

        if let h = health {
            let ramText = h.freeRamMb >= 1024 ? String(format: "%.1f GB", Double(h.freeRamMb) / 1024.0) : "\(h.freeRamMb) MB"
            let chg = h.isCharging ? "Đang sạc" : "Pin"
            healthLabel.stringValue = "Thiết bị: \(h.batteryPct)% (\(chg)) • \(String(format: "%.1f°C", h.tempCelsius)) • RAM trống \(ramText) • Wi-Fi \(h.wifiRssi)dBm • API \(h.androidSdk)"
            healthLabel.isHidden = false
        } else {
            healthLabel.isHidden = true
        }
    }

    @objc private func onScreenClicked() { onToggleScreenPower?() }
    @objc private func onPasteClicked() { onPasteClipboard?() }
    @objc private func onFilesClicked() { onOpenFiles?() }
    @objc private func onShotClicked() { onScreenshot?() }
    @objc private func onCodecChanged() {
        let selected: VideoCodec
        switch codecSegment.selectedSegment {
        case 1: selected = .h264
        case 2: selected = .hevc
        default: selected = .auto
        }
        onCodecModeSelected?(selected)
    }
    @objc private func onRsFecClicked() { onRsFecToggled?(rsFecCheck.state == .on) }
    @objc private func onVrrClicked() { onVrrIdleToggled?(vrrCheck.state == .on) }
    @objc private func onThermalChanged() {
        let temps = [0, 380, 400, 420]
        let idx = max(0, min(temps.count - 1, thermalSegment.selectedSegment))
        onThermalCapSelected?(temps[idx])
    }
    @objc private func onVirtualDisplayToggled() {
        let pkg = vdPkgField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        onVirtualDisplayChanged?(virtualDisplayCheck.state == .on, pkg)
    }
    @objc private func onLaunchVirtualDisplayApp() {
        virtualDisplayCheck.state = .on
        let pkg = vdPkgField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        onVirtualDisplayChanged?(true, pkg)
    }
    @objc private func onCameraModeChanged() {
        let mode = VirtualCameraMode(rawValue: max(0, min(2, cameraSegment.selectedSegment))) ?? .screen
        onVirtualCameraSelected?(mode)
    }
    @objc private func onMediaChanged() { onMediaModeChanged?(max(0, min(2, mediaSegment.selectedSegment))) }
    @objc private func onKeepSysToggled() { onKeepSourceSysChanged?(keepSourceSysCheck.state == .on) }
    @objc private func onMixerClicked() { onOpenAudioMixer?() }
    @objc private func onOrientChanged() {
        let idx = orientSegment.selectedSegment
        if idx >= 0 && idx <= 3 { onOrientationModeSelected?(idx) }
    }
    @objc private func onAbrToggledClicked() { onAbrToggled?(abrCheck.state == .on) }
    @objc private func onMulticastClicked() { triggerMcast(enable: multicastCheck.state == .on) }
    @objc private func onApplyMcastClicked() { triggerMcast(enable: watchOnly ? true : (multicastCheck.state == .on)) }

    private func triggerMcast(enable: Bool) {
        let g = groupField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let vp = Int(vidPortField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)) ?? prefs.multicastVideoPort
        let ap = Int(audPortField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)) ?? prefs.multicastAudioPort
        onMulticastApply?(enable, g.isEmpty ? defaultMulticastGroup : g, vp, ap)
    }
}

private extension NSTextField {
    var hasFocusOrEditing: Bool {
        currentEditor() != nil
    }
}

private final class FlippedSecureCanvasView: NSView {
    override var isFlipped: Bool { true }
}

private final class SecureUiOverlayView: NSView {
    var onNodeClick: ((SecureUiNode, SecureUiSnapshot) -> Void)?
    var onSubmitSecretAgent: ((Int, String, Bool) -> Void)?
    var onSubmitSecretKeys: ((String) -> Void)?
    var onGlobalAction: ((Int) -> Void)?
    var onRefreshRequested: (() -> Void)?
    var onWakeUnlockRequested: (() -> Void)?
    var onCloseRequested: (() -> Void)?

    private let titleLabel = NSTextField(labelWithString: "Màn hình bảo mật (Accessibility Bridge)")
    private let hintLabel = NSTextField(wrappingLabelWithString: "Android ẩn hình FLAG_SECURE khi không root. Nếu hiện hộp thoại vân tay/khuôn mặt hãy bấm 'Use PIN' / 'Dùng mã PIN' bên dưới.")
    private let canvasHost = NSView()
    private let proportionalCanvas = FlippedSecureCanvasView()
    private let secretField = NSSecureTextField()

    private var currentSnapshot: SecureUiSnapshot?
    private var renderedNodes: [SecureUiNode] = []
    private var selectedInputNodeId: Int = -1
    private var canvasWidthConstraint: NSLayoutConstraint?
    private var canvasHeightConstraint: NSLayoutConstraint?
    private var lastRelayoutHostSize: CGSize = .zero

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor(srgbRed: 0.04, green: 0.06, blue: 0.09, alpha: 0.96).cgColor
        layer?.cornerRadius = 14
        layer?.borderWidth = 1.2
        layer?.borderColor = NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.55).cgColor

        let header = NSStackView()
        header.orientation = .horizontal
        header.alignment = .centerY
        header.spacing = 6
        header.translatesAutoresizingMaskIntoConstraints = false

        let shieldImg = NSImageView(image: SvgIcons.image("shield", size: 15, tint: .systemCyan))
        shieldImg.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            shieldImg.widthAnchor.constraint(equalToConstant: 16),
            shieldImg.heightAnchor.constraint(equalToConstant: 16),
        ])

        titleLabel.font = NSFont.systemFont(ofSize: 12.5, weight: .bold)
        titleLabel.textColor = .white
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let refreshBtn = makeFlatBtn(icon: "refresh-cw", title: "", tint: .systemCyan, action: #selector(onRefreshTapped))
        let closeBtn = makeFlatBtn(icon: "x", title: "", tint: NSColor.white.withAlphaComponent(0.75), action: #selector(onCloseTapped))

        header.addArrangedSubview(shieldImg)
        header.addArrangedSubview(titleLabel)
        header.addArrangedSubview(NSView())
        header.addArrangedSubview(refreshBtn)
        header.addArrangedSubview(closeBtn)

        hintLabel.font = NSFont.systemFont(ofSize: 10.5)
        hintLabel.textColor = NSColor(srgbRed: 0.58, green: 0.64, blue: 0.72, alpha: 1.0)
        hintLabel.translatesAutoresizingMaskIntoConstraints = false

        canvasHost.wantsLayer = true
        canvasHost.translatesAutoresizingMaskIntoConstraints = false

        proportionalCanvas.wantsLayer = true
        proportionalCanvas.layer?.backgroundColor = NSColor(srgbRed: 0.06, green: 0.09, blue: 0.13, alpha: 1.0).cgColor
        proportionalCanvas.layer?.cornerRadius = 10
        proportionalCanvas.layer?.borderWidth = 1
        proportionalCanvas.layer?.borderColor = NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 0.25).cgColor
        proportionalCanvas.translatesAutoresizingMaskIntoConstraints = false
        canvasHost.addSubview(proportionalCanvas)

        let cw = proportionalCanvas.widthAnchor.constraint(equalToConstant: 260)
        cw.priority = .defaultHigh
        let ch = proportionalCanvas.heightAnchor.constraint(equalToConstant: 360)
        ch.priority = .defaultHigh
        canvasWidthConstraint = cw
        canvasHeightConstraint = ch
        NSLayoutConstraint.activate([
            proportionalCanvas.centerXAnchor.constraint(equalTo: canvasHost.centerXAnchor),
            proportionalCanvas.centerYAnchor.constraint(equalTo: canvasHost.centerYAnchor),
            proportionalCanvas.widthAnchor.constraint(lessThanOrEqualTo: canvasHost.widthAnchor, constant: -4),
            proportionalCanvas.heightAnchor.constraint(lessThanOrEqualTo: canvasHost.heightAnchor, constant: -4),
            cw,
            ch,
        ])

        let quickRow = NSStackView()
        quickRow.orientation = .horizontal
        quickRow.spacing = 6
        quickRow.translatesAutoresizingMaskIntoConstraints = false
        let wakeBtn = makePillBtn(icon: "lock", title: "Mở khóa", fill: NSColor(srgbRed: 0.06, green: 0.46, blue: 0.43, alpha: 1.0), action: #selector(onWakeTapped))
        let backBtn = makePillBtn(icon: "arrow-left", title: "Quay lại", fill: NSColor(srgbRed: 0.14, green: 0.18, blue: 0.25, alpha: 1.0), action: #selector(onGlobalBackTapped))
        quickRow.addArrangedSubview(wakeBtn)
        quickRow.addArrangedSubview(backBtn)
        quickRow.addArrangedSubview(NSView())

        secretField.placeholderString = "PIN / Mật khẩu (ẩn cục bộ)..."
        secretField.font = NSFont.systemFont(ofSize: 12.5)
        secretField.usesSingleLineMode = true
        secretField.maximumNumberOfLines = 1
        secretField.cell?.isScrollable = true
        secretField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        secretField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        secretField.target = self
        secretField.action = #selector(onSendAgentTapped)
        secretField.translatesAutoresizingMaskIntoConstraints = false

        let sendAgentBtn = makePillBtn(icon: "key", title: "Gửi Agent", fill: NSColor(srgbRed: 0.15, green: 0.39, blue: 0.92, alpha: 1.0), action: #selector(onSendAgentTapped))
        let sendKeysBtn = makePillBtn(icon: "keyboard", title: "Phím cứng", fill: NSColor(srgbRed: 0.20, green: 0.25, blue: 0.33, alpha: 1.0), action: #selector(onSendKeysTapped))

        let inputRow = NSStackView(views: [secretField, sendAgentBtn, sendKeysBtn])
        inputRow.orientation = .horizontal
        inputRow.alignment = .centerY
        inputRow.spacing = 6
        inputRow.translatesAutoresizingMaskIntoConstraints = false

        addSubview(header)
        addSubview(hintLabel)
        addSubview(canvasHost)
        addSubview(quickRow)
        addSubview(inputRow)

        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: topAnchor, constant: 10),
            header.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            header.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),

            hintLabel.topAnchor.constraint(equalTo: header.bottomAnchor, constant: 4),
            hintLabel.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            hintLabel.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),

            canvasHost.topAnchor.constraint(equalTo: hintLabel.bottomAnchor, constant: 8),
            canvasHost.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            canvasHost.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            canvasHost.bottomAnchor.constraint(equalTo: quickRow.topAnchor, constant: -8),

            quickRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            quickRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            quickRow.bottomAnchor.constraint(equalTo: inputRow.topAnchor, constant: -6),

            inputRow.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            inputRow.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            inputRow.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -10),
        ])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layout() {
        super.layout()
        let curSize = canvasHost.bounds.size
        if abs(curSize.width - lastRelayoutHostSize.width) > 1.0 || abs(curSize.height - lastRelayoutHostSize.height) > 1.0 {
            lastRelayoutHostSize = curSize
            DispatchQueue.main.async { [weak self] in
                self?.relayoutNodes()
            }
        }
    }

    func updateSnapshot(_ snap: SecureUiSnapshot?) {
        currentSnapshot = snap
        if let s = snap {
            let tag = s.secure ? "FLAG_SECURE" : (s.locked ? "Màn hình khóa" : "Inspector")
            let ttl = !s.title.isEmpty ? s.title : (!s.pkg.isEmpty ? s.pkg : "Thiết bị gốc")
            titleLabel.stringValue = "\(tag) • \(ttl) (\(s.nodes.count))"
            if let focused = s.nodes.first(where: { $0.e && $0.f }) {
                selectedInputNodeId = focused.id
            }
        } else {
            titleLabel.stringValue = "Màn hình bảo mật (Đang đồng bộ...)"
        }
        relayoutNodes()
    }

    func focusSecretFieldIfShown() {
        guard !isHidden else { return }
        window?.makeFirstResponder(secretField)
    }

    private func relayoutNodes() {
        for sub in proportionalCanvas.subviews {
            sub.removeFromSuperview()
        }
        renderedNodes = []

        let hostW = max(120, canvasHost.bounds.width - 8)
        let hostH = max(140, canvasHost.bounds.height - 8)

        guard let snap = currentSnapshot else {
            canvasWidthConstraint?.constant = hostW
            canvasHeightConstraint?.constant = hostH
            addCenteredStatusLabel("Đang đợi Omni Agent gửi cây giao diện qua :5567...")
            return
        }

        let aspect = CGFloat(max(1, snap.w)) / CGFloat(max(1, snap.h))
        var boxW = hostW
        var boxH = boxW / max(0.25, aspect)
        if boxH > hostH {
            boxH = hostH
            boxW = boxH * aspect
        }
        boxW = max(120, boxW)
        boxH = max(140, boxH)
        canvasWidthConstraint?.constant = boxW
        canvasHeightConstraint?.constant = boxH

        if snap.nodes.isEmpty {
            addCenteredStatusLabel("Chưa có node tương tác.\nBấm Làm mới hoặc kiểm tra Accessibility trên Omni Agent.")
            return
        }

        let sx = boxW / CGFloat(max(1, snap.w))
        let sy = boxH / CGFloat(max(1, snap.h))
        for node in snap.nodes {
            let lRaw = CGFloat(node.b.count > 0 ? node.b[0] : 0) * sx
            let tRaw = CGFloat(node.b.count > 1 ? node.b[1] : 0) * sy
            let rRaw = CGFloat(node.b.count > 2 ? node.b[2] : 100) * sx
            let bRaw = CGFloat(node.b.count > 3 ? node.b[3] : 60) * sy

            let l = max(0, min(boxW - 18, lRaw))
            let t = max(0, min(boxH - 16, tRaw))
            let r = max(l + 24, min(boxW, rRaw))
            let b = max(t + 20, min(boxH, bRaw))
            let frame = CGRect(x: l, y: t, width: r - l, height: b - t)

            let isInput = node.e || node.k == "password" || node.k == "input"
            let interactive = node.c || isInput || node.k == "button" || node.k == "switch" || node.k == "check"
            let label = node.displayLabel

            if interactive {
                let tag = renderedNodes.count
                renderedNodes.append(node)
                let btn = NSButton(title: isInput ? "[] \(label)" : label, target: self, action: #selector(onCanvasNodeTapped(_:)))
                btn.tag = tag
                btn.isBordered = false
                btn.wantsLayer = true
                btn.layer?.cornerRadius = 6
                btn.layer?.borderWidth = 1
                if isInput {
                    btn.layer?.backgroundColor = NSColor(srgbRed: 0.09, green: 0.13, blue: 0.22, alpha: 0.92).cgColor
                    btn.layer?.borderColor = (node.f || node.id == selectedInputNodeId)
                        ? NSColor.systemCyan.cgColor
                        : NSColor.gray.withAlphaComponent(0.55).cgColor
                } else if node.ck {
                    btn.layer?.backgroundColor = NSColor(srgbRed: 0.06, green: 0.30, blue: 0.27, alpha: 0.92).cgColor
                    btn.layer?.borderColor = NSColor.systemTeal.cgColor
                } else {
                    btn.layer?.backgroundColor = NSColor(srgbRed: 0.12, green: 0.16, blue: 0.23, alpha: 0.92).cgColor
                    btn.layer?.borderColor = NSColor(srgbRed: 0.28, green: 0.33, blue: 0.41, alpha: 0.85).cgColor
                }
                btn.contentTintColor = .white
                btn.font = NSFont.systemFont(ofSize: frame.width < 64 ? 10.5 : 11.5, weight: .semibold)
                btn.frame = frame
                proportionalCanvas.addSubview(btn)
            } else if !label.isEmpty {
                let lbl = NSTextField(labelWithString: label)
                lbl.textColor = NSColor(srgbRed: 0.80, green: 0.84, blue: 0.88, alpha: 1.0)
                lbl.font = NSFont.systemFont(ofSize: 11)
                lbl.lineBreakMode = .byTruncatingTail
                lbl.frame = frame
                proportionalCanvas.addSubview(lbl)
            }
        }
    }

    private func addCenteredStatusLabel(_ text: String) {
        let lbl = NSTextField(wrappingLabelWithString: text)
        lbl.alignment = .center
        lbl.textColor = NSColor(srgbRed: 0.58, green: 0.64, blue: 0.72, alpha: 1.0)
        lbl.font = NSFont.systemFont(ofSize: 12)
        lbl.translatesAutoresizingMaskIntoConstraints = false
        proportionalCanvas.addSubview(lbl)
        NSLayoutConstraint.activate([
            lbl.leadingAnchor.constraint(equalTo: proportionalCanvas.leadingAnchor, constant: 16),
            lbl.trailingAnchor.constraint(equalTo: proportionalCanvas.trailingAnchor, constant: -16),
            lbl.centerYAnchor.constraint(equalTo: proportionalCanvas.centerYAnchor),
        ])
    }

    private func makeFlatBtn(icon: String, title: String, tint: NSColor, action: Selector) -> NSButton {
        let b = NSButton(title: title, target: self, action: action)
        b.isBordered = false
        b.image = SvgIcons.image(icon, size: 14, tint: tint)
        b.contentTintColor = tint
        b.setContentHuggingPriority(.required, for: .horizontal)
        b.setContentCompressionResistancePriority(.required, for: .horizontal)
        b.translatesAutoresizingMaskIntoConstraints = false
        return b
    }

    private func makePillBtn(icon: String, title: String, fill: NSColor, action: Selector) -> NSButton {
        let b = NSButton(title: " \(title)  ", target: self, action: action)
        b.isBordered = false
        b.wantsLayer = true
        b.layer?.backgroundColor = fill.cgColor
        b.layer?.cornerRadius = 8
        b.contentTintColor = .white
        b.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        b.image = SvgIcons.image(icon, size: 12.5, tint: .white)
        b.imagePosition = .imageLeading
        b.setContentHuggingPriority(.required, for: .horizontal)
        b.setContentCompressionResistancePriority(.required, for: .horizontal)
        b.translatesAutoresizingMaskIntoConstraints = false
        b.heightAnchor.constraint(equalToConstant: 26).isActive = true
        return b
    }

    @objc private func onCanvasNodeTapped(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < renderedNodes.count, let snap = currentSnapshot else { return }
        let node = renderedNodes[sender.tag]
        if node.e || node.k == "password" || node.k == "input" {
            selectedInputNodeId = node.id
            window?.makeFirstResponder(secretField)
        }
        onNodeClick?(node, snap)
    }

    @objc private func onSendAgentTapped() {
        let val = secretField.stringValue
        guard !val.isEmpty else { return }
        secretField.stringValue = ""
        onSubmitSecretAgent?(selectedInputNodeId, val, true)
    }

    @objc private func onSendKeysTapped() {
        let val = secretField.stringValue
        guard !val.isEmpty else { return }
        secretField.stringValue = ""
        onSubmitSecretKeys?(val + "\n")
    }

    @objc private func onWakeTapped() { onWakeUnlockRequested?() }
    @objc private func onGlobalBackTapped() { onGlobalAction?(1) }
    @objc private func onRefreshTapped() { onRefreshRequested?() }
    @objc private func onCloseTapped() { onCloseRequested?() }
}

// MARK: - Mirror Window Controller (UDP Wi-Fi + USB Native LMAX + Wi-Fi TCP + Multicast 1->N)

final class UDPMirrorWindowController: NSObject, NSWindowDelegate, NSPopoverDelegate {
    let device: DisplayDevice
    private let adbTarget: String
    private var prefs: MirrorPreferences
    let transportMode: MirrorTransportMode
    let watchOnlyMulticast: Bool
    private let store: HistoryStore?
    private let macIP: String
    private let controlSocketName: String

    private let topBarHeight: CGFloat = 32
    private let bezelPad: CGFloat = 2

    private var window: MirrorWindow!
    private var chassisView: ChassisTrackingView!
    private var toolbarView: NSView!
    private var canvas: VideoCanvasView!
    private var toastView: ToastView!
    private var toastHideWorkItem: DispatchWorkItem?
    private var telemetryLabel: NSTextField!
    private var healthPillWrapper: NSView!
    private var healthPillLabel: NSTextField!
    private var lockBtn: NSButton!
    private var secureUiBtn: NSButton!
    private var backBtn: NSButton!
    private var homeBtn: NSButton!
    private var recentBtn: NSButton!
    private var audioBtn: NSButton!
    private var rotateBtn: NSButton!
    private var settingsBtn: NSButton!
    private var floatBtn: NSButton!
    private var fullScreenBtn: NSButton!
    private var unlockPillBtn: NSButton!
    private var secureUiOverlay: SecureUiOverlayView!

    private var audioPopover: NSPopover?
    private var audioPopoverVC: AudioControlPopoverController?
    private var orientPopover: NSPopover?
    private var orientPopoverVC: OrientationControlPopoverController?
    private var settingsPopover: NSPopover?
    private var settingsPopoverVC: MirrorSettingsPopoverController?

    private var toolbarAutoHideTimer: Timer?
    private var isToolbarFadedOut = false
    private var isPointerInVideoViewport = false
    private var latestDeviceHealth: RemoteDeviceHealth?
    private var latestSecureUi: SecureUiSnapshot?
    private var secureUiPinned = false
    private var lastHealthSensitive = false
    private var lastHapticPulseNs: UInt64 = 0
    private var pendingLaunchPackage: String?
    private var pendingLaunchNotifKey: String?

    private var toolbarHeightConstraint: NSLayoutConstraint!
    private var canvasBottomConstraint: NSLayoutConstraint!
    private var canvasLeadingConstraint: NSLayoutConstraint!
    private var canvasTrailingConstraint: NSLayoutConstraint!

    private var receiver: VideoReceiverProtocol?
    private var audioReceiver: AudioReceiverProtocol?
    private var micRecorder: AudioMicRecorder?
    private var ctrlClient: ADBControlClient?

    private let portLock = NSLock()
    private var forwardedCtrlPort: UInt16 = 0
    private var forwardedVidPort: UInt16 = 0
    private var forwardedAudPort: UInt16 = 0
    private var savedUnicastVidPort: UInt16 = 0
    private var savedUnicastAudPort: UInt16 = 0

    private let statsLock = NSLock()
    private var adaptiveAbrFlag: Bool
    private var latestRttMs: Int = 0
    private var latestJitterMs: Int = 0
    private var pendingPingNs: [UInt32: UInt64] = [:]

    private var activeMulticastGroup: String
    private var activeMulticastVideoPort: UInt16
    private var activeMulticastAudioPort: UInt16
    private var isMulticastActiveLocal: Bool = false
    private var localAudioMuted: Bool = false

    private var latestTransportStats = AeronTransportStats()
    private var lastTelemetry: UDPTelemetry?

    private var serverProcess: Process?
    private var bridgeStdinPipe: Pipe?
    private var usedNativeBridge: Bool = false
    private var keepaliveTimer: Timer?
    private var rttPingTimer: Timer?
    private var fileExplorer: VMFileExplorerController?
    private var rawVideoAspect: CGFloat = 1440.0 / 2960.0
    private var currentVideoAspect: CGFloat = 1440.0 / 2960.0
    private var lastEnqueuedW = 0
    private var lastEnqueuedH = 0
    private var remoteAudioStatus = RemoteAudioStatus()
    private var lastFeedbackTripped = false
    private var isScreenOn: Bool
    private var isFloating: Bool
    private var isFullScreen = false
    private var restoreFloatingAfterFullScreen = false
    private var didNotifyClose = false
    private var secureUiDismissed = false
    private var errReadingHandle: FileHandle?

    private let gamepadBridge = GamepadBridge()
    private var isVirtualDisplayActive = false
    private var virtualDisplayPkg: String = ""
    private var virtualCameraMode: VirtualCameraMode = .screen
    private var isReceivingCameraStream = false
    private var activeVideoCodec: VideoCodec = .h264
    private var connectedGamepadCount = 0
    private var lastEnqueuedSubType: CMVideoCodecType = 0

    private(set) var lastMeasuredFPS = 0
    private(set) var peakMeasuredFPS = 0
    private(set) var currentFECRecovered: UInt64 = 0
    private(set) var currentNackRecovered: UInt64 = 0
    private(set) var currentDroppedFrames: UInt64 = 0
    private(set) var currentCorruptGaps: UInt64 = 0
    private(set) var currentDeliveredFrames: UInt64 = 0
    var suppressSystemPasteboardSync = false

    var onClosed: ((String) -> Void)?
    var onError: ((String) -> Void)?
    var onControlReady: (() -> Void)?
    var onClipboardSynced: ((String) -> Void)?
    var onRemoteClipboardForContinuity: ((String) -> Void)?
    var onSendSecureUiAction: ((String, String, Int, Double, Double, Bool, Int, String) -> Void)?
    var onPong: ((UInt32) -> Void)?
    var onPreferencesUpdated: ((MirrorPreferences) -> Void)?
    var onForwardDroppedFilesToContinuity: (([URL], String) -> Bool)?
    var onForwardDroppedImageToContinuity: ((Data, Int, Int, String) -> Bool)?

    var connectionMode: ConnectionMode { transportMode.connectionMode }

    func pushClipboardFromHost(_ text: String) {
        guard !text.isEmpty else { return }
        ctrlClient?.sendSetClipboard(text)
    }

    func sendLaunchPackage(_ pkg: String, notifKey: String? = nil) {
        if let client = ctrlClient {
            client.sendLaunchPackage(pkg, notifKey: notifKey)
        } else {
            pendingLaunchPackage = pkg
            pendingLaunchNotifKey = notifKey
        }
    }

    func sendDismissNotif(_ notifKey: String) {
        ctrlClient?.sendDismissNotif(notifKey)
    }

    var currentWindowFrame: NSRect { window?.frame ?? .zero }
    var currentWindowLevel: NSWindow.Level { window?.level ?? .normal }
    var isCurrentlyFullScreen: Bool { isFullScreen || (window?.styleMask.contains(.fullScreen) == true) }
    var isToolbarHidden: Bool { toolbarView?.isHidden ?? false }

    var debugControlSocketName: String { controlSocketName }
    func debugControlClient() -> ADBControlClient? { ctrlClient }
    func debugToggleFullScreen() { toggleFullScreenAction() }

    func triggerQAAction(_ action: String) {
        switch action {
        case "settings":
            if !(settingsPopover?.isShown ?? false) { onSettingsPopoverClicked() }
        case "audio":
            if !(audioPopover?.isShown ?? false) { onAudioPopoverClicked() }
        case "orient":
            if !(orientPopover?.isShown ?? false) { onRotatePopoverClicked() }
        case "orient-90":
            applyOrientationChange(
                mode: OrientationMode.independentRemote.rawValue,
                forceIgnoreApp: prefs.forceIgnoreAppOrient,
                localRot: 1
            )
            if !(orientPopover?.isShown ?? false) { onRotatePopoverClicked() }
        case "files":
            onFilesClicked()
        case "secure":
            if !secureUiPinned { onToggleSecureUiClicked() }
        case "fullscreen":
            if !isCurrentlyFullScreen { toggleFullScreenAction() }
        case "multicast":
            if !isMulticastActiveLocal {
                applyMulticastConfig(
                    enable: true,
                    group: prefs.multicastGroup,
                    videoPort: max(1024, min(65535, prefs.multicastVideoPort)),
                    audioPort: max(1024, min(65535, prefs.multicastAudioPort))
                )
            }
        default:
            break
        }
    }

    func displayedPixelBufferInfo() -> (width: Int, height: Int, nonBlack: Int)? {
        if #available(macOS 14.4, *) {
            guard let canvas,
                  let px = canvas.displayLayer.sampleBufferRenderer.displayedPixelBuffer() else {
                return nil
            }
            CVPixelBufferLockBaseAddress(px, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(px, .readOnly) }
            let w = CVPixelBufferGetWidth(px)
            let h = CVPixelBufferGetHeight(px)
            guard w > 0, h > 0,
                  let base = CVPixelBufferGetBaseAddressOfPlane(px, 0)?.assumingMemoryBound(to: UInt8.self) else {
                return (w, h, 0)
            }
            let bpr = CVPixelBufferGetBytesPerRowOfPlane(px, 0)
            var nonBlack = 0
            let rowsToSample = 250
            let colsToSample = 200
            for r in 0..<rowsToSample {
                let y = (r * h) / rowsToSample
                let rowPtr = base + y * bpr
                for c in 0..<colsToSample {
                    let x = (c * w) / colsToSample
                    if rowPtr[x] > 20 { nonBlack += 1 }
                }
            }
            return (w, h, nonBlack)
        }
        return nil
    }

    init(
        device: DisplayDevice,
        adbTarget: String,
        prefs: MirrorPreferences,
        transportMode: MirrorTransportMode = .udpWifi,
        store: HistoryStore? = nil,
        pendingLaunchPackage: String? = nil,
        pendingLaunchNotifKey: String? = nil
    ) {
        self.device = device
        self.adbTarget = adbTarget
        self.prefs = prefs
        self.transportMode = transportMode
        self.watchOnlyMulticast = false
        self.store = store
        self.pendingLaunchPackage = pendingLaunchPackage
        self.pendingLaunchNotifKey = pendingLaunchNotifKey
        self.macIP = transportMode.isLocalStream ? "127.0.0.1" : localIPv4ForTarget(device.ip)
        self.controlSocketName = "udpmirror_\(UInt32.random(in: 100000...999999))"
        self.adaptiveAbrFlag = prefs.adaptiveBitrate
        self.activeMulticastGroup = isValidMulticastIPv4(prefs.multicastGroup) ? prefs.multicastGroup : defaultMulticastGroup
        self.activeMulticastVideoPort = UInt16(max(1, min(65535, prefs.multicastVideoPort)))
        self.activeMulticastAudioPort = UInt16(max(1, min(65535, prefs.multicastAudioPort)))
        self.isScreenOn = !prefs.turnScreenOff
        self.isFloating = prefs.alwaysOnTop
        self.virtualDisplayPkg = prefs.virtualDisplayPkg
        self.currentVideoAspect = displayedVideoAspect(rawAspect: rawVideoAspect, rotQuarter: prefs.effectiveLocalRot)
        super.init()
    }

    init(
        multicastGroup: String,
        videoPort: Int,
        audioPort: Int,
        prefs: MirrorPreferences,
        store: HistoryStore? = nil
    ) {
        let validGroup = isValidMulticastIPv4(multicastGroup) ? multicastGroup : defaultMulticastGroup
        let vPort = UInt16(max(1, min(65535, videoPort)))
        let aPort = UInt16(max(1, min(65535, audioPort)))
        self.device = DisplayDevice(
            serial: "mcast-\(validGroup)-\(vPort)",
            model: "Multicast \(validGroup):\(vPort)",
            androidVersion: "",
            hardware: "",
            ip: validGroup,
            port: Int(vPort),
            usbTarget: nil,
            wifiTarget: nil,
            wifiNeedsConnect: false,
            wifiTransport: .offline,
            lastSeen: "",
            pairedVia: "multicast",
            isSaved: false,
            activeMode: .udp
        )
        self.adbTarget = ""
        self.prefs = prefs
        self.transportMode = .udpWifi
        self.watchOnlyMulticast = true
        self.store = store
        self.macIP = MulticastSocketHelper.preferredLanIPv4()
        self.controlSocketName = "mcast_watch_\(UInt32.random(in: 100000...999999))"
        self.adaptiveAbrFlag = false
        self.activeMulticastGroup = validGroup
        self.activeMulticastVideoPort = vPort
        self.activeMulticastAudioPort = aPort
        self.isMulticastActiveLocal = true
        self.localAudioMuted = !prefs.enableAudio
        self.isScreenOn = false
        self.isFloating = prefs.alwaysOnTop
        self.currentVideoAspect = displayedVideoAspect(rawAspect: rawVideoAspect, rotQuarter: prefs.remoteLocalRot & 3)
        super.init()
    }

    func start() -> Bool {
        if watchOnlyMulticast {
            guard let mcastVid = UDPVideoReceiver(
                multicastGroup: activeMulticastGroup,
                port: activeMulticastVideoPort,
                ifaceIP: macIP
            ) else {
                onError?("Không mở được cổng Multicast video \(activeMulticastGroup):\(activeMulticastVideoPort) trên Mac.")
                return false
            }
            self.receiver = mcastVid
            self.isMulticastActiveLocal = true

            if let mcastAud = UDPAudioReceiver(
                multicastGroup: activeMulticastGroup,
                port: activeMulticastAudioPort,
                ifaceIP: macIP,
                smoothMode: prefs.smoothMode
            ) {
                mcastAud.setLocalMuted(localAudioMuted)
                self.audioReceiver = mcastAud
            }

            buildWindow()
            wireVideoReceiver(mcastVid)
            mcastVid.start()
            audioReceiver?.start()
            refreshTelemetryLabel()
            return true
        }

        var udpVidPort: UInt16 = 0
        var udpAudPort: UInt16 = 0

        if transportMode == .udpWifi {
            guard let uniVid = UDPVideoReceiver() else {
                onError?("Không mở được cổng video UDP trên Mac.")
                return false
            }
            udpVidPort = uniVid.localPort
            self.savedUnicastVidPort = udpVidPort

            let uniAud = UDPAudioReceiver(smoothMode: prefs.smoothMode)
            udpAudPort = uniAud?.localPort ?? 0
            self.savedUnicastAudPort = udpAudPort

            if prefs.multicastEnabled,
               let mcastVid = UDPVideoReceiver(
                   multicastGroup: activeMulticastGroup,
                   port: activeMulticastVideoPort,
                   ifaceIP: macIP
               ) {
                uniVid.stop()
                uniAud?.stop()
                self.receiver = mcastVid
                self.isMulticastActiveLocal = true
                if let mcastAud = UDPAudioReceiver(
                    multicastGroup: activeMulticastGroup,
                    port: activeMulticastAudioPort,
                    ifaceIP: macIP,
                    smoothMode: prefs.smoothMode
                ) {
                    self.audioReceiver = mcastAud
                }
            } else {
                self.receiver = uniVid
                self.audioReceiver = uniAud
                self.isMulticastActiveLocal = false
            }
        }

        buildWindow()

        if let vidRx = self.receiver {
            wireVideoReceiver(vidRx)
            vidRx.start()
        }
        audioReceiver?.start()

        if prefs.micUplinkEnabled && prefs.enableAudio {
            startMicUplinkIfAuthorized()
        }

        setupGamepadBridge()
        launchDeviceServer(udpVideoPort: udpVidPort, udpAudioPort: udpAudPort)
        keepaliveTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            self?.ctrlClient?.sendKeepalive()
        }
        if transportMode == .udpWifi {
            rttPingTimer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: true) { [weak self] _ in
                self?.sendRttPing()
            }
        }
        return true
    }

    private func sendRttPing() {
        guard !watchOnlyMulticast, let client = ctrlClient else { return }
        let seq = client.sendPing()
        guard seq != 0 else { return }
        let nowNs = DispatchTime.now().uptimeNanoseconds
        statsLock.lock()
        if pendingPingNs.count > 16 {
            pendingPingNs.removeAll(keepingCapacity: true)
        }
        pendingPingNs[seq] = nowNs
        statsLock.unlock()
    }

    private func handlePongRTT(seq: UInt32) {
        let nowNs = DispatchTime.now().uptimeNanoseconds
        statsLock.lock()
        if let sentNs = pendingPingNs.removeValue(forKey: seq), nowNs >= sentNs {
            latestRttMs = Int(min(65535, (nowNs &- sentNs) / 1_000_000))
        }
        statsLock.unlock()
    }

    private func wireVideoReceiver(_ rx: VideoReceiverProtocol) {
        rx.onRequestIDR = { [weak self] in
            guard let self, !self.watchOnlyMulticast else { return }
            self.ctrlClient?.sendRequestIDR()
        }
        rx.onTelemetry = { [weak self] telem in
            DispatchQueue.main.async {
                self?.updateTelemetry(telem)
            }
        }
        rx.onSampleBuffer = { [weak self] sample, w, h in
            DispatchQueue.main.async {
                self?.enqueueSample(sample, width: w, height: h)
            }
        }
        if let tcpRx = rx as? StreamVideoReceiver {
            tcpRx.onRotationChanged = { [weak self] rot in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if self.remoteAudioStatus.sourceRotation != rot {
                        self.remoteAudioStatus.sourceRotation = rot
                        self.orientPopoverVC?.updateState(prefs: self.prefs, sourceRotation: rot)
                    }
                }
            }
            tcpRx.onCodecChanged = { [weak self] codec in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.activeVideoCodec = codec
                    self.refreshTelemetryLabel()
                    self.refreshSettingsPopover()
                }
            }
            tcpRx.onCameraStreamChanged = { [weak self] isCam in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.isReceivingCameraStream = isCam
                    self.refreshTelemetryLabel()
                }
            }
        }
        if let udpRx = rx as? UDPVideoReceiver {
            udpRx.onRotationChanged = { [weak self] rot in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if self.remoteAudioStatus.sourceRotation != rot {
                        self.remoteAudioStatus.sourceRotation = rot
                        self.orientPopoverVC?.updateState(prefs: self.prefs, sourceRotation: rot)
                    }
                }
            }
            udpRx.onCodecChanged = { [weak self] codec in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.activeVideoCodec = codec
                    self.refreshTelemetryLabel()
                    self.refreshSettingsPopover()
                }
            }
            udpRx.onCameraStreamChanged = { [weak self] isCam in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.isReceivingCameraStream = isCam
                    self.refreshTelemetryLabel()
                }
            }
            udpRx.onNackIDR = { [weak self] frameSeq, baseFragIdx, missingMask32 in
                guard let self, !self.watchOnlyMulticast else { return }
                self.ctrlClient?.sendNackIDR(frameSeq: frameSeq, baseFragIdx: baseFragIdx, missingMask32: missingMask32)
            }
            udpRx.onStatusReport = { [weak self] lossPermille, fecPermille, jitterMs, nackDelta in
                guard let self else { return }
                self.statsLock.lock()
                self.latestJitterMs = jitterMs
                let rttMs = self.latestRttMs
                let abr = self.adaptiveAbrFlag
                self.statsLock.unlock()
                if !self.watchOnlyMulticast {
                    self.ctrlClient?.sendReceiverStatus(
                        lossPermille: lossPermille,
                        fecPermille: fecPermille,
                        jitterMs: jitterMs,
                        rttMs: rttMs,
                        nackDelta: nackDelta,
                        adaptiveEnabled: abr
                    )
                }
            }
        }
    }

    func closeMirror() {
        shutdown()
        window?.close()
    }

    func bringToFront() {
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func setWindowFrame(_ frame: NSRect) {
        guard let win = window, !isFullScreen, !win.styleMask.contains(.fullScreen) else { return }
        win.setFrame(frame, display: true, animate: true)
        canvas?.applyRotationLayout()
    }

    func windowWillClose(_ notification: Notification) {
        shutdown()
    }

    func windowWillResize(_ sender: NSWindow, to frameSize: NSSize) -> NSSize {
        if isFullScreen || sender.styleMask.contains(.fullScreen) {
            return frameSize
        }
        let overheadW = bezelPad * 2
        let overheadH = topBarHeight + bezelPad
        let curSize = sender.frame.size
        let dw = abs(frameSize.width - curSize.width)
        let dh = abs(frameSize.height - curSize.height)

        let maxVisibleH = sender.screen?.visibleFrame.height ?? NSScreen.main?.visibleFrame.height ?? 1080
        var targetW: CGFloat
        var targetH: CGFloat

        if dw > dh {
            targetW = max(380.0, frameSize.width)
            let canvasW = max(200.0, targetW - overheadW)
            let canvasH = (canvasW / max(0.2, currentVideoAspect)).rounded()
            targetH = max(380.0, canvasH + overheadH)
            if targetH > maxVisibleH {
                targetH = maxVisibleH
                let clampedCanvasH = max(200.0, targetH - overheadH)
                targetW = max(380.0, (clampedCanvasH * currentVideoAspect).rounded() + overheadW)
            }
        } else {
            targetH = min(maxVisibleH, max(380.0, frameSize.height))
            let canvasH = max(200.0, targetH - overheadH)
            let canvasW = (canvasH * currentVideoAspect).rounded()
            targetW = max(380.0, canvasW + overheadW)
        }
        return NSSize(width: targetW, height: targetH)
    }

    func windowWillEnterFullScreen(_ notification: Notification) {
        audioPopover?.performClose(nil)
        orientPopover?.performClose(nil)
        settingsPopover?.performClose(nil)
        fileExplorer?.close()
        fileExplorer = nil
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        isFullScreen = true
        setToolbarFadedOut(false, animated: false)
        toolbarView?.isHidden = true
        toolbarHeightConstraint?.constant = 0
        canvasBottomConstraint?.constant = 0
        canvasLeadingConstraint?.constant = 0
        canvasTrailingConstraint?.constant = 0
        chassisView?.layer?.backgroundColor = NSColor.black.cgColor
        canvas?.setFullScreenStyle(true)
    }

    func windowDidEnterFullScreen(_ notification: Notification) {
        fullScreenBtn?.image = SvgIcons.image("minimize-2", size: 12.5, tint: nil)
        window?.makeFirstResponder(canvas)
        showToast("Toàn màn hình • Nhấn ⌘F để thoát", duration: 2.2)
    }

    private func restoreWindowedChrome() {
        isFullScreen = false
        toolbarView?.isHidden = false
        setToolbarFadedOut(false, animated: false)
        toolbarHeightConstraint?.constant = topBarHeight
        canvasBottomConstraint?.constant = -bezelPad
        canvasLeadingConstraint?.constant = bezelPad
        canvasTrailingConstraint?.constant = -bezelPad
        chassisView?.layer?.backgroundColor = NSColor(srgbRed: 0.08, green: 0.08, blue: 0.10, alpha: 1.0).cgColor
        canvas?.setFullScreenStyle(false)
        isFloating = restoreFloatingAfterFullScreen
        applyWindowLevel()
        floatBtn?.image = SvgIcons.image("pin", size: 12.5, tint: nil)
        floatBtn?.contentTintColor = isFloating ? .systemCyan : NSColor.white.withAlphaComponent(0.85)
        fullScreenBtn?.image = SvgIcons.image("maximize-2", size: 12.5, tint: nil)
        window?.makeFirstResponder(canvas)
    }

    func windowDidExitFullScreen(_ notification: Notification) {
        restoreWindowedChrome()
    }

    func windowDidFailToEnterFullScreen(_ window: NSWindow) {
        restoreWindowedChrome()
    }

    func windowDidResignKey(_ notification: Notification) {
        canvas?.cancelActiveGestures()
    }

    private func applyWindowLevel() {
        guard let win = window else { return }
        win.level = (!isFullScreen && isFloating) ? .floating : .normal
        if let zoomBtn = win.standardWindowButton(.zoomButton) {
            zoomBtn.isEnabled = true
            zoomBtn.target = self
            zoomBtn.action = #selector(onToggleFullScreenClicked)
        }
    }

    private func toggleFullScreenAction() {
        guard let win = window else { return }
        let currentlyFS = isFullScreen || win.styleMask.contains(.fullScreen)
        if !currentlyFS {
            restoreFloatingAfterFullScreen = isFloating
            if win.level != .normal {
                win.level = .normal
                DispatchQueue.main.async { [weak self] in
                    self?.window?.performNativeToggleFullScreen(nil)
                }
                return
            }
        }
        win.performNativeToggleFullScreen(nil)
    }

    private func computeBalancedWindowSize(for aspect: CGFloat, in vis: NSRect) -> NSSize {
        let overheadW = bezelPad * 2
        let overheadH = topBarHeight + bezelPad
        let safeAspect = max(0.2, aspect)
        let maxW = max(480.0, (vis.width * 0.86).rounded())
        let maxH = max(400.0, vis.height - 20.0)

        var canvasH: CGFloat
        var canvasW: CGFloat
        if safeAspect >= 1.0 {
            canvasH = min(maxH - overheadH, max(440.0, (vis.height * 0.62).rounded()))
        } else {
            canvasH = min(maxH - overheadH, max(540.0, (vis.height * 0.88).rounded()))
        }
        canvasW = (canvasH * safeAspect).rounded()
        if canvasW + overheadW > maxW {
            canvasW = (maxW - overheadW).rounded()
            canvasH = (canvasW / safeAspect).rounded()
        }
        if canvasH + overheadH > maxH {
            canvasH = (maxH - overheadH).rounded()
            canvasW = (canvasH * safeAspect).rounded()
        }
        let winW = max(380.0, canvasW + overheadW)
        let winH = max(380.0, canvasH + overheadH)
        return NSSize(width: winW, height: winH)
    }

    private func buildWindow() {
        let vis = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let initSize = computeBalancedWindowSize(for: currentVideoAspect, in: vis)
        let winW = initSize.width
        let winH = initSize.height

        window = MirrorWindow(
            contentRect: NSRect(x: 0, y: 0, width: winW, height: winH),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = ""
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.backgroundColor = NSColor(srgbRed: 0.08, green: 0.08, blue: 0.10, alpha: 1.0)
        window.minSize = NSSize(width: 380, height: 380)
        window.collectionBehavior = [.fullScreenPrimary]
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.onRequestToggleFullScreen = { [weak self] in
            self?.toggleFullScreenAction()
        }
        applyWindowLevel()
        window.setFrameOrigin(NSPoint(
            x: (vis.midX - winW * 0.5).rounded(),
            y: (vis.midY - winH * 0.5).rounded()
        ))

        let chassis = ChassisTrackingView(frame: NSRect(x: 0, y: 0, width: winW, height: winH))
        chassis.wantsLayer = true
        chassis.layer?.backgroundColor = NSColor(srgbRed: 0.08, green: 0.08, blue: 0.10, alpha: 1.0).cgColor
        chassis.onMouseMovedInChassis = { [weak self] pt in
            self?.handleChassisMouseMoved(pt)
        }
        chassis.onMouseExitedChassis = { [weak self] in
            self?.handleChassisMouseExited()
        }
        window.contentView = chassis
        self.chassisView = chassis

        let toolbar = NSView()
        toolbar.translatesAutoresizingMaskIntoConstraints = false
        self.toolbarView = toolbar

        let initText = watchOnlyMulticast
            ? "MCAST Chờ \(activeMulticastGroup):\(activeMulticastVideoPort)..."
            : "\(transportMode.shortBadge) Đang kết nối..."
        let initIcon = watchOnlyMulticast ? "radio" : transportMode.iconName
        let telemFont = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold)
        let telemColor = NSColor.white.withAlphaComponent(0.78)
        telemetryLabel = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: initIcon,
            text: initText,
            size: 11.5,
            font: telemFont,
            tint: telemColor,
            textColor: telemColor
        ))
        telemetryLabel.lineBreakMode = .byTruncatingTail
        telemetryLabel.usesSingleLineMode = true
        telemetryLabel.maximumNumberOfLines = 1
        telemetryLabel.cell?.truncatesLastVisibleLine = true
        telemetryLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        telemetryLabel.translatesAutoresizingMaskIntoConstraints = false

        healthPillLabel = NSTextField(labelWithString: "")
        healthPillLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold)
        healthPillLabel.textColor = NSColor.white.withAlphaComponent(0.86)
        healthPillLabel.lineBreakMode = .byTruncatingTail
        healthPillLabel.usesSingleLineMode = true
        healthPillLabel.setContentHuggingPriority(.required, for: .horizontal)
        healthPillLabel.setContentCompressionResistancePriority(.required, for: .horizontal)
        healthPillLabel.translatesAutoresizingMaskIntoConstraints = false

        healthPillWrapper = NSView()
        healthPillWrapper.wantsLayer = true
        healthPillWrapper.layer?.backgroundColor = NSColor.white.withAlphaComponent(0.10).cgColor
        healthPillWrapper.layer?.cornerRadius = 7
        healthPillWrapper.setContentHuggingPriority(.required, for: .horizontal)
        healthPillWrapper.setContentCompressionResistancePriority(.required, for: .horizontal)
        healthPillWrapper.isHidden = true
        healthPillWrapper.translatesAutoresizingMaskIntoConstraints = false
        healthPillWrapper.addSubview(healthPillLabel)
        NSLayoutConstraint.activate([
            healthPillLabel.topAnchor.constraint(equalTo: healthPillWrapper.topAnchor, constant: 2),
            healthPillLabel.bottomAnchor.constraint(equalTo: healthPillWrapper.bottomAnchor, constant: -2),
            healthPillLabel.leadingAnchor.constraint(equalTo: healthPillWrapper.leadingAnchor, constant: 6),
            healthPillLabel.trailingAnchor.constraint(equalTo: healthPillWrapper.trailingAnchor, constant: -6),
        ])

        lockBtn = makeHUDSvgButton("lock", tooltip: "Đánh thức & Mở khóa (⌘U)", action: #selector(onWakeUnlockClicked))
        secureUiBtn = makeHUDSvgButton("shield", tooltip: "Màn hình bảo mật (FLAG_SECURE Accessibility)", action: #selector(onToggleSecureUiClicked))
        backBtn = makeHUDIconButton("chevron-left", tooltip: "Back (Chuột phải / ⌘B)", action: #selector(onBackClicked))
        homeBtn = makeHUDIconButton("circle-dot", tooltip: "Home (⌘H)", action: #selector(onHomeClicked))
        recentBtn = makeHUDIconButton("layers", tooltip: "Đa nhiệm (⌘S)", action: #selector(onRecentsClicked))
        audioBtn = makeHUDIconButton("volume-2", tooltip: watchOnlyMulticast ? "Bật/tắt tiếng Multicast" : "Âm thanh 3 chế độ & Mic Uplink", action: #selector(onAudioPopoverClicked))
        rotateBtn = makeHUDIconButton("rotate-cw", tooltip: "Chế độ xoay & Xoay độc lập (⌘R xoay nhanh)", action: #selector(onRotatePopoverClicked))
        settingsBtn = makeHUDIconButton("settings", tooltip: "Cài đặt, Bitrate, Tệp & Sức khỏe thiết bị", action: #selector(onSettingsPopoverClicked))
        floatBtn = makeHUDIconButton(
            "pin",
            tooltip: "Ghim nổi cửa sổ",
            action: #selector(onToggleFloatClicked)
        )
        fullScreenBtn = makeHUDIconButton(
            "maximize-2",
            tooltip: "Toàn màn hình (⌘F)",
            action: #selector(onToggleFullScreenClicked)
        )

        if watchOnlyMulticast {
            for b in [lockBtn, secureUiBtn, backBtn, homeBtn, recentBtn] {
                b?.isHidden = true
            }
        }

        let btnStack = NSStackView(views: [
            lockBtn, secureUiBtn, backBtn, homeBtn, recentBtn, audioBtn, rotateBtn, settingsBtn, floatBtn, fullScreenBtn
        ])
        btnStack.orientation = .horizontal
        btnStack.alignment = .centerY
        btnStack.spacing = 2
        btnStack.translatesAutoresizingMaskIntoConstraints = false

        let statusGroup = NSStackView(views: [telemetryLabel, healthPillWrapper])
        statusGroup.orientation = .horizontal
        statusGroup.alignment = .centerY
        statusGroup.spacing = 5
        statusGroup.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        statusGroup.translatesAutoresizingMaskIntoConstraints = false

        toolbar.addSubview(statusGroup)
        toolbar.addSubview(btnStack)

        canvas = VideoCanvasView(frame: .zero)
        canvas.rotQuarter = watchOnlyMulticast ? (prefs.remoteLocalRot & 3) : prefs.effectiveLocalRot
        canvas.videoAspect = currentVideoAspect
        canvas.translatesAutoresizingMaskIntoConstraints = false

        toastView = ToastView(frame: .zero)
        toastView.translatesAutoresizingMaskIntoConstraints = false

        unlockPillBtn = NSButton(title: " Đánh thức & Mở khóa  ", target: self, action: #selector(onWakeUnlockClicked))
        unlockPillBtn.isBordered = false
        unlockPillBtn.wantsLayer = true
        unlockPillBtn.layer?.backgroundColor = NSColor(srgbRed: 0.06, green: 0.46, blue: 0.43, alpha: 0.94).cgColor
        unlockPillBtn.layer?.cornerRadius = 15
        unlockPillBtn.layer?.borderWidth = 1
        unlockPillBtn.layer?.borderColor = NSColor(srgbRed: 0.18, green: 0.83, blue: 0.75, alpha: 0.75).cgColor
        unlockPillBtn.contentTintColor = .white
        unlockPillBtn.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        unlockPillBtn.image = SvgIcons.image("lock", size: 13, tint: .white)
        unlockPillBtn.imagePosition = .imageLeading
        unlockPillBtn.isHidden = true
        unlockPillBtn.translatesAutoresizingMaskIntoConstraints = false

        secureUiOverlay = SecureUiOverlayView(frame: .zero)
        secureUiOverlay.isHidden = true
        secureUiOverlay.translatesAutoresizingMaskIntoConstraints = false
        secureUiOverlay.onNodeClick = { [weak self] node, snap in
            guard let self else { return }
            let cx = Double(node.b.count > 2 ? (node.b[0] + node.b[2]) : 0) * 0.5 / Double(max(1, snap.w))
            let cy = Double(node.b.count > 3 ? (node.b[1] + node.b[3]) : 0) * 0.5 / Double(max(1, snap.h))
            self.dispatchSecureUiAction(action: "click", nodeId: node.id, nx: cx, ny: cy, submit: false, globalAction: 0, secret: "")
        }
        secureUiOverlay.onSubmitSecretAgent = { [weak self] nodeId, secret, submit in
            self?.dispatchSecureUiAction(action: "set_text", nodeId: nodeId, nx: -1.0, ny: -1.0, submit: submit, globalAction: 0, secret: secret)
        }
        secureUiOverlay.onSubmitSecretKeys = { [weak self] secret in
            self?.ctrlClient?.sendTypeSecret(secret)
        }
        secureUiOverlay.onGlobalAction = { [weak self] gAct in
            self?.dispatchSecureUiAction(action: "global", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: gAct, secret: "")
        }
        secureUiOverlay.onRefreshRequested = { [weak self] in
            self?.dispatchSecureUiAction(action: "refresh", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: 0, secret: "")
        }
        secureUiOverlay.onWakeUnlockRequested = { [weak self] in
            self?.triggerWakeUnlock()
        }
        secureUiOverlay.onCloseRequested = { [weak self] in
            guard let self else { return }
            self.secureUiPinned = false
            self.secureUiDismissed = true
            self.secureUiOverlay.isHidden = true
            self.window?.makeFirstResponder(self.canvas)
            self.refreshLockStateUi()
            self.refreshToolbarIcons()
        }

        chassis.addSubview(toolbar)
        chassis.addSubview(canvas)
        chassis.addSubview(secureUiOverlay)
        chassis.addSubview(unlockPillBtn)
        chassis.addSubview(toastView)

        toolbarHeightConstraint = toolbar.heightAnchor.constraint(equalToConstant: topBarHeight)
        canvasBottomConstraint = canvas.bottomAnchor.constraint(equalTo: chassis.bottomAnchor, constant: -bezelPad)
        canvasLeadingConstraint = canvas.leadingAnchor.constraint(equalTo: chassis.leadingAnchor, constant: bezelPad)
        canvasTrailingConstraint = canvas.trailingAnchor.constraint(equalTo: chassis.trailingAnchor, constant: -bezelPad)

        NSLayoutConstraint.activate([
            toolbar.topAnchor.constraint(equalTo: chassis.topAnchor),
            toolbar.leadingAnchor.constraint(equalTo: chassis.leadingAnchor),
            toolbar.trailingAnchor.constraint(equalTo: chassis.trailingAnchor),
            toolbarHeightConstraint,

            statusGroup.leadingAnchor.constraint(equalTo: toolbar.leadingAnchor, constant: 80),
            statusGroup.centerYAnchor.constraint(equalTo: toolbar.centerYAnchor),
            statusGroup.trailingAnchor.constraint(lessThanOrEqualTo: btnStack.leadingAnchor, constant: -6),

            btnStack.trailingAnchor.constraint(equalTo: toolbar.trailingAnchor, constant: -6),
            btnStack.centerYAnchor.constraint(equalTo: toolbar.centerYAnchor),

            canvas.topAnchor.constraint(equalTo: toolbar.bottomAnchor),
            canvasBottomConstraint,
            canvasLeadingConstraint,
            canvasTrailingConstraint,

            toastView.centerXAnchor.constraint(equalTo: chassis.centerXAnchor),
            toastView.bottomAnchor.constraint(equalTo: chassis.bottomAnchor, constant: -24),
            toastView.widthAnchor.constraint(lessThanOrEqualTo: chassis.widthAnchor, constant: -32),

            unlockPillBtn.topAnchor.constraint(equalTo: toolbar.bottomAnchor, constant: 12),
            unlockPillBtn.centerXAnchor.constraint(equalTo: chassis.centerXAnchor),
            unlockPillBtn.heightAnchor.constraint(equalToConstant: 30),

            secureUiOverlay.topAnchor.constraint(equalTo: toolbar.bottomAnchor, constant: 10),
            secureUiOverlay.bottomAnchor.constraint(equalTo: chassis.bottomAnchor, constant: -10),
            secureUiOverlay.leadingAnchor.constraint(equalTo: chassis.leadingAnchor, constant: 10),
            secureUiOverlay.trailingAnchor.constraint(equalTo: chassis.trailingAnchor, constant: -10),
        ])

        refreshToolbarIcons()
        wireCanvasEvents()
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(canvas)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func anyPopoverShown() -> Bool {
        (audioPopover?.isShown == true)
            || (orientPopover?.isShown == true)
            || (settingsPopover?.isShown == true)
    }

    private func setToolbarFadedOut(_ faded: Bool, animated: Bool = true) {
        if faded && (isFullScreen || anyPopoverShown()) {
            return
        }
        isToolbarFadedOut = faded
        let targetAlpha: CGFloat = faded ? 0.0 : 1.0
        let trafficButtons: [NSView] = [
            window?.standardWindowButton(.closeButton),
            window?.standardWindowButton(.miniaturizeButton),
            window?.standardWindowButton(.zoomButton),
        ].compactMap { $0 }

        if animated {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = faded ? 0.24 : 0.14
                ctx.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                toolbarView?.animator().alphaValue = targetAlpha
                for btn in trafficButtons {
                    btn.animator().alphaValue = targetAlpha
                }
            }
        } else {
            toolbarView?.alphaValue = targetAlpha
            for btn in trafficButtons {
                btn.alphaValue = targetAlpha
            }
        }
    }

    private func scheduleToolbarAutoHide() {
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        guard !isFullScreen, !anyPopoverShown(), isPointerInVideoViewport else { return }
        toolbarAutoHideTimer = Timer.scheduledTimer(withTimeInterval: 2.2, repeats: false) { [weak self] _ in
            guard let self, self.isPointerInVideoViewport, !self.anyPopoverShown(), !self.isFullScreen else { return }
            self.setToolbarFadedOut(true, animated: true)
        }
    }

    private func handleChassisMouseMoved(_ pt: NSPoint) {
        guard !isFullScreen, let chassis = chassisView else { return }
        let distFromTop = chassis.bounds.height - pt.y
        if distFromTop <= 48.0 {
            isPointerInVideoViewport = false
            toolbarAutoHideTimer?.invalidate()
            toolbarAutoHideTimer = nil
            if isToolbarFadedOut {
                setToolbarFadedOut(false, animated: true)
            }
        } else {
            isPointerInVideoViewport = true
            if !anyPopoverShown() && !isToolbarFadedOut && toolbarAutoHideTimer == nil {
                scheduleToolbarAutoHide()
            }
        }
    }

    private func handleChassisMouseExited() {
        isPointerInVideoViewport = false
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        if isToolbarFadedOut {
            setToolbarFadedOut(false, animated: true)
        }
    }

    func popoverDidClose(_ notification: Notification) {
        if isPointerInVideoViewport && !anyPopoverShown() {
            scheduleToolbarAutoHide()
        }
    }

    private func makeHUDIconButton(_ iconName: String, tooltip: String, action: Selector) -> NSButton {
        let btn = NSButton()
        btn.bezelStyle = .recessed
        btn.isBordered = false
        btn.image = SvgIcons.image(iconName, size: 12.5, tint: nil)
        btn.contentTintColor = NSColor.white.withAlphaComponent(0.85)
        btn.toolTip = tooltip
        btn.target = self
        btn.action = action
        btn.widthAnchor.constraint(equalToConstant: 18).isActive = true
        btn.heightAnchor.constraint(equalToConstant: 22).isActive = true
        return btn
    }

    private func makeHUDSvgButton(_ iconName: String, tooltip: String, action: Selector) -> NSButton {
        let btn = NSButton()
        btn.bezelStyle = .recessed
        btn.isBordered = false
        btn.image = SvgIcons.image(iconName, size: 12.5, tint: NSColor.white.withAlphaComponent(0.85))
        btn.toolTip = tooltip
        btn.target = self
        btn.action = action
        btn.widthAnchor.constraint(equalToConstant: 18).isActive = true
        btn.heightAnchor.constraint(equalToConstant: 22).isActive = true
        return btn
    }

    private func refreshToolbarIcons() {
        floatBtn?.image = SvgIcons.image("pin", size: 12.5, tint: nil)
        floatBtn?.contentTintColor = isFloating ? .systemCyan : NSColor.white.withAlphaComponent(0.85)

        if watchOnlyMulticast {
            if localAudioMuted {
                audioBtn?.image = SvgIcons.image("volume-x", size: 12.5, tint: nil)
                audioBtn?.contentTintColor = NSColor.white.withAlphaComponent(0.70)
            } else {
                audioBtn?.image = SvgIcons.image("volume-2", size: 12.5, tint: nil)
                audioBtn?.contentTintColor = .systemGreen
            }
            if (prefs.remoteLocalRot & 3) != 0 {
                rotateBtn?.contentTintColor = .systemCyan
            } else {
                rotateBtn?.contentTintColor = NSColor.white.withAlphaComponent(0.85)
            }
            settingsBtn?.contentTintColor = .systemCyan
            return
        }

        let effMedia = prefs.enableAudio ? prefs.mediaAudioMode : 0
        let effCall = prefs.enableAudio ? prefs.callAudioMode : 0
        if remoteAudioStatus.feedbackTripped {
            audioBtn?.image = SvgIcons.image("alert-triangle", size: 12.5, tint: nil)
            audioBtn?.contentTintColor = .systemOrange
        } else if effMedia == 0 && (!remoteAudioStatus.inCallDetected || effCall == 0) {
            audioBtn?.image = SvgIcons.image("volume-x", size: 12.5, tint: nil)
            audioBtn?.contentTintColor = NSColor.white.withAlphaComponent(0.70)
        } else {
            audioBtn?.image = SvgIcons.image("volume-2", size: 12.5, tint: nil)
            audioBtn?.contentTintColor = (effMedia == AudioRoutingMode.syncBoth.rawValue) ? .systemCyan : .systemGreen
        }

        if prefs.resolvedOrientationMode == .independentRemote && prefs.effectiveLocalRot != 0 {
            rotateBtn?.contentTintColor = .systemCyan
        } else if prefs.orientationMode >= 2 {
            rotateBtn?.contentTintColor = .systemGreen
        } else {
            rotateBtn?.contentTintColor = NSColor.white.withAlphaComponent(0.85)
        }

        if isMulticastActiveLocal || latestTransportStats.multicastActive {
            settingsBtn?.contentTintColor = .systemCyan
        } else if transportMode == .udpWifi && prefs.adaptiveBitrate {
            settingsBtn?.contentTintColor = .systemGreen
        } else {
            settingsBtn?.contentTintColor = NSColor.white.withAlphaComponent(0.85)
        }

        let lockNeedsAttn = latestDeviceHealth.map { $0.keyguardLocked || !$0.interactive } ?? false
        let lockTint: NSColor = lockNeedsAttn ? .systemTeal : NSColor.white.withAlphaComponent(0.85)
        lockBtn?.image = SvgIcons.image("lock", size: 13.5, tint: lockTint)

        let secActive = secureUiPinned || (latestDeviceHealth?.secureScreen == true) || (latestSecureUi?.secure == true)
        let secTint: NSColor = secActive ? .systemCyan : NSColor.white.withAlphaComponent(0.85)
        secureUiBtn?.image = SvgIcons.image("shield", size: 13.5, tint: secTint)
    }

    private func wireCanvasEvents() {
        canvas.onKeyEquivalent = { [weak self] event in
            self?.handleKeyEquivalent(event) ?? false
        }
        guard !watchOnlyMulticast else { return }

        canvas.onPointerEvent = { [weak self] cmd, nx, ny in
            let dup = (cmd == cmdDown || cmd == cmdUp) ? 2 : 1
            self?.ctrlClient?.sendTouch(cmd: cmd, normX: nx, normY: ny, duplicate: dup)
        }
        canvas.onPinchEvent = { [weak self] cmd, nx0, ny0, nx1, ny1 in
            let dup = (cmd == cmdPinchDown || cmd == cmdPinchUp) ? 2 : 1
            self?.ctrlClient?.sendPinch(cmd: cmd, nx0: nx0, ny0: ny0, nx1: nx1, ny1: ny1, duplicate: dup)
        }
        canvas.onScrollEvent = { [weak self] nx, ny, vMilli, hMilli in
            self?.ctrlClient?.sendScroll(normX: nx, normY: ny, vDeltaMilli: vMilli, hDeltaMilli: hMilli)
        }
        canvas.onRightClick = { [weak self] in
            self?.ctrlClient?.sendKey(keyCode: 4) // KEYCODE_BACK
        }
        canvas.onMiddleClick = { [weak self] in
            self?.ctrlClient?.sendKey(keyCode: 3) // KEYCODE_HOME
        }
        canvas.onKeyEvent = { [weak self] event in
            self?.handleKeyEvent(event)
        }
        canvas.onCommitText = { [weak self] text in
            self?.ctrlClient?.sendCommitText(text)
        }
        canvas.onFilesDropped = { [weak self] urls in
            self?.handleDroppedFiles(urls)
        }
        canvas.onImageDropped = { [weak self] pngData, w, h in
            self?.handleDroppedImage(pngData: pngData, width: w, height: h)
        }
    }

    private func handleKeyEquivalent(_ event: NSEvent) -> Bool {
        let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        guard mods.contains(.command) else { return false }

        let ch = (event.charactersIgnoringModifiers ?? "").lowercased()
        switch ch {
        case "f":
            toggleFullScreenAction()
            return true
        case "r":
            onQuickRotateShortcut()
            return true
        case "u":
            if !watchOnlyMulticast {
                triggerWakeUnlock()
                return true
            }
            return false
        case "g", "0":
            resetWindowToDefaultSize()
            return true
        case "w":
            closeMirror()
            return true
        case "q", "m":
            return false // Allow macOS Quit / Minimize
        default:
            break
        }

        if watchOnlyMulticast {
            return false
        }

        switch ch {
        case "h":
            ctrlClient?.sendKey(keyCode: 3) // HOME
            return true
        case "b":
            ctrlClient?.sendKey(keyCode: 4) // BACK
            return true
        case "s":
            ctrlClient?.sendKey(keyCode: 187) // APP_SWITCH
            return true
        case "n":
            ctrlClient?.sendKey(keyCode: 83) // NOTIFICATION
            return true
        case "v":
            onPasteClicked()
            return true
        case "c":
            ctrlClient?.sendCopySync()
            return true
        case "x":
            ctrlClient?.sendKey(keyCode: 277) // CUT
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
                self?.ctrlClient?.sendGetClipboard()
            }
            return true
        case "a":
            ctrlClient?.sendKey(keyCode: 29, actionMode: 2, metaState: 0x3000) // Ctrl+A
            return true
        case "o":
            let turnOn = mods.contains(.shift)
            isScreenOn = turnOn
            ctrlClient?.sendScreenPower(on: isScreenOn)
            refreshSettingsPopover()
            showToast(turnOn ? "Đã bật màn hình \(device.model)" : "Đã tắt màn hình \(device.model)", duration: 1.5)
            return true
        case "p":
            ctrlClient?.sendKey(keyCode: 26) // POWER
            return true
        default:
            switch event.keyCode {
            case 51: // Cmd+Backspace -> BACK
                ctrlClient?.sendKey(keyCode: 4)
                return true
            case 126: // Cmd+Up -> Volume Up
                ctrlClient?.sendKey(keyCode: 24)
                return true
            case 125: // Cmd+Down -> Volume Down
                ctrlClient?.sendKey(keyCode: 25)
                return true
            default:
                return false
            }
        }
    }

    private func handleKeyEvent(_ event: NSEvent) {
        if handleKeyEquivalent(event) {
            return
        }

        let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var meta: Int32 = 0
        if mods.contains(.shift) { meta |= 1 }
        if mods.contains(.option) { meta |= 2 }
        if mods.contains(.control) { meta |= 0x1000 }

        if mods.contains(.control), let rawCh = event.charactersIgnoringModifiers?.lowercased(), rawCh.count == 1,
           let ascii = rawCh.first?.asciiValue, ascii >= 97 && ascii <= 122 {
            ctrlClient?.sendKey(keyCode: Int32(ascii - 97 + 29), actionMode: 2, metaState: meta, duplicate: 1)
            return
        }

        switch event.keyCode {
        case 103: toggleFullScreenAction(); return                                // F11
        case 36, 76: ctrlClient?.sendKey(keyCode: 66, metaState: meta); return    // Enter
        case 51: ctrlClient?.sendKey(keyCode: 67, metaState: meta); return        // Backspace
        case 117: ctrlClient?.sendKey(keyCode: 112, metaState: meta); return      // Forward Delete
        case 53: ctrlClient?.sendKey(keyCode: 4, metaState: meta); return         // Esc -> Back
        case 48: ctrlClient?.sendKey(keyCode: 61, metaState: meta); return        // Tab
        case 123: ctrlClient?.sendKey(keyCode: 21, metaState: meta); return       // Left
        case 124: ctrlClient?.sendKey(keyCode: 22, metaState: meta); return       // Right
        case 126: ctrlClient?.sendKey(keyCode: 19, metaState: meta); return       // Up
        case 125: ctrlClient?.sendKey(keyCode: 20, metaState: meta); return       // Down
        case 49: ctrlClient?.sendKey(keyCode: 62, metaState: meta); return        // Space
        case 116: ctrlClient?.sendKey(keyCode: 92, metaState: meta); return       // Page Up
        case 121: ctrlClient?.sendKey(keyCode: 93, metaState: meta); return       // Page Down
        case 115: ctrlClient?.sendKey(keyCode: 122, metaState: meta); return      // Home
        case 119: ctrlClient?.sendKey(keyCode: 123, metaState: meta); return      // End
        default: break
        }

        if let chars = event.characters, !chars.isEmpty {
            if let mapped = mapBasicASCIIToAndroidKey(chars) {
                let effectiveMeta = meta | (mapped.shift ? 1 : 0)
                ctrlClient?.sendKey(keyCode: mapped.code, actionMode: 2, metaState: effectiveMeta, duplicate: 1)
            } else if chars.unicodeScalars.allSatisfy({ $0.value >= 32 }) {
                ctrlClient?.sendCommitText(chars)
            }
        }
    }

    private func mapBasicASCIIToAndroidKey(_ s: String) -> (code: Int32, shift: Bool)? {
        guard s.count == 1, let ch = s.first, let ascii = ch.asciiValue else { return nil }
        if ascii >= 97 && ascii <= 122 { // a-z
            return (Int32(ascii - 97 + 29), false)
        }
        if ascii >= 65 && ascii <= 90 { // A-Z
            return (Int32(ascii - 65 + 29), true)
        }
        if ascii >= 48 && ascii <= 57 { // 0-9
            return (Int32(ascii - 48 + 7), false)
        }
        switch ch {
        case ".": return (56, false)
        case ">": return (56, true)
        case ",": return (55, false)
        case "<": return (55, true)
        case "-": return (69, false)
        case "_": return (69, true)
        case "=": return (70, false)
        case "+": return (70, true)
        case "/": return (76, false)
        case "?": return (76, true)
        case "@": return (77, false)
        case ";": return (74, false)
        case ":": return (74, true)
        case "'": return (75, false)
        case "\"": return (75, true)
        case "[": return (71, false)
        case "{": return (71, true)
        case "]": return (72, false)
        case "}": return (72, true)
        case "\\": return (73, false)
        case "|": return (73, true)
        case "`": return (68, false)
        case "~": return (68, true)
        case "!": return (8, true)
        case "#": return (18, false)
        case "$": return (11, true)
        case "%": return (12, true)
        case "^": return (13, true)
        case "&": return (14, true)
        case "*": return (17, false)
        case "(": return (16, true)
        case ")": return (7, true)
        default: return nil
        }
    }

    // MARK: - Audio & Rotation Popover Actions

    @objc private func onAudioPopoverClicked() {
        if watchOnlyMulticast {
            localAudioMuted.toggle()
            audioReceiver?.setLocalMuted(localAudioMuted)
            refreshToolbarIcons()
            showToast(localAudioMuted ? "Đã tắt tiếng Multicast" : "Đã bật âm thanh Multicast", duration: 1.3)
            return
        }
        orientPopover?.performClose(nil)
        settingsPopover?.performClose(nil)
        if let pop = audioPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        setToolbarFadedOut(false, animated: true)

        let vc = AudioControlPopoverController(prefs: prefs, remoteStatus: remoteAudioStatus)
        vc.onConfigChanged = { [weak self] media, call, delay, mic, btHfp, keepSourceSys in
            self?.applyAudioConfig(
                mediaMode: media,
                callMode: call,
                syncDelayMs: delay,
                micUplink: mic,
                preferBtHfp: btHfp,
                keepSystemAudioOnSource: keepSourceSys
            )
        }
        vc.onDelayChanged = { [weak self] delay in
            self?.applyAudioSyncDelay(delay)
        }
        vc.onResetFeedbackGuard = { [weak self] in
            guard let self else { return }
            self.applyAudioConfig(
                mediaMode: self.prefs.mediaAudioMode,
                callMode: self.prefs.callAudioMode,
                syncDelayMs: self.prefs.audioSyncDelayMs,
                micUplink: self.prefs.micUplinkEnabled,
                preferBtHfp: self.prefs.preferBtHfp,
                keepSystemAudioOnSource: self.prefs.keepSystemAudioOnSource
            )
            self.showToast("Đã đặt lại Feedback Safety Guard", duration: 1.6)
        }

        let pop = NSPopover()
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.delegate = self
        pop.show(relativeTo: audioBtn.bounds, of: audioBtn, preferredEdge: .minY)
        self.audioPopoverVC = vc
        self.audioPopover = pop
    }

    @objc private func onRotatePopoverClicked() {
        audioPopover?.performClose(nil)
        settingsPopover?.performClose(nil)
        if let pop = orientPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        setToolbarFadedOut(false, animated: true)

        let vc = OrientationControlPopoverController(prefs: prefs, sourceRotation: remoteAudioStatus.sourceRotation, watchOnly: watchOnlyMulticast)
        vc.onModeSelected = { [weak self] mode, forceIgnore in
            self?.applyOrientationChange(mode: mode, forceIgnoreApp: forceIgnore, localRot: nil)
        }
        vc.onLocalRotateDelta = { [weak self] delta in
            guard let self else { return }
            let nextRot = (self.prefs.effectiveLocalRot + delta + 4) & 3
            self.applyOrientationChange(mode: OrientationMode.independentRemote.rawValue, forceIgnoreApp: self.prefs.forceIgnoreAppOrient, localRot: nextRot)
        }
        vc.onLocalRotateReset = { [weak self] in
            guard let self else { return }
            self.applyOrientationChange(mode: OrientationMode.independentRemote.rawValue, forceIgnoreApp: self.prefs.forceIgnoreAppOrient, localRot: 0)
        }

        let pop = NSPopover()
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.delegate = self
        pop.show(relativeTo: rotateBtn.bounds, of: rotateBtn, preferredEdge: .minY)
        self.orientPopoverVC = vc
        self.orientPopover = pop
    }

    @objc private func onSettingsPopoverClicked() {
        audioPopover?.performClose(nil)
        orientPopover?.performClose(nil)
        if let pop = settingsPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        setToolbarFadedOut(false, animated: true)

        statsLock.lock()
        let jit = latestJitterMs
        let rtt = latestRttMs
        statsLock.unlock()

        let vc = MirrorSettingsPopoverController(
            prefs: prefs,
            stats: latestTransportStats,
            lastTelemetry: lastTelemetry,
            health: latestDeviceHealth,
            remoteStatus: remoteAudioStatus,
            jitterMs: jit,
            rttMs: rtt,
            nackRecovered: currentNackRecovered,
            fecRecovered: currentFECRecovered,
            multicastActive: isMulticastActiveLocal,
            isScreenOn: isScreenOn,
            virtualDisplayActive: isVirtualDisplayActive,
            virtualDisplayPkg: virtualDisplayPkg,
            virtualCameraMode: virtualCameraMode,
            gamepadCount: connectedGamepadCount,
            watchOnly: watchOnlyMulticast,
            isUdpMode: transportMode == .udpWifi
        )
        vc.onToggleScreenPower = { [weak self] in
            self?.onToggleScreenClicked()
        }
        vc.onPasteClipboard = { [weak self] in
            self?.onPasteClicked()
        }
        vc.onOpenFiles = { [weak self] in
            self?.settingsPopover?.performClose(nil)
            self?.onFilesClicked()
        }
        vc.onScreenshot = { [weak self] in
            self?.settingsPopover?.performClose(nil)
            self?.onScreenshotClicked()
        }
        vc.onCodecModeSelected = { [weak self] codec in
            self?.applyVideoCodec(codec)
        }
        vc.onRsFecToggled = { [weak self] enabled in
            self?.applyRsFec(enabled)
        }
        vc.onVrrIdleToggled = { [weak self] enabled in
            self?.applyVrrIdle(enabled)
        }
        vc.onThermalCapSelected = { [weak self] tenthsC in
            self?.applyThermalCap(tenthsC)
        }
        vc.onVirtualDisplayChanged = { [weak self] active, pkg in
            self?.applyVirtualDisplay(active: active, pkg: pkg)
        }
        vc.onVirtualCameraSelected = { [weak self] mode in
            self?.applyVirtualCamera(mode)
        }
        vc.onMediaModeChanged = { [weak self] media in
            guard let self else { return }
            self.applyAudioConfig(
                mediaMode: media,
                callMode: self.prefs.callAudioMode,
                syncDelayMs: self.prefs.audioSyncDelayMs,
                micUplink: self.prefs.micUplinkEnabled,
                preferBtHfp: self.prefs.preferBtHfp,
                keepSystemAudioOnSource: self.prefs.keepSystemAudioOnSource
            )
        }
        vc.onKeepSourceSysChanged = { [weak self] keep in
            guard let self else { return }
            self.applyAudioConfig(
                mediaMode: self.prefs.mediaAudioMode,
                callMode: self.prefs.callAudioMode,
                syncDelayMs: self.prefs.audioSyncDelayMs,
                micUplink: self.prefs.micUplinkEnabled,
                preferBtHfp: self.prefs.preferBtHfp,
                keepSystemAudioOnSource: keep
            )
        }
        vc.onOpenAudioMixer = { [weak self] in
            self?.settingsPopover?.performClose(nil)
            DispatchQueue.main.async {
                self?.onAudioPopoverClicked()
            }
        }
        vc.onOrientationModeSelected = { [weak self] mode in
            guard let self else { return }
            self.applyOrientationChange(mode: mode, forceIgnoreApp: self.prefs.forceIgnoreAppOrient, localRot: nil)
        }
        vc.onAbrToggled = { [weak self] enabled in
            self?.applyAbrEnabled(enabled)
        }
        vc.onMulticastApply = { [weak self] enable, group, vidPort, audPort in
            self?.applyMulticastConfig(enable: enable, group: group, videoPort: vidPort, audioPort: audPort)
        }

        let pop = NSPopover()
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.delegate = self
        pop.show(relativeTo: settingsBtn.bounds, of: settingsBtn, preferredEdge: .minY)
        self.settingsPopoverVC = vc
        self.settingsPopover = pop
    }

    private func setupGamepadBridge() {
        guard !watchOnlyMulticast else { return }
        gamepadBridge.isForwardingActive = { [weak self] in
            guard let self, !self.watchOnlyMulticast, !self.didNotifyClose else { return false }
            return self.ctrlClient != nil && (self.window?.isKeyWindow ?? true)
        }
        gamepadBridge.onButton = { [weak self] down, keyCode in
            self?.ctrlClient?.sendGamepadButton(down: down, androidKeyCode: keyCode)
        }
        gamepadBridge.onAxes = { [weak self] lx, ly, rx, ry in
            self?.ctrlClient?.sendGamepadAxes(lx: lx, ly: ly, rx: rx, ry: ry)
        }
        gamepadBridge.onTriggers = { [weak self] lt, rt, hatX, hatY in
            self?.ctrlClient?.sendGamepadTriggers(lt: lt, rt: rt, hatX: hatX, hatY: hatY)
        }
        gamepadBridge.onConnectedCountChanged = { [weak self] count in
            DispatchQueue.main.async {
                guard let self else { return }
                let prev = self.connectedGamepadCount
                self.connectedGamepadCount = count
                if count != prev {
                    self.refreshTelemetryLabel()
                    self.refreshSettingsPopover()
                    if count > prev {
                        self.showToast("Đã kết nối Tay cầm (\(count)) -> Gamepad Passthrough", duration: 2.0)
                    }
                }
            }
        }
        gamepadBridge.start()
    }

    private func sendCurrentCodecPolicy() {
        guard !watchOnlyMulticast else { return }
        ctrlClient?.sendSetVideoCodec(
            codec: prefs.resolvedVideoCodec,
            intraRefresh: true,
            lowLatency: true,
            idleZeroVrr: prefs.vrrIdleEnabled,
            thermalAbr: prefs.thermalCapTenthsC > 0,
            rsFec: prefs.rsFecEnabled
        )
    }

    private func applyVideoCodec(_ codec: VideoCodec) {
        guard !watchOnlyMulticast else { return }
        prefs.videoCodecMode = codec.rawValue
        persistPrefs()
        sendCurrentCodecPolicy()
        ctrlClient?.sendRequestIDR()
        refreshSettingsPopover()
        refreshTelemetryLabel()
        showToast("Video Codec: \(codec.shortLabel)", duration: 1.5)
    }

    private func applyRsFec(_ enabled: Bool) {
        guard !watchOnlyMulticast, transportMode == .udpWifi else { return }
        prefs.rsFecEnabled = enabled
        persistPrefs()
        sendCurrentCodecPolicy()
        refreshSettingsPopover()
        refreshTelemetryLabel()
        showToast(enabled ? "Đã bật Cauchy RS-FEC (Chống mất burst)" : "Đã chuyển về XOR FEC", duration: 1.6)
    }

    private func applyVrrIdle(_ enabled: Bool) {
        guard !watchOnlyMulticast else { return }
        prefs.vrrIdleEnabled = enabled
        persistPrefs()
        sendCurrentCodecPolicy()
        ctrlClient?.sendSetThermalPolicy(maxTempTenthsC: prefs.thermalCapTenthsC, vrrIdleEnabled: enabled)
        refreshSettingsPopover()
        refreshTelemetryLabel()
        showToast(enabled ? "Đã bật Idle-Zero VRR" : "Đã tắt Idle-Zero VRR", duration: 1.5)
    }

    private func applyThermalCap(_ tenthsC: Int) {
        guard !watchOnlyMulticast else { return }
        prefs.thermalCapTenthsC = max(0, min(1000, tenthsC))
        persistPrefs()
        sendCurrentCodecPolicy()
        ctrlClient?.sendSetThermalPolicy(maxTempTenthsC: prefs.thermalCapTenthsC, vrrIdleEnabled: prefs.vrrIdleEnabled)
        refreshSettingsPopover()
        let label = tenthsC == 0 ? "Tắt" : String(format: "%.0f°C", Double(tenthsC) / 10.0)
        showToast("Thermal Cap: \(label)", duration: 1.5)
    }

    private func applyVirtualDisplay(active: Bool, pkg: String) {
        guard !watchOnlyMulticast else { return }
        let trimmedPkg = pkg.trimmingCharacters(in: .whitespacesAndNewlines)
        isVirtualDisplayActive = active
        if !trimmedPkg.isEmpty {
            virtualDisplayPkg = trimmedPkg
            prefs.virtualDisplayPkg = trimmedPkg
            persistPrefs()
        }
        ctrlClient?.sendSetVirtualDisplay(
            active: active,
            width: 1080,
            height: 2160,
            dpi: 420,
            packageName: trimmedPkg
        )
        ctrlClient?.sendRequestIDR()
        refreshSettingsPopover()
        refreshTelemetryLabel()
        if active {
            let suffix = trimmedPkg.isEmpty ? "" : " (\(trimmedPkg))"
            showToast("Virtual Secondary Display Bật\(suffix)", duration: 2.0)
        } else {
            showToast("Đã quay về Màn hình chính (Display 0)", duration: 1.6)
        }
    }

    private func applyVirtualCamera(_ mode: VirtualCameraMode) {
        guard !watchOnlyMulticast else { return }
        virtualCameraMode = mode
        let w = (mode == .screen) ? 0 : 1280
        let h = (mode == .screen) ? 0 : 720
        ctrlClient?.sendSetCameraStream(mode: mode, width: w, height: h, fps: 30)
        ctrlClient?.sendRequestIDR()
        refreshSettingsPopover()
        refreshTelemetryLabel()
        showToast("Nguồn Video: \(mode.shortLabel)", duration: 1.6)
    }

    func pushRelayTarget(_ rawRelay: String) {
        guard !watchOnlyMulticast, transportMode == .udpWifi else { return }
        guard let ep = RelayEndpoint.parse(rawRelay) else { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            if let ipBE = ep.resolvedIPv4BE() {
                self?.ctrlClient?.sendSetRelayTarget(ipv4BE: ipBE, port: ep.port)
            }
        }
    }

    private func applyAbrEnabled(_ enabled: Bool) {
        guard !watchOnlyMulticast, transportMode == .udpWifi else { return }
        prefs.adaptiveBitrate = enabled
        statsLock.lock()
        adaptiveAbrFlag = enabled
        let jit = latestJitterMs
        let rtt = latestRttMs
        statsLock.unlock()
        persistPrefs()

        ctrlClient?.sendReceiverStatus(
            lossPermille: 0,
            fecPermille: 0,
            jitterMs: jit,
            rttMs: rtt,
            nackDelta: 0,
            adaptiveEnabled: enabled
        )
        refreshTransportPopover()
        refreshToolbarIcons()
        refreshTelemetryLabel()
        showToast(enabled ? "Đã bật ABR/FEC tự động (Aeron)" : "Đã tắt ABR/FEC tự động", duration: 1.5)
    }

    private func applyMulticastConfig(enable: Bool, group: String, videoPort: Int, audioPort: Int) {
        guard transportMode == .udpWifi else { return }
        let trimmedGroup = group.trimmingCharacters(in: .whitespacesAndNewlines)
        guard isValidMulticastIPv4(trimmedGroup), let groupBE = parseIPv4BE(trimmedGroup) else {
            showToast("Địa chỉ Multicast không hợp lệ (224.0.0.0 - 239.255.255.255)", duration: 2.4)
            refreshTransportPopover()
            return
        }
        let vPort = UInt16(max(1, min(65535, videoPort)))
        let aPort = UInt16(max(1, min(65535, audioPort)))

        if watchOnlyMulticast || enable {
            guard let newVid = UDPVideoReceiver(multicastGroup: trimmedGroup, port: vPort, ifaceIP: macIP) else {
                showToast("Không mở được cổng Multicast \(trimmedGroup):\(vPort)", duration: 2.5)
                refreshTransportPopover()
                return
            }
            let newAud = UDPAudioReceiver(
                multicastGroup: trimmedGroup,
                port: aPort,
                ifaceIP: macIP,
                smoothMode: prefs.smoothMode
            )
            if watchOnlyMulticast {
                newAud?.setLocalMuted(localAudioMuted)
            }

            let oldVid = self.receiver
            let oldAud = self.audioReceiver
            if let oldUdpAud = oldAud as? UDPAudioReceiver {
                newAud?.copyPeerAddr(from: oldUdpAud)
            }
            oldVid?.stop()
            oldAud?.stop()

            self.activeMulticastGroup = trimmedGroup
            self.activeMulticastVideoPort = vPort
            self.activeMulticastAudioPort = aPort
            self.isMulticastActiveLocal = true
            self.receiver = newVid
            self.audioReceiver = newAud
            wireVideoReceiver(newVid)
            newVid.start()
            newAud?.start()

            prefs.multicastGroup = trimmedGroup
            prefs.multicastVideoPort = Int(vPort)
            prefs.multicastAudioPort = Int(aPort)
            if !watchOnlyMulticast {
                prefs.multicastEnabled = true
                ctrlClient?.sendSetMulticast(enabled: true, groupIPv4BE: groupBE, videoPort: Int(vPort), audioPort: Int(aPort))
                ctrlClient?.sendRequestIDR()
            }
            persistPrefs()
            refreshTransportPopover()
            refreshToolbarIcons()
            refreshTelemetryLabel()
            showToast("Đang nhận Multicast \(trimmedGroup):\(vPort)/\(aPort)", duration: 1.8)
            return
        }

        // Disable multicast -> switch back to unicast receiver
        let newUniVid = UDPVideoReceiver(bindSocket: true, port: savedUnicastVidPort) ?? UDPVideoReceiver()
        guard let uniVid = newUniVid else {
            showToast("Không mở lại được cổng UDP unicast.", duration: 2.4)
            refreshTransportPopover()
            return
        }
        let uniAud = UDPAudioReceiver(smoothMode: prefs.smoothMode, port: savedUnicastAudPort) ?? UDPAudioReceiver(smoothMode: prefs.smoothMode)

        let oldVid = self.receiver
        let oldAud = self.audioReceiver
        oldVid?.stop()
        oldAud?.stop()

        self.savedUnicastVidPort = uniVid.localPort
        self.savedUnicastAudPort = uniAud?.localPort ?? 0
        self.isMulticastActiveLocal = false
        self.receiver = uniVid
        self.audioReceiver = uniAud
        wireVideoReceiver(uniVid)
        uniVid.start()
        uniAud?.start()

        prefs.multicastEnabled = false
        persistPrefs()
        ctrlClient?.sendSetMulticast(
            enabled: false,
            groupIPv4BE: 0,
            videoPort: Int(uniVid.localPort),
            audioPort: Int(uniAud?.localPort ?? 0)
        )
        ctrlClient?.sendRequestIDR()
        refreshTransportPopover()
        refreshToolbarIcons()
        refreshTelemetryLabel()
        showToast("Đã tắt Multicast, quay về Unicast", duration: 1.6)
    }

    private func refreshTransportPopover() {
        refreshSettingsPopover()
    }

    private func refreshSettingsPopover() {
        statsLock.lock()
        let jit = latestJitterMs
        let rtt = latestRttMs
        statsLock.unlock()
        settingsPopoverVC?.updateState(
            prefs: prefs,
            stats: latestTransportStats,
            lastTelemetry: lastTelemetry,
            health: latestDeviceHealth,
            remoteStatus: remoteAudioStatus,
            jitterMs: jit,
            rttMs: rtt,
            nackRecovered: currentNackRecovered,
            fecRecovered: currentFECRecovered,
            multicastActive: isMulticastActiveLocal,
            isScreenOn: isScreenOn,
            virtualDisplayActive: isVirtualDisplayActive,
            virtualDisplayPkg: virtualDisplayPkg,
            virtualCameraMode: virtualCameraMode,
            gamepadCount: connectedGamepadCount
        )
    }

    private func handleTransportStats(_ stats: AeronTransportStats) {
        latestTransportStats = stats
        if stats.virtualDisplayActive != isVirtualDisplayActive && stats.virtualDisplayActive {
            isVirtualDisplayActive = true
        }
        refreshSettingsPopover()
        refreshToolbarIcons()
        refreshTelemetryLabel()
    }

    private func handleRemoteHaptic(_ ev: RemoteHapticEvent) {
        guard ev.isActive else { return }
        let nowNs = DispatchTime.now().uptimeNanoseconds
        guard nowNs &- lastHapticPulseNs >= 20_000_000 else { return }
        lastHapticPulseNs = nowNs
        let pattern: NSHapticFeedbackManager.FeedbackPattern = (ev.kind == 3) ? .alignment : .generic
        NSHapticFeedbackManager.defaultPerformer.perform(pattern, performanceTime: .now)
    }

    func windowDidResize(_ notification: Notification) {
        if let health = latestDeviceHealth {
            updateHealthPillDisplay(health)
        }
    }

    private func updateHealthPillDisplay(_ health: RemoteDeviceHealth) {
        guard let pill = healthPillLabel, let wrapper = healthPillWrapper else { return }
        let winW = window?.frame.width ?? 480
        if winW < 440 {
            wrapper.isHidden = true
            return
        }
        let iconName = health.isCharging ? "battery-charging" : "battery"
        let tempStr = String(format: "%.0f°C", health.tempCelsius)
        let ramStr = health.freeRamMb >= 1024
            ? String(format: "%.1fG", Double(health.freeRamMb) / 1024.0)
            : "\(health.freeRamMb)M"
        let pillColor: NSColor
        if health.batteryPct <= 15 && !health.isCharging {
            pillColor = .systemRed
        } else if health.tempCelsius >= 43.0 || (health.batteryPct <= 25 && !health.isCharging) {
            pillColor = .systemOrange
        } else if health.isCharging {
            pillColor = .systemGreen
        } else {
            pillColor = NSColor.white.withAlphaComponent(0.88)
        }
        let compactHealth: String
        if winW >= 510 {
            compactHealth = "\(health.batteryPct)% • \(tempStr) • \(ramStr)"
        } else {
            compactHealth = "\(health.batteryPct)% • \(tempStr)"
        }
        pill.attributedStringValue = SvgIcons.attributed(
            icon: iconName,
            text: compactHealth,
            size: 11,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold),
            tint: pillColor,
            textColor: pillColor
        )
        let chgLabel = health.isCharging ? "Đang sạc" : "Pin"
        let secTag = health.secureScreen ? " • FLAG_SECURE" : (health.keyguardLocked ? " • Đang khóa" : (!health.interactive ? " • Đang ngủ" : ""))
        let wifiSeg = (health.wifiRssi > -127 && health.wifiRssi < 0) ? " • Wi-Fi: \(health.wifiRssi) dBm (mức \(health.signalLevel)/4)" : ""
        let tip = "Pin: \(health.batteryPct)% (\(chgLabel)) • Nhiệt độ: \(String(format: "%.1f°C", health.tempCelsius)) • RAM trống: \(health.freeRamMb) MB\(wifiSeg) • Android API \(health.androidSdk)\(secTag)"
        pill.toolTip = tip
        wrapper.toolTip = tip
        wrapper.isHidden = false
    }

    private func handleDeviceHealth(_ health: RemoteDeviceHealth) {
        latestDeviceHealth = health
        updateHealthPillDisplay(health)
        let sensitive = health.keyguardLocked || health.secureScreen
        if sensitive && !lastHealthSensitive && !watchOnlyMulticast {
            secureUiDismissed = false
            dispatchSecureUiAction(action: "refresh", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: 0, secret: "")
        } else if !health.secureScreen && !(latestSecureUi?.secure ?? false) {
            secureUiDismissed = false
        }
        lastHealthSensitive = sensitive
        refreshLockStateUi()
        refreshToolbarIcons()
        refreshSettingsPopover()
    }

    func handleSecureUiUpdate(_ snapshot: SecureUiSnapshot) {
        let wasSecure = latestSecureUi?.secure ?? false
        latestSecureUi = snapshot
        if snapshot.secure && !wasSecure {
            secureUiDismissed = false
        } else if !snapshot.secure && !(latestDeviceHealth?.secureScreen ?? false) {
            secureUiDismissed = false
        }
        secureUiOverlay?.updateSnapshot(snapshot)
        refreshLockStateUi()
        refreshToolbarIcons()
    }

    private func refreshLockStateUi() {
        let secureActive = (latestDeviceHealth?.secureScreen == true) || (latestSecureUi?.secure == true)
        let shouldShowOverlay = !watchOnlyMulticast
            && (secureUiPinned || (secureActive && !secureUiDismissed))
        secureUiOverlay?.isHidden = !shouldShowOverlay
        let showPill = !watchOnlyMulticast
            && !shouldShowOverlay
            && (latestDeviceHealth.map { $0.keyguardLocked || !$0.interactive } ?? false)
        if showPill, let h = latestDeviceHealth {
            unlockPillBtn?.title = h.keyguardLocked ? " Đánh thức & Mở khóa" : " Đánh thức màn hình"
        }
        unlockPillBtn?.isHidden = !showPill
    }

    private func triggerWakeUnlock() {
        ctrlClient?.sendWakeUnlock(dismissKeyguard: true)
        dispatchSecureUiAction(action: "wake_unlock", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: 0, secret: "")
        dispatchSecureUiAction(action: "refresh", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: 0, secret: "")
        showToast("Đã gửi lệnh Đánh thức & Mở khóa tới \(device.model)", duration: 1.4)
    }

    private func dispatchSecureUiAction(
        action: String,
        nodeId: Int,
        nx: Double,
        ny: Double,
        submit: Bool,
        globalAction: Int,
        secret: String
    ) {
        guard !watchOnlyMulticast else { return }
        onSendSecureUiAction?(device.ip, action, nodeId, nx, ny, submit, globalAction, secret)
    }

    @objc private func onWakeUnlockClicked() {
        triggerWakeUnlock()
    }

    @objc private func onToggleSecureUiClicked() {
        secureUiPinned.toggle()
        if secureUiPinned {
            secureUiDismissed = false
            secureUiOverlay?.updateSnapshot(latestSecureUi)
            dispatchSecureUiAction(action: "refresh", nodeId: -1, nx: -1.0, ny: -1.0, submit: false, globalAction: 0, secret: "")
        } else {
            secureUiDismissed = true
        }
        refreshLockStateUi()
        refreshToolbarIcons()
        if secureUiPinned {
            secureUiOverlay?.focusSecretFieldIfShown()
        }
    }

    private func applyAudioConfig(
        mediaMode: Int,
        callMode: Int,
        syncDelayMs: Int,
        micUplink: Bool,
        preferBtHfp: Bool,
        keepSystemAudioOnSource: Bool? = nil
    ) {
        let m = max(0, min(2, mediaMode))
        let c = max(0, min(2, callMode))
        let d = max(0, min(150, syncDelayMs))
        let keepSrc = keepSystemAudioOnSource ?? prefs.keepSystemAudioOnSource

        var requestedMic = micUplink
        if requestedMic && !prefs.micUplinkEnabled {
            let auth = AVCaptureDevice.authorizationStatus(for: .audio)
            if auth == .denied || auth == .restricted {
                requestedMic = false
                showToast("Vui lòng cấp quyền Micro trong Cài đặt macOS", duration: 2.4)
            } else if auth == .notDetermined {
                AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                    DispatchQueue.main.async {
                        guard let self else { return }
                        if granted {
                            self.applyAudioConfig(mediaMode: m, callMode: c, syncDelayMs: d, micUplink: true, preferBtHfp: preferBtHfp, keepSystemAudioOnSource: keepSrc)
                        } else {
                            self.applyAudioConfig(mediaMode: m, callMode: c, syncDelayMs: d, micUplink: false, preferBtHfp: preferBtHfp, keepSystemAudioOnSource: keepSrc)
                            self.showToast("Chưa cấp quyền Micro — Mic Uplink đã tắt", duration: 2.2)
                        }
                    }
                }
                requestedMic = false
            }
        }

        prefs.mediaAudioMode = m
        prefs.callAudioMode = c
        prefs.audioSyncDelayMs = d
        prefs.micUplinkEnabled = requestedMic
        prefs.preferBtHfp = preferBtHfp
        prefs.keepSystemAudioOnSource = keepSrc
        prefs.enableAudio = (m > 0 || c > 0 || requestedMic)

        persistPrefs()

        let preferPcm = (transportMode == .usbLocalStream)
        ctrlClient?.sendAudioConfig(
            mediaMode: m,
            callMode: c,
            syncDelayMs: d,
            micUplink: requestedMic,
            preferPcm: preferPcm,
            autoCallDetect: true,
            preferBtHfp: preferBtHfp,
            keepSystemAudioOnSource: keepSrc
        )

        if requestedMic {
            startMicUplinkIfAuthorized()
        } else {
            micRecorder?.stop()
            micRecorder = nil
        }

        audioPopoverVC?.updateState(prefs: prefs, remoteStatus: remoteAudioStatus)
        refreshSettingsPopover()
        refreshToolbarIcons()
    }

    private func applyAudioSyncDelay(_ delayMs: Int) {
        let d = max(0, min(150, delayMs))
        prefs.audioSyncDelayMs = d
        persistPrefs()
        ctrlClient?.sendAudioSyncOffset(syncDelayMs: d)
        if remoteAudioStatus.captureBackend == 2 {
            audioReceiver?.setSyncDelayMs(d)
        }
        audioPopoverVC?.updateState(prefs: prefs, remoteStatus: remoteAudioStatus)
    }

    private func applyOrientationChange(mode: Int, forceIgnoreApp: Bool, localRot: Int?) {
        let clampedMode = watchOnlyMulticast ? OrientationMode.independentRemote.rawValue : max(0, min(5, mode))
        let prevMode = prefs.orientationMode
        var effectiveForceIgnore = forceIgnoreApp
        if !watchOnlyMulticast {
            if clampedMode >= 2 && prevMode < 2 {
                effectiveForceIgnore = true
            }
            prefs.orientationMode = clampedMode
            prefs.forceIgnoreAppOrient = effectiveForceIgnore
            if clampedMode >= 2 || clampedMode == 0 {
                prefs.remoteLocalRot = 0
            }
        }
        if let lr = localRot {
            prefs.remoteLocalRot = lr & 3
        }
        persistPrefs()

        if !watchOnlyMulticast {
            ctrlClient?.sendOrientationMode(mode: clampedMode, forceIgnoreApp: effectiveForceIgnore)
        }

        let effRot = watchOnlyMulticast ? (prefs.remoteLocalRot & 3) : prefs.effectiveLocalRot
        canvas.rotQuarter = effRot
        updateAspectForCurrentRotation()
        orientPopoverVC?.updateState(prefs: prefs, sourceRotation: remoteAudioStatus.sourceRotation)
        refreshToolbarIcons()

        if let lr = localRot {
            showToast("Xoay khung Mac: \((lr & 3) * 90)°", duration: 1.2)
        } else if let mEnum = OrientationMode(rawValue: clampedMode) {
            showToast("Xoay: \(mEnum.shortLabel)", duration: 1.3)
        }
    }

    private func persistPrefs() {
        let snapshot = prefs
        if let store {
            _ = store.updatePreferences { p in
                p.enableAudio = snapshot.enableAudio
                p.mediaAudioMode = snapshot.mediaAudioMode
                p.callAudioMode = snapshot.callAudioMode
                p.audioSyncDelayMs = snapshot.audioSyncDelayMs
                p.micUplinkEnabled = snapshot.micUplinkEnabled
                p.preferBtHfp = snapshot.preferBtHfp
                p.keepSystemAudioOnSource = snapshot.keepSystemAudioOnSource
                p.orientationMode = snapshot.orientationMode
                p.forceIgnoreAppOrient = snapshot.forceIgnoreAppOrient
                p.remoteLocalRot = snapshot.remoteLocalRot
                p.adaptiveBitrate = snapshot.adaptiveBitrate
                p.multicastEnabled = snapshot.multicastEnabled
                p.multicastGroup = snapshot.multicastGroup
                p.multicastVideoPort = snapshot.multicastVideoPort
                p.multicastAudioPort = snapshot.multicastAudioPort
                p.videoCodecMode = snapshot.videoCodecMode
                p.rsFecEnabled = snapshot.rsFecEnabled
                p.vrrIdleEnabled = snapshot.vrrIdleEnabled
                p.thermalCapTenthsC = snapshot.thermalCapTenthsC
                p.virtualDisplayPkg = snapshot.virtualDisplayPkg
            }
        }
        onPreferencesUpdated?(snapshot)
    }

    private func startMicUplinkIfAuthorized() {
        let auth = AVCaptureDevice.authorizationStatus(for: .audio)
        if auth == .notDetermined {
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                if granted {
                    DispatchQueue.main.async {
                        self?.startMicUplinkIfAuthorized()
                    }
                }
            }
            return
        }
        guard auth == .authorized else { return }
        if micRecorder == nil {
            micRecorder = AudioMicRecorder()
        }
        micRecorder?.onEncodedPacket = { [weak self] buf, len in
            self?.audioReceiver?.sendUplinkPacket(buf, length: len)
        }
        _ = micRecorder?.start(preferPcm: transportMode.isLocalStream)
    }

    private func handleAudioStatus(_ status: RemoteAudioStatus) {
        let newlyTripped = status.feedbackTripped && !lastFeedbackTripped
        lastFeedbackTripped = status.feedbackTripped
        remoteAudioStatus = status
        if status.captureBackend == 2 {
            audioReceiver?.setSyncDelayMs(prefs.audioSyncDelayMs)
        }
        audioPopoverVC?.updateState(prefs: prefs, remoteStatus: status)
        orientPopoverVC?.updateState(prefs: prefs, sourceRotation: status.sourceRotation)
        refreshSettingsPopover()
        refreshToolbarIcons()
        if newlyTripped {
            showToast("Feedback Safety Guard đã tự ngắt loa máy gốc để chống hú âm!", duration: 3.5)
        }
    }

    private func updateAspectForCurrentRotation() {
        let targetAspect = displayedVideoAspect(rawAspect: rawVideoAspect, rotQuarter: canvas.rotQuarter)
        if abs(targetAspect - currentVideoAspect) > 0.02 {
            currentVideoAspect = targetAspect
            canvas.videoAspect = targetAspect
            if !isFullScreen && !(window?.styleMask.contains(.fullScreen) ?? false) {
                updateWindowAspectRatio(targetAspect)
            }
        }
    }

    @objc private func onBackClicked() { ctrlClient?.sendKey(keyCode: 4) }
    @objc private func onHomeClicked() { ctrlClient?.sendKey(keyCode: 3) }
    @objc private func onRecentsClicked() { ctrlClient?.sendKey(keyCode: 187) }

    private func onQuickRotateShortcut() {
        if watchOnlyMulticast || prefs.resolvedOrientationMode == .independentRemote {
            let nextRot = (prefs.remoteLocalRot + 1) & 3
            applyOrientationChange(mode: OrientationMode.independentRemote.rawValue, forceIgnoreApp: prefs.forceIgnoreAppOrient, localRot: nextRot)
        } else {
            ctrlClient?.sendRotate()
            showToast("Đang xoay màn hình...", duration: 1.3)
        }
    }

    @objc private func onToggleScreenClicked() {
        isScreenOn.toggle()
        ctrlClient?.sendScreenPower(on: isScreenOn)
        refreshSettingsPopover()
        showToast(isScreenOn ? "Đã bật màn hình \(device.model)" : "Đã tắt màn hình \(device.model)", duration: 1.5)
    }

    @objc private func onToggleFloatClicked() {
        if isFullScreen || (window?.styleMask.contains(.fullScreen) == true) {
            showToast("Hãy thoát toàn màn hình (⌘F) trước khi ghim nổi", duration: 2.0)
            return
        }
        isFloating.toggle()
        applyWindowLevel()
        floatBtn?.image = SvgIcons.image("pin", size: 12.5, tint: nil)
        floatBtn?.contentTintColor = isFloating ? .systemCyan : NSColor.white.withAlphaComponent(0.85)
        if !watchOnlyMulticast {
            let pinnedNow = isFloating
            if let store {
                let updated = store.updatePreferences { p in
                    p.alwaysOnTop = pinnedNow
                }
                onPreferencesUpdated?(updated)
            }
        }
    }

    @objc private func onToggleFullScreenClicked() {
        toggleFullScreenAction()
    }

    @objc private func onPasteClicked() {
        if let str = NSPasteboard.general.string(forType: .string), !str.isEmpty {
            ctrlClient?.sendPasteText(str)
            showToast("Đã dán vào \(device.model)", duration: 1.2)
        }
    }

    @objc private func onFilesClicked() {
        if fileExplorer == nil {
            fileExplorer = VMFileExplorerController(device: device, adbTarget: adbTarget)
        }
        fileExplorer?.show(windowLevel: currentWindowLevel)
    }

    @objc private func onScreenshotClicked() {
        showToast("Đang chụp màn hình \(device.model)...", duration: 1.5)
        VMFileExplorerController.captureVMScreenshot(adbTarget: adbTarget) { [weak self] result in
            switch result {
            case .success(let url):
                self?.showToast("Đã lưu: \(url.lastPathComponent)", duration: 2.2)
                NSWorkspace.shared.activateFileViewerSelecting([url])
            case .failure(let err):
                self?.showToast("Lỗi chụp màn hình: \(err.message)", duration: 2.5)
            }
        }
    }

    private func handleDroppedFiles(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        let target = self.adbTarget
        let apkUrls = urls.filter { $0.pathExtension.lowercased() == "apk" }
        let regularUrls = urls.filter { $0.pathExtension.lowercased() != "apk" }

        if !regularUrls.isEmpty && apkUrls.isEmpty,
           let forwarder = onForwardDroppedFilesToContinuity,
           forwarder(regularUrls, device.ip) {
            showToast("Đang gửi \(regularUrls.count) tệp qua OmniDrop...", duration: 2.2)
            return
        }

        showToast(!apkUrls.isEmpty ? "Đang cài \(urls.count) tệp..." : "Đang gửi \(urls.count) tệp vào /sdcard/Download/...", duration: 3.0)

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var okCount = 0
            var lastErr = ""
            for url in urls {
                let path = url.path
                let isAPK = url.pathExtension.lowercased() == "apk"
                let safeName = ContinuityPeer.sanitizeFilename(url.lastPathComponent)
                let remotePath = "/sdcard/Download/\(safeName)"
                let args = isAPK
                    ? ["-s", target, "install", "-r", path]
                    : ["-s", target, "push", path, remotePath]
                let res = runCommand(adbPath, args)
                if res.status == 0 {
                    okCount += 1
                    if !isAPK {
                        let escaped = remotePath.replacingOccurrences(of: "'", with: "'\\''")
                        _ = runCommand(adbPath, ["-s", target, "shell", "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://\(escaped)'"])
                    }
                } else {
                    lastErr = res.output
                }
            }
            DispatchQueue.main.async {
                guard let self else { return }
                if okCount == urls.count {
                    let noun = (apkUrls.count == urls.count) ? "APK" : "tệp"
                    self.showToast("Đã gửi/cài xong \(okCount) \(noun)", duration: 2.5)
                } else {
                    let tail = lastErr.split(whereSeparator: \.isNewline).last.map(String.init) ?? lastErr
                    self.showToast("Lỗi gửi tệp (\(okCount)/\(urls.count)): \(tail)", duration: 3.5)
                }
            }
        }
    }

    private func handleDroppedImage(pngData: Data, width: Int, height: Int) {
        if let forwarder = onForwardDroppedImageToContinuity,
           forwarder(pngData, width, height, device.ip) {
            showToast("Đã gửi ảnh \(width)×\(height) qua OmniDrop", duration: 2.0)
            return
        }
        let target = self.adbTarget
        guard !target.isEmpty else { return }
        showToast("Đang đẩy ảnh \(width)×\(height) sang \(device.model)...", duration: 2.0)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("omnidrop_\(Int(Date().timeIntervalSince1970)).png")
            defer { try? FileManager.default.removeItem(at: tmp) }
            do {
                try pngData.write(to: tmp)
            } catch {
                return
            }
            let remote = "/sdcard/Pictures/OmniDrop_\(Int(Date().timeIntervalSince1970)).png"
            let res = runCommand(adbPath, ["-s", target, "push", tmp.path, remote])
            if res.status == 0 {
                _ = runCommand(adbPath, ["-s", target, "shell", "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file://\(remote)'"])
            }
            DispatchQueue.main.async {
                self?.showToast(res.status == 0 ? "Đã gửi ảnh vào \(remote)" : "Lỗi gửi ảnh: \(res.output)", duration: 2.4)
            }
        }
    }

    private func showToast(_ message: String, duration: TimeInterval = 2.2) {
        guard toastView != nil else { return }
        toastHideWorkItem?.cancel()
        toastView.setText(message)
        toastView.isHidden = false
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.15
            toastView.animator().alphaValue = 1.0
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self, let tv = self.toastView else { return }
            NSAnimationContext.runAnimationGroup({ ctx in
                ctx.duration = 0.25
                tv.animator().alphaValue = 0.0
            }, completionHandler: {
                DispatchQueue.main.async {
                    if tv.alphaValue <= 0.01 {
                        tv.isHidden = true
                    }
                }
            })
        }
        toastHideWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + duration, execute: work)
    }

    private func enqueueSample(_ sampleBuffer: CMSampleBuffer, width: Int, height: Int) {
        guard canvas != nil else { return }
        let dimChanged = width > 0 && height > 0 && lastEnqueuedW > 0 && (width != lastEnqueuedW || height != lastEnqueuedH)
        let subType = CMSampleBufferGetFormatDescription(sampleBuffer).map { CMFormatDescriptionGetMediaSubType($0) } ?? 0
        let codecChanged = lastEnqueuedSubType != 0 && subType != 0 && subType != lastEnqueuedSubType

        var isSync = true
        if let atts = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false),
           CFArrayGetCount(atts) > 0 {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(atts, 0), to: CFDictionary.self)
            if let notSync = CFDictionaryGetValue(dict, Unmanaged.passUnretained(kCMSampleAttachmentKey_NotSync).toOpaque()),
               unsafeBitCast(notSync, to: CFBoolean.self) == kCFBooleanTrue {
                isSync = false
            }
        }

        if width > 0 && height > 0 {
            rawVideoAspect = CGFloat(width) / CGFloat(height)
            updateAspectForCurrentRotation()
        }

        if #available(macOS 14.0, *) {
            let renderer = canvas.displayLayer.sampleBufferRenderer
            if renderer.status == .failed || renderer.requiresFlushToResumeDecoding || dimChanged || codecChanged {
                renderer.flush(removingDisplayedImage: true, completionHandler: nil)
                if renderer.status == .failed || renderer.requiresFlushToResumeDecoding || ((dimChanged || codecChanged) && !isSync) {
                    receiver?.invalidateSync()
                    ctrlClient?.sendRequestIDR()
                    if (dimChanged || codecChanged) && !isSync {
                        return
                    }
                }
            }
            if !renderer.isReadyForMoreMediaData && !isSync {
                receiver?.invalidateSync()
                ctrlClient?.sendRequestIDR()
                return
            }
            renderer.enqueue(sampleBuffer)
        } else {
            if canvas.displayLayer.status == .failed || dimChanged || codecChanged {
                canvas.displayLayer.flushAndRemoveImage()
                if canvas.displayLayer.status == .failed || ((dimChanged || codecChanged) && !isSync) {
                    receiver?.invalidateSync()
                    ctrlClient?.sendRequestIDR()
                    if (dimChanged || codecChanged) && !isSync {
                        return
                    }
                }
            }
            if !canvas.displayLayer.isReadyForMoreMediaData && !isSync {
                receiver?.invalidateSync()
                ctrlClient?.sendRequestIDR()
                return
            }
            canvas.displayLayer.enqueue(sampleBuffer)
        }
        if width > 0 && height > 0 {
            lastEnqueuedW = width
            lastEnqueuedH = height
        }
        if subType != 0 {
            lastEnqueuedSubType = subType
        }
    }

    private func updateWindowAspectRatio(_ aspect: CGFloat) {
        guard let win = window, !isFullScreen, !win.styleMask.contains(.fullScreen) else { return }
        let vis = win.screen?.visibleFrame ?? NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let targetSize = computeBalancedWindowSize(for: aspect, in: vis)
        let newW = targetSize.width
        let newH = targetSize.height

        var nextFrame = win.frame
        let centerX = nextFrame.midX
        let centerY = nextFrame.midY
        nextFrame.origin.x = max(vis.minX + 10, min(vis.maxX - newW - 10, (centerX - newW * 0.5).rounded()))
        nextFrame.origin.y = max(vis.minY + 10, min(vis.maxY - newH - 10, (centerY - newH * 0.5).rounded()))
        nextFrame.size = targetSize
        win.setFrame(nextFrame, display: true, animate: false)
        canvas?.applyRotationLayout()
    }

    private func resetWindowToDefaultSize() {
        guard let win = window else { return }
        if isFullScreen || win.styleMask.contains(.fullScreen) {
            toggleFullScreenAction()
            return
        }
        let vis = win.screen?.visibleFrame ?? NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let targetSize = computeBalancedWindowSize(for: currentVideoAspect, in: vis)
        let newW = targetSize.width
        let newH = targetSize.height
        var nextFrame = win.frame
        nextFrame.size = targetSize
        nextFrame.origin.x = (vis.midX - newW * 0.5).rounded()
        nextFrame.origin.y = (vis.midY - newH * 0.5).rounded()
        win.setFrame(nextFrame, display: true, animate: false)
        canvas?.applyRotationLayout()
        showToast("Đã đặt lại kích thước chuẩn", duration: 1.4)
    }

    private func updateTelemetry(_ telem: UDPTelemetry) {
        lastTelemetry = telem
        lastMeasuredFPS = telem.fps
        if telem.fps > peakMeasuredFPS {
            peakMeasuredFPS = telem.fps
        }
        currentFECRecovered = telem.fecRecovered
        currentNackRecovered = telem.nackRecovered
        currentDroppedFrames = telem.droppedFrames
        currentCorruptGaps = telem.corruptGaps
        currentDeliveredFrames = telem.deliveredFrames
        statsLock.lock()
        latestJitterMs = telem.jitterMs
        statsLock.unlock()

        refreshTelemetryLabel()
        refreshTransportPopover()
    }

    private func refreshTelemetryLabel() {
        statsLock.lock()
        let jit = latestJitterMs
        let rtt = latestRttMs
        statsLock.unlock()

        let telemFont = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold)
        let telemColor = latestTransportStats.thermalThrottled
            ? NSColor.systemOrange.withAlphaComponent(0.92)
            : NSColor.white.withAlphaComponent(0.78)

        var badges: [String] = []
        let effCodec = lastTelemetry?.activeCodec ?? activeVideoCodec
        if effCodec == .hevc || latestTransportStats.activeCodec == 1 {
            badges.append("HEVC")
        } else if effCodec == .av1 || latestTransportStats.activeCodec == 2 {
            badges.append("AV1")
        } else {
            badges.append("H264")
        }
        if latestTransportStats.rsFecActive { badges.append("RS") }
        if latestTransportStats.vrrIdle { badges.append("VRR") }
        if isVirtualDisplayActive || latestTransportStats.virtualDisplayActive { badges.append("VD") }
        if isReceivingCameraStream { badges.append("CAM") }
        if connectedGamepadCount > 0 { badges.append("GP") }
        let badgeTag = badges.isEmpty ? "" : " [\(badges.joined(separator: "·"))]"

        if watchOnlyMulticast {
            if let telem = lastTelemetry {
                let mbpsStr = String(format: "%.1fM", telem.mbps)
                telemetryLabel?.attributedStringValue = SvgIcons.attributed(
                    icon: "radio",
                    text: "MCAST \(telem.fps)fps • \(mbpsStr)\(badgeTag)",
                    size: 11.5,
                    font: telemFont,
                    tint: telemColor,
                    textColor: telemColor
                )
                telemetryLabel?.toolTip = "Watch-Only Multicast \(activeMulticastGroup):\(activeMulticastVideoPort)/\(activeMulticastAudioPort)\nCodec: \(effCodec.shortLabel) | FPS: \(telem.fps) | Rx: \(mbpsStr) | FEC: +\(telem.fecRecovered) | NAK: \(telem.nackRecovered) | Jitter: \(jit)ms"
            } else {
                telemetryLabel?.attributedStringValue = SvgIcons.attributed(
                    icon: "radio",
                    text: "MCAST \(activeMulticastVideoPort)...",
                    size: 11.5,
                    font: telemFont,
                    tint: telemColor,
                    textColor: telemColor
                )
                telemetryLabel?.toolTip = "Đang lắng nghe Multicast \(activeMulticastGroup):\(activeMulticastVideoPort)/\(activeMulticastAudioPort)"
            }
            return
        }

        if transportMode == .udpWifi {
            let mActive = isMulticastActiveLocal || latestTransportStats.multicastActive
            let iconName = isReceivingCameraStream ? "video" : (mActive ? "radio" : "zap")
            let prefixText = mActive ? "MCAST " : ""
            let abrMbps = latestTransportStats.appliedBitrateKbps > 0
                ? latestTransportStats.mbps
                : (lastTelemetry?.mbps ?? 12.0)
            let abrStr = String(format: "%.1fM", abrMbps)
            telemetryLabel?.attributedStringValue = SvgIcons.attributed(
                icon: iconName,
                text: "\(prefixText)\(lastMeasuredFPS)fps • \(abrStr)\(badgeTag)",
                size: 11.5,
                font: telemFont,
                tint: telemColor,
                textColor: telemColor
            )
            let throtNote = latestTransportStats.thermalThrottled ? " | THERMAL THROTTLED" : ""
            let vrrNote = latestTransportStats.vrrIdle ? " | VRR IDLE" : ""
            telemetryLabel?.toolTip = "Codec: \(effCodec.shortLabel) | ABR: \(abrStr) | FEC: \(latestTransportStats.rsFecActive ? "RS-FEC" : latestTransportStats.fecLabel) (+\(currentFECRecovered)) | Pacing: \(latestTransportStats.pacingUsPerPkt) µs\nNAK retx/rec: \(latestTransportStats.nackRetransmits)/\(currentNackRecovered) | Jitter: \(jit)ms | RTT: \(rtt)ms | MCAST: \(mActive ? "\(activeMulticastGroup):\(activeMulticastVideoPort)" : "Tắt")\(throtNote)\(vrrNote)"
            return
        }

        let suffixText = currentFECRecovered > 0
            ? "\(transportMode.shortBadge) \(lastMeasuredFPS) fps • FEC +\(currentFECRecovered)\(badgeTag)"
            : "\(transportMode.shortBadge) \(lastMeasuredFPS) fps\(badgeTag)"
        telemetryLabel?.attributedStringValue = SvgIcons.attributed(
            icon: isReceivingCameraStream ? "video" : transportMode.iconName,
            text: suffixText,
            size: 11.5,
            font: telemFont,
            tint: telemColor,
            textColor: telemColor
        )
    }

    private func forwardLocalAbstract(target: String, socketName: String) -> UInt16? {
        let res = runCommand(adbPath, ["-s", target, "forward", "tcp:0", "localabstract:\(socketName)"])
        guard res.status == 0,
              let port = UInt16(res.output.trimmingCharacters(in: .whitespacesAndNewlines)),
              port > 0 else {
            return nil
        }
        return port
    }

    private func launchDeviceServer(udpVideoPort: UInt16, udpAudioPort: UInt16) {
        let target = self.adbTarget
        let turnOffArg = prefs.turnScreenOff ? "1" : "0"
        let sockName = self.controlSocketName
        let mode = self.transportMode
        let ipArg = mode.isLocalStream ? "local" : self.macIP
        let vidPortArg = mode.isLocalStream ? "0" : "\(udpVideoPort)"
        let maxSizeArg = prefs.maxSize > 0 ? prefs.maxSize : 0
        let defaultBitrate: Int
        switch mode {
        case .usbLocalStream:
            defaultBitrate = 28_000_000
        case .tcpWifiLocalStream:
            defaultBitrate = 16_000_000
        case .udpWifi:
            defaultBitrate = 12_000_000
        }
        let bitrateArg = prefs.bitrateBps > 0 ? max(2_000_000, min(50_000_000, prefs.bitrateBps)) : defaultBitrate

        let initMedia = prefs.enableAudio ? prefs.mediaAudioMode : 0
        let initCall = prefs.enableAudio ? prefs.callAudioMode : 0
        let preferPcm = (mode == .usbLocalStream)
        let audioFlags = prefs.audioModeFlags(preferPcm: preferPcm)
        let audioTransportArg = mode.isLocalStream
            ? "audio_sock=\(sockName)_aud"
            : "audio_port=\(udpAudioPort)"
        let audioModeArg = "audio_mode=\(initMedia),\(initCall),\(prefs.audioSyncDelayMs),\(audioFlags)"
        let orientArg = "orient=\(prefs.orientationMode),\(prefs.forceIgnoreAppOrient ? 1 : 0)"

        var extraArgs: [String] = [
            "codec=\(prefs.resolvedVideoCodec.cliArgValue)",
            "fec_mode=\(prefs.rsFecEnabled ? "rs" : "xor")",
            "vrr=\(prefs.vrrIdleEnabled ? 1 : 0)",
            "intra_refresh=1",
            "thermal_cap=\(prefs.thermalCapTenthsC)"
        ]
        if mode == .udpWifi {
            extraArgs.append("abr=\(prefs.adaptiveBitrate ? 1 : 0)")
            if isMulticastActiveLocal {
                extraArgs.append("mcast=\(activeMulticastGroup):\(activeMulticastVideoPort):\(activeMulticastAudioPort)")
            }
        }
        let extraSuffix = extraArgs.isEmpty ? "" : " " + extraArgs.joined(separator: " ")

        let serverCmd = "CLASSPATH=/data/local/tmp/udp-mirror-server-swift.jar app_process / local.mike.udpmirror.Server \(ipArg) \(vidPortArg) localabstract:\(sockName) \(maxSizeArg) \(bitrateArg) 60 \(turnOffArg) \(audioTransportArg) \(audioModeArg) \(orientArg)\(extraSuffix)"

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }

            let useNativeBridge = self.prefs.adbEnginePreferNative && NativeAdbHelper.isAvailable
            if useNativeBridge, let bridgeBin = NativeAdbHelper.binaryPath {
                var bridgeArgs: [String] = [
                    "adb", "mirror-bridge",
                    "--serial", target,
                    "--jar", udpServerJarPath,
                    "--remote-jar", "/data/local/tmp/udp-mirror-server-swift.jar",
                    "--sock", sockName,
                ]
                if mode.isLocalStream {
                    bridgeArgs.append("--stream")
                }
                bridgeArgs.append("--")
                bridgeArgs.append(serverCmd)

                let proc = Process()
                proc.executableURL = URL(fileURLWithPath: bridgeBin)
                proc.arguments = bridgeArgs
                var env = ProcessInfo.processInfo.environment
                let curPath = env["PATH"] ?? ""
                env["PATH"] = runtimePATHPrefix + curPath
                proc.environment = env

                let inPipe = Pipe()
                let outPipe = Pipe()
                let errPipe = Pipe()
                proc.standardInput = inPipe
                proc.standardOutput = outPipe
                proc.standardError = errPipe

                let errTailLock = NSLock()
                var errTail = Data()
                let errHandle = errPipe.fileHandleForReading
                self.errReadingHandle = errHandle
                errHandle.readabilityHandler = { handle in
                    let chunk = handle.availableData
                    guard !chunk.isEmpty else { return }
                    errTailLock.lock()
                    errTail.append(chunk)
                    if errTail.count > 8192 {
                        errTail.removeFirst(errTail.count - 8192)
                    }
                    errTailLock.unlock()
                }

                proc.terminationHandler = { [weak self] p in
                    errHandle.readabilityHandler = nil
                    let rem = (try? errHandle.readToEnd()) ?? Data()
                    errTailLock.lock()
                    if !rem.isEmpty {
                        errTail.append(rem)
                        if errTail.count > 8192 {
                            errTail.removeFirst(errTail.count - 8192)
                        }
                    }
                    let finalData = errTail
                    errTailLock.unlock()
                    let errText = String(data: finalData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    DispatchQueue.main.async {
                        guard let self else { return }
                        self.errReadingHandle = nil
                        if !self.didNotifyClose && p.terminationStatus != 0 && p.terminationStatus != 15 && !errText.isEmpty {
                            self.onError?("Mirror Server (Native Rust) thoát: \(errText)")
                        }
                        self.shutdown()
                        self.window?.close()
                    }
                }

                do {
                    try proc.run()
                    DispatchQueue.main.async {
                        self.bridgeStdinPipe = inPipe
                        self.serverProcess = proc
                    }
                } catch {
                    DispatchQueue.main.async {
                        self.onError?("Lỗi khởi chạy Native Rust mirror-bridge: \(error.localizedDescription)")
                        self.closeMirror()
                    }
                    return
                }

                // Read first newline-terminated JSON status line with 15s deadline (never block forever).
                let outFd = outPipe.fileHandleForReading.fileDescriptor
                let deadline = Date().addingTimeInterval(15.0)
                var lineBuf = Data()
                var tmp = [UInt8](repeating: 0, count: 1024)
                var gotLine = false
                while Date() < deadline && lineBuf.count < 65_536 {
                    let remMs = max(1, Int32(deadline.timeIntervalSinceNow * 1000.0))
                    var pfd = pollfd(fd: outFd, events: Int16(POLLIN), revents: 0)
                    let pr = poll(&pfd, 1, min(remMs, 250))
                    if pr > 0 {
                        if (pfd.revents & Int16(POLLIN | POLLHUP)) != 0 {
                            let n = Darwin.read(outFd, &tmp, tmp.count)
                            if n > 0 {
                                if let nlIdx = tmp[0..<n].firstIndex(of: 0x0A) {
                                    lineBuf.append(contentsOf: tmp[0..<nlIdx])
                                    gotLine = true
                                    break
                                } else {
                                    lineBuf.append(contentsOf: tmp[0..<n])
                                }
                            } else if n == 0 {
                                break
                            } else if errno != EINTR && errno != EAGAIN {
                                break
                            }
                        } else if (pfd.revents & Int16(POLLERR | POLLNVAL)) != 0 {
                            break
                        }
                    } else if pr < 0 && errno != EINTR {
                        break
                    }
                }
                try? outPipe.fileHandleForReading.close()

                let trimmedLine = String(data: lineBuf, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                guard let lineData = trimmedLine.data(using: .utf8),
                      let json = (try? JSONSerialization.jsonObject(with: lineData)) as? [String: Any] else {
                    if proc.isRunning { proc.terminate() }
                    let reason = gotLine ? trimmedLine : (trimmedLine.isEmpty ? "hết thời gian chờ phản hồi từ mirror-bridge" : trimmedLine)
                    DispatchQueue.main.async {
                        self.onError?("Lỗi Native Rust mirror-bridge: \(reason)")
                        self.closeMirror()
                    }
                    return
                }
                let ok = (json["ok"] as? Bool) ?? false
                guard ok else {
                    let errMsg = (json["error"] as? String) ?? "mirror-bridge thất bại"
                    if proc.isRunning { proc.terminate() }
                    DispatchQueue.main.async {
                        self.onError?("Không khởi chạy được Mirror Server (Native Rust): \(errMsg)")
                        self.closeMirror()
                    }
                    return
                }
                let ctrlPort = UInt16((json["ctrlPort"] as? NSNumber)?.intValue ?? 0)
                let vidPort = UInt16((json["vidPort"] as? NSNumber)?.intValue ?? 0)
                let audPort = UInt16((json["audPort"] as? NSNumber)?.intValue ?? 0)
                guard ctrlPort > 0, (!mode.isLocalStream || (vidPort > 0 && audPort > 0)) else {
                    if proc.isRunning { proc.terminate() }
                    DispatchQueue.main.async {
                        self.onError?("mirror-bridge trả về cổng loopback không hợp lệ.")
                        self.closeMirror()
                    }
                    return
                }
                self.portLock.lock()
                self.forwardedCtrlPort = ctrlPort
                self.forwardedVidPort = vidPort
                self.forwardedAudPort = audPort
                self.portLock.unlock()
                DispatchQueue.main.async {
                    self.usedNativeBridge = true
                }
                self.connectControlAndStreams(ctrlPort: ctrlPort, vidPort: vidPort, audPort: audPort, mode: mode)
                return
            }

            _ = runCommand(adbPath, ["-s", target, "shell", "input", "keyevent", "KEYCODE_WAKEUP"])
            _ = runCommand(adbPath, ["-s", target, "shell", "pkill -f '[u]dp-mirror-server-swift\\.jar' || true"])
            var pushRes = runCommand(adbPath, ["-s", target, "push", udpServerJarPath, "/data/local/tmp/udp-mirror-server-swift.jar"])
            if pushRes.status != 0,
               splitHostPort(target) != nil,
               (pushRes.output.lowercased().contains("not found") || pushRes.output.lowercased().contains("offline")) {
                _ = runCommand(adbPath, ["connect", target])
                pushRes = runCommand(adbPath, ["-s", target, "push", udpServerJarPath, "/data/local/tmp/udp-mirror-server-swift.jar"])
            }
            guard pushRes.status == 0 else {
                DispatchQueue.main.async {
                    self.onError?("Không đẩy được udp-mirror-server-swift.jar: \(pushRes.output)")
                    self.closeMirror()
                }
                return
            }

            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: adbPath)
            proc.arguments = ["-s", target, "shell", serverCmd]
            var env = ProcessInfo.processInfo.environment
            let curPath = env["PATH"] ?? ""
            env["PATH"] = runtimePATHPrefix + curPath
            proc.environment = env

            let errPipe = Pipe()
            proc.standardOutput = FileHandle.nullDevice
            proc.standardError = errPipe

            let errTailLock = NSLock()
            var errTail = Data()
            let errHandle = errPipe.fileHandleForReading
            self.errReadingHandle = errHandle
            errHandle.readabilityHandler = { handle in
                let chunk = handle.availableData
                guard !chunk.isEmpty else { return }
                errTailLock.lock()
                errTail.append(chunk)
                if errTail.count > 8192 {
                    errTail.removeFirst(errTail.count - 8192)
                }
                errTailLock.unlock()
            }

            proc.terminationHandler = { [weak self] p in
                errHandle.readabilityHandler = nil
                let rem = (try? errHandle.readToEnd()) ?? Data()
                errTailLock.lock()
                if !rem.isEmpty {
                    errTail.append(rem)
                    if errTail.count > 8192 {
                        errTail.removeFirst(errTail.count - 8192)
                    }
                }
                let finalData = errTail
                errTailLock.unlock()
                let errText = String(data: finalData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.errReadingHandle = nil
                    if !self.didNotifyClose && p.terminationStatus != 0 && p.terminationStatus != 15 && !errText.isEmpty {
                        self.onError?("Mirror Server thoát: \(errText)")
                    }
                    self.shutdown()
                    self.window?.close()
                }
            }

            do {
                try proc.run()
                DispatchQueue.main.async {
                    self.serverProcess = proc
                }
            } catch {
                DispatchQueue.main.async {
                    self.onError?("Lỗi khởi chạy Mirror Server: \(error.localizedDescription)")
                    self.closeMirror()
                }
                return
            }

            guard let ctrlPort = self.forwardLocalAbstract(target: target, socketName: sockName) else {
                DispatchQueue.main.async {
                    self.onError?("Không mở được kênh điều khiển adb forward.")
                    self.closeMirror()
                }
                return
            }
            self.portLock.lock()
            self.forwardedCtrlPort = ctrlPort
            self.portLock.unlock()

            var vidPort: UInt16 = 0
            var audPort: UInt16 = 0
            if mode.isLocalStream {
                guard let vp = self.forwardLocalAbstract(target: target, socketName: "\(sockName)_vid"),
                      let ap = self.forwardLocalAbstract(target: target, socketName: "\(sockName)_aud") else {
                    DispatchQueue.main.async {
                        self.onError?("Không mở được kênh stream video/audio qua adb forward.")
                        self.closeMirror()
                    }
                    return
                }
                vidPort = vp
                audPort = ap
                self.portLock.lock()
                self.forwardedVidPort = vidPort
                self.forwardedAudPort = audPort
                self.portLock.unlock()
            }

            self.connectControlAndStreams(ctrlPort: ctrlPort, vidPort: vidPort, audPort: audPort, mode: mode)
        }
    }

    private func connectControlAndStreams(ctrlPort: UInt16, vidPort: UInt16, audPort: UInt16, mode: MirrorTransportMode) {
            guard !self.didNotifyClose else { return }
            guard let client = ADBControlClient.connectWithHandshake(port: ctrlPort, timeoutSeconds: 6.0) else {
                DispatchQueue.main.async {
                    self.onError?("Hết thời gian kết nối điều khiển qua ADB loopback.")
                    self.closeMirror()
                }
                return
            }

            client.onClipboardReceived = { [weak self] text in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if self.prefs.autoSyncClipboard && !self.suppressSystemPasteboardSync && !text.isEmpty {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(text, forType: .string)
                        self.showToast("Đã chép vào Clipboard Mac", duration: 1.4)
                        self.onRemoteClipboardForContinuity?(text)
                    }
                    self.onClipboardSynced?(text)
                }
            }
            client.onPongReceived = { [weak self] pongSeq in
                self?.handlePongRTT(seq: pongSeq)
                DispatchQueue.main.async {
                    self?.onPong?(pongSeq)
                }
            }
            client.onAudioStatusReceived = { [weak self] status in
                DispatchQueue.main.async {
                    self?.handleAudioStatus(status)
                }
            }
            client.onTransportStatsReceived = { [weak self] stats in
                DispatchQueue.main.async {
                    self?.handleTransportStats(stats)
                }
            }
            client.onHapticReceived = { [weak self] ev in
                DispatchQueue.main.async {
                    self?.handleRemoteHaptic(ev)
                }
            }
            client.onDeviceHealthReceived = { [weak self] health in
                DispatchQueue.main.async {
                    self?.handleDeviceHealth(health)
                }
            }

            DispatchQueue.main.async { [weak self] in
                guard let self else {
                    client.closeSocket()
                    return
                }
                if self.didNotifyClose {
                    client.closeSocket()
                    return
                }
                self.ctrlClient = client

                if mode.isLocalStream {
                    let streamVid = StreamVideoReceiver(port: vidPort)
                    self.wireVideoReceiver(streamVid)
                    self.receiver = streamVid
                    streamVid.start()

                    let streamAud = StreamAudioReceiver(port: audPort)
                    self.audioReceiver = streamAud
                    streamAud.start()

                    if self.prefs.micUplinkEnabled && self.prefs.enableAudio {
                        self.startMicUplinkIfAuthorized()
                    }
                }

                if !self.isScreenOn {
                    client.sendScreenPower(on: false)
                }
                self.sendCurrentCodecPolicy()
                client.sendSetThermalPolicy(maxTempTenthsC: self.prefs.thermalCapTenthsC, vrrIdleEnabled: self.prefs.vrrIdleEnabled)
                if !self.prefs.relayTarget.isEmpty {
                    self.pushRelayTarget(self.prefs.relayTarget)
                }
                if mode == .udpWifi {
                    self.sendRttPing()
                }
                if let pkg = self.pendingLaunchPackage, !pkg.isEmpty {
                    client.sendLaunchPackage(pkg, notifKey: self.pendingLaunchNotifKey)
                    self.pendingLaunchPackage = nil
                    self.pendingLaunchNotifKey = nil
                }
                self.onControlReady?()
            }
    }

    private func shutdown() {
        guard !didNotifyClose else { return }
        didNotifyClose = true
        toolbarAutoHideTimer?.invalidate()
        toolbarAutoHideTimer = nil
        keepaliveTimer?.invalidate()
        keepaliveTimer = nil
        rttPingTimer?.invalidate()
        rttPingTimer = nil
        audioPopover?.performClose(nil)
        orientPopover?.performClose(nil)
        settingsPopover?.performClose(nil)
        fileExplorer?.close()
        fileExplorer = nil
        errReadingHandle?.readabilityHandler = nil
        errReadingHandle = nil

        micRecorder?.stop()
        micRecorder = nil
        gamepadBridge.stop()
        audioReceiver?.stop()
        audioReceiver = nil

        if !watchOnlyMulticast {
            ctrlClient?.sendStop()
            ctrlClient?.closeSocket()
        }
        ctrlClient = nil
        receiver?.stop()
        receiver = nil

        if let inPipe = bridgeStdinPipe {
            try? inPipe.fileHandleForWriting.close()
            bridgeStdinPipe = nil
        }

        portLock.lock()
        let pCtrl = forwardedCtrlPort
        let pVid = forwardedVidPort
        let pAud = forwardedAudPort
        forwardedCtrlPort = 0
        forwardedVidPort = 0
        forwardedAudPort = 0
        portLock.unlock()

        if !watchOnlyMulticast && !usedNativeBridge && !adbTarget.isEmpty {
            let target = self.adbTarget
            let portsToRemove = [pCtrl, pVid, pAud].filter { $0 > 0 }
            if !portsToRemove.isEmpty {
                DispatchQueue.global(qos: .utility).async {
                    for p in portsToRemove {
                        _ = runCommand(adbPath, ["-s", target, "forward", "--remove", "tcp:\(p)"])
                    }
                }
            }
        }

        if let proc = serverProcess, proc.isRunning {
            proc.terminate()
        }
        serverProcess = nil
        onClosed?(device.serial)
    }
}
