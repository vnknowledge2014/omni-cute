import AppKit
import CryptoKit
import Darwin
import Foundation

struct ContinuityPeerInfo: Equatable, Sendable {
    let id: String
    let name: String
    let os: String
    let ip: String
    let tcpPort: UInt16
    var lastSeenMs: UInt64
    var role: String = ""
    var adbPort: Int = 0
    var isManual: Bool = false
    var relayPort: UInt16 = 0
    var appliancePort: UInt16 = 0
    var headlessPort: UInt16 = 0
    var privilegeTier: String = ""
    var codename: String = ""
}

struct MirroredNotification: Equatable, Sendable {
    let id: String
    let fromName: String
    let fromIP: String
    let fromPort: UInt16
    let notifKey: String
    let pkg: String
    let appName: String
    let title: String
    let text: String
    let subText: String
    let postTime: Int64
    let canReply: Bool
    let otp: String
    let vibrate: Bool
    let category: String
    let adbHost: String
    let adbPort: Int
    let iconPng: Data?
}

struct UrlHandoffEvent: Equatable, Sendable {
    let fromName: String
    let fromIP: String
    let url: String
    let title: String
    let autoOpen: Bool
}

struct GpsFixPayload: Equatable, Sendable {
    let lat: Double
    let lon: Double
    let alt: Double
    let acc: Double
    let speed: Double
    let bearing: Double
    let enabled: Bool
}

struct HapticRelayEvent: Equatable, Sendable {
    let fromName: String
    let kind: Int
    let durationMs: Int
    let intensity: Int
}

enum PasteboardImageHelper {
    static func extractPNG(from pasteboard: NSPasteboard = .general) -> (data: Data, width: Int, height: Int)? {
        let types = pasteboard.types ?? []
        if types.contains(.fileURL) {
            return nil
        }

        if types.contains(.png), let pngData = pasteboard.data(forType: .png) {
            if let rep = NSBitmapImageRep(data: pngData), pngData.count <= Int(ContinuityPeer.maxClipImageBytes) {
                return (pngData, rep.pixelsWide, rep.pixelsHigh)
            }
        }

        if types.contains(.tiff), let tiffData = pasteboard.data(forType: .tiff) {
            if let rep = NSBitmapImageRep(data: tiffData),
               let pngData = rep.representation(using: .png, properties: [:]),
               pngData.count <= Int(ContinuityPeer.maxClipImageBytes) {
                return (pngData, rep.pixelsWide, rep.pixelsHigh)
            }
        }

        if let images = pasteboard.readObjects(forClasses: [NSImage.self], options: nil) as? [NSImage],
           let img = images.first,
           let converted = imageToPNG(img) {
            return converted
        }

        return nil
    }

    static func imageToPNG(_ image: NSImage) -> (data: Data, width: Int, height: Int)? {
        guard let tiff = image.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff),
              let pngData = rep.representation(using: .png, properties: [:]),
              pngData.count <= Int(ContinuityPeer.maxClipImageBytes) else {
            return nil
        }
        return (pngData, rep.pixelsWide, rep.pixelsHigh)
    }

    @discardableResult
    static func writePNG(_ pngData: Data, to pasteboard: NSPasteboard = .general) -> Bool {
        guard !pngData.isEmpty, let image = NSImage(data: pngData) else { return false }
        pasteboard.clearContents()
        let item = NSPasteboardItem()
        item.setData(pngData, forType: .png)
        if let tiff = image.tiffRepresentation {
            item.setData(tiff, forType: .tiff)
        }
        return pasteboard.writeObjects([item])
    }
}

final class ContinuityPeer: @unchecked Sendable {
    static let defaultPort: UInt16 = 5567
    static let magicPXDR: UInt32 = 0x5058_4452 // "PXDR"
    static let magicOKAY: UInt32 = 0x4F4B_4159 // "OKAY"

    static let kindClipText: UInt8 = 1
    static let kindFilePush: UInt8 = 2
    static let kindPing: UInt8 = 3
    static let kindClipImage: UInt8 = 4
    static let kindUrlHandoff: UInt8 = 5
    static let kindNotifPost: UInt8 = 6
    static let kindNotifRemove: UInt8 = 7
    static let kindNotifAction: UInt8 = 8
    static let kindGpsFix: UInt8 = 9
    static let kindHapticEvent: UInt8 = 10
    static let kindSecureUi: UInt8 = 11
    static let kindSecureUiAction: UInt8 = 12

    static let maxClipImageBytes: UInt64 = 12 * 1024 * 1024
    static let maxSecureUiBytes: UInt64 = 262_144
    static let peerTTLMs: UInt64 = 15_000

    let selfId: String
    let selfName: String
    let selfOS = "darwin"
    let selfRole = "desktop"
    let selfAdbPort = 0
    let downloadDir: URL
    let configuredUdpPort: UInt16
    private(set) var boundTcpPort: UInt16 = 0
    private(set) var boundUdpPort: UInt16 = 0

    var onPeersChanged: (([ContinuityPeerInfo]) -> Void)?
    var onClipboardReceived: ((String, String) -> Void)?
    var onImageClipboardReceived: ((String, Data, Int, Int) -> Void)?
    var onFileReceived: ((String, URL, UInt64) -> Void)?
    var onUrlHandoffReceived: ((UrlHandoffEvent) -> Void)?
    var onNotifPostReceived: ((MirroredNotification) -> Void)?
    var onNotifRemoveReceived: ((String, String) -> Void)?
    var onNotifActionReceived: ((String, String, String, String, String) -> Void)?
    var onGpsFixReceived: ((String, GpsFixPayload) -> Void)?
    var onHapticEventReceived: ((HapticRelayEvent) -> Void)?
    var onSecureUiReceived: ((String, String, SecureUiSnapshot) -> Void)?

    private let lock = NSLock()
    private var running = false
    private var tcpFD: Int32 = -1
    private var udpFD: Int32 = -1
    private var peers: [String: ContinuityPeerInfo] = [:]
    private var hintIPs: Set<String> = []
    private var lastClip = ""
    private var lastImageHash = ""
    private var selfRelayPort: UInt16 = 0

    func setRelayPort(_ port: UInt16) {
        lock.lock()
        selfRelayPort = port
        let isRunning = running
        lock.unlock()
        if isRunning {
            sendBeacon()
        }
    }

    static func defaultDownloadDir() -> URL {
        let dl = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Downloads")
        return dl.appendingPathComponent("OmniDrop", isDirectory: true)
    }

    static func sha256Hex(_ data: Data) -> String {
        let digest = SHA256.hash(data: data)
        return digest.map { String(format: "%02x", $0) }.joined()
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

    func addManualPeer(
        id: String,
        name: String,
        os: String,
        ip: String,
        tcpPort: UInt16,
        role: String = "",
        adbPort: Int = 0
    ) {
        guard id != selfId, !ip.isEmpty, tcpPort > 0 else { return }
        lock.lock()
        peers[id] = ContinuityPeerInfo(
            id: id,
            name: name,
            os: os,
            ip: ip,
            tcpPort: tcpPort,
            lastSeenMs: Self.nowMs(),
            role: role,
            adbPort: adbPort,
            isManual: true
        )
        let sorted = Self.sortedPeers(peers)
        lock.unlock()
        onPeersChanged?(sorted)
    }

    func updateLastClipboard(_ text: String) {
        lock.lock()
        lastClip = text
        lock.unlock()
    }

    func updateLastImageData(_ pngData: Data) {
        let hash = Self.sha256Hex(pngData)
        lock.lock()
        lastImageHash = hash
        lock.unlock()
    }

    func announceNow() {
        sendBeacon()
    }

    func getPeers() -> [ContinuityPeerInfo] {
        let now = Self.nowMs()
        lock.lock()
        peers = peers.filter { $0.value.isManual || (now &- $0.value.lastSeenMs <= Self.peerTTLMs) }
        let sorted = Self.sortedPeers(peers)
        lock.unlock()
        return sorted
    }

    func broadcastClipboard(_ text: String, excludingIP: String = "") {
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
        for p in list where excludingIP.isEmpty || p.ip != excludingIP {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                guard let self else { return }
                _ = try? Self.sendFrameRaw(
                    ip: p.ip,
                    port: p.tcpPort,
                    kind: Self.kindClipText,
                    selfId: self.selfId,
                    selfName: self.selfName,
                    selfOS: self.selfOS,
                    extraMeta: [:],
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
            extraMeta: [:],
            data: Data(text.utf8)
        )
    }

    func broadcastImageClipboard(_ pngData: Data, width: Int, height: Int) {
        guard isRunning(), !pngData.isEmpty, UInt64(pngData.count) <= Self.maxClipImageBytes else { return }
        let hash = Self.sha256Hex(pngData)
        lock.lock()
        if lastImageHash == hash {
            lock.unlock()
            return
        }
        lastImageHash = hash
        lock.unlock()

        let list = getPeers()
        let extra: [String: Any] = [
            "mime": "image/png",
            "width": width,
            "height": height,
        ]
        for p in list {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                guard let self else { return }
                _ = try? Self.sendFrameRaw(
                    ip: p.ip,
                    port: p.tcpPort,
                    kind: Self.kindClipImage,
                    selfId: self.selfId,
                    selfName: self.selfName,
                    selfOS: self.selfOS,
                    extraMeta: extra,
                    data: pngData
                )
            }
        }
    }

    func sendImageClipboard(to peer: ContinuityPeerInfo, pngData: Data, width: Int, height: Int) throws {
        guard !pngData.isEmpty, UInt64(pngData.count) <= Self.maxClipImageBytes else { return }
        updateLastImageData(pngData)
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindClipImage,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "mime": "image/png",
                "width": width,
                "height": height,
            ],
            data: pngData
        )
    }

    func sendUrlHandoff(to peer: ContinuityPeerInfo, url: String, title: String = "", autoOpen: Bool = false) throws {
        guard !url.isEmpty else { return }
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindUrlHandoff,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "title": title,
                "autoOpen": autoOpen,
            ],
            data: Data(url.utf8)
        )
    }

    func sendNotifPost(to peer: ContinuityPeerInfo, notif: MirroredNotification) throws {
        let extra: [String: Any] = [
            "notifKey": notif.notifKey,
            "pkg": notif.pkg,
            "appName": notif.appName,
            "title": notif.title,
            "text": notif.text,
            "subText": notif.subText,
            "postTime": notif.postTime,
            "canReply": notif.canReply,
            "otp": notif.otp,
            "vibrate": notif.vibrate,
            "category": notif.category,
            "adbHost": notif.adbHost,
            "adbPort": notif.adbPort,
        ]
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindNotifPost,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: extra,
            data: notif.iconPng ?? Data()
        )
    }

    func sendNotifRemove(toIP ip: String, port: UInt16, notifKey: String) throws {
        guard !ip.isEmpty, port > 0, !notifKey.isEmpty else { return }
        try Self.sendFrameRaw(
            ip: ip,
            port: port,
            kind: Self.kindNotifRemove,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: ["notifKey": notifKey],
            data: Data()
        )
    }

    func broadcastNotifRemove(notifKey: String) {
        guard !notifKey.isEmpty else { return }
        for p in getPeers() {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                try? self?.sendNotifRemove(toIP: p.ip, port: p.tcpPort, notifKey: notifKey)
            }
        }
    }

    func sendNotifAction(
        toIP ip: String,
        port: UInt16,
        notifKey: String,
        pkg: String,
        action: String,
        replyText: String? = nil
    ) throws {
        guard !ip.isEmpty, port > 0 else { return }
        let data = replyText.map { Data($0.utf8) } ?? Data()
        try Self.sendFrameRaw(
            ip: ip,
            port: port,
            kind: Self.kindNotifAction,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "notifKey": notifKey,
                "pkg": pkg,
                "action": action,
            ],
            data: data
        )
    }

    func sendGpsFix(to peer: ContinuityPeerInfo, fix: GpsFixPayload) throws {
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindGpsFix,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "lat": fix.lat,
                "lon": fix.lon,
                "alt": fix.alt,
                "acc": fix.acc,
                "speed": fix.speed,
                "bearing": fix.bearing,
                "enabled": fix.enabled,
            ],
            data: Data()
        )
    }

    func sendHapticEvent(to peer: ContinuityPeerInfo, kind: Int, durationMs: Int, intensity: Int) throws {
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindHapticEvent,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "kind": kind,
                "durationMs": durationMs,
                "intensity": intensity,
            ],
            data: Data()
        )
    }

    func sendPing(to peer: ContinuityPeerInfo) throws {
        try Self.sendFrameRaw(
            ip: peer.ip,
            port: peer.tcpPort,
            kind: Self.kindPing,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [:],
            data: Data()
        )
    }

    func sendSecureUiAction(
        toIP ip: String,
        port: UInt16,
        action: String,
        nodeId: Int,
        nx: Double,
        ny: Double,
        submit: Bool,
        globalAction: Int,
        secretText: String
    ) throws {
        let payload = secretText.data(using: .utf8) ?? Data()
        try Self.sendFrameRaw(
            ip: ip,
            port: port,
            kind: Self.kindSecureUiAction,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: [
                "tcpPort": Int(boundTcpPort),
                "action": action,
                "nodeId": nodeId,
                "nx": nx,
                "ny": ny,
                "submit": submit,
                "globalAction": globalAction,
            ],
            data: payload
        )
    }

    func sendFile(to peer: ContinuityPeerInfo, fileURL: URL) throws {
        let attrs = try FileManager.default.attributesOfItem(atPath: fileURL.path)
        if (attrs[.type] as? FileAttributeType) == .typeDirectory {
            throw NSError(domain: "ContinuityPeer", code: 21, userInfo: [NSLocalizedDescriptionKey: "Không hỗ trợ gửi trực tiếp thư mục qua OmniDrop"])
        }
        let safe = Self.sanitizeFilename(fileURL.lastPathComponent)
        let fh = try FileHandle(forReadingFrom: fileURL)
        defer { try? fh.close() }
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

    private func resolvePeerPort(peerId: String, peerIP: String) -> UInt16 {
        lock.lock()
        defer { lock.unlock() }
        if !peerId.isEmpty, let match = peers[peerId] {
            return match.tcpPort
        }
        if let ipMatch = peers.values.first(where: { $0.ip == peerIP }) {
            return ipMatch.tcpPort
        }
        return Self.defaultPort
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
        let fromId = (metaObj["id"] as? String) ?? ""
        let fromNameRaw = (metaObj["name"] as? String) ?? ""
        let fromName = fromNameRaw.isEmpty ? peerIP : fromNameRaw

        guard let lenData = Self.readExact(fd: fd, count: 8) else { return }
        let dataLen = Self.readU64BE(lenData, 0)

        switch kind {
        case Self.kindClipText:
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

        case Self.kindFilePush:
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
                if n < 0 && errno == EINTR {
                    continue
                }
                if n <= 0 {
                    try? fh.close()
                    try? FileManager.default.removeItem(at: dstURL)
                    return
                }
                do {
                    try fh.write(contentsOf: Data(buf[0..<n]))
                } catch {
                    try? fh.close()
                    try? FileManager.default.removeItem(at: dstURL)
                    return
                }
                rem -= UInt64(n)
            }
            try? fh.close()
            onFileReceived?(fromName, dstURL, dataLen)

        case Self.kindPing:
            if dataLen > 0 {
                guard dataLen <= 65536, Self.readExact(fd: fd, count: Int(dataLen)) != nil else { return }
            }

        case Self.kindClipImage:
            guard dataLen > 0, dataLen <= Self.maxClipImageBytes else { return }
            guard let imgData = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
            let hash = Self.sha256Hex(imgData)
            var emit = false
            lock.lock()
            if lastImageHash != hash {
                lastImageHash = hash
                emit = true
            }
            lock.unlock()
            if emit {
                let width = (metaObj["width"] as? NSNumber)?.intValue ?? 0
                let height = (metaObj["height"] as? NSNumber)?.intValue ?? 0
                onImageClipboardReceived?(fromName, imgData, width, height)
            }

        case Self.kindUrlHandoff:
            guard dataLen > 0, dataLen <= 65536 else { return }
            guard let body = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
            let urlStr = (String(data: body, encoding: .utf8) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !urlStr.isEmpty {
                let title = (metaObj["title"] as? String) ?? ""
                let autoOpen = (metaObj["autoOpen"] as? Bool) ?? (metaObj["auto_open"] as? Bool) ?? false
                onUrlHandoffReceived?(UrlHandoffEvent(
                    fromName: fromName,
                    fromIP: peerIP,
                    url: urlStr,
                    title: title,
                    autoOpen: autoOpen
                ))
            }

        case Self.kindNotifPost:
            guard dataLen <= 512 * 1024 else { return }
            let iconData: Data?
            if dataLen > 0 {
                guard let d = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
                iconData = d
            } else {
                iconData = nil
            }
            let adbHostRaw = (metaObj["adbHost"] as? String) ?? ""
            let notif = MirroredNotification(
                id: fromId,
                fromName: fromName,
                fromIP: peerIP,
                fromPort: resolvePeerPort(peerId: fromId, peerIP: peerIP),
                notifKey: (metaObj["notifKey"] as? String) ?? "",
                pkg: (metaObj["pkg"] as? String) ?? "",
                appName: (metaObj["appName"] as? String) ?? ((metaObj["pkg"] as? String) ?? "Android"),
                title: (metaObj["title"] as? String) ?? "",
                text: (metaObj["text"] as? String) ?? "",
                subText: (metaObj["subText"] as? String) ?? "",
                postTime: (metaObj["postTime"] as? NSNumber)?.int64Value ?? 0,
                canReply: (metaObj["canReply"] as? Bool) ?? false,
                otp: (metaObj["otp"] as? String) ?? "",
                vibrate: (metaObj["vibrate"] as? Bool) ?? false,
                category: (metaObj["category"] as? String) ?? "",
                adbHost: adbHostRaw.isEmpty ? peerIP : adbHostRaw,
                adbPort: (metaObj["adbPort"] as? NSNumber)?.intValue ?? 0,
                iconPng: iconData
            )
            onNotifPostReceived?(notif)

        case Self.kindNotifRemove:
            if dataLen > 0 {
                guard dataLen <= 4096, Self.readExact(fd: fd, count: Int(dataLen)) != nil else { return }
            }
            let notifKey = (metaObj["notifKey"] as? String) ?? ""
            if !notifKey.isEmpty {
                onNotifRemoveReceived?(fromName, notifKey)
            }

        case Self.kindNotifAction:
            guard dataLen <= 65536 else { return }
            let replyText: String
            if dataLen > 0 {
                guard let d = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
                replyText = String(data: d, encoding: .utf8) ?? ""
            } else {
                replyText = ""
            }
            let notifKey = (metaObj["notifKey"] as? String) ?? ""
            let pkg = (metaObj["pkg"] as? String) ?? ""
            let action = (metaObj["action"] as? String) ?? ""
            onNotifActionReceived?(fromName, notifKey, pkg, action, replyText)

        case Self.kindGpsFix:
            if dataLen > 0 {
                guard dataLen <= 4096, Self.readExact(fd: fd, count: Int(dataLen)) != nil else { return }
            }
            let fix = GpsFixPayload(
                lat: (metaObj["lat"] as? NSNumber)?.doubleValue ?? 0.0,
                lon: (metaObj["lon"] as? NSNumber)?.doubleValue ?? 0.0,
                alt: (metaObj["alt"] as? NSNumber)?.doubleValue ?? 0.0,
                acc: (metaObj["acc"] as? NSNumber)?.doubleValue ?? 5.0,
                speed: (metaObj["speed"] as? NSNumber)?.doubleValue ?? 0.0,
                bearing: (metaObj["bearing"] as? NSNumber)?.doubleValue ?? 0.0,
                enabled: (metaObj["enabled"] as? Bool) ?? true
            )
            onGpsFixReceived?(fromName, fix)

        case Self.kindHapticEvent:
            if dataLen > 0 {
                guard dataLen <= 4096, Self.readExact(fd: fd, count: Int(dataLen)) != nil else { return }
            }
            let ev = HapticRelayEvent(
                fromName: fromName,
                kind: (metaObj["kind"] as? NSNumber)?.intValue ?? 0,
                durationMs: (metaObj["durationMs"] as? NSNumber)?.intValue ?? 0,
                intensity: (metaObj["intensity"] as? NSNumber)?.intValue ?? 0
            )
            onHapticEventReceived?(ev)

        case Self.kindSecureUi:
            guard dataLen > 0, dataLen <= Self.maxSecureUiBytes,
                  let body = Self.readExact(fd: fd, count: Int(dataLen)) else { return }
            if var snap = try? JSONDecoder().decode(SecureUiSnapshot.self, from: body) {
                if snap.w <= 0 { snap.w = 1440 }
                if snap.h <= 0 { snap.h = 2960 }
                onSecureUiReceived?(fromName, peerIP, snap)
            }

        case Self.kindSecureUiAction:
            if dataLen > 0 {
                guard dataLen <= 65536, Self.readExact(fd: fd, count: Int(dataLen)) != nil else { return }
            }

        default:
            return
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
            let prole = (json["role"] as? String) ?? ""
            let padb = (json["adbPort"] as? NSNumber)?.intValue ?? 0
            let prelayInt = (json["relayPort"] as? NSNumber)?.intValue ?? 0
            let prelay: UInt16 = (prelayInt > 0 && prelayInt <= 65535) ? UInt16(prelayInt) : 0
            let papInt = (json["appliancePort"] as? NSNumber)?.intValue ?? 0
            let pap: UInt16 = (papInt > 0 && papInt <= 65535) ? UInt16(papInt) : 0
            let phpInt = (json["headlessPort"] as? NSNumber)?.intValue ?? 0
            let php: UInt16 = (phpInt > 0 && phpInt <= 65535) ? UInt16(phpInt) : 0
            let ptier = (json["privilegeTier"] as? String) ?? ""
            let pcode = (json["codename"] as? String) ?? ""
            let now = Self.nowMs()

            lock.lock()
            let prev = peers[pid]
            let manualRemoved = peers.contains { $0.value.isManual && $0.value.ip == ip && $0.key != pid }
            if manualRemoved {
                peers = peers.filter { !($0.value.isManual && $0.value.ip == ip && $0.key != pid) }
            }
            let next = ContinuityPeerInfo(
                id: pid,
                name: pname,
                os: pos,
                ip: ip,
                tcpPort: UInt16(tcpPortInt),
                lastSeenMs: now,
                role: prole,
                adbPort: padb,
                isManual: false,
                relayPort: prelay,
                appliancePort: pap,
                headlessPort: php,
                privilegeTier: ptier,
                codename: pcode
            )
            let changed = manualRemoved
                || (prev?.ip != next.ip)
                || (prev?.tcpPort != next.tcpPort)
                || (prev?.name != next.name)
                || (prev?.role != next.role)
                || (prev?.adbPort != next.adbPort)
                || (prev?.relayPort != next.relayPort)
                || (prev?.appliancePort != next.appliancePort)
                || (prev?.headlessPort != next.headlessPort)
                || (prev?.privilegeTier != next.privilegeTier)
                || (prev?.codename != next.codename)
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
        peers = peers.filter { $0.value.isManual || (now &- $0.value.lastSeenMs <= Self.peerTTLMs) }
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
        let rport = selfRelayPort
        lock.unlock()
        guard fd >= 0, tport > 0 else { return }

        let obj: [String: Any] = [
            "v": 2,
            "id": selfId,
            "name": selfName,
            "os": selfOS,
            "tcpPort": Int(tport),
            "role": selfRole,
            "adbPort": selfAdbPort,
            "relayPort": Int(rport),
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
        var extra: [String: Any] = [:]
        if let f = filename {
            extra["filename"] = f
        }
        try sendFrameRaw(
            ip: ip,
            port: port,
            kind: kind,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: extra,
            data: data
        )
    }

    static func sendFrameRaw(
        ip: String,
        port: UInt16,
        kind: UInt8,
        selfId: String,
        selfName: String,
        selfOS: String,
        extraMeta: [String: Any],
        data: Data
    ) throws {
        let fd = try connectTCP(ip: ip, port: port)
        defer { Darwin.close(fd) }

        try writeHeader(
            fd: fd,
            kind: kind,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: extraMeta,
            dataLen: UInt64(data.count)
        )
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

        try writeHeader(
            fd: fd,
            kind: kindFilePush,
            selfId: selfId,
            selfName: selfName,
            selfOS: selfOS,
            extraMeta: ["filename": filename, "size": size],
            dataLen: size
        )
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
        extraMeta: [String: Any],
        dataLen: UInt64
    ) throws {
        var meta = extraMeta
        meta["id"] = selfId
        meta["name"] = selfName
        meta["os"] = selfOS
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
                if n < 0 && errno == EINTR { continue }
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
                if n < 0 && errno == EINTR { continue }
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
            if n < 0 && errno == EINTR { continue }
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

    static func uniqueTargetURL(dir: URL, filename: String) -> URL {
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
    let imgSem = DispatchSemaphore(value: 0)
    let urlSem = DispatchSemaphore(value: 0)
    let notifPostSem = DispatchSemaphore(value: 0)
    let notifRemoveSem = DispatchSemaphore(value: 0)
    let notifActionSem = DispatchSemaphore(value: 0)
    let gpsSem = DispatchSemaphore(value: 0)
    let hapticSem = DispatchSemaphore(value: 0)
    let secureUiSem = DispatchSemaphore(value: 0)

    var gotClip = ""
    var gotFileURL: URL?
    var gotFileSize: UInt64 = 0
    var gotImgData = Data()
    var gotImgW = 0
    var gotImgH = 0
    var gotUrlEvent: UrlHandoffEvent?
    var gotNotif: MirroredNotification?
    var gotRemovedKey = ""
    var gotAction: (key: String, pkg: String, act: String, reply: String) = ("", "", "", "")
    var gotGps: GpsFixPayload?
    var gotHaptic: HapticRelayEvent?
    var gotSecureUi: SecureUiSnapshot?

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
    peerB.onImageClipboardReceived = { from, data, w, h in
        if from == "SwiftHostA" {
            gotImgData = data
            gotImgW = w
            gotImgH = h
            imgSem.signal()
        }
    }
    peerB.onUrlHandoffReceived = { ev in
        if ev.fromName == "SwiftHostA" {
            gotUrlEvent = ev
            urlSem.signal()
        }
    }
    peerB.onNotifPostReceived = { n in
        if n.fromName == "SwiftHostA" {
            gotNotif = n
            notifPostSem.signal()
        }
    }
    peerB.onNotifRemoveReceived = { from, key in
        if from == "SwiftHostA" {
            gotRemovedKey = key
            notifRemoveSem.signal()
        }
    }
    peerB.onNotifActionReceived = { from, key, pkg, act, reply in
        if from == "SwiftHostA" {
            gotAction = (key, pkg, act, reply)
            notifActionSem.signal()
        }
    }
    peerB.onGpsFixReceived = { from, fix in
        if from == "SwiftHostA" {
            gotGps = fix
            gpsSem.signal()
        }
    }
    peerB.onHapticEventReceived = { ev in
        if ev.fromName == "SwiftHostA" {
            gotHaptic = ev
            hapticSem.signal()
        }
    }
    peerB.onSecureUiReceived = { _, _, snap in
        gotSecureUi = snap
        secureUiSem.signal()
    }

    peerB.start()
    peerA.start()
    defer {
        peerA.stop()
        peerB.stop()
    }

    let targetPeerB = ContinuityPeerInfo(
        id: "swift_b",
        name: "SwiftHostB",
        os: "darwin",
        ip: "127.0.0.1",
        tcpPort: peerB.boundTcpPort,
        lastSeenMs: 0,
        role: "desktop",
        adbPort: 0
    )
    peerA.addManualPeer(
        id: targetPeerB.id,
        name: targetPeerB.name,
        os: targetPeerB.os,
        ip: targetPeerB.ip,
        tcpPort: targetPeerB.tcpPort,
        role: "desktop",
        adbPort: 0
    )

    // 1. KIND_CLIP_TEXT
    peerA.broadcastClipboard("Swift Continuity Việt OK")
    guard clipSem.wait(timeout: .now() + 3.0) == .success, gotClip == "Swift Continuity Việt OK" else {
        return false
    }

    // 2. KIND_FILE_PUSH + path traversal sanitization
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

    // 3. KIND_PING
    do {
        try peerA.sendPing(to: targetPeerB)
    } catch {
        return false
    }

    // 4. KIND_CLIP_IMAGE (real 2x2 PNG via NSBitmapImageRep + PasteboardImageHelper)
    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: 2,
        pixelsHigh: 2,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ), let syntheticPng = rep.representation(using: .png, properties: [:]) else {
        return false
    }
    let syntheticImg = NSImage(size: NSSize(width: 2, height: 2))
    syntheticImg.addRepresentation(rep)
    guard let pbConverted = PasteboardImageHelper.imageToPNG(syntheticImg),
          pbConverted.width == 2, pbConverted.height == 2, !pbConverted.data.isEmpty else {
        return false
    }

    do {
        try peerA.sendImageClipboard(to: targetPeerB, pngData: syntheticPng, width: 2, height: 2)
    } catch {
        return false
    }
    guard imgSem.wait(timeout: .now() + 3.0) == .success,
          gotImgData == syntheticPng,
          gotImgW == 2,
          gotImgH == 2 else {
        return false
    }

    // 5. KIND_URL_HANDOFF
    do {
        try peerA.sendUrlHandoff(to: targetPeerB, url: "https://example.com/omni?v=6", title: "Omni-Cute Docs", autoOpen: true)
    } catch {
        return false
    }
    guard urlSem.wait(timeout: .now() + 3.0) == .success,
          let uEv = gotUrlEvent,
          uEv.url == "https://example.com/omni?v=6",
          uEv.title == "Omni-Cute Docs",
          uEv.autoOpen == true else {
        return false
    }

    // 6. KIND_NOTIF_POST (with OTP + Reply + Icon PNG)
    let testNotif = MirroredNotification(
        id: "swift_a",
        fromName: "SwiftHostA",
        fromIP: "127.0.0.1",
        fromPort: peerA.boundTcpPort,
        notifKey: "0|com.vng.zalo|42|null|1023",
        pkg: "com.vng.zalo",
        appName: "Zalo",
        title: "Mã xác thực OTP",
        text: "Mã OTP của bạn là 849201",
        subText: "Bảo mật",
        postTime: 1700000000123,
        canReply: true,
        otp: "849201",
        vibrate: true,
        category: "msg",
        adbHost: "127.0.0.1",
        adbPort: 5555,
        iconPng: syntheticPng
    )
    do {
        try peerA.sendNotifPost(to: targetPeerB, notif: testNotif)
    } catch {
        return false
    }
    guard notifPostSem.wait(timeout: .now() + 3.0) == .success,
          let rNotif = gotNotif,
          rNotif.notifKey == testNotif.notifKey,
          rNotif.pkg == "com.vng.zalo",
          rNotif.appName == "Zalo",
          rNotif.otp == "849201",
          rNotif.canReply == true,
          rNotif.vibrate == true,
          rNotif.adbPort == 5555,
          rNotif.iconPng == syntheticPng else {
        return false
    }

    // 7. KIND_NOTIF_REMOVE
    do {
        try peerA.sendNotifRemove(toIP: "127.0.0.1", port: peerB.boundTcpPort, notifKey: testNotif.notifKey)
    } catch {
        return false
    }
    guard notifRemoveSem.wait(timeout: .now() + 3.0) == .success,
          gotRemovedKey == testNotif.notifKey else {
        return false
    }

    // 8. KIND_NOTIF_ACTION (reply UTF-8)
    do {
        try peerA.sendNotifAction(
            toIP: "127.0.0.1",
            port: peerB.boundTcpPort,
            notifKey: testNotif.notifKey,
            pkg: "com.vng.zalo",
            action: "reply",
            replyText: "Đã nhận nha"
        )
    } catch {
        return false
    }
    guard notifActionSem.wait(timeout: .now() + 3.0) == .success,
          gotAction.key == testNotif.notifKey,
          gotAction.pkg == "com.vng.zalo",
          gotAction.act == "reply",
          gotAction.reply == "Đã nhận nha" else {
        return false
    }

    // 9. KIND_GPS_FIX
    let fix = GpsFixPayload(lat: 10.776889, lon: 106.700806, alt: 12.5, acc: 3.2, speed: 1.5, bearing: 90.0, enabled: true)
    do {
        try peerA.sendGpsFix(to: targetPeerB, fix: fix)
    } catch {
        return false
    }
    guard gpsSem.wait(timeout: .now() + 3.0) == .success,
          let rGps = gotGps,
          abs(rGps.lat - fix.lat) < 0.00001,
          abs(rGps.lon - fix.lon) < 0.00001,
          rGps.enabled == true else {
        return false
    }

    // 10. KIND_HAPTIC_EVENT
    do {
        try peerA.sendHapticEvent(to: targetPeerB, kind: 5, durationMs: 35, intensity: 200)
    } catch {
        return false
    }
    guard hapticSem.wait(timeout: .now() + 3.0) == .success,
          let rHap = gotHaptic,
          rHap.kind == 5,
          rHap.durationMs == 35,
          rHap.intensity == 200 else {
        return false
    }

    // 11. KIND_SECURE_UI inbound + KIND_SECURE_UI_ACTION outbound
    let expectedUi = SecureUiSnapshot(
        secure: true,
        locked: true,
        pkg: "com.android.systemui",
        title: "Keyguard",
        w: 1440,
        h: 2960,
        seq: 12,
        nodes: [
            SecureUiNode(id: 0, k: "password", t: "", h: "PIN", r: "pinEntry", f: true, c: true, e: true, ck: false, b: [100, 300, 1340, 460])
        ]
    )
    do {
        let uiData = try JSONEncoder().encode(expectedUi)
        try ContinuityPeer.sendFrameRaw(
            ip: "127.0.0.1",
            port: peerB.boundTcpPort,
            kind: ContinuityPeer.kindSecureUi,
            selfId: "agent_1",
            selfName: "Pixel 3 XL",
            selfOS: "android",
            extraMeta: [:],
            data: uiData
        )
    } catch {
        return false
    }
    guard secureUiSem.wait(timeout: .now() + 3.0) == .success,
          gotSecureUi == expectedUi else {
        return false
    }
    do {
        try peerA.sendSecureUiAction(
            toIP: "127.0.0.1",
            port: peerB.boundTcpPort,
            action: "set_text",
            nodeId: 0,
            nx: 0.5,
            ny: 0.2,
            submit: true,
            globalAction: 0,
            secretText: "1234"
        )
    } catch {
        return false
    }

    return true
}
