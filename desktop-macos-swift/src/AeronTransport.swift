import Darwin
import Foundation

// MARK: - Aeron v5.0 / v7.0 Wire Protocol Constants

let flagRetransmit: UInt8 = 0x08
let flagCodecHevc: UInt8 = 0x10
let flagCodecAv1: UInt8 = 0x20
let flagRsFec: UInt8 = 0x40
let flagCameraStream: UInt8 = 0x80

let cmdReceiverStatus: UInt32 = 23
let cmdNackIDR: UInt32 = 24
let cmdSetMulticast: UInt32 = 25
let cmdSetVideoCodec: UInt32 = 34
let cmdSetVirtualDisplay: UInt32 = 35
let cmdSetCameraStream: UInt32 = 36
let cmdGamepadEvent: UInt32 = 37
let cmdSetThermalPolicy: UInt32 = 38
let cmdSetRelayTarget: UInt32 = 39

let codecFeatureIntraRefresh: UInt32 = 0x01
let codecFeatureLowLatency: UInt32 = 0x02
let codecFeatureIdleZeroVrr: UInt32 = 0x04
let codecFeatureThermalAbr: UInt32 = 0x08
let codecFeatureRsFec: UInt32 = 0x10

let gamepadKindBtnDown: UInt32 = 0
let gamepadKindBtnUp: UInt32 = 1
let gamepadKindAxes: UInt32 = 2
let gamepadKindTriggers: UInt32 = 3

let maxRsFecPayloadSize = 2 + 1340

enum VideoCodec: Int, Codable, CaseIterable, Sendable {
    case h264 = 0
    case hevc = 1
    case av1 = 2
    case auto = 3

    var shortLabel: String {
        switch self {
        case .h264: return "H.264"
        case .hevc: return "HEVC"
        case .av1: return "AV1"
        case .auto: return "Auto"
        }
    }

    var cliArgValue: String {
        switch self {
        case .h264: return "h264"
        case .hevc: return "hevc"
        case .av1: return "av1"
        case .auto: return "auto"
        }
    }

    static func fromPacketFlags(_ flags: UInt8) -> VideoCodec {
        if (flags & flagCodecHevc) != 0 { return .hevc }
        if (flags & flagCodecAv1) != 0 { return .av1 }
        return .h264
    }
}

enum VirtualCameraMode: Int, Codable, CaseIterable, Sendable {
    case screen = 0
    case rear = 1
    case front = 2

    var shortLabel: String {
        switch self {
        case .screen: return "Screen"
        case .rear: return "Rear"
        case .front: return "Front"
        }
    }
}

let replyMagicTransportStats: UInt32 = 0x55445054 // "UDPT"

let defaultMulticastGroup = "239.255.42.1"
let defaultMulticastGroupBE: UInt32 = 0xEFFF2A01
let defaultMulticastVideoPort: UInt16 = 5600
let defaultMulticastAudioPort: UInt16 = 5601

let aeronStatusIntervalNs: UInt64 = 200_000_000   // 200ms Receiver Status SM
let aeronIdrNakDelayNs: UInt64 = 12_000_000       // >= 12ms before selective IDR NAK
let aeronIdrNakCooldownNs: UInt64 = 18_000_000    // 18ms cooldown per frameSeq
let aeronIdrNakMaxRetries: Int = 2
let aeronBurstDrainMax: Int = 32                  // Max packets drained per wake via MSG_DONTWAIT

// MARK: - IPv4 Helpers & Transport Stats (UDPT)

func parseIPv4BE(_ ip: String) -> UInt32? {
    let trimmed = ip.trimmingCharacters(in: .whitespacesAndNewlines)
    let parts = trimmed.split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count == 4 else { return nil }
    var value: UInt32 = 0
    for part in parts {
        guard !part.isEmpty, part.count <= 3, let octet = UInt32(part), octet <= 255 else {
            return nil
        }
        value = (value << 8) | octet
    }
    return value
}

func formatIPv4BE(_ addrBE: UInt32) -> String {
    let b0 = (addrBE >> 24) & 0xFF
    let b1 = (addrBE >> 16) & 0xFF
    let b2 = (addrBE >> 8) & 0xFF
    let b3 = addrBE & 0xFF
    return "\(b0).\(b1).\(b2).\(b3)"
}

func isValidMulticastIPv4(_ ip: String) -> Bool {
    guard let be = parseIPv4BE(ip) else { return false }
    let firstOctet = (be >> 24) & 0xFF
    return firstOctet >= 224 && firstOctet <= 239
}

struct AeronTransportStats: Equatable, Sendable {
    var appliedBitrateKbps: Int = 0
    var fecLevel: Int = 1 // 0 = Lean, 1 = Normal, 2 = High
    var activeCodec: Int = 0 // 0 = H.264, 1 = HEVC, 2 = AV1
    var rsFecActive: Bool = false
    var thermalThrottled: Bool = false
    var vrrIdle: Bool = false
    var virtualDisplayActive: Bool = false
    var nackRetransmits: Int = 0
    var multicastActive: Bool = false
    var mcastVPort: Int = 0
    var pacingUsPerPkt: Int = 0
    var mcastGroupIPv4BE: UInt32 = 0

    var mbps: Double {
        Double(appliedBitrateKbps) / 1000.0
    }

    var fecLabel: String {
        switch fecLevel {
        case 0: return "Lean"
        case 2: return "High"
        default: return "Norm"
        }
    }

    var codecLabel: String {
        switch activeCodec {
        case 1: return "HEVC"
        case 2: return "AV1"
        default: return "H.264"
        }
    }

    var multicastGroupString: String {
        mcastGroupIPv4BE == 0 ? defaultMulticastGroup : formatIPv4BE(mcastGroupIPv4BE)
    }

    static func fromWords(w0: UInt32, w1: UInt32, w2: UInt32, w3: UInt32) -> AeronTransportStats {
        AeronTransportStats(
            appliedBitrateKbps: Int(w0),
            fecLevel: Int(w1 & 0x03),
            activeCodec: Int((w1 >> 2) & 0x03),
            rsFecActive: (w1 & 0x10) != 0,
            thermalThrottled: (w1 & 0x20) != 0,
            vrrIdle: (w1 & 0x40) != 0,
            virtualDisplayActive: (w1 & 0x80) != 0,
            nackRetransmits: Int((w1 >> 8) & 0xFFFFFF),
            multicastActive: (w2 & 0x01) != 0,
            mcastVPort: Int((w2 >> 8) & 0xFFFF),
            pacingUsPerPkt: Int((w2 >> 24) & 0xFF),
            mcastGroupIPv4BE: w3
        )
    }

    static func parse(payload16 payload: [UInt8]) -> AeronTransportStats? {
        guard payload.count >= 16 else { return nil }
        let w0 = aeronReadUInt32BE(payload, 0)
        let w1 = aeronReadUInt32BE(payload, 4)
        let w2 = aeronReadUInt32BE(payload, 8)
        let w3 = aeronReadUInt32BE(payload, 12)
        return fromWords(w0: w0, w1: w1, w2: w2, w3: w3)
    }
}

// MARK: - DSCP QoS Helper & Relay Endpoint Parser

enum DscpSocketHelper {
    static let dscpEF: Int32 = 0xB8
    static let dscpCS4: Int32 = 0x80

    /// Configures DSCP EF (0xB8) with fallback to CS4 (0x80) via IP_TOS on AF_INET sockets.
    @discardableResult
    static func applyVideoQoS(fd: Int32) -> Bool {
        guard fd >= 0 else { return false }
        var ef = dscpEF
        if setsockopt(fd, IPPROTO_IP, IP_TOS, &ef, socklen_t(MemoryLayout<Int32>.size)) == 0 {
            return true
        }
        var cs4 = dscpCS4
        return setsockopt(fd, IPPROTO_IP, IP_TOS, &cs4, socklen_t(MemoryLayout<Int32>.size)) == 0
    }
}

struct RelayEndpoint: Equatable, Sendable {
    let host: String
    let port: UInt16
    let token: String?

    static func parse(_ raw: String) -> RelayEndpoint? {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        if s.lowercased().hasPrefix("relay://") {
            s = String(s.dropFirst(8))
        }
        var token: String?
        if let slashIdx = s.firstIndex(of: "/") {
            let tok = String(s[s.index(after: slashIdx)...]).trimmingCharacters(in: .whitespacesAndNewlines)
            if !tok.isEmpty { token = tok }
            s = String(s[..<slashIdx])
        }
        guard let hp = splitHostPort(s), hp.port > 0, hp.port <= 65535 else { return nil }
        return RelayEndpoint(host: hp.host, port: UInt16(hp.port), token: token)
    }

    func resolvedIPv4BE() -> UInt32? {
        if let direct = parseIPv4BE(host) {
            return direct
        }
        var hints = addrinfo()
        hints.ai_family = AF_INET
        hints.ai_socktype = SOCK_DGRAM
        var resPtr: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host, nil, &hints, &resPtr) == 0, let first = resPtr else {
            return nil
        }
        defer { freeaddrinfo(first) }
        if let addr = first.pointee.ai_addr, addr.pointee.sa_family == UInt8(AF_INET) {
            let sin = UnsafeRawPointer(addr).assumingMemoryBound(to: sockaddr_in.self).pointee
            return UInt32(bigEndian: sin.sin_addr.s_addr)
        }
        return nil
    }
}

// MARK: - Cauchy GF(2^8) Reed-Solomon FEC (Poly 0x11D, Gen 2)

enum ReedSolomonGF256 {
    static let primitivePoly = 0x11D
    static let generator = 2
    static let maxDataShards = 250
    static let maxFecShards = 4

    private static let tables: (exp: [UInt8], log: [UInt8], mulTable: [UInt8]) = {
        var exp = [UInt8](repeating: 0, count: 512)
        var log = [UInt8](repeating: 0, count: 256)
        var x = 1
        for i in 0..<255 {
            exp[i] = UInt8(x)
            log[x] = UInt8(i)
            x <<= 1
            if (x & 0x100) != 0 {
                x ^= primitivePoly
            }
        }
        for i in 255..<512 {
            exp[i] = exp[i - 255]
        }
        var mulTable = [UInt8](repeating: 0, count: 256 * 256)
        for a in 1..<256 {
            let la = Int(log[a])
            let row = a << 8
            for b in 1..<256 {
                mulTable[row | b] = exp[la + Int(log[b])]
            }
        }
        return (exp, log, mulTable)
    }()

    @inline(__always)
    static func gfMul(_ a: UInt8, _ b: UInt8) -> UInt8 {
        tables.mulTable[(Int(a) << 8) | Int(b)]
    }

    @inline(__always)
    static func gfInv(_ a: UInt8) -> UInt8 {
        guard a != 0 else { return 0 }
        return tables.exp[255 - Int(tables.log[Int(a)])]
    }

    @inline(__always)
    static func cauchyCoeff(parityIdx p: Int, dataIdx d: Int) -> UInt8 {
        gfInv(UInt8(p ^ (4 + d)))
    }

    /// Encodes `dataShards` (1...250) into `fecCount` (1...4) parity payloads `[hi(len), lo(len), ...bytes]`.
    /// Returns nil when `dataShards.count > 250` so caller falls back to legacy XOR FEC.
    static func encode(dataShards: [[UInt8]], fecCount: Int) -> [[UInt8]]? {
        let dataCount = dataShards.count
        guard dataCount >= 1, dataCount <= maxDataShards,
              fecCount >= 1, fecCount <= maxFecShards else {
            return nil
        }
        var maxDataLen = 0
        for shard in dataShards {
            if shard.count > maxDataLen { maxDataLen = shard.count }
        }
        let mul = tables.mulTable
        var out: [[UInt8]] = []
        out.reserveCapacity(fecCount)
        for p in 0..<fecCount {
            var parity = [UInt8](repeating: 0, count: 2 + maxDataLen)
            for d in 0..<dataCount {
                let cRow = Int(cauchyCoeff(parityIdx: p, dataIdx: d)) << 8
                let shard = dataShards[d]
                let len = shard.count
                parity[0] ^= mul[cRow | ((len >> 8) & 0xFF)]
                parity[1] ^= mul[cRow | (len & 0xFF)]
                for b in 0..<len {
                    parity[2 + b] ^= mul[cRow | Int(shard[b])]
                }
            }
            out.append(parity)
        }
        return out
    }

    /// Inverts a `k x k` submatrix over GF(2^8) via Gauss-Jordan elimination.
    static func invertMatrix(_ matrix: [[UInt8]]) -> [[UInt8]]? {
        let k = matrix.count
        guard k > 0 else { return nil }
        var a = matrix
        var inv = [[UInt8]](repeating: [UInt8](repeating: 0, count: k), count: k)
        for i in 0..<k { inv[i][i] = 1 }

        for col in 0..<k {
            var pivotRow = -1
            for r in col..<k where a[r][col] != 0 {
                pivotRow = r
                break
            }
            guard pivotRow >= 0 else { return nil }
            if pivotRow != col {
                a.swapAt(col, pivotRow)
                inv.swapAt(col, pivotRow)
            }
            let pivotInv = gfInv(a[col][col])
            if pivotInv != 1 {
                let pRow = Int(pivotInv) << 8
                for c in 0..<k {
                    a[col][c] = tables.mulTable[pRow | Int(a[col][c])]
                    inv[col][c] = tables.mulTable[pRow | Int(inv[col][c])]
                }
            }
            for r in 0..<k where r != col {
                let factor = a[r][col]
                if factor != 0 {
                    let fRow = Int(factor) << 8
                    for c in 0..<k {
                        a[r][c] ^= tables.mulTable[fRow | Int(a[col][c])]
                        inv[r][c] ^= tables.mulTable[fRow | Int(inv[col][c])]
                    }
                }
            }
        }
        return inv
    }

    /// Recovers 1...fecCount missing shards in `dataShards` (with original variable byte lengths).
    static func decode(
        dataShards: inout [[UInt8]?],
        fecCount: Int,
        parityShards: [(parityIdx: Int, payload: [UInt8])],
        maxChunkLen: Int = 1340
    ) -> Bool {
        let dataCount = dataShards.count
        guard dataCount >= 1, dataCount <= maxDataShards,
              fecCount >= 1, fecCount <= maxFecShards else {
            return false
        }
        var missing: [Int] = []
        for i in 0..<dataCount where dataShards[i] == nil {
            missing.append(i)
        }
        let k = missing.count
        if k == 0 { return true }
        guard k <= fecCount else { return false }

        var chosenParities: [(parityIdx: Int, payload: [UInt8])] = []
        var seenP = Set<Int>()
        for entry in parityShards where entry.parityIdx >= 0 && entry.parityIdx < fecCount && entry.payload.count >= 2 {
            if seenP.insert(entry.parityIdx).inserted {
                chosenParities.append(entry)
                if chosenParities.count == k { break }
            }
        }
        guard chosenParities.count == k else { return false }

        var cauchySub = [[UInt8]](repeating: [UInt8](repeating: 0, count: k), count: k)
        for r in 0..<k {
            for c in 0..<k {
                cauchySub[r][c] = cauchyCoeff(parityIdx: chosenParities[r].parityIdx, dataIdx: missing[c])
            }
        }
        guard let invA = invertMatrix(cauchySub) else { return false }

        let mul = tables.mulTable
        var rhsHi = [UInt8](repeating: 0, count: k)
        var rhsLo = [UInt8](repeating: 0, count: k)
        for r in 0..<k {
            let pIdx = chosenParities[r].parityIdx
            rhsHi[r] = chosenParities[r].payload[0]
            rhsLo[r] = chosenParities[r].payload[1]
            for d in 0..<dataCount {
                guard let shard = dataShards[d] else { continue }
                let cRow = Int(cauchyCoeff(parityIdx: pIdx, dataIdx: d)) << 8
                rhsHi[r] ^= mul[cRow | ((shard.count >> 8) & 0xFF)]
                rhsLo[r] ^= mul[cRow | (shard.count & 0xFF)]
            }
        }

        var recLens = [Int](repeating: 0, count: k)
        var maxRecLen = 0
        for c in 0..<k {
            var hi: UInt8 = 0
            var lo: UInt8 = 0
            for r in 0..<k {
                let aRow = Int(invA[c][r]) << 8
                hi ^= mul[aRow | Int(rhsHi[r])]
                lo ^= mul[aRow | Int(rhsLo[r])]
            }
            let len = (Int(hi) << 8) | Int(lo)
            guard len > 0, len <= maxChunkLen else { return false }
            recLens[c] = len
            if len > maxRecLen { maxRecLen = len }
        }

        var rhsRows = [[UInt8]](repeating: [UInt8](repeating: 0, count: maxRecLen), count: k)
        for r in 0..<k {
            let pIdx = chosenParities[r].parityIdx
            let payload = chosenParities[r].payload
            let copyCap = min(maxRecLen, payload.count - 2)
            for b in 0..<copyCap {
                rhsRows[r][b] = payload[2 + b]
            }
            for d in 0..<dataCount {
                guard let shard = dataShards[d] else { continue }
                let cRow = Int(cauchyCoeff(parityIdx: pIdx, dataIdx: d)) << 8
                let limit = min(shard.count, maxRecLen)
                for b in 0..<limit {
                    rhsRows[r][b] ^= mul[cRow | Int(shard[b])]
                }
            }
        }

        for c in 0..<k {
            let tLen = recLens[c]
            var recovered = [UInt8](repeating: 0, count: tLen)
            for r in 0..<k {
                let coeff = invA[c][r]
                if coeff != 0 {
                    let aRow = Int(coeff) << 8
                    for b in 0..<tLen {
                        recovered[b] ^= mul[aRow | Int(rhsRows[r][b])]
                    }
                }
            }
            dataShards[missing[c]] = recovered
        }
        return true
    }

    /// Low-overhead in-place Gaussian elimination recovery directly inside `VideoReassemblySlot`.
    static func decodeSlotInPlace(
        dataCount: Int,
        fecCount: Int,
        maxChunkSize: Int,
        maxFecPayload: Int,
        dataBuf: inout [UInt8],
        chunkLens: inout [UInt16],
        chunkPresent: inout [UInt8],
        fecBuf: [UInt8],
        fecRawLens: [UInt16],
        fecPresentMask: UInt8
    ) -> Int? {
        guard dataCount >= 1, dataCount <= maxDataShards,
              fecCount >= 1, fecCount <= maxFecShards else {
            return nil
        }

        var missing: [Int] = []
        missing.reserveCapacity(fecCount)
        for i in 0..<dataCount where chunkPresent[i] == 0 {
            missing.append(i)
            if missing.count > fecCount { return nil }
        }
        let k = missing.count
        if k == 0 { return 0 }

        var chosenP: [Int] = []
        chosenP.reserveCapacity(k)
        for p in 0..<fecCount where (fecPresentMask & UInt8(1 << p)) != 0 {
            if Int(fecRawLens[p]) >= 2 {
                chosenP.append(p)
                if chosenP.count == k { break }
            }
        }
        guard chosenP.count == k else { return nil }

        var cauchySub = [[UInt8]](repeating: [UInt8](repeating: 0, count: k), count: k)
        for r in 0..<k {
            for c in 0..<k {
                cauchySub[r][c] = cauchyCoeff(parityIdx: chosenP[r], dataIdx: missing[c])
            }
        }
        guard let invA = invertMatrix(cauchySub) else { return nil }

        let mul = tables.mulTable
        var rhsHi = [UInt8](repeating: 0, count: k)
        var rhsLo = [UInt8](repeating: 0, count: k)
        for r in 0..<k {
            let p = chosenP[r]
            let fOff = p * maxFecPayload
            rhsHi[r] = fecBuf[fOff]
            rhsLo[r] = fecBuf[fOff + 1]
            for d in 0..<dataCount where chunkPresent[d] != 0 {
                let cRow = Int(cauchyCoeff(parityIdx: p, dataIdx: d)) << 8
                let dLen = Int(chunkLens[d])
                rhsHi[r] ^= mul[cRow | ((dLen >> 8) & 0xFF)]
                rhsLo[r] ^= mul[cRow | (dLen & 0xFF)]
            }
        }

        var recLens = [Int](repeating: 0, count: k)
        var maxRecLen = 0
        for c in 0..<k {
            var hi: UInt8 = 0
            var lo: UInt8 = 0
            for r in 0..<k {
                let aRow = Int(invA[c][r]) << 8
                hi ^= mul[aRow | Int(rhsHi[r])]
                lo ^= mul[aRow | Int(rhsLo[r])]
            }
            let len = (Int(hi) << 8) | Int(lo)
            guard len > 0, len <= maxChunkSize else { return nil }
            recLens[c] = len
            if len > maxRecLen { maxRecLen = len }
        }

        var rhsRows = [UInt8](repeating: 0, count: k * maxRecLen)
        rhsRows.withUnsafeMutableBufferPointer { rhsRaw in
            dataBuf.withUnsafeBufferPointer { dataRaw in
                fecBuf.withUnsafeBufferPointer { fecRaw in
                    guard let rhsBase = rhsRaw.baseAddress,
                          let dataBase = dataRaw.baseAddress,
                          let fecBase = fecRaw.baseAddress else { return }
                    for r in 0..<k {
                        let p = chosenP[r]
                        let rBase = rhsBase + (r * maxRecLen)
                        let fStart = p * maxFecPayload + 2
                        let copyCap = min(maxRecLen, Int(fecRawLens[p]) - 2)
                        if copyCap > 0 {
                            memcpy(rBase, fecBase + fStart, copyCap)
                        }
                        for d in 0..<dataCount where chunkPresent[d] != 0 {
                            let cRow = Int(cauchyCoeff(parityIdx: p, dataIdx: d)) << 8
                            let limit = min(Int(chunkLens[d]), maxRecLen)
                            let dPtr = dataBase + (d * maxChunkSize)
                            for b in 0..<limit {
                                rBase[b] ^= mul[cRow | Int(dPtr[b])]
                            }
                        }
                    }
                }
            }
        }

        dataBuf.withUnsafeMutableBufferPointer { dstRaw in
            rhsRows.withUnsafeBufferPointer { rhsRaw in
                guard let dstBase = dstRaw.baseAddress, let rhsBase = rhsRaw.baseAddress else { return }
                for c in 0..<k {
                    let mIdx = missing[c]
                    let tLen = recLens[c]
                    let dstPtr = dstBase + (mIdx * maxChunkSize)
                    memset(dstPtr, 0, tLen)
                    for r in 0..<k {
                        let coeff = invA[c][r]
                        if coeff != 0 {
                            let aRow = Int(coeff) << 8
                            let rPtr = rhsBase + (r * maxRecLen)
                            for b in 0..<tLen {
                                dstPtr[b] ^= mul[aRow | Int(rPtr[b])]
                            }
                        }
                    }
                }
            }
        }

        for c in 0..<k {
            let mIdx = missing[c]
            chunkLens[mIdx] = UInt16(recLens[c])
            chunkPresent[mIdx] = 1
        }
        return k
    }
}

// MARK: - Multicast UDP Socket Helper (SO_REUSEADDR + SO_REUSEPORT + IP_ADD_MEMBERSHIP)

enum MulticastSocketHelper {
    static func preferredLanIPv4(hintTargetIP: String = "") -> String {
        if !hintTargetIP.isEmpty {
            let resolved = localIPv4ForTarget(hintTargetIP)
            if resolved != "127.0.0.1" {
                return resolved
            }
        }

        var en0IP: String?
        var anyEnIP: String?
        var otherLanIP: String?
        var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
        if getifaddrs(&ifaddrPtr) == 0, let firstAddr = ifaddrPtr {
            defer { freeifaddrs(firstAddr) }
            var ptr: UnsafeMutablePointer<ifaddrs>? = firstAddr
            while let current = ptr {
                let flags = Int32(current.pointee.ifa_flags)
                if (flags & IFF_UP) != 0 && (flags & IFF_LOOPBACK) == 0 && (flags & IFF_MULTICAST) != 0,
                   let addr = current.pointee.ifa_addr,
                   addr.pointee.sa_family == UInt8(AF_INET) {
                    var sin = UnsafeRawPointer(addr).assumingMemoryBound(to: sockaddr_in.self).pointee
                    var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    if inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                        let ip = String(cString: buf)
                        let name = String(cString: current.pointee.ifa_name)
                        if !ip.isEmpty && ip != "0.0.0.0" && !ip.hasPrefix("169.254.") {
                            if name == "en0" && en0IP == nil {
                                en0IP = ip
                            } else if name.hasPrefix("en") && anyEnIP == nil {
                                anyEnIP = ip
                            } else if !name.hasPrefix("utun") && !name.hasPrefix("awdl") && !name.hasPrefix("llw") && otherLanIP == nil {
                                otherLanIP = ip
                            }
                        }
                    }
                }
                ptr = current.pointee.ifa_next
            }
        }

        if let en0IP { return en0IP }
        if let anyEnIP { return anyEnIP }
        if let otherLanIP { return otherLanIP }
        return localIPv4ForTarget("")
    }

    static func bindMulticastUDP(
        groupIP: String,
        port: UInt16,
        ifaceIP: String = "",
        rcvBufBytes: Int32 = 4 * 1024 * 1024
    ) -> Int32? {
        guard isValidMulticastIPv4(groupIP) else { return nil }

        let fd = socket(AF_INET, SOCK_DGRAM, 0)
        guard fd >= 0 else { return nil }
        DscpSocketHelper.applyVideoQoS(fd: fd)

        var yes: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &yes, socklen_t(MemoryLayout<Int32>.size))

        let requestedBuf = max(Int32(64 * 1024), rcvBufBytes)
        let twoMB: Int32 = 2 * 1024 * 1024
        let oneMB: Int32 = 1024 * 1024
        let halfMB: Int32 = 512 * 1024
        let bufCandidates: [Int32] = [requestedBuf, min(requestedBuf, twoMB), oneMB, halfMB]
        for sz in bufCandidates {
            var rcvBuf = sz
            if setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size)) == 0 {
                break
            }
        }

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

        var mreq = ip_mreq()
        let validGroup = groupIP.withCString { cstr in
            inet_pton(AF_INET, cstr, &mreq.imr_multiaddr)
        }
        guard validGroup == 1 else {
            Darwin.close(fd)
            return nil
        }

        var joined = false
        let resolvedIface = ifaceIP.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? preferredLanIPv4()
            : ifaceIP.trimmingCharacters(in: .whitespacesAndNewlines)

        if !resolvedIface.isEmpty && resolvedIface != "0.0.0.0" && resolvedIface != "127.0.0.1" {
            if resolvedIface.withCString({ inet_pton(AF_INET, $0, &mreq.imr_interface) }) == 1 {
                if setsockopt(fd, IPPROTO_IP, IP_ADD_MEMBERSHIP, &mreq, socklen_t(MemoryLayout<ip_mreq>.size)) == 0 {
                    joined = true
                }
            }
        }

        if !joined {
            mreq.imr_interface = in_addr(s_addr: INADDR_ANY)
            if setsockopt(fd, IPPROTO_IP, IP_ADD_MEMBERSHIP, &mreq, socklen_t(MemoryLayout<ip_mreq>.size)) == 0 {
                joined = true
            }
        }

        if !joined {
            var loAddr = in_addr()
            if "127.0.0.1".withCString({ inet_pton(AF_INET, $0, &loAddr) }) == 1 {
                mreq.imr_interface = loAddr
                if setsockopt(fd, IPPROTO_IP, IP_ADD_MEMBERSHIP, &mreq, socklen_t(MemoryLayout<ip_mreq>.size)) == 0 {
                    joined = true
                }
            }
        }

        guard joined else {
            Darwin.close(fd)
            return nil
        }
        return fd
    }
}

private func aeronReadUInt32BE(_ b: [UInt8], _ off: Int) -> UInt32 {
    (UInt32(b[off]) << 24) | (UInt32(b[off + 1]) << 16) | (UInt32(b[off + 2]) << 8) | UInt32(b[off + 3])
}

// MARK: - Aeron v5.0 Self-Check

func runAeronV5SelfCheck() -> Bool {
    // 1. IPv4 BE conversion & UDPT transport stats parsing
    guard parseIPv4BE(defaultMulticastGroup) == defaultMulticastGroupBE,
          formatIPv4BE(defaultMulticastGroupBE) == defaultMulticastGroup,
          parseIPv4BE("999.1.2.3") == nil,
          isValidMulticastIPv4(defaultMulticastGroup),
          !isValidMulticastIPv4("10.0.0.1") else {
        return false
    }

    let w0: UInt32 = 8500
    let w1: UInt32 = 2 | (42 << 8) // fecLevel=2 (High), nackRetransmits=42
    let w2: UInt32 = 1 | (5600 << 8) | (19 << 24) // multicastActive=true, mcastVPort=5600, pacingUsPerPkt=19
    let w3: UInt32 = defaultMulticastGroupBE
    let udptPayload: [UInt8] = [
        UInt8((w0 >> 24) & 0xFF), UInt8((w0 >> 16) & 0xFF), UInt8((w0 >> 8) & 0xFF), UInt8(w0 & 0xFF),
        UInt8((w1 >> 24) & 0xFF), UInt8((w1 >> 16) & 0xFF), UInt8((w1 >> 8) & 0xFF), UInt8(w1 & 0xFF),
        UInt8((w2 >> 24) & 0xFF), UInt8((w2 >> 16) & 0xFF), UInt8((w2 >> 8) & 0xFF), UInt8(w2 & 0xFF),
        UInt8((w3 >> 24) & 0xFF), UInt8((w3 >> 16) & 0xFF), UInt8((w3 >> 8) & 0xFF), UInt8(w3 & 0xFF),
    ]
    guard let stats = AeronTransportStats.parse(payload16: udptPayload),
          stats == AeronTransportStats.fromWords(w0: w0, w1: w1, w2: w2, w3: w3),
          stats.appliedBitrateKbps == 8500,
          stats.fecLevel == 2,
          stats.nackRetransmits == 42,
          stats.multicastActive,
          stats.mcastVPort == 5600,
          stats.pacingUsPerPkt == 19,
          stats.mcastGroupIPv4BE == defaultMulticastGroupBE,
          stats.multicastGroupString == defaultMulticastGroup else {
        return false
    }

    // 2. Command serialization (24B BE each: cmd 23 / 24 / 25)
    let p1Status: UInt32 = UInt32(15) | (UInt32(120) << 16) // loss=15 permille, fec=120 permille
    let p2Status: UInt32 = UInt32(28) | (UInt32(34) << 16)  // jitter=28ms, rtt=34ms
    let p3Status: UInt32 = UInt32(3) | (UInt32(1) << 16)    // nackDelta=3, adaptiveEnabled=1
    let p3Multicast: UInt32 = UInt32(5600) | (UInt32(5601) << 16)
    let cmds = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 11, cmd: cmdReceiverStatus, p1: p1Status, p2: p2Status, p3: p3Status),
        ControlEvent(seq: 12, cmd: cmdNackIDR, p1: 77, p2: 1, p3: 0x0000_0005),
        ControlEvent(seq: 13, cmd: cmdSetMulticast, p1: 1, p2: defaultMulticastGroupBE, p3: p3Multicast),
    ])
    var txBuf = [UInt8](repeating: 0, count: 128)
    let txLen = ControlEventRing.serialize(cmds, into: &txBuf)
    guard txLen == 72,
          aeronReadUInt32BE(txBuf, 0) == udpMagicCtrl,
          aeronReadUInt32BE(txBuf, 8) == cmdReceiverStatus,
          aeronReadUInt32BE(txBuf, 12) == p1Status,
          aeronReadUInt32BE(txBuf, 16) == p2Status,
          aeronReadUInt32BE(txBuf, 20) == p3Status,
          aeronReadUInt32BE(txBuf, 32) == cmdNackIDR,
          aeronReadUInt32BE(txBuf, 36) == 77,
          aeronReadUInt32BE(txBuf, 40) == 1,
          aeronReadUInt32BE(txBuf, 44) == 0x0000_0005,
          aeronReadUInt32BE(txBuf, 56) == cmdSetMulticast,
          aeronReadUInt32BE(txBuf, 60) == 1,
          aeronReadUInt32BE(txBuf, 64) == defaultMulticastGroupBE,
          aeronReadUInt32BE(txBuf, 68) == (5600 | (5601 << 16)) else {
        return false
    }

    // 3. Selective IDR NAK bitmap, cooldown/max-retries, and FLAG_RETRANSMIT recovery
    func makeTestPkt(seq: UInt32, fragIdx: UInt16, dataCount: UInt16, flags: UInt8, fecCount: UInt8, payloadLen: UInt16, body: [UInt8]) -> [UInt8] {
        var pkt = [UInt8](repeating: 0, count: headerSize + body.count)
        func putU32(_ v: UInt32, at off: Int) {
            pkt[off] = UInt8((v >> 24) & 0xFF)
            pkt[off + 1] = UInt8((v >> 16) & 0xFF)
            pkt[off + 2] = UInt8((v >> 8) & 0xFF)
            pkt[off + 3] = UInt8(v & 0xFF)
        }
        func putU16(_ v: UInt16, at off: Int) {
            pkt[off] = UInt8((v >> 8) & 0xFF)
            pkt[off + 1] = UInt8(v & 0xFF)
        }
        putU32(udpMagicVideo, at: 0)
        putU32(seq, at: 4)
        putU16(fragIdx, at: 8)
        putU16(dataCount, at: 10)
        pkt[12] = flags
        pkt[13] = (fecCount & 0x0F) << 4
        putU16(payloadLen, at: 14)
        putU16(1440, at: 16)
        putU16(2960, at: 18)
        for i in 0..<body.count {
            pkt[headerSize + i] = body[i]
        }
        return pkt
    }

    guard let rx = UDPVideoReceiver(bindSocket: false) else { return false }
    var emittedFrames = 0
    var nackCalls: [(seq: UInt32, base: UInt32, mask: UInt32)] = []
    var statusReports: [(loss: Int, fec: Int, jitter: Int, nackDelta: Int)] = []

    rx.onSampleBuffer = { _, _, _ in
        emittedFrames += 1
    }
    rx.onNackIDR = { seq, base, mask in
        nackCalls.append((seq: seq, base: base, mask: mask))
    }
    rx.onStatusReport = { loss, fec, jitter, nackDelta in
        statusReports.append((loss: loss, fec: fec, jitter: jitter, nackDelta: nackDelta))
    }

    // Build 4-chunk IDR (chunks 0..3) where chunks 1 & 3 are in the same FEC group (fecCount=2)
    let sps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x80, 0x0A, 0xDA, 0x03, 0xA0, 0x3C, 0x68, 0x06, 0xD0, 0xA1, 0x35]
    let pps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x06, 0xE2]
    let idr: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21, 0xA0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77]
    let c0 = sps
    let c1 = pps
    let c2 = Array(idr.prefix(8))
    let c3 = Array(idr.dropFirst(8))

    var tNs: UInt64 = 10_000_000_000
    let idrFlags = flagConfig | flagKeyFrame
    // Feed chunks 0 and 2 (drop chunks 1 and 3, both in FEC group 1 -> XOR FEC cannot recover!)
    rx.feedRawPacketForTest(makeTestPkt(seq: 1, fragIdx: 0, dataCount: 4, flags: idrFlags, fecCount: 2, payloadLen: UInt16(c0.count), body: c0), nowNs: tNs)
    rx.feedRawPacketForTest(makeTestPkt(seq: 1, fragIdx: 2, dataCount: 4, flags: idrFlags, fecCount: 2, payloadLen: UInt16(c2.count), body: c2), nowNs: tNs)
    // Not yet >= 12ms and last chunk hasn't arrived -> no NAK yet
    guard nackCalls.isEmpty else { return false }

    // Advance 13ms -> Selective IDR NAK #1 must fire with base=1, mask=0b0101 (chunks 1 and 3)
    tNs += 13_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard nackCalls.count == 1,
          nackCalls[0].seq == 1,
          nackCalls[0].base == 1,
          nackCalls[0].mask == 0b0101 else {
        return false
    }

    // Advance 10ms (< 18ms cooldown) -> still 1 NAK
    tNs += 10_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard nackCalls.count == 1 else { return false }

    // Advance +10ms (total 20ms >= 18ms cooldown) -> retry #2 fires
    tNs += 10_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard nackCalls.count == 2 else { return false }

    // Advance +25ms (>= 18ms cooldown again) -> max 2 retries enforces NO 3rd NAK!
    tNs += 25_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard nackCalls.count == 2 else { return false }

    // Feed retransmitted chunks 1 & 3 marked with flagRetransmit -> recovers IDR and increments nackRecovered!
    tNs += 2_000_000
    rx.feedRawPacketForTest(makeTestPkt(seq: 1, fragIdx: 1, dataCount: 4, flags: idrFlags | flagRetransmit, fecCount: 2, payloadLen: UInt16(c1.count), body: c1), nowNs: tNs)
    rx.feedRawPacketForTest(makeTestPkt(seq: 1, fragIdx: 3, dataCount: 4, flags: idrFlags | flagRetransmit, fecCount: 2, payloadLen: UInt16(c3.count), body: c3), nowNs: tNs)
    guard emittedFrames == 1, rx.nackRecoveredTotal == 1 else {
        return false
    }

    // Also test FEC/last-chunk immediate NAK trigger when >=2 chunks missing in same group on a fresh IDR (seq 2)
    tNs += 16_000_000
    rx.feedRawPacketForTest(makeTestPkt(seq: 2, fragIdx: 1, dataCount: 4, flags: idrFlags, fecCount: 2, payloadLen: UInt16(c1.count), body: c1), nowNs: tNs)
    rx.feedRawPacketForTest(makeTestPkt(seq: 2, fragIdx: 3, dataCount: 4, flags: idrFlags, fecCount: 2, payloadLen: UInt16(c3.count), body: c3), nowNs: tNs)
    guard nackCalls.count == 3,
          nackCalls[2].seq == 2,
          nackCalls[2].base == 0,
          nackCalls[2].mask == 0b0101 else {
        fputs("AeronV5SelfCheck: immediate NAK mismatch count=\(nackCalls.count)\n", stderr)
        return false
    }
    // Recover seq 2 with retransmits so seq advances cleanly
    rx.feedRawPacketForTest(makeTestPkt(seq: 2, fragIdx: 0, dataCount: 4, flags: idrFlags | flagRetransmit, fecCount: 2, payloadLen: UInt16(c0.count), body: c0), nowNs: tNs)
    rx.feedRawPacketForTest(makeTestPkt(seq: 2, fragIdx: 2, dataCount: 4, flags: idrFlags | flagRetransmit, fecCount: 2, payloadLen: UInt16(c2.count), body: c2), nowNs: tNs)
    guard emittedFrames == 2, rx.nackRecoveredTotal == 2 else {
        fputs("AeronV5SelfCheck: seq2 retransmit recovery failed emitted=\(emittedFrames) nackRec=\(rx.nackRecoveredTotal)\n", stderr)
        return false
    }

    // 4. Verify 200ms onStatusReport + EWMA jitter + FEC permille + nackDelta (within same 200ms window starting at 10_000_000_000)
    // tNs is now at +76ms from window start; add 116ms of jittery P-frames (+16+42+12+46 = +116ms -> +192ms),
    // plus 1 FEC-recovered P-frame at +196ms, then cross 200ms at +212ms.
    let pSlice: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x41, 0x9A, 0x22, 0x11]
    let intervalsNs: [UInt64] = [16_000_000, 42_000_000, 12_000_000, 46_000_000]
    var seqNum: UInt32 = 3
    for dt in intervalsNs {
        tNs += dt
        rx.feedRawPacketForTest(makeTestPkt(seq: seqNum, fragIdx: 0, dataCount: 1, flags: 0, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice), nowNs: tNs)
        seqNum += 1
    }
    // Feed 1 FEC-recovered P-frame (data chunk 0 dropped, FEC0 arrives) at +196ms
    tNs += 4_000_000
    rx.feedRawPacketForTest(makeTestPkt(seq: seqNum, fragIdx: 1, dataCount: 1, flags: flagFEC, fecCount: 1, payloadLen: UInt16(pSlice.count), body: pSlice), nowNs: tNs)
    // Cross 200ms mark (+212ms) to trigger status report
    tNs += 16_000_000
    rx.feedRawPacketForTest([], nowNs: tNs)
    guard let report = statusReports.last,
          report.fec > 0,
          report.jitter > 0,
          report.nackDelta >= 1 else {
        fputs("AeronV5SelfCheck: statusReport failed reports=\(statusReports)\n", stderr)
        return false
    }

    // 5. Verify backward-compatible MirrorPreferences decode
    let v4Json = #"{"engine":"udp","turnScreenOff":true,"smoothMode":false,"alwaysOnTop":true,"enableAudio":true}"#
    guard let v4Data = v4Json.data(using: .utf8),
          let decodedPrefs = try? JSONDecoder().decode(MirrorPreferences.self, from: v4Data),
          decodedPrefs.adaptiveBitrate == true,
          decodedPrefs.multicastEnabled == false,
          decodedPrefs.multicastGroup == defaultMulticastGroup,
          decodedPrefs.multicastVideoPort == Int(defaultMulticastVideoPort),
          decodedPrefs.multicastAudioPort == Int(defaultMulticastAudioPort) else {
        return false
    }

    // 6. Verify MulticastSocketHelper socket bind + DSCP IP_TOS QoS
    guard let mcastFD = MulticastSocketHelper.bindMulticastUDP(
        groupIP: defaultMulticastGroup,
        port: 0,
        ifaceIP: MulticastSocketHelper.preferredLanIPv4(),
        rcvBufBytes: 512 * 1024
    ) else {
        return false
    }
    var boundAddr = sockaddr_in()
    var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
    let gsRes = withUnsafeMutablePointer(to: &boundAddr) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
            getsockname(mcastFD, sockPtr, &boundLen)
        }
    }
    let qosApplied = DscpSocketHelper.applyVideoQoS(fd: mcastFD)
    Darwin.close(mcastFD)
    guard gsRes == 0, UInt16(bigEndian: boundAddr.sin_port) > 0, qosApplied else {
        return false
    }

    // 7. Verify v7.0 UDPT bit-unpacking (activeCodec, rsFecActive, thermalThrottled, vrrIdle, virtualDisplayActive)
    let v7W1: UInt32 = 1 // fecLevel=1
        | (1 << 2)       // activeCodec=HEVC
        | 0x10           // rsFecActive
        | 0x20           // thermalThrottled
        | 0x40           // vrrIdle
        | 0x80           // virtualDisplayActive
        | (99 << 8)      // nackRetransmits=99
    let v7Stats = AeronTransportStats.fromWords(w0: 12000, w1: v7W1, w2: 0, w3: 0)
    guard v7Stats.fecLevel == 1,
          v7Stats.activeCodec == 1,
          v7Stats.codecLabel == "HEVC",
          v7Stats.rsFecActive,
          v7Stats.thermalThrottled,
          v7Stats.vrrIdle,
          v7Stats.virtualDisplayActive,
          v7Stats.nackRetransmits == 99 else {
        fputs("AeronV5SelfCheck: v7 UDPT stats bit-unpack mismatch\n", stderr)
        return false
    }

    // 8. Verify Cauchy GF(2^8) Reed-Solomon FEC (1..4 consecutive burst losses + short tail + >250 XOR fallback)
    func verifyRSCase(lengths: [Int], fecCount: Int, dropIndices: [Int]) -> Bool {
        var shards: [[UInt8]] = []
        for (idx, len) in lengths.enumerated() {
            var s = [UInt8](repeating: 0, count: len)
            for b in 0..<len {
                s[b] = UInt8((b * 29 + idx * 13 + 5) & 0xFF)
            }
            shards.append(s)
        }
        guard let parities = ReedSolomonGF256.encode(dataShards: shards, fecCount: fecCount),
              parities.count == fecCount else {
            return false
        }
        let dropSet = Set(dropIndices)
        var partial: [[UInt8]?] = shards.enumerated().map { dropSet.contains($0.offset) ? nil : $0.element }
        let parityList = parities.enumerated().map { (parityIdx: $0.offset, payload: $0.element) }
        guard ReedSolomonGF256.decode(dataShards: &partial, fecCount: fecCount, parityShards: parityList) else {
            return false
        }
        for i in 0..<shards.count {
            guard partial[i] == shards[i] else { return false }
        }
        return true
    }

    let rsTailLens = [1340, 1340, 1340, 517]
    guard verifyRSCase(lengths: rsTailLens, fecCount: 1, dropIndices: [3]),
          verifyRSCase(lengths: rsTailLens, fecCount: 2, dropIndices: [0, 1]),
          verifyRSCase(lengths: rsTailLens, fecCount: 2, dropIndices: [2, 3]),
          verifyRSCase(lengths: [1340, 1340, 1340, 1340, 1340, 1340, 1340, 311], fecCount: 3, dropIndices: [5, 6, 7]) else {
        fputs("AeronV5SelfCheck: Cauchy RS 1..3 burst loss check failed\n", stderr)
        return false
    }
    let rs16Lens = [Int](repeating: 1340, count: 15) + [433]
    guard verifyRSCase(lengths: rs16Lens, fecCount: 4, dropIndices: [0, 1, 2, 3]),
          verifyRSCase(lengths: rs16Lens, fecCount: 4, dropIndices: [6, 7, 8, 9]),
          verifyRSCase(lengths: rs16Lens, fecCount: 4, dropIndices: [12, 13, 14, 15]) else {
        fputs("AeronV5SelfCheck: Cauchy RS 4 burst loss + short tail check failed\n", stderr)
        return false
    }
    let tooManyShards = [[UInt8]](repeating: [1, 2, 3], count: 251)
    guard ReedSolomonGF256.encode(dataShards: tooManyShards, fecCount: 2) == nil else {
        fputs("AeronV5SelfCheck: expected XOR fallback nil when dataCount > 250\n", stderr)
        return false
    }

    // 9. Verify UDPVideoReceiver RS-FEC end-to-end packet recovery (16 shards, 4 consecutive drops incl. short tail, payloadLen=1342)
    guard let rsRx = UDPVideoReceiver(bindSocket: false) else { return false }
    var rsDelivered: [[UInt8]] = []
    rsRx.onSampleBuffer = { _, _, _ in }
    // Assemble synthetic 16-shard H.264 IDR frame with RS-FEC (fecCount=4)
    let rsSps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x80, 0x0A, 0xDA, 0x03, 0xA0, 0x3C, 0x68, 0x06, 0xD0, 0xA1, 0x35]
    let rsPps: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x06, 0xE2]
    let rsIdrHead: [UInt8] = [0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21]
    var fullIdrFrame = rsSps + rsPps + rsIdrHead
    while fullIdrFrame.count < 15 * 1340 + 433 {
        fullIdrFrame.append(UInt8((fullIdrFrame.count * 7 + 3) & 0xFF))
    }
    var rsFrameShards: [[UInt8]] = []
    var offset = 0
    while offset < fullIdrFrame.count {
        let end = min(fullIdrFrame.count, offset + 1340)
        rsFrameShards.append(Array(fullIdrFrame[offset..<end]))
        offset = end
    }
    guard rsFrameShards.count == 16,
          let rsParities = ReedSolomonGF256.encode(dataShards: rsFrameShards, fecCount: 4) else {
        return false
    }
    let rsFlags = flagConfig | flagKeyFrame | flagRsFec
    let rsDrop = Set([12, 13, 14, 15])
    let rsNow: UInt64 = 20_000_000_000
    for idx in 0..<rsFrameShards.count where !rsDrop.contains(idx) {
        let chunk = rsFrameShards[idx]
        rsRx.feedRawPacketForTest(
            makeTestPkt(seq: 1, fragIdx: UInt16(idx), dataCount: 16, flags: rsFlags, fecCount: 4, payloadLen: UInt16(chunk.count), body: chunk),
            nowNs: rsNow
        )
    }
    for p in 0..<4 {
        let parity = rsParities[p]
        rsRx.feedRawPacketForTest(
            makeTestPkt(seq: 1, fragIdx: UInt16(16 + p), dataCount: 16, flags: rsFlags | flagFEC, fecCount: 4, payloadLen: UInt16(parity.count), body: parity),
            nowNs: rsNow
        )
    }
    _ = rsDelivered
    guard rsRx.fecRecoveredTotal == 1, rsRx.deliveredTotalCount == 1 else {
        fputs("AeronV5SelfCheck: UDPVideoReceiver RS-FEC recovery failed fec=\(rsRx.fecRecoveredTotal) deliv=\(rsRx.deliveredTotalCount)\n", stderr)
        return false
    }

    // 10. Verify v7.0 opcodes 34..39 wire serialization + RelayEndpoint parsing
    guard let relayEp = RelayEndpoint.parse("relay://192.0.2.55:7788/my-secret-token"),
          relayEp.host == "192.0.2.55",
          relayEp.port == 7788,
          relayEp.token == "my-secret-token",
          let relayIPBE = relayEp.resolvedIPv4BE(),
          formatIPv4BE(relayIPBE) == "192.0.2.55" else {
        fputs("AeronV5SelfCheck: RelayEndpoint parse failed\n", stderr)
        return false
    }
    let vdBytes = Array("1|1080|2160|420|com.android.settings".utf8)
    let v7Cmds = ContiguousArray<ControlEvent>([
        ControlEvent(seq: 1, cmd: cmdSetVideoCodec, p1: 1, p2: 0x1F, p3: 0),
        ControlEvent(seq: 2, cmd: cmdSetVirtualDisplay, p1: UInt32(vdBytes.count), p2: 0, p3: 0, textBytes: vdBytes),
        ControlEvent(seq: 3, cmd: cmdSetCameraStream, p1: 1, p2: UInt32(1280 | (720 << 16)), p3: 30),
        ControlEvent(seq: 4, cmd: cmdGamepadEvent, p1: gamepadKindAxes, p2: UInt32(bitPattern: (Int32(-16384) << 16) | (Int32(32767) & 0xFFFF)), p3: 0),
        ControlEvent(seq: 5, cmd: cmdSetThermalPolicy, p1: 400, p2: 1, p3: 0),
        ControlEvent(seq: 6, cmd: cmdSetRelayTarget, p1: relayIPBE, p2: UInt32(relayEp.port), p3: 0),
    ])
    var v7TxBuf = [UInt8](repeating: 0, count: 512)
    let v7TxLen = ControlEventRing.serialize(v7Cmds, into: &v7TxBuf)
    guard v7TxLen == (24 * 5 + 16 + vdBytes.count),
          aeronReadUInt32BE(v7TxBuf, 8) == cmdSetVideoCodec,
          aeronReadUInt32BE(v7TxBuf, 12) == 1,
          aeronReadUInt32BE(v7TxBuf, 16) == 0x1F,
          aeronReadUInt32BE(v7TxBuf, 32) == cmdSetVirtualDisplay,
          aeronReadUInt32BE(v7TxBuf, 36) == UInt32(vdBytes.count),
          Array(v7TxBuf[40..<(40 + vdBytes.count)]) == vdBytes else {
        fputs("AeronV5SelfCheck: v7 control serialization failed\n", stderr)
        return false
    }

    return true
}
