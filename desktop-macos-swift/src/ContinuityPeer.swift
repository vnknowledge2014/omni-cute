import Darwin
import Foundation

struct ContinuityPeerInfo: Equatable, Sendable {
    let id: String
    let name: String
    let os: String
    let ip: String
    let tcpPort: UInt16
    var lastSeenMs: UInt64
}

final class ContinuityPeer: @unchecked Sendable {
    static let defaultPort: UInt16 = 5567
    static let magicPXDR: UInt32 = 0x5058_4452 // "PXDR"
    static let magicOKAY: UInt32 = 0x4F4B_4159 // "OKAY"
    static let kindClipText: UInt8 = 1
    static let kindFilePush: UInt8 = 2
    static let peerTTLMs: UInt64 = 15_000

    let selfId: String
    let selfName: String
    let selfOS = "darwin"
    let downloadDir: URL
    let configuredUdpPort: UInt16
    private(set) var boundTcpPort: UInt16 = 0
    private(set) var boundUdpPort: UInt16 = 0

    var onPeersChanged: (([ContinuityPeerInfo]) -> Void)?
    var onClipboardReceived: ((String, String) -> Void)?
    var onFileReceived: ((String, URL, UInt64) -> Void)?

    private let lock = NSLock()
    private var running = false
    private var tcpFD: Int32 = -1
    private var udpFD: Int32 = -1
    private var peers: [String: ContinuityPeerInfo] = [:]
    private var hintIPs: Set<String> = []
    private var lastClip = ""

    static func defaultDownloadDir() -> URL {
        let dl = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Downloads")
        return dl.appendingPathComponent("PixelDrop", isDirectory: true)
    }

    init(
        selfId: String,
        selfName: String,
        tcpPort: UInt16 = ContinuityPeer.defaultPort,
        udpPort: UInt16 = ContinuityPeer.defaultPort,
        downloadDir: URL = ContinuityPeer.defaultDownloadDir()
    ) throws {
        self.selfId = selfId
        self.selfName = selfName
        self.downloadDir = downloadDir
        self.configuredUdpPort = udpPort == 0 ? ContinuityPeer.defaultPort : udpPort
        try FileManager.default.createDirectory(at: downloadDir, withIntermediateDirectories: true)

        let (tfd, tport) = try Self.bindTcpResilient(port: tcpPort)
        let (ufd, uport) = try Self.bindUdpResilient(port: udpPort)
        self.tcpFD = tfd
        self.boundTcpPort = tport
        self.udpFD = ufd
        self.boundUdpPort = uport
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

        DispatchQueue.global(qos: .utility).async { [weak self] in
            self?.tcpAcceptLoop()
        }
        DispatchQueue.global(qos: .utility).async { [weak self] in
            self?.udpRxLoop()
        }
        DispatchQueue.global(qos: .utility).async { [weak self] in
            self?.udpBeaconLoop()
        }
    }

    func stop() {
        lock.lock()
        let wasRunning = running
        running = false
        let tfd = tcpFD
        let ufd = udpFD
        tcpFD = -1
        udpFD = -1
        lock.unlock()

        if tfd >= 0 { Darwin.close(tfd) }
        if ufd >= 0 { Darwin.close(ufd) }
        _ = wasRunning
    }

    private func isRunning() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return running
    }

    func addHintIP(_ ip: String) {
        guard !ip.isEmpty, !ip.hasPrefix("127.") else { return }
        lock.lock()
        hintIPs.insert(ip)
        lock.unlock()
    }

    func addManualPeer(id: String, name: String, os: String, ip: String, tcpPort: UInt16) {
        guard id != selfId, !ip.isEmpty, tcpPort > 0 else { return }
        lock.lock()
        peers[id] = ContinuityPeerInfo(id: id, name: name, os: os, ip: ip, tcpPort: tcpPort, lastSeenMs: Self.nowMs())
        let sorted = Self.sortedPeers(peers)
        lock.unlock()
        onPeersChanged?(sorted)
    }

    func updateLastClipboard(_ text: String) {
        lock.lock()
        lastClip = text
        lock.unlock()
    }

    func announceNow() {
        sendBeacon()
    }

    func getPeers() -> [ContinuityPeerInfo] {
        let now = Self.nowMs()
        lock.lock()
        peers = peers.filter { now &- $0.value.lastSeenMs <= Self.peerTTLMs }
        let sorted = Self.sortedPeers(peers)
        lock.unlock()
        return sorted
    }

    func broadcastClipboard(_ text: String) {
        guard isRunning(), !text.isEmpty, text.utf8.count <= 1_048_576 else { return }
        lock.lock()
        if lastClip == text {
            lock.unlock()
            return
        }
        lastClip = text
        lock.unlock()

        let list = getPeers()
        let data = Data(text.utf8)
        for p in list {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                guard let self else { return }
                _ = try? Self.sendFrameRaw(
                    ip: p.ip,
                    port: p.tcpPort,
                    kind: Self.kindClipText,
                    selfId: self.selfId,
                    selfName: self.selfName,
                    selfOS: self.selfOS,
                    filename: nil,
                    data: data
                )
            }
        }
    }

    func sendClipboard(to peer: ContinuityPeerInfo, text: String) throws {
        guard !text.isEmpty else { return }
        updateLastClipboard(text)
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindClipText,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            filename: nil,
            data: Data(text.utf8)
        )
    }

    func sendFile(to peer: ContinuityPeerInfo, fileURL: URL) throws {
        let safe = Self.sanitizeFilename(fileURL.lastPathComponent)
        let fh = try FileHandle(forReadingFrom: fileURL)
        defer { try? fh.close() }
        let attrs = try FileManager.default.attributesOfItem(atPath: fileURL.path)
        let size = (attrs[.size] as? NSNumber)?.uint64Value ?? 0
        try Self.sendFileHandleRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            filename: safe,
            size: size,
            handle: fh
        )
    }

    // MARK: - Loops

    private func tcpAcceptLoop() {
        while isRunning() {
            lock.lock()
            let fd = tcpFD
            lock.unlock()
            guard fd >= 0 else { break }

            var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let pr = Darwin.poll(&pfd, 1, 250)
            if pr <= 0 { continue }

            var clientAddr = sockaddr_in()
            var addrLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let cfd = withUnsafeMutablePointer(to: &clientAddr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.accept(fd, $0, &addrLen)
                }
            }
            if cfd < 0 { continue }

            var yes: Int32 = 1
            setsockopt(cfd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))
            var tv = timeval(tv_sec: 30, tv_usec: 0)
            setsockopt(cfd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

            var ipBuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            var sinAddr = clientAddr.sin_addr
            inet_ntop(AF_INET, &sinAddr, &ipBuf, socklen_t(INET_ADDRSTRLEN))
            let peerIP = String(cString: ipBuf)

            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                defer { Darwin.close(cfd) }
                self?.handleIncomingTCP(fd: cfd, peerIP: peerIP)
            }
        }
    }

    private func handleIncomingTCP(fd: Int32, peerIP: String) {
        guard let hdr = Self.readExact(fd: fd, count: 9) else { return }
        let magic = Self.readU32BE(hdr, 0)
        guard magic == Self.magicPXDR else { return }
        let kind = hdr[4]
        let metaLen = Int(Self.readU32BE(hdr, 5))
        guard metaLen >= 0, metaLen <= 65536 else { return }

        var metaObj: [String: Any] = [:]
        if metaLen > 0 {
            guard let metaData = Self.readExact(fd: fd, count: metaLen) else { return }
            if let parsed = try? JSONSerialization.jsonObject(with: metaData) as? [String: Any] {
                metaObj = parsed
            }
        }
        let fromNameRaw = (metaObj["name"] as? String) ?? ""
        let fromName = fromNameRaw.isEmpty ? peerIP : fromNameRaw

        guard let lenData = Self.readExact(fd: fd, count: 8) else { return }
        let dataLen = Self.readU64BE(lenData, 0)

        if kind == Self.kindClipText {
            guard dataLen <= 1_048_576 else { return }
            let body: Data
            if dataLen == 0 {
                body = Data()
            } else {
                guard let d = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
                body = d
            }
            let text = String(data: body, encoding: .utf8) ?? ""
            var emit = false
            lock.lock()
            if !text.isEmpty && lastClip != text {
                lastClip = text
                emit = true
            }
            lock.unlock()
            if emit {
                onClipboardReceived?(fromName, text)
            }
        } else if kind == Self.kindFilePush {
            let safeName = Self.sanitizeFilename((metaObj["filename"] as? String) ?? "shared.bin")
            let dstURL = Self.uniqueTargetURL(dir: downloadDir, filename: safeName)
            try? FileManager.default.createDirectory(at: downloadDir, withIntermediateDirectories: true)
            FileManager.default.createFile(atPath: dstURL.path, contents: nil)
            guard let fh = try? FileHandle(forWritingTo: dstURL) else { return }
            var rem = dataLen
            var buf = [UInt8](repeating: 0, count: 32 * 1024)
            while rem > 0 {
                let want = Int(min(UInt64(buf.count), rem))
                let n = Darwin.recv(fd, &buf, want, 0)
                if n <= 0 {
                    try? fh.close()
                    try? FileManager.default.removeItem(at: dstURL)
                    return
                }
                fh.write(Data(buf[0..<n]))
                rem -= UInt64(n)
            }
            try? fh.close()
            onFileReceived?(fromName, dstURL, dataLen)
        }

        let ack = Self.beBytesU32(Self.magicOKAY)
        _ = Self.writeAll(fd: fd, bytes: ack)
    }

    private func udpRxLoop() {
        var buf = [UInt8](repeating: 0, count: 2048)
        while isRunning() {
            lock.lock()
            let fd = udpFD
            lock.unlock()
            guard fd >= 0 else { break }

            var srcAddr = sockaddr_in()
            var srcLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let n = withUnsafeMutablePointer(to: &srcAddr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.recvfrom(fd, &buf, buf.count, 0, $0, &srcLen)
                }
            }
            if n <= 0 {
                pruneExpired()
                continue
            }

            var ipBuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            var sinAddr = srcAddr.sin_addr
            inet_ntop(AF_INET, &sinAddr, &ipBuf, socklen_t(INET_ADDRSTRLEN))
            let ip = String(cString: ipBuf)
            if ip.isEmpty || ip.hasPrefix("127.") { continue }

            let payload = Data(buf[0..<n])
            guard let json = try? JSONSerialization.jsonObject(with: payload) as? [String: Any],
                  let pid = json["id"] as? String, !pid.isEmpty, pid != selfId else {
                continue
            }
            let tcpPortInt = (json["tcpPort"] as? NSNumber)?.intValue ?? 0
            guard tcpPortInt > 0 && tcpPortInt <= 65535 else { continue }
            let pname = (json["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? ip
            let pos = (json["os"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "unknown"
            let now = Self.nowMs()

            lock.lock()
            let prev = peers[pid]
            let next = ContinuityPeerInfo(id: pid, name: pname, os: pos, ip: ip, tcpPort: UInt16(tcpPortInt), lastSeenMs: now)
            let changed = (prev?.ip != next.ip) || (prev?.tcpPort != next.tcpPort) || (prev?.name != next.name)
            peers[pid] = next
            let sorted = changed ? Self.sortedPeers(peers) : nil
            lock.unlock()
            if let list = sorted {
                onPeersChanged?(list)
            }
        }
    }

    private func udpBeaconLoop() {
        while isRunning() {
            sendBeacon()
            pruneExpired()
            Thread.sleep(forTimeInterval: 3.0)
        }
    }

    private func pruneExpired() {
        let now = Self.nowMs()
        lock.lock()
        let before = peers.count
        peers = peers.filter { now &- $0.value.lastSeenMs <= Self.peerTTLMs }
        let sorted = (peers.count != before) ? Self.sortedPeers(peers) : nil
        lock.unlock()
        if let list = sorted {
            onPeersChanged?(list)
        }
    }

    private func sendBeacon() {
        lock.lock()
        let fd = udpFD
        let hints = hintIPs
        let tport = boundTcpPort
        let targetPort = configuredUdpPort
        lock.unlock()
        guard fd >= 0, tport > 0 else { return }

        let obj: [String: Any] = [
            "v": 1,
            "id": selfId,
            "name": selfName,
            "os": selfOS,
            "tcpPort": Int(tport),
        ]
        guard let bytes = try? JSONSerialization.data(withJSONObject: obj) else { return }

        var targets = Set<String>(["255.255.255.255"])
        targets.formUnion(hints)

        var ifap: UnsafeMutablePointer<ifaddrs>?
        if getifaddrs(&ifap) == 0, let first = ifap {
            var ptr: UnsafeMutablePointer<ifaddrs>? = first
            while let cur = ptr {
                defer { ptr = cur.pointee.ifa_next }
                let name = String(cString: cur.pointee.ifa_name)
                if name == "lo0" || name.hasPrefix("utun") || name.hasPrefix("tun") || name.hasPrefix("ppp") || name.hasPrefix("wg") {
                    continue
                }
                guard let sa = cur.pointee.ifa_addr, sa.pointee.sa_family == UInt8(AF_INET) else { continue }
                let flags = Int32(cur.pointee.ifa_flags)
                if (flags & IFF_UP) == 0 || (flags & IFF_LOOPBACK) != 0 { continue }

                if let dst = cur.pointee.ifa_dstaddr, dst.pointee.sa_family == UInt8(AF_INET), (flags & IFF_BROADCAST) != 0 {
                    var bcastIn = dst.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr }
                    var cbuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    inet_ntop(AF_INET, &bcastIn, &cbuf, socklen_t(INET_ADDRSTRLEN))
                    let s = String(cString: cbuf)
                    if !s.isEmpty { targets.insert(s) }
                } else if let mask = cur.pointee.ifa_netmask, mask.pointee.sa_family == UInt8(AF_INET) {
                    let ipV = sa.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr.s_addr }
                    let mV = mask.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr.s_addr }
                    var bcast = in_addr(s_addr: ipV | ~mV)
                    var cbuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    inet_ntop(AF_INET, &bcast, &cbuf, socklen_t(INET_ADDRSTRLEN))
                    let s = String(cString: cbuf)
                    if !s.isEmpty { targets.insert(s) }
                }
            }
            freeifaddrs(first)
        }

        bytes.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            for ip in targets {
                var dst = sockaddr_in()
                dst.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                dst.sin_family = sa_family_t(AF_INET)
                dst.sin_port = targetPort.bigEndian
                guard inet_pton(AF_INET, ip, &dst.sin_addr) == 1 else { continue }
                withUnsafePointer(to: &dst) {
                    $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        _ = Darwin.sendto(fd, base, bytes.count, 0, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                    }
                }
            }
        }
    }

    // MARK: - Wire Helpers

    static func sendFrameRaw(
        ip: String,
        port: UInt16,
        kind: UInt8,
        selfId: String,
        selfName: String,
        selfOS: String,
        filename: String?,
        data: Data
    ) throws {
        let fd = try connectTCP(ip: ip, port: port)
        defer { Darwin.close(fd) }

        try writeHeader(fd: fd, kind: kind, selfId: selfId, selfName: selfName, selfOS: selfOS, filename: filename, dataLen: UInt64(data.count))
        if !data.isEmpty {
            try writeData(fd: fd, data: data)
        }
        guard let ack = readExact(fd: fd, count: 4), readU32BE(ack, 0) == magicOKAY else {
            throw NSError(domain: "ContinuityPeer", code: 2, userInfo: [NSLocalizedDescriptionKey: "Peer did not return OKAY"])
        }
    }

    private static func sendFileHandleRaw(
        ip: String,
        port: UInt16,
        selfId: String,
        selfName: String,
        selfOS: String,
        filename: String,
        size: UInt64,
        handle: FileHandle
    ) throws {
        let fd = try connectTCP(ip: ip, port: port)
        defer { Darwin.close(fd) }

        try writeHeader(fd: fd, kind: kindFilePush, selfId: selfId, selfName: selfName, selfOS: selfOS, filename: filename, dataLen: size)
        var sent: UInt64 = 0
        while sent < size {
            let chunk = handle.readData(ofLength: 32 * 1024)
            if chunk.isEmpty { break }
            try writeData(fd: fd, data: chunk)
            sent += UInt64(chunk.count)
        }
        guard let ack = readExact(fd: fd, count: 4), readU32BE(ack, 0) == magicOKAY else {
            throw NSError(domain: "ContinuityPeer", code: 3, userInfo: [NSLocalizedDescriptionKey: "Peer did not confirm file transfer"])
        }
    }

    private static func connectTCP(ip: String, port: UInt16) throws -> Int32 {
        let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw NSError(domain: "ContinuityPeer", code: 1, userInfo: [NSLocalizedDescriptionKey: "socket() failed"])
        }
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &yes, socklen_t(MemoryLayout<Int32>.size))
        var tv = timeval(tv_sec: 15, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = port.bigEndian
        guard inet_pton(AF_INET, ip, &addr.sin_addr) == 1 else {
            Darwin.close(fd)
            throw NSError(domain: "ContinuityPeer", code: 4, userInfo: [NSLocalizedDescriptionKey: "Invalid IPv4: \(ip)"])
        }
        let rc = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if rc != 0 {
            let err = errno
            Darwin.close(fd)
            throw NSError(domain: "ContinuityPeer", code: Int(err), userInfo: [NSLocalizedDescriptionKey: "TCP connect \(ip):\(port) failed (\(err))"])
        }
        return fd
    }

    private static func writeHeader(
        fd: Int32,
        kind: UInt8,
        selfId: String,
        selfName: String,
        selfOS: String,
        filename: String?,
        dataLen: UInt64
    ) throws {
        var meta: [String: Any] = ["id": selfId, "name": selfName, "os": selfOS]
        if let f = filename { meta["filename"] = f }
        let metaData = try JSONSerialization.data(withJSONObject: meta)

        var hdr: [UInt8] = []
        hdr.reserveCapacity(17 + metaData.count)
        hdr.append(contentsOf: beBytesU32(magicPXDR))
        hdr.append(kind)
        hdr.append(contentsOf: beBytesU32(UInt32(metaData.count)))
        hdr.append(contentsOf: metaData)
        hdr.append(contentsOf: beBytesU64(dataLen))
        if !writeAll(fd: fd, bytes: hdr) {
            throw NSError(domain: "ContinuityPeer", code: 5, userInfo: [NSLocalizedDescriptionKey: "Write header failed"])
        }
    }

    private static func writeData(fd: Int32, data: Data) throws {
        let ok = data.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return true }
            var sent = 0
            while sent < data.count {
                let n = Darwin.send(fd, base + sent, data.count - sent, 0)
                if n <= 0 { return false }
                sent += n
            }
            return true
        }
        if !ok {
            throw NSError(domain: "ContinuityPeer", code: 6, userInfo: [NSLocalizedDescriptionKey: "Socket write failed"])
        }
    }

    private static func writeAll(fd: Int32, bytes: [UInt8]) -> Bool {
        bytes.withUnsafeBytes { raw in
            guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return true }
            var sent = 0
            while sent < bytes.count {
                let n = Darwin.send(fd, base + sent, bytes.count - sent, 0)
                if n <= 0 { return false }
                sent += n
            }
            return true
        }
    }

    private static func readExact(fd: Int32, count: Int) -> Data? {
        if count == 0 { return Data() }
        var buf = [UInt8](repeating: 0, count: count)
        var got = 0
        while got < count {
            let n = buf.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self) else { return -1 }
                return Darwin.recv(fd, base + got, count - got, 0)
            }
            if n <= 0 { return nil }
            got += n
        }
        return Data(buf)
    }

    private static func bindTcpResilient(port: UInt16) throws -> (Int32, UInt16) {
        func tryBind(_ p: UInt16) -> (Int32, UInt16)? {
            let fd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
            if fd < 0 { return nil }
            var yes: Int32 = 1
            setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
            var addr = sockaddr_in()
            addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            addr.sin_family = sa_family_t(AF_INET)
            addr.sin_port = p.bigEndian
            addr.sin_addr = in_addr(s_addr: 0)
            let rc = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }
            if rc != 0 || Darwin.listen(fd, 16) != 0 {
                Darwin.close(fd)
                return nil
            }
            var bound = sockaddr_in()
            var blen = socklen_t(MemoryLayout<sockaddr_in>.size)
            withUnsafeMutablePointer(to: &bound) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    _ = Darwin.getsockname(fd, $0, &blen)
                }
            }
            return (fd, UInt16(bigEndian: bound.sin_port))
        }

        if let pair = tryBind(port) { return pair }
        if port != 0, let pair = tryBind(0) { return pair }
        throw NSError(domain: "ContinuityPeer", code: 10, userInfo: [NSLocalizedDescriptionKey: "Failed to bind TCP port"])
    }

    private static func bindUdpResilient(port: UInt16) throws -> (Int32, UInt16) {
        func tryBind(_ p: UInt16) -> (Int32, UInt16)? {
            let fd = Darwin.socket(AF_INET, SOCK_DGRAM, 0)
            if fd < 0 { return nil }
            var yes: Int32 = 1
            setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, &yes, socklen_t(MemoryLayout<Int32>.size))
            setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &yes, socklen_t(MemoryLayout<Int32>.size))
            var tv = timeval(tv_sec: 0, tv_usec: 800_000)
            setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

            var addr = sockaddr_in()
            addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            addr.sin_family = sa_family_t(AF_INET)
            addr.sin_port = p.bigEndian
            addr.sin_addr = in_addr(s_addr: 0)
            let rc = withUnsafePointer(to: &addr) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
                }
            }
            if rc != 0 {
                Darwin.close(fd)
                return nil
            }
            var bound = sockaddr_in()
            var blen = socklen_t(MemoryLayout<sockaddr_in>.size)
            withUnsafeMutablePointer(to: &bound) {
                $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                    _ = Darwin.getsockname(fd, $0, &blen)
                }
            }
            return (fd, UInt16(bigEndian: bound.sin_port))
        }

        if let pair = tryBind(port) { return pair }
        if port != 0, let pair = tryBind(0) { return pair }
        throw NSError(domain: "ContinuityPeer", code: 11, userInfo: [NSLocalizedDescriptionKey: "Failed to bind UDP port"])
    }

    static func sanitizeFilename(_ raw: String) -> String {
        let normalized = raw.replacingOccurrences(of: "\\", with: "/")
        let base = normalized.split(separator: "/").last.map(String.init) ?? "shared.bin"
        let clean = String(base.map { ch -> Character in
            if ch.isASCII && (ch.isLetter || ch.isNumber || ch == "." || ch == "_" || ch == "-" || ch == " ") {
                return ch
            }
            return "_"
        }).trimmingCharacters(in: .whitespacesAndNewlines)
        return clean.isEmpty ? "shared_\(nowMs()).bin" : clean
    }

    private static func uniqueTargetURL(dir: URL, filename: String) -> URL {
        let fm = FileManager.default
        let first = dir.appendingPathComponent(filename)
        if !fm.fileExists(atPath: first.path) { return first }
        let ns = filename as NSString
        let stem = ns.deletingPathExtension
        let ext = ns.pathExtension
        for i in 1..<1000 {
            let cand = ext.isEmpty ? "\(stem)_\(i)" : "\(stem)_\(i).\(ext)"
            let url = dir.appendingPathComponent(cand)
            if !fm.fileExists(atPath: url.path) { return url }
        }
        return dir.appendingPathComponent("\(nowMs())_\(filename)")
    }

    private static func sortedPeers(_ map: [String: ContinuityPeerInfo]) -> [ContinuityPeerInfo] {
        map.values.sorted { $0.name.lowercased() < $1.name.lowercased() }
    }

    private static func nowMs() -> UInt64 {
        UInt64(Date().timeIntervalSince1970 * 1000.0)
    }

    private static func beBytesU32(_ v: UInt32) -> [UInt8] {
        [UInt8((v >> 24) & 0xFF), UInt8((v >> 16) & 0xFF), UInt8((v >> 8) & 0xFF), UInt8(v & 0xFF)]
    }

    private static func beBytesU64(_ v: UInt64) -> [UInt8] {
        (0..<8).map { UInt8((v >> UInt64((7 - $0) * 8)) & 0xFF) }
    }

    private static func readU32BE(_ d: Data, _ off: Int) -> UInt32 {
        (UInt32(d[off]) << 24) | (UInt32(d[off + 1]) << 16) | (UInt32(d[off + 2]) << 8) | UInt32(d[off + 3])
    }

    private static func readU64BE(_ d: Data, _ off: Int) -> UInt64 {
        var val: UInt64 = 0
        for i in 0..<8 {
            val = (val << 8) | UInt64(d[off + i])
        }
        return val
    }
}

func runContinuityLoopbackCheck() -> Bool {
    let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("swift-pxdr-check-\(getpid())", isDirectory: true)
    try? FileManager.default.removeItem(at: tmp)
    defer { try? FileManager.default.removeItem(at: tmp) }

    guard let peerB = try? ContinuityPeer(selfId: "swift_b", selfName: "SwiftHostB", tcpPort: 0, udpPort: 0, downloadDir: tmp),
          let peerA = try? ContinuityPeer(selfId: "swift_a", selfName: "SwiftHostA", tcpPort: 0, udpPort: 0, downloadDir: tmp.appendingPathComponent("a")) else {
        return false
    }

    let clipSem = DispatchSemaphore(value: 0)
    let fileSem = DispatchSemaphore(value: 0)
    var gotClip = ""
    var gotFileURL: URL?
    var gotFileSize: UInt64 = 0

    peerB.onClipboardReceived = { from, text in
        if from == "SwiftHostA" {
            gotClip = text
            clipSem.signal()
        }
    }
    peerB.onFileReceived = { from, url, size in
        if from == "SwiftHostA" {
            gotFileURL = url
            gotFileSize = size
            fileSem.signal()
        }
    }

    peerB.start()
    peerA.start()
    defer {
        peerA.stop()
        peerB.stop()
    }

    peerA.addManualPeer(id: "swift_b", name: "SwiftHostB", os: "darwin", ip: "127.0.0.1", tcpPort: peerB.boundTcpPort)
    peerA.broadcastClipboard("Swift Continuity Việt OK 🎯")
    guard clipSem.wait(timeout: .now() + 3.0) == .success, gotClip == "Swift Continuity Việt OK 🎯" else {
        return false
    }

    let payload = Data((0..<32768).map { UInt8(($0 * 17 + 5) & 0xFF) })
    do {
        try ContinuityPeer.sendFrameRaw(
            ip: "127.0.0.1",
            port: peerB.boundTcpPort,
            kind: ContinuityPeer.kindFilePush,
            selfId: "swift_a",
            selfName: "SwiftHostA",
            selfOS: "darwin",
            filename: ContinuityPeer.sanitizeFilename("../../etc/photo.png"),
            data: payload
        )
    } catch {
        return false
    }

    guard fileSem.wait(timeout: .now() + 3.0) == .success,
          let fURL = gotFileURL,
          fURL.lastPathComponent == "photo.png",
          gotFileSize == UInt64(payload.count),
          (try? Data(contentsOf: fURL)) == payload else {
        return false
    }
    return true
}
