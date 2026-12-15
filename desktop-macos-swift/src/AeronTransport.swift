import Darwin
import Foundation

// MARK: - Aeron v5.0 Wire Protocol Constants

let flagRetransmit: UInt8 = 0x08

let cmdReceiverStatus: UInt32 = 23
let cmdNackIDR: UInt32 = 24
let cmdSetMulticast: UInt32 = 25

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

    var multicastGroupString: String {
        mcastGroupIPv4BE == 0 ? defaultMulticastGroup : formatIPv4BE(mcastGroupIPv4BE)
    }

    static func fromWords(w0: UInt32, w1: UInt32, w2: UInt32, w3: UInt32) -> AeronTransportStats {
        AeronTransportStats(
            appliedBitrateKbps: Int(w0),
            fecLevel: Int(w1 & 0xFF),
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

    // 6. Verify MulticastSocketHelper socket bind (ephemeral port 0 to avoid collision)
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
    Darwin.close(mcastFD)
    guard gsRes == 0, UInt16(bigEndian: boundAddr.sin_port) > 0 else {
        return false
    }

    return true
}
