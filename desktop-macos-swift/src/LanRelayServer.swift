import CommonCrypto
import Darwin
import Foundation

/// Bidirectional LAN & Outbound Reverse Relay Server ("ORLY" v1 + v2 on TCP :5571 + ephemeral UDP forwarding).
/// Allows Android controllers & desktops behind asymmetric Mesh/router/AP-isolation or 4G networks
/// to probe, list outbound-registered agents, dial reverse streams (ORLY v2), and bridge UDP video/audio+mic.
final class LanRelayServer: @unchecked Sendable {
    static let defaultPort: UInt16 = 5571
    static let magicORLY: UInt32 = 0x4F52_4C59 // "ORLY"
    static let version: UInt8 = 1
    static let versionV2: UInt8 = 2
    static let replyOK: UInt32 = 0x524F_4B31  // "ROK1"
    static let replyERR: UInt32 = 0x5245_5252 // "RERR"

    static let cmdPingTarget: UInt8 = 1
    static let cmdTcpTunnel: UInt8 = 2
    static let cmdUdpBridge: UInt8 = 3
    static let cmdRegisterAgent: UInt8 = 4
    static let cmdListAgents: UInt8 = 5
    static let cmdDialAgent: UInt8 = 6
    static let cmdAcceptStream: UInt8 = 7

    static let agentKeepalive: UInt8 = 0x00
    static let agentOpenStream: UInt8 = 0x01

    struct RelayAgentInfo: Equatable {
        let deviceId: String
        let name: String
        let adbPort: UInt16
        let pxdrPort: UInt16
    }

    private struct RegisteredAgent {
        let info: RelayAgentInfo
        let ctlFD: Int32
        let sendLock: NSLock
        let connId: UInt64
    }

    private final class PendingStream {
        let sem = DispatchSemaphore(value: 0)
        var dataFD: Int32 = -1
    }

    private let lock = NSLock()
    private let v2Lock = NSLock()
    private var running = false
    private var listenFD: Int32 = -1
    private let allowLoopback: Bool
    private let expectedTokenHash: [UInt8]?
    private var agents: [String: RegisteredAgent] = [:]
    private var pendingStreams: [UInt64: PendingStream] = [:]
    private var nextConnId: UInt64 = 1
    private var nextSessionId: UInt64 = 1
    private(set) var boundPort: UInt16 = 0

    init(port: UInt16 = LanRelayServer.defaultPort, allowLoopback: Bool = false, token: String? = nil) throws {
        self.allowLoopback = allowLoopback
        let cleanToken = token?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.expectedTokenHash = cleanToken.isEmpty ? nil : Self.orlyV2TokenHash(cleanToken)
        let (fd, actualPort) = try Self.bindTcp(port: port, loopbackOnly: allowLoopback)
        self.listenFD = fd
        self.boundPort = actualPort
    }

    static func orlyV2TokenHash(_ token: String) -> [UInt8] {
        let trimmed = token.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            return [UInt8](repeating: 0, count: 32)
        }
        let msg = [UInt8]("orly-v2-auth:\(trimmed)".utf8)
        var digest = [UInt8](repeating: 0, count: Int(CC_SHA256_DIGEST_LENGTH))
        msg.withUnsafeBytes { ptr in
            _ = CC_SHA256(ptr.baseAddress, CC_LONG(msg.count), &digest)
        }
        return digest
    }

    private static func constantTimeEq32(_ a: [UInt8], _ b: [UInt8]) -> Bool {
        guard a.count == 32, b.count == 32 else { return false }
        var diff: UInt8 = 0
        for i in 0..<32 { diff |= a[i] ^ b[i] }
        return diff == 0
    }

    func registeredAgents() -> [RelayAgentInfo] {
        v2Lock.lock()
        let out = agents.values.map(\.info).sorted { $0.deviceId < $1.deviceId }
        v2Lock.unlock()
        return out
    }

    deinit {
        stop()
    }

    func start() {
        lock.lock()
        if running {
            lock.unlock()
            return
        }
        running = true
        lock.unlock()

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            self?.acceptLoop()
        }
    }

    func stop() {
        lock.lock()
        running = false
        let fd = listenFD
        listenFD = -1
        lock.unlock()
        if fd >= 0 {
            _ = Darwin.shutdown(fd, SHUT_RDWR)
            Darwin.close(fd)
        }
    }

    private func isRunning() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return running
    }

    private func acceptLoop() {
        while isRunning() {
            lock.lock()
            let fd = listenFD
            lock.unlock()
            guard fd >= 0 else { break }

            var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let pr = Darwin.poll(&pfd, 1, 250)
            if pr <= 0 { continue }

            var addr = sockaddr_in()
            var addrLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let cfd = withUnsafeMutablePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.accept(fd, $0, &addrLen)
                }
            }
            if cfd < 0 { continue }

            let clientIP = Self.ipv4String(from: addr.sin_addr)
            let loopbackOK = allowLoopback
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                self?.handleClient(fd: cfd, clientIP: clientIP, allowLoopback: loopbackOK)
            }
        }
    }

    private func handleClient(fd: Int32, clientIP: String, allowLoopback: Bool) {
        var closedByTunnel = false
        defer {
            if !closedByTunnel {
                _ = Darwin.shutdown(fd, SHUT_RDWR)
                Darwin.close(fd)
            }
        }

        guard Self.isAllowedLanIPv4(clientIP, allowLoopback: true) else {
            return
        }
        Self.tuneTcpSocket(fd: fd, timeoutSec: 5)

        guard let hdr = Self.readExact(fd: fd, count: 6) else { return }
        let magic = Self.readU32BE(hdr, 0)
        let ver = hdr[4]
        let cmd = hdr[5]
        guard magic == Self.magicORLY else {
            _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
            return
        }
        if ver == Self.versionV2 {
            closedByTunnel = handleV2Client(fd: fd, cmd: cmd)
            return
        }
        guard ver == Self.version else {
            _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
            return
        }

        switch cmd {
        case Self.cmdPingTarget:
            guard let targetIP = Self.readLenIP(fd: fd, allowLoopback: allowLoopback),
                  let portRaw = Self.readExact(fd: fd, count: 2),
                  let tmoRaw = Self.readExact(fd: fd, count: 2) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            let targetPort = Self.readU16BE(portRaw, 0)
            let timeoutMs = min(5000, max(200, Int(Self.readU16BE(tmoRaw, 0))))
            guard targetPort >= 1024 else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            if let probeFD = Self.connectTcpIPv4(ip: targetIP, port: targetPort, timeoutMs: timeoutMs) {
                _ = Darwin.shutdown(probeFD, SHUT_RDWR)
                Darwin.close(probeFD)
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyOK))
            } else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
            }

        case Self.cmdTcpTunnel:
            guard let targetIP = Self.readLenIP(fd: fd, allowLoopback: allowLoopback),
                  let portRaw = Self.readExact(fd: fd, count: 2) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            let targetPort = Self.readU16BE(portRaw, 0)
            guard targetPort >= 1024,
                  let tfd = Self.connectTcpIPv4(ip: targetIP, port: targetPort, timeoutMs: 4000) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            Self.tuneTcpSocket(fd: fd, timeoutSec: 0)
            Self.tuneTcpSocket(fd: tfd, timeoutSec: 0)
            guard Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyOK)) else {
                _ = Darwin.shutdown(tfd, SHUT_RDWR)
                Darwin.close(tfd)
                return
            }

            closedByTunnel = true
            let wg = DispatchGroup()
            wg.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                Self.spliceBytes(from: fd, to: tfd)
                wg.leave()
            }
            Self.spliceBytes(from: tfd, to: fd)
            wg.wait()
            _ = Darwin.shutdown(fd, SHUT_RDWR)
            Darwin.close(fd)
            _ = Darwin.shutdown(tfd, SHUT_RDWR)
            Darwin.close(tfd)

        case Self.cmdUdpBridge:
            guard let vpRaw = Self.readExact(fd: fd, count: 2),
                  let apRaw = Self.readExact(fd: fd, count: 2),
                  let sourceIP = Self.readLenIP(fd: fd, allowLoopback: allowLoopback) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            let clientVideoPort = Self.readU16BE(vpRaw, 0)
            let clientAudioPort = Self.readU16BE(apRaw, 0)
            if (clientVideoPort == 0 && clientAudioPort == 0)
                || (clientVideoPort != 0 && clientVideoPort < 1024)
                || (clientAudioPort != 0 && clientAudioPort < 1024) {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }

            let loopbackSrc = allowLoopback && sourceIP == "127.0.0.1"
            guard let (vfd, rvPort) = try? Self.bindUdpEphemeral(loopbackOnly: loopbackSrc),
                  let (afd, raPort) = try? Self.bindUdpEphemeral(loopbackOnly: loopbackSrc) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }
            let relayIP = Self.resolveLocalIPv4(forTarget: sourceIP, allowLoopback: allowLoopback)
            let relayBytes = [UInt8](relayIP.utf8)
            guard !relayBytes.isEmpty, relayBytes.count <= 64 else {
                Darwin.close(vfd)
                Darwin.close(afd)
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return
            }

            var resp = [UInt8]()
            resp.append(contentsOf: Self.beU32(Self.replyOK))
            resp.append(UInt8(relayBytes.count))
            resp.append(contentsOf: relayBytes)
            resp.append(contentsOf: Self.beU16(rvPort))
            resp.append(contentsOf: Self.beU16(raPort))
            guard Self.writeAll(fd: fd, bytes: resp) else {
                Darwin.close(vfd)
                Darwin.close(afd)
                return
            }

            let bridgeLock = NSLock()
            var bridgeAlive = true
            func isBridgeAlive() -> Bool {
                bridgeLock.lock()
                let v = bridgeAlive
                bridgeLock.unlock()
                return v && isRunning()
            }
            func stopBridge() {
                bridgeLock.lock()
                bridgeAlive = false
                bridgeLock.unlock()
                Darwin.close(vfd)
                Darwin.close(afd)
            }

            let srcAddrBE = inet_addr(sourceIP)
            let cliAddrBE = inet_addr(clientIP)
            let wg = DispatchGroup()

            wg.enter()
            DispatchQueue.global(qos: .userInteractive).async {
                defer { wg.leave() }
                var buf = [UInt8](repeating: 0, count: 65536)
                var cliSin = sockaddr_in()
                cliSin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                cliSin.sin_family = sa_family_t(AF_INET)
                cliSin.sin_port = clientVideoPort.bigEndian
                cliSin.sin_addr = in_addr(s_addr: cliAddrBE)

                while isBridgeAlive() {
                    var pfd = pollfd(fd: vfd, events: Int16(POLLIN), revents: 0)
                    let pr = Darwin.poll(&pfd, 1, 250)
                    if pr <= 0 { continue }

                    var fromAddr = sockaddr_in()
                    var fromLen = socklen_t(MemoryLayout<sockaddr_in>.size)
                    let n = withUnsafeMutablePointer(to: &fromAddr) {
                        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                            Darwin.recvfrom(vfd, &buf, buf.count, 0, $0, &fromLen)
                        }
                    }
                    if n <= 0 { continue }
                    if clientVideoPort > 0 && fromAddr.sin_addr.s_addr == srcAddrBE {
                        _ = withUnsafePointer(to: &cliSin) {
                            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { dst in
                                Darwin.sendto(vfd, &buf, n, 0, dst, socklen_t(MemoryLayout<sockaddr_in>.size))
                            }
                        }
                    }
                }
            }

            wg.enter()
            DispatchQueue.global(qos: .userInteractive).async {
                defer { wg.leave() }
                var buf = [UInt8](repeating: 0, count: 16384)
                var cliSin = sockaddr_in()
                cliSin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                cliSin.sin_family = sa_family_t(AF_INET)
                cliSin.sin_port = clientAudioPort.bigEndian
                cliSin.sin_addr = in_addr(s_addr: cliAddrBE)
                var lastSrcAudioPortBE: in_port_t = 0

                while isBridgeAlive() {
                    var pfd = pollfd(fd: afd, events: Int16(POLLIN), revents: 0)
                    let pr = Darwin.poll(&pfd, 1, 250)
                    if pr <= 0 { continue }

                    var fromAddr = sockaddr_in()
                    var fromLen = socklen_t(MemoryLayout<sockaddr_in>.size)
                    let n = withUnsafeMutablePointer(to: &fromAddr) {
                        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                            Darwin.recvfrom(afd, &buf, buf.count, 0, $0, &fromLen)
                        }
                    }
                    if n <= 0 { continue }
                    if fromAddr.sin_addr.s_addr == cliAddrBE
                        && (cliAddrBE != srcAddrBE || UInt16(bigEndian: fromAddr.sin_port) == clientAudioPort) {
                        if lastSrcAudioPortBE != 0 {
                            var srcSin = sockaddr_in()
                            srcSin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                            srcSin.sin_family = sa_family_t(AF_INET)
                            srcSin.sin_port = lastSrcAudioPortBE
                            srcSin.sin_addr = in_addr(s_addr: srcAddrBE)
                            _ = withUnsafePointer(to: &srcSin) {
                                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { dst in
                                    Darwin.sendto(afd, &buf, n, 0, dst, socklen_t(MemoryLayout<sockaddr_in>.size))
                                }
                            }
                        }
                    } else if fromAddr.sin_addr.s_addr == srcAddrBE && clientAudioPort > 0 {
                        lastSrcAudioPortBE = fromAddr.sin_port
                        _ = withUnsafePointer(to: &cliSin) {
                            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { dst in
                                Darwin.sendto(afd, &buf, n, 0, dst, socklen_t(MemoryLayout<sockaddr_in>.size))
                            }
                        }
                    }
                }
            }

            // Hold control socket until client disconnects or server stops
            var ctlBuf = [UInt8](repeating: 0, count: 16)
            while isBridgeAlive() {
                var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let pr = Darwin.poll(&pfd, 1, 300)
                if pr > 0 {
                    let r = Darwin.recv(fd, &ctlBuf, ctlBuf.count, 0)
                    if r <= 0 { break }
                }
            }
            stopBridge()
            wg.wait()

        default:
            _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
        }
    }

    private func handleV2Client(fd: Int32, cmd: UInt8) -> Bool {
        guard let tokenHash = Self.readExact(fd: fd, count: 32) else { return false }
        if let expected = expectedTokenHash, !Self.constantTimeEq32(expected, tokenHash) {
            _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
            return false
        }

        switch cmd {
        case Self.cmdRegisterAgent:
            guard let devId = Self.readLenUtf8(fd: fd, minLen: 1, maxLen: 64),
                  let name = Self.readLenUtf8(fd: fd, minLen: 0, maxLen: 64),
                  let adbRaw = Self.readExact(fd: fd, count: 2),
                  let pxdrRaw = Self.readExact(fd: fd, count: 2) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }
            let adbPort = Self.readU16BE(adbRaw, 0)
            let pxdrPort = Self.readU16BE(pxdrRaw, 0)
            let sendLock = NSLock()
            let effName = name.isEmpty ? devId : name
            let info = RelayAgentInfo(deviceId: devId, name: effName, adbPort: adbPort, pxdrPort: pxdrPort)

            v2Lock.lock()
            let connId = nextConnId
            nextConnId &+= 1
            agents[devId] = RegisteredAgent(info: info, ctlFD: fd, sendLock: sendLock, connId: connId)
            v2Lock.unlock()

            sendLock.lock()
            let replyOKSent = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyOK))
            sendLock.unlock()
            if !replyOKSent {
                removeAgentIfConn(deviceId: devId, connId: connId)
                return false
            }

            Self.tuneTcpSocket(fd: fd, timeoutSec: 0)
            var lastRx = Date()
            var lastKa = Date()
            var buf = [UInt8](repeating: 0, count: 16)
            while isRunning() {
                var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
                let pr = Darwin.poll(&pfd, 1, 500)
                if pr > 0 {
                    let r = Darwin.recv(fd, &buf, buf.count, 0)
                    if r <= 0 { break }
                    lastRx = Date()
                } else {
                    if Date().timeIntervalSince(lastRx) >= 45.0 { break }
                    if Date().timeIntervalSince(lastKa) >= 15.0 {
                        lastKa = Date()
                        sendLock.lock()
                        let kaOk = Self.writeAll(fd: fd, bytes: [Self.agentKeepalive])
                        sendLock.unlock()
                        if !kaOk { break }
                    }
                }
            }
            removeAgentIfConn(deviceId: devId, connId: connId)
            return false

        case Self.cmdListAgents:
            let list = registeredAgents()
            let capped = min(list.count, 65535)
            var resp = [UInt8]()
            resp.append(contentsOf: Self.beU32(Self.replyOK))
            resp.append(contentsOf: Self.beU16(UInt16(capped)))
            for a in list.prefix(capped) {
                let idB = Array([UInt8](a.deviceId.utf8).prefix(64))
                let nmB = Array([UInt8](a.name.utf8).prefix(64))
                resp.append(UInt8(idB.count))
                resp.append(contentsOf: idB)
                resp.append(UInt8(nmB.count))
                resp.append(contentsOf: nmB)
                resp.append(contentsOf: Self.beU16(a.adbPort))
                resp.append(contentsOf: Self.beU16(a.pxdrPort))
            }
            _ = Self.writeAll(fd: fd, bytes: resp)
            return false

        case Self.cmdDialAgent:
            guard let devId = Self.readLenUtf8(fd: fd, minLen: 1, maxLen: 64),
                  let portRaw = Self.readExact(fd: fd, count: 2) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }
            let targetPort = Self.readU16BE(portRaw, 0)
            guard targetPort >= 1024 else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }

            v2Lock.lock()
            let agent = agents[devId]
            let sessId = nextSessionId
            nextSessionId &+= 1
            let pending = PendingStream()
            if agent != nil {
                pendingStreams[sessId] = pending
            }
            v2Lock.unlock()

            guard let agent else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }

            var reqBytes: [UInt8] = [Self.agentOpenStream]
            reqBytes.append(contentsOf: Self.beU64(sessId))
            reqBytes.append(contentsOf: Self.beU16(targetPort))
            agent.sendLock.lock()
            let sent = Self.writeAll(fd: agent.ctlFD, bytes: reqBytes)
            agent.sendLock.unlock()
            if !sent {
                v2Lock.lock()
                pendingStreams.removeValue(forKey: sessId)
                v2Lock.unlock()
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }

            let waitRes = pending.sem.wait(timeout: .now() + 8.0)
            v2Lock.lock()
            pendingStreams.removeValue(forKey: sessId)
            let dataFD = pending.dataFD
            v2Lock.unlock()

            guard waitRes == .success, dataFD >= 0 else {
                if dataFD >= 0 { Darwin.close(dataFD) }
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }

            Self.tuneTcpSocket(fd: fd, timeoutSec: 0)
            Self.tuneTcpSocket(fd: dataFD, timeoutSec: 0)
            guard Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyOK)) else {
                _ = Darwin.shutdown(dataFD, SHUT_RDWR)
                Darwin.close(dataFD)
                return false
            }

            let wg = DispatchGroup()
            wg.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                Self.spliceBytes(from: fd, to: dataFD)
                wg.leave()
            }
            Self.spliceBytes(from: dataFD, to: fd)
            wg.wait()
            _ = Darwin.shutdown(fd, SHUT_RDWR)
            Darwin.close(fd)
            _ = Darwin.shutdown(dataFD, SHUT_RDWR)
            Darwin.close(dataFD)
            return true

        case Self.cmdAcceptStream:
            guard let sessRaw = Self.readExact(fd: fd, count: 8) else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }
            let sessId = Self.readU64BE(sessRaw, 0)
            v2Lock.lock()
            let pending = pendingStreams.removeValue(forKey: sessId)
            v2Lock.unlock()
            guard let pending else {
                _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
                return false
            }
            Self.tuneTcpSocket(fd: fd, timeoutSec: 0)
            guard Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyOK)) else {
                return false
            }
            pending.dataFD = fd
            pending.sem.signal()
            return true

        default:
            _ = Self.writeAll(fd: fd, bytes: Self.beU32(Self.replyERR))
            return false
        }
    }

    private func removeAgentIfConn(deviceId: String, connId: UInt64) {
        v2Lock.lock()
        if agents[deviceId]?.connId == connId {
            agents.removeValue(forKey: deviceId)
        }
        v2Lock.unlock()
    }

    private static func readLenUtf8(fd: Int32, minLen: Int, maxLen: Int) -> String? {
        guard let lb = readExact(fd: fd, count: 1) else { return nil }
        let len = Int(lb[0])
        guard len >= minLen, len <= maxLen else { return nil }
        if len == 0 { return "" }
        guard let raw = readExact(fd: fd, count: len) else { return nil }
        return String(bytes: raw, encoding: .utf8)
    }

    private static func beU64(_ v: UInt64) -> [UInt8] {
        (0..<8).map { UInt8((v >> ((7 - $0) * 8)) & 0xFF) }
    }

    private static func readU64BE(_ b: [UInt8], _ o: Int) -> UInt64 {
        var v: UInt64 = 0
        for i in 0..<8 { v = (v << 8) | UInt64(b[o + i]) }
        return v
    }

    // MARK: - Socket & IP Helpers

    static func isAllowedLanIPv4(_ ip: String, allowLoopback: Bool) -> Bool {
        if allowLoopback && ip == "127.0.0.1" { return true }
        let parts = ip.split(separator: ".")
        guard parts.count == 4,
              let a = Int(parts[0]), let b = Int(parts[1]),
              let c = Int(parts[2]), let d = Int(parts[3]),
              (0...255).contains(a), (0...255).contains(b),
              (0...255).contains(c), (0...255).contains(d) else {
            return false
        }
        return a == 10
            || (a == 172 && b >= 16 && b <= 31)
            || (a == 192 && b == 168)
            || (a == 169 && b == 254)
    }

    static func resolveLocalIPv4(forTarget targetIP: String, allowLoopback: Bool) -> String {
        if allowLoopback && targetIP == "127.0.0.1" {
            return "127.0.0.1"
        }
        let ufd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
        if ufd >= 0 {
            defer { Darwin.close(ufd) }
            var sin = sockaddr_in()
            sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            sin.sin_family = sa_family_t(AF_INET)
            sin.sin_port = UInt16(5555).bigEndian
            if inet_pton(AF_INET, targetIP, &sin.sin_addr) == 1 {
                let rc = withUnsafePointer(to: &sin) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        Darwin.connect(ufd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                    }
                }
                if rc == 0 {
                    var local = sockaddr_in()
                    var len = socklen_t(MemoryLayout<sockaddr_in>.size)
                    let gc = withUnsafeMutablePointer(to: &local) {
                        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                            Darwin.getsockname(ufd, $0, &len)
                        }
                    }
                    if gc == 0 {
                        let s = ipv4String(from: local.sin_addr)
                        if !s.isEmpty && s != "0.0.0.0" && !s.hasPrefix("127.") {
                            return s
                        }
                    }
                }
            }
        }
        return fallbackLanIPv4() ?? "127.0.0.1"
    }

    private static func fallbackLanIPv4() -> String? {
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let first = ifaddr else { return nil }
        defer { freeifaddrs(first) }
        var cur: UnsafeMutablePointer<ifaddrs>? = first
        while let c = cur {
            cur = c.pointee.ifa_next
            let flags = Int32(c.pointee.ifa_flags)
            guard (flags & IFF_UP) != 0, (flags & IFF_LOOPBACK) == 0,
                  let sa = c.pointee.ifa_addr, sa.pointee.sa_family == UInt8(AF_INET) else { continue }
            let sin = sa.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr }
            let ip = ipv4String(from: sin)
            if isAllowedLanIPv4(ip, allowLoopback: false) {
                return ip
            }
        }
        return nil
    }

    private static func ipv4String(from addr: in_addr) -> String {
        var copy = addr
        var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
        inet_ntop(AF_INET, &copy, &buf, socklen_t(INET_ADDRSTRLEN))
        return String(cString: buf)
    }

    private static func bindTcp(port: UInt16, loopbackOnly: Bool) throws -> (Int32, UInt16) {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw NSError(domain: "LanRelayServer", code: Int(errno))
        }
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))

        func tryBind(_ p: UInt16) -> Bool {
            var sin = sockaddr_in()
            sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            sin.sin_family = sa_family_t(AF_INET)
            sin.sin_port = p.bigEndian
            sin.sin_addr = loopbackOnly ? in_addr(s_addr: inet_addr("127.0.0.1")) : in_addr(s_addr: INADDR_ANY)
            return withUnsafePointer(to: &sin) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
                }
            }
        }

        if !tryBind(port) {
            if port == 0 || !tryBind(0) {
                let err = Int(errno)
                Darwin.close(fd)
                throw NSError(domain: "LanRelayServer", code: err)
            }
        }
        guard Darwin.listen(fd, 32) == 0 else {
            let err = Int(errno)
            Darwin.close(fd)
            throw NSError(domain: "LanRelayServer", code: err)
        }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len)
            }
        }
        return (fd, UInt16(bigEndian: bound.sin_port))
    }

    private static func bindUdpEphemeral(loopbackOnly: Bool) throws -> (Int32, UInt16) {
        let fd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
        guard fd >= 0 else {
            throw NSError(domain: "LanRelayServer", code: Int(errno))
        }
        var rcvBuf: Int32 = 2 * 1024 * 1024
        setsockopt(fd, SOL_SOCKET, SO_RCVBUF, &rcvBuf, socklen_t(MemoryLayout<Int32>.size))
        var sndBuf: Int32 = 1024 * 1024
        setsockopt(fd, SOL_SOCKET, SO_SNDBUF, &sndBuf, socklen_t(MemoryLayout<Int32>.size))

        var sin = sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = 0
        sin.sin_addr = loopbackOnly ? in_addr(s_addr: inet_addr("127.0.0.1")) : in_addr(s_addr: INADDR_ANY)
        let ok = withUnsafePointer(to: &sin) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
        if !ok {
            let err = Int(errno)
            Darwin.close(fd)
            throw NSError(domain: "LanRelayServer", code: err)
        }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len)
            }
        }
        return (fd, UInt16(bigEndian: bound.sin_port))
    }

    static func connectTcpIPv4(ip: String, port: UInt16, timeoutMs: Int) -> Int32? {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))

        var sin = sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = port.bigEndian
        guard inet_pton(AF_INET, ip, &sin.sin_addr) == 1 else {
            Darwin.close(fd)
            return nil
        }

        let oldFlags = fcntl(fd, F_GETFL, 0)
        _ = fcntl(fd, F_SETFL, oldFlags | O_NONBLOCK)
        let rc = withUnsafePointer(to: &sin) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if rc != 0 && errno != EINPROGRESS {
            Darwin.close(fd)
            return nil
        }
        if rc != 0 {
            var pfd = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
            let pr = Darwin.poll(&pfd, 1, Int32(timeoutMs))
            var soErr: Int32 = 0
            var soLen = socklen_t(MemoryLayout<Int32>.size)
            getsockopt(fd, SOL_SOCKET, SO_ERROR, &soErr, &soLen)
            if pr <= 0 || soErr != 0 {
                Darwin.close(fd)
                return nil
            }
        }
        _ = fcntl(fd, F_SETFL, oldFlags)
        return fd
    }

    static func tuneTcpSocket(fd: Int32, timeoutSec: Int) {
        var yes: Int32 = 1
        setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &yes, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &yes, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))
        var tv = timeval(tv_sec: timeoutSec, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    }

    private static func spliceBytes(from srcFD: Int32, to dstFD: Int32) {
        var buf = [UInt8](repeating: 0, count: 32 * 1024)
        while true {
            let n = Darwin.recv(srcFD, &buf, buf.count, 0)
            if n <= 0 { break }
            if !writeAll(fd: dstFD, bytes: Array(buf[0..<n])) { break }
        }
        _ = Darwin.shutdown(dstFD, SHUT_WR)
    }

    private static func readLenIP(fd: Int32, allowLoopback: Bool) -> String? {
        guard let lb = readExact(fd: fd, count: 1) else { return nil }
        let len = Int(lb[0])
        guard len > 0, len <= 64, let raw = readExact(fd: fd, count: len),
              let ip = String(bytes: raw, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
              isAllowedLanIPv4(ip, allowLoopback: allowLoopback) else {
            return nil
        }
        return ip
    }

    static func readExact(fd: Int32, count: Int) -> [UInt8]? {
        var out = [UInt8](repeating: 0, count: count)
        var got = 0
        while got < count {
            let n = out.withUnsafeMutableBytes { ptr -> Int in
                let base = ptr.baseAddress!.advanced(by: got)
                return Darwin.recv(fd, base, count - got, 0)
            }
            if n <= 0 { return nil }
            got += n
        }
        return out
    }

    static func writeAll(fd: Int32, bytes: [UInt8]) -> Bool {
        var sent = 0
        while sent < bytes.count {
            let n = bytes.withUnsafeBytes { ptr -> Int in
                let base = ptr.baseAddress!.advanced(by: sent)
                return Darwin.send(fd, base, bytes.count - sent, 0)
            }
            if n <= 0 { return false }
            sent += n
        }
        return true
    }

    private static func beU32(_ v: UInt32) -> [UInt8] {
        [UInt8((v >> 24) & 0xFF), UInt8((v >> 16) & 0xFF), UInt8((v >> 8) & 0xFF), UInt8(v & 0xFF)]
    }

    private static func beU16(_ v: UInt16) -> [UInt8] {
        [UInt8((v >> 8) & 0xFF), UInt8(v & 0xFF)]
    }

    private static func readU32BE(_ b: [UInt8], _ o: Int) -> UInt32 {
        (UInt32(b[o]) << 24) | (UInt32(b[o + 1]) << 16) | (UInt32(b[o + 2]) << 8) | UInt32(b[o + 3])
    }

    private static func readU16BE(_ b: [UInt8], _ o: Int) -> UInt16 {
        (UInt16(b[o]) << 8) | UInt16(b[o + 1])
    }
}

func verifyLanRelaySelfTest() -> Bool {
    guard !LanRelayServer.isAllowedLanIPv4("8.8.8.8", allowLoopback: false),
          LanRelayServer.isAllowedLanIPv4("192.168.1.196", allowLoopback: false) else {
        return false
    }
    guard let relay = try? LanRelayServer(port: 0, allowLoopback: true) else {
        return false
    }
    relay.start()
    defer { relay.stop() }
    let rport = relay.boundPort

    let echoSrvFD: Int32 = {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        var sin = sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = 0
        sin.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        _ = withUnsafePointer(to: &sin) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        Darwin.listen(fd, 4)
        return fd
    }()
    guard echoSrvFD >= 0 else {
        return false
    }
    defer {
        _ = Darwin.shutdown(echoSrvFD, SHUT_RDWR)
        Darwin.close(echoSrvFD)
    }

    var esin = sockaddr_in()
    var elen = socklen_t(MemoryLayout<sockaddr_in>.size)
    _ = withUnsafeMutablePointer(to: &esin) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            Darwin.getsockname(echoSrvFD, $0, &elen)
        }
    }
    let echoPort = UInt16(bigEndian: esin.sin_port)

    DispatchQueue.global().async {
        while true {
            var ca = sockaddr_in()
            var cl = socklen_t(MemoryLayout<sockaddr_in>.size)
            let cfd = withUnsafeMutablePointer(to: &ca) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.accept(echoSrvFD, $0, &cl)
                }
            }
            if cfd < 0 { break }
            DispatchQueue.global().async {
                var buf = [UInt8](repeating: 0, count: 64)
                let n = Darwin.recv(cfd, &buf, buf.count, 0)
                if n > 0 {
                    _ = LanRelayServer.writeAll(fd: cfd, bytes: Array(buf[0..<n]))
                }
                _ = Darwin.shutdown(cfd, SHUT_RDWR)
                Darwin.close(cfd)
            }
        }
    }

    // 1. Test CMD_PING_TARGET on reachable port
    guard let pfd = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: rport, timeoutMs: 2000) else {
        return false
    }
    LanRelayServer.tuneTcpSocket(fd: pfd, timeoutSec: 3)
    let ipBytes = [UInt8]("127.0.0.1".utf8)
    var pingReq: [UInt8] = [0x4F, 0x52, 0x4C, 0x59, 1, LanRelayServer.cmdPingTarget, UInt8(ipBytes.count)]
    pingReq.append(contentsOf: ipBytes)
    pingReq.append(contentsOf: [UInt8(echoPort >> 8), UInt8(echoPort & 0xFF), 0x03, 0xE8])
    let pingOK = LanRelayServer.writeAll(fd: pfd, bytes: pingReq)
    let pingRep = pingOK ? LanRelayServer.readExact(fd: pfd, count: 4) : nil
    Darwin.close(pfd)
    guard pingRep == [0x52, 0x4F, 0x4B, 0x31] else { return false }

    // 2. Test CMD_TCP_TUNNEL
    guard let tfd = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: rport, timeoutMs: 2000) else {
        return false
    }
    LanRelayServer.tuneTcpSocket(fd: tfd, timeoutSec: 3)
    var tunReq: [UInt8] = [0x4F, 0x52, 0x4C, 0x59, 1, LanRelayServer.cmdTcpTunnel, UInt8(ipBytes.count)]
    tunReq.append(contentsOf: ipBytes)
    tunReq.append(contentsOf: [UInt8(echoPort >> 8), UInt8(echoPort & 0xFF)])
    guard LanRelayServer.writeAll(fd: tfd, bytes: tunReq),
          LanRelayServer.readExact(fd: tfd, count: 4) == [0x52, 0x4F, 0x4B, 0x31],
          LanRelayServer.writeAll(fd: tfd, bytes: [UInt8]("SWIFT_RELAY_OK".utf8)),
          let echoed = LanRelayServer.readExact(fd: tfd, count: 14),
          String(bytes: echoed, encoding: .utf8) == "SWIFT_RELAY_OK" else {
        Darwin.close(tfd)
        return false
    }
    Darwin.close(tfd)

    // 3. Test ORLY v2 Outbound Reverse Register -> List -> Dial -> Accept bidirectional echo
    let tokenHash = LanRelayServer.orlyV2TokenHash("")
    guard let regFD = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: rport, timeoutMs: 2000) else {
        return false
    }
    LanRelayServer.tuneTcpSocket(fd: regFD, timeoutSec: 3)
    let idBytes = [UInt8]("swift-agent-1".utf8)
    let nameBytes = [UInt8]("Pixel 3 XL".utf8)
    var regReq: [UInt8] = [0x4F, 0x52, 0x4C, 0x59, LanRelayServer.versionV2, LanRelayServer.cmdRegisterAgent]
    regReq.append(contentsOf: tokenHash)
    regReq.append(UInt8(idBytes.count))
    regReq.append(contentsOf: idBytes)
    regReq.append(UInt8(nameBytes.count))
    regReq.append(contentsOf: nameBytes)
    regReq.append(contentsOf: [UInt8(echoPort >> 8), UInt8(echoPort & 0xFF), 0x15, 0xBF]) // adb=echoPort, pxdr=5567
    guard LanRelayServer.writeAll(fd: regFD, bytes: regReq),
          LanRelayServer.readExact(fd: regFD, count: 4) == [0x52, 0x4F, 0x4B, 0x31],
          relay.registeredAgents().count == 1 else {
        Darwin.close(regFD)
        return false
    }

    // Spawn mock agent control reader answering 0x01 open-stream
    DispatchQueue.global().async {
        while true {
            guard let tag = LanRelayServer.readExact(fd: regFD, count: 1) else { break }
            if tag[0] == LanRelayServer.agentKeepalive {
                _ = LanRelayServer.writeAll(fd: regFD, bytes: [LanRelayServer.agentKeepalive])
                continue
            }
            if tag[0] == LanRelayServer.agentOpenStream,
               let req = LanRelayServer.readExact(fd: regFD, count: 10) {
                let tPort: UInt16 = (UInt16(req[8]) << 8) | UInt16(req[9])
                DispatchQueue.global().async {
                    guard let locFD = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: tPort, timeoutMs: 2000),
                          let accFD = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: rport, timeoutMs: 2000) else {
                        return
                    }
                    LanRelayServer.tuneTcpSocket(fd: locFD, timeoutSec: 3)
                    LanRelayServer.tuneTcpSocket(fd: accFD, timeoutSec: 3)
                    var acc: [UInt8] = [0x4F, 0x52, 0x4C, 0x59, LanRelayServer.versionV2, LanRelayServer.cmdAcceptStream]
                    acc.append(contentsOf: tokenHash)
                    acc.append(contentsOf: req[0..<8])
                    guard LanRelayServer.writeAll(fd: accFD, bytes: acc),
                          LanRelayServer.readExact(fd: accFD, count: 4) == [0x52, 0x4F, 0x4B, 0x31] else {
                        Darwin.close(locFD)
                        Darwin.close(accFD)
                        return
                    }
                    var buf = [UInt8](repeating: 0, count: 1024)
                    let n = Darwin.recv(accFD, &buf, buf.count, 0)
                    if n > 0 {
                        _ = LanRelayServer.writeAll(fd: locFD, bytes: Array(buf[0..<n]))
                        let n2 = Darwin.recv(locFD, &buf, buf.count, 0)
                        if n2 > 0 { _ = LanRelayServer.writeAll(fd: accFD, bytes: Array(buf[0..<n2])) }
                    }
                    Darwin.close(locFD)
                    Darwin.close(accFD)
                }
            }
        }
    }

    guard let dialFD = LanRelayServer.connectTcpIPv4(ip: "127.0.0.1", port: rport, timeoutMs: 2000) else {
        Darwin.close(regFD)
        return false
    }
    LanRelayServer.tuneTcpSocket(fd: dialFD, timeoutSec: 3)
    var dialReq: [UInt8] = [0x4F, 0x52, 0x4C, 0x59, LanRelayServer.versionV2, LanRelayServer.cmdDialAgent]
    dialReq.append(contentsOf: tokenHash)
    dialReq.append(UInt8(idBytes.count))
    dialReq.append(contentsOf: idBytes)
    dialReq.append(contentsOf: [UInt8(echoPort >> 8), UInt8(echoPort & 0xFF)])
    guard LanRelayServer.writeAll(fd: dialFD, bytes: dialReq),
          LanRelayServer.readExact(fd: dialFD, count: 4) == [0x52, 0x4F, 0x4B, 0x31],
          LanRelayServer.writeAll(fd: dialFD, bytes: [UInt8]("SWIFT_V2_OK".utf8)),
          let echoedV2 = LanRelayServer.readExact(fd: dialFD, count: 11),
          String(bytes: echoedV2, encoding: .utf8) == "SWIFT_V2_OK" else {
        Darwin.close(dialFD)
        Darwin.close(regFD)
        return false
    }
    Darwin.close(dialFD)
    Darwin.close(regFD)
    return true
}
