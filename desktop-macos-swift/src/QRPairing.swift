import AppKit
import CoreImage
import Foundation

func makeQRCardImage(payload: String, cardSize: CGFloat = 280, padding: CGFloat = 20) -> NSImage? {
    guard let data = payload.data(using: .utf8),
          let filter = CIFilter(name: "CIQRCodeGenerator") else {
        return nil
    }
    filter.setValue(data, forKey: "inputMessage")
    filter.setValue("M", forKey: "inputCorrectionLevel")

    guard let outputImage = filter.outputImage else { return nil }
    let context = CIContext(options: nil)
    guard let cgQR = context.createCGImage(outputImage, from: outputImage.extent) else {
        return nil
    }

    let size = NSSize(width: cardSize, height: cardSize)
    let cardImage = NSImage(size: size)
    cardImage.lockFocus()
    defer { cardImage.unlockFocus() }

    NSColor.white.setFill()
    NSBezierPath(rect: NSRect(origin: .zero, size: size)).fill()

    let drawSize = cardSize - (padding * 2)
    let drawRect = NSRect(x: padding, y: padding, width: drawSize, height: drawSize)
    if let nsCtx = NSGraphicsContext.current {
        nsCtx.imageInterpolation = .none
        nsCtx.cgContext.interpolationQuality = .none
        nsCtx.cgContext.draw(cgQR, in: drawRect)
    }
    return cardImage
}

private final class QRPairingSessionState: @unchecked Sendable {
    private let lock = NSLock()
    private var _sessionID: Int = 0
    private var _serviceName: String = ""
    private var _password: String = ""
    private var _attemptInProgress: Bool = false
    private var _sessionFinished: Bool = false

    func reset() -> (sessionID: Int, serviceName: String, password: String, payload: String) {
        lock.lock()
        defer { lock.unlock() }
        _sessionID += 1
        _serviceName = "studio-" + randomAlnum(10)
        _password = randomAlnum(12)
        _attemptInProgress = false
        _sessionFinished = false
        let payload = "WIFI:T:ADB;S:\(_serviceName);P:\(_password);;"
        return (_sessionID, _serviceName, _password, payload)
    }

    func snapshot() -> (sessionID: Int, serviceName: String, password: String, busy: Bool) {
        lock.lock()
        defer { lock.unlock() }
        return (_sessionID, _serviceName, _password, _attemptInProgress || _sessionFinished)
    }

    func tryBeginAttempt(for sessionID: Int) -> (serviceName: String, password: String)? {
        lock.lock()
        defer { lock.unlock() }
        guard sessionID == _sessionID, !_attemptInProgress, !_sessionFinished else { return nil }
        _attemptInProgress = true
        return (_serviceName, _password)
    }

    func finishAttempt(for sessionID: Int) {
        lock.lock()
        defer { lock.unlock() }
        guard sessionID == _sessionID else { return }
        _attemptInProgress = false
        _sessionFinished = true
    }

    func failAttempt(for sessionID: Int) {
        lock.lock()
        defer { lock.unlock() }
        guard sessionID == _sessionID else { return }
        _attemptInProgress = false
    }

    func isCurrent(_ sessionID: Int) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return sessionID == _sessionID
    }
}

final class QRPairingWindowController: NSObject, NSWindowDelegate, NetServiceBrowserDelegate, NetServiceDelegate {
    private let store: HistoryStore
    private let state = QRPairingSessionState()
    private var window: NSWindow!
    private var qrImageView: NSImageView!
    private var spinner: NSProgressIndicator!
    private var statusLabel: NSTextField!
    private var refreshButton: NSButton!
    private var manualButton: NSButton!
    private var closeButton: NSButton!
    private var pairingBrowser: NetServiceBrowser?
    private var resolvingServices: [NetService] = []
    private let pollLock = NSLock()
    private var _pollingActive = true
    private var completed = false

    private func isPollingActive() -> Bool {
        pollLock.lock()
        let v = _pollingActive
        pollLock.unlock()
        return v
    }

    private func setPollingActive(_ active: Bool) {
        pollLock.lock()
        _pollingActive = active
        pollLock.unlock()
    }

    var onPairedSuccess: ((String, String) -> Void)?
    var onCancelled: (() -> Void)?

    init(store: HistoryStore) {
        self.store = store
        super.init()
        buildWindow()
        startNewSession()
        startPolling()
    }

    func show() {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func close() {
        stopPairingBrowser()
        setPollingActive(false)
        window.close()
    }

    func windowWillClose(_ notification: Notification) {
        stopPairingBrowser()
        setPollingActive(false)
        if !completed {
            onCancelled?()
        }
    }

    private func startPairingBrowser() {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.isPollingActive(), !self.completed else { return }
            self.stopPairingBrowserOnMain()
            let browser = NetServiceBrowser()
            browser.delegate = self
            browser.searchForServices(ofType: "_adb-tls-pairing._tcp.", inDomain: "local.")
            self.pairingBrowser = browser
        }
    }

    private func stopPairingBrowser() {
        if Thread.isMainThread {
            stopPairingBrowserOnMain()
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.stopPairingBrowserOnMain()
            }
        }
    }

    private func stopPairingBrowserOnMain() {
        pairingBrowser?.stop()
        pairingBrowser?.delegate = nil
        pairingBrowser = nil
        for svc in resolvingServices {
            svc.stop()
            svc.delegate = nil
        }
        resolvingServices.removeAll()
    }

    private func serviceNameMatchesSession(_ foundName: String, expected: String) -> Bool {
        let a = foundName.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let b = expected.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !a.isEmpty, !b.isEmpty else { return false }
        return a == b || a.hasPrefix(b + ".")
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didFind service: NetService, moreComing: Bool) {
        let snap = state.snapshot()
        guard !snap.busy, serviceNameMatchesSession(service.name, expected: snap.serviceName) else { return }
        if !resolvingServices.contains(where: { $0 === service }) {
            resolvingServices.append(service)
        }
        service.delegate = self
        service.resolve(withTimeout: 6.0)
    }

    func netServiceDidResolveAddress(_ sender: NetService) {
        let snap = state.snapshot()
        let targets = extractSortedNetServiceTargets(addresses: sender.addresses ?? [], port: sender.port)
        resolvingServices.removeAll { $0 === sender }
        guard !targets.isEmpty, serviceNameMatchesSession(sender.name, expected: snap.serviceName) else { return }
        guard let active = state.tryBeginAttempt(for: snap.sessionID) else { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            self?.handlePairing(sessionID: snap.sessionID, targets: targets, password: active.password, pairedVia: "qr")
        }
    }

    func netService(_ sender: NetService, didNotResolve errorDict: [String: NSNumber]) {
        resolvingServices.removeAll { $0 === sender }
    }

    private func buildWindow() {
        let winSize = NSSize(width: 420, height: 520)
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: winSize),
            styleMask: [.titled, .closable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Ghép nối QR"
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()

        let bg = NSVisualEffectView(frame: NSRect(origin: .zero, size: winSize))
        bg.material = .underWindowBackground
        bg.blendingMode = .behindWindow
        bg.state = .active
        window.contentView = bg

        let iconView = NSImageView()
        iconView.image = SvgIcons.image("qr-code", size: 22, tint: .controlAccentColor)
        iconView.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            iconView.widthAnchor.constraint(equalToConstant: 24),
            iconView.heightAnchor.constraint(equalToConstant: 24),
        ])

        let titleLabel = NSTextField(labelWithString: "Quét mã QR để thêm thiết bị")
        titleLabel.font = NSFont.systemFont(ofSize: 16, weight: .semibold)
        titleLabel.alignment = .center

        let headerRow = NSStackView(views: [iconView, titleLabel])
        headerRow.orientation = .horizontal
        headerRow.alignment = .centerY
        headerRow.spacing = 8
        headerRow.translatesAutoresizingMaskIntoConstraints = false

        let guideLabel = NSTextField(wrappingLabelWithString: "Cài đặt → Hệ thống → Tùy chọn nhà phát triển → Gỡ lỗi không dây → Ghép nối thiết bị bằng mã QR")
        guideLabel.font = NSFont.systemFont(ofSize: 12)
        guideLabel.textColor = .secondaryLabelColor
        guideLabel.alignment = .center
        guideLabel.translatesAutoresizingMaskIntoConstraints = false

        let qrContainer = NSView()
        qrContainer.wantsLayer = true
        qrContainer.layer?.backgroundColor = NSColor.white.cgColor
        qrContainer.layer?.cornerRadius = 16
        qrContainer.layer?.shadowColor = NSColor.black.cgColor
        qrContainer.layer?.shadowOpacity = 0.16
        qrContainer.layer?.shadowRadius = 12
        qrContainer.layer?.shadowOffset = NSSize(width: 0, height: -4)
        qrContainer.translatesAutoresizingMaskIntoConstraints = false

        qrImageView = NSImageView()
        qrImageView.imageScaling = .scaleProportionallyUpOrDown
        qrImageView.wantsLayer = true
        qrImageView.layer?.cornerRadius = 16
        qrImageView.layer?.masksToBounds = true
        qrImageView.translatesAutoresizingMaskIntoConstraints = false
        qrContainer.addSubview(qrImageView)

        spinner = NSProgressIndicator()
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        spinner.translatesAutoresizingMaskIntoConstraints = false

        statusLabel = NSTextField(wrappingLabelWithString: "Đang chờ thiết bị quét mã QR...")
        statusLabel.font = NSFont.systemFont(ofSize: 12.5, weight: .medium)
        statusLabel.textColor = .labelColor
        statusLabel.alignment = .left
        statusLabel.maximumNumberOfLines = 3
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.cell?.truncatesLastVisibleLine = true
        statusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        let statusStack = NSStackView(views: [spinner, statusLabel])
        statusStack.orientation = .horizontal
        statusStack.alignment = .centerY
        statusStack.spacing = 8
        statusStack.translatesAutoresizingMaskIntoConstraints = false

        refreshButton = NSButton(title: "Tạo mã mới", target: self, action: #selector(onRefreshClicked))
        refreshButton.bezelStyle = .rounded

        manualButton = NSButton(title: "Nhập mã 6 số", target: self, action: #selector(onManualClicked))
        manualButton.bezelStyle = .rounded

        closeButton = NSButton(title: "Đóng", target: self, action: #selector(onCloseClicked))
        closeButton.bezelStyle = .rounded
        closeButton.keyEquivalent = "\u{1b}"

        let buttonStack = NSStackView(views: [refreshButton, manualButton, closeButton])
        buttonStack.orientation = .horizontal
        buttonStack.distribution = .fillEqually
        buttonStack.spacing = 10
        buttonStack.translatesAutoresizingMaskIntoConstraints = false

        bg.addSubview(headerRow)
        bg.addSubview(guideLabel)
        bg.addSubview(qrContainer)
        bg.addSubview(statusStack)
        bg.addSubview(buttonStack)

        NSLayoutConstraint.activate([
            headerRow.topAnchor.constraint(equalTo: bg.topAnchor, constant: 34),
            headerRow.centerXAnchor.constraint(equalTo: bg.centerXAnchor),

            guideLabel.topAnchor.constraint(equalTo: headerRow.bottomAnchor, constant: 10),
            guideLabel.leadingAnchor.constraint(equalTo: bg.leadingAnchor, constant: 26),
            guideLabel.trailingAnchor.constraint(equalTo: bg.trailingAnchor, constant: -26),

            qrContainer.topAnchor.constraint(equalTo: guideLabel.bottomAnchor, constant: 18),
            qrContainer.centerXAnchor.constraint(equalTo: bg.centerXAnchor),
            qrContainer.widthAnchor.constraint(equalToConstant: 280),
            qrContainer.heightAnchor.constraint(equalToConstant: 280),

            qrImageView.topAnchor.constraint(equalTo: qrContainer.topAnchor),
            qrImageView.bottomAnchor.constraint(equalTo: qrContainer.bottomAnchor),
            qrImageView.leadingAnchor.constraint(equalTo: qrContainer.leadingAnchor),
            qrImageView.trailingAnchor.constraint(equalTo: qrContainer.trailingAnchor),

            statusStack.topAnchor.constraint(equalTo: qrContainer.bottomAnchor, constant: 18),
            statusStack.leadingAnchor.constraint(equalTo: bg.leadingAnchor, constant: 28),
            statusStack.trailingAnchor.constraint(equalTo: bg.trailingAnchor, constant: -28),
            statusStack.bottomAnchor.constraint(lessThanOrEqualTo: buttonStack.topAnchor, constant: -10),

            buttonStack.leadingAnchor.constraint(equalTo: bg.leadingAnchor, constant: 24),
            buttonStack.trailingAnchor.constraint(equalTo: bg.trailingAnchor, constant: -24),
            buttonStack.bottomAnchor.constraint(equalTo: bg.bottomAnchor, constant: -20),
        ])
    }

    private func startNewSession() {
        let session = state.reset()
        qrImageView.image = makeQRCardImage(payload: session.payload)
        setStatus("Đang chờ thiết bị quét mã QR...", color: .labelColor, spinning: true)
        startPairingBrowser()
    }

    private func setStatus(_ text: String, color: NSColor, spinning: Bool) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.statusLabel.stringValue = text
            self.statusLabel.toolTip = text
            self.statusLabel.textColor = color
            self.spinner.isHidden = !spinning
            if spinning {
                self.spinner.startAnimation(nil)
            } else {
                self.spinner.stopAnimation(nil)
            }
        }
    }

    private func pairingHintIPs() -> [String] {
        var ips: [String] = []
        for dev in store.load().devices where !dev.lastIP.isEmpty {
            if !ips.contains(dev.lastIP) { ips.append(dev.lastIP) }
        }
        return ips
    }

    private func startPolling() {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            _ = runCommand(adbPath, ["start-server"])
            var iter = 0
            while let self, self.isPollingActive() {
                let snap = self.state.snapshot()
                if !snap.busy {
                    iter += 1
                    let hints = self.pairingHintIPs()
                    var candidateTargets: [String] = []
                    // Primary: RFC 6762 §6.7 unicast-reply DNS-SD (sub-20ms on Mesh Wi-Fi even when
                    // multicast replies are dropped and `adb mdns services` is empty).
                    for entry in discoverMdnsUnicastAdbService(
                        "_adb-tls-pairing._tcp",
                        expectedInstance: snap.serviceName,
                        hintIPs: hints,
                        timeoutMs: 650
                    ) {
                        if self.serviceNameMatchesSession(entry.serial, expected: snap.serviceName)
                            && !candidateTargets.contains(entry.target) {
                            candidateTargets.append(entry.target)
                        }
                    }
                    if candidateTargets.isEmpty {
                        let res = runCommand(adbPath, ["mdns", "services"])
                        if res.status == 0 {
                            for line in res.output.split(whereSeparator: \.isNewline) {
                                let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
                                guard fields.count >= 3 else { continue }
                                let svcName = fields[0]
                                let svcType = fields[1]
                                let addr = fields[2]

                                let nameMatches = self.serviceNameMatchesSession(svcName, expected: snap.serviceName)
                                let typeMatches = svcType.hasPrefix("_adb-tls-pairing._tcp")
                                if nameMatches && typeMatches && !candidateTargets.contains(addr) {
                                    candidateTargets.append(addr)
                                }
                            }
                        }
                    }
                    if candidateTargets.isEmpty && (iter % 2 == 0) {
                        for entry in discoverBonjourAdbPairing(expectedInstance: snap.serviceName, hintIPs: hints) {
                            if self.serviceNameMatchesSession(entry.serial, expected: snap.serviceName)
                                && !candidateTargets.contains(entry.target) {
                                candidateTargets.append(entry.target)
                            }
                        }
                    }
                    if !candidateTargets.isEmpty {
                        if let active = self.state.tryBeginAttempt(for: snap.sessionID) {
                            self.handlePairing(sessionID: snap.sessionID, targets: candidateTargets, password: active.password, pairedVia: "qr")
                        }
                    }
                }
                Thread.sleep(forTimeInterval: 0.35)
            }
        }
    }

    private func handlePairing(sessionID: Int, targets: [String], password: String, pairedVia: String) {
        var pairedAddr = ""
        var lastErr = ""
        for addr in targets {
            guard state.isCurrent(sessionID) else { return }
            setStatus("Đã tìm thấy thiết bị tại \(addr), đang ghép nối...", color: .labelColor, spinning: true)
            let pairRes = runCommandWithTimeout(adbPath, ["pair", addr, password], timeoutMs: 15_000)
            let ok = (pairRes.status == 0) || pairRes.output.localizedCaseInsensitiveContains("Successfully paired")
            if ok {
                pairedAddr = addr
                break
            }
            lastErr = pairRes.output.isEmpty ? "adb pair trả về mã \(pairRes.status)" : pairRes.output
        }

        guard state.isCurrent(sessionID) else { return }
        if !pairedAddr.isEmpty {
            state.finishAttempt(for: sessionID)
            let pairedIP = splitHostPort(pairedAddr)?.host ?? ""
            setStatus("Ghép nối thành công! Đang kết nối và mở cổng Wi-Fi ADB :5555...", color: .systemGreen, spinning: true)

            let conn = connectAndRecord(pairedIP: pairedIP, pairedVia: pairedVia)
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.completed = true
                self.stopPairingBrowserOnMain()
                self.setPollingActive(false)
                let cb = self.onPairedSuccess
                self.window.close()
                cb?(conn.serial, conn.target)
            }
        } else {
            state.failAttempt(for: sessionID)
            let errText = lastErr.isEmpty ? "không nhận được phản hồi từ thiết bị" : lastErr
            setStatus("Ghép nối thất bại: \(errText). Bấm \"Tạo mã mới\" hoặc quét lại.", color: .systemRed, spinning: false)
        }
    }

    private func connectAndRecord(pairedIP: String, pairedVia: String) -> (serial: String, target: String) {
        let deadline = Date().addingTimeInterval(4.5)
        var foundAddr = ""
        var foundSerialFromMDNS = ""

        let connectHints = pairedIP.isEmpty ? pairingHintIPs() : [pairedIP]
        while Date() < deadline {
            var fallbackEntry: BonjourAdbTlsEntry?
            for entry in discoverBonjourAdbTls(hintIPs: connectHints) {
                if pairedIP.isEmpty || entry.host == pairedIP {
                    foundAddr = entry.target
                    foundSerialFromMDNS = entry.serial
                    break
                } else if fallbackEntry == nil {
                    fallbackEntry = entry
                }
            }
            if foundAddr.isEmpty {
                let mdnsRes = runCommand(adbPath, ["mdns", "services"])
                if mdnsRes.status == 0 {
                    for line in mdnsRes.output.split(whereSeparator: \.isNewline) {
                        let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
                        guard fields.count >= 3 else { continue }
                        let svcName = fields[0]
                        let svcType = fields[1]
                        let connectAddr = fields[2]
                        guard svcType.hasPrefix("_adb-tls-connect._tcp") else { continue }
                        if pairedIP.isEmpty || splitHostPort(connectAddr)?.host == pairedIP {
                            foundAddr = connectAddr
                            foundSerialFromMDNS = extractSerialFromMDNSName(svcName) ?? ""
                            break
                        }
                    }
                }
            }
            if foundAddr.isEmpty, Date().addingTimeInterval(0.6) >= deadline, let fb = fallbackEntry {
                foundAddr = fb.target
                foundSerialFromMDNS = fb.serial
            }
            if !foundAddr.isEmpty { break }
            Thread.sleep(forTimeInterval: 0.35)
        }

        var activeTarget = foundAddr
        if !foundAddr.isEmpty {
            _ = runCommandWithTimeout(adbPath, ["connect", foundAddr], timeoutMs: 8_000)
        }

        var resolvedSerial = foundSerialFromMDNS
        var resolvedModel = ""
        var resolvedAndroid = ""
        var resolvedHardware = ""
        var resolvedWlanIP = ""

        if !activeTarget.isEmpty, let props = queryDeviceProps(target: activeTarget) {
            resolvedSerial = props.serial
            resolvedModel = props.model
            resolvedAndroid = props.androidVersion
            resolvedHardware = props.hardware
            resolvedWlanIP = props.wlanIP
        } else if !foundSerialFromMDNS.isEmpty {
            let devRes = runCommand(adbPath, ["devices"])
            for line in devRes.output.split(whereSeparator: \.isNewline) {
                let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
                if fields.count >= 2 && fields[1] == "device" && fields[0].contains(foundSerialFromMDNS) {
                    activeTarget = fields[0]
                    if let props = queryDeviceProps(target: activeTarget) {
                        resolvedSerial = props.serial
                        resolvedModel = props.model
                        resolvedAndroid = props.androidVersion
                        resolvedHardware = props.hardware
                        resolvedWlanIP = props.wlanIP
                    }
                    break
                }
            }
        }

        let hp = splitHostPort(foundAddr)
        let targetIP = !resolvedWlanIP.isEmpty ? resolvedWlanIP : ((hp?.host.isEmpty == false) ? (hp?.host ?? pairedIP) : pairedIP)
        var finalPort = hp?.port ?? 0
        var finalTransport = "Wi-Fi TLS"

        // Bridge newly paired TLS transport to TCP :5555 immediately so Mac (Swift/Rust) and Fold all connect.
        if !activeTarget.isEmpty && finalPort != 5555 && !targetIP.isEmpty {
            let tcpRes = runCommandWithTimeout(adbPath, ["-s", activeTarget, "tcpip", "5555"], timeoutMs: 8_000)
            if tcpRes.status == 0 {
                Thread.sleep(forTimeInterval: 1.4)
                if checkTCPOpen(host: targetIP, port: 5555, timeoutMs: 600) {
                    let tcpTarget = formatAdbTarget(host: targetIP, port: 5555)
                    _ = runCommandWithTimeout(adbPath, ["connect", tcpTarget], timeoutMs: 8_000)
                    activeTarget = tcpTarget
                    finalPort = 5555
                    finalTransport = "Wi-Fi TCP"
                }
            }
        }

        if !resolvedSerial.isEmpty {
            store.upsertDevice(
                serial: resolvedSerial,
                model: resolvedModel,
                androidVersion: resolvedAndroid,
                hardware: resolvedHardware,
                ip: targetIP,
                port: finalPort,
                transport: finalTransport,
                pairedVia: pairedVia
            )
        }
        return (resolvedSerial, activeTarget)
    }

    @objc private func onRefreshClicked() {
        startNewSession()
    }

    @objc private func onManualClicked() {
        let alert = NSAlert()
        alert.messageText = "Nhập mã ghép nối 6 số"
        alert.informativeText = "Mở Wireless debugging → Pair device with pairing code trên điện thoại.\nNhập mã 6 số (có thể ghi thêm cổng hoặc ip:cổng phía sau, vd: 123456 hoặc 123456 37891):"
        alert.addButton(withTitle: "Ghép nối")
        alert.addButton(withTitle: "Hủy")

        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 24))
        input.placeholderString = "Ví dụ: 123456"
        alert.accessoryView = input
        alert.window.initialFirstResponder = input

        let response = alert.runModal()
        guard response == .alertFirstButtonReturn else { return }

        let raw = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = raw.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard let code = parts.first, !code.isEmpty else { return }

        setStatus("Đang ghép nối bằng mã 6 số...", color: .labelColor, spinning: true)
        setPollingActive(false)
        manualButton.isEnabled = false
        refreshButton.isEnabled = false

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let hints = self.pairingHintIPs()
            var pairAddr = ""
            if parts.count >= 2 {
                let second = parts[1]
                if second.contains(":") {
                    pairAddr = second
                } else {
                    var discoveredIP = discoverBonjourAdbPairing(hintIPs: hints).first?.host ?? ""
                    if discoveredIP.isEmpty {
                        let mdns = runCommand(adbPath, ["mdns", "services"])
                        for line in mdns.output.split(whereSeparator: \.isNewline) {
                            let f = line.split(whereSeparator: \.isWhitespace).map(String.init)
                            if f.count >= 3, f[1].hasPrefix("_adb-tls-pairing._tcp"), let hp = splitHostPort(f[2]) {
                                discoveredIP = hp.host
                                break
                            }
                        }
                    }
                    if discoveredIP.isEmpty {
                        discoveredIP = self.store.load().devices.first?.lastIP ?? ""
                    }
                    if !discoveredIP.isEmpty, let portNum = Int(second), portNum > 0 {
                        pairAddr = formatAdbTarget(host: discoveredIP, port: portNum)
                    } else if !discoveredIP.isEmpty {
                        pairAddr = "\(discoveredIP):\(second)"
                    }
                }
            } else {
                pairAddr = discoverBonjourAdbPairing(hintIPs: hints).first?.target ?? ""
                if pairAddr.isEmpty {
                    let mdns = runCommand(adbPath, ["mdns", "services"])
                    for line in mdns.output.split(whereSeparator: \.isNewline) {
                        let f = line.split(whereSeparator: \.isWhitespace).map(String.init)
                        if f.count >= 3, f[1].hasPrefix("_adb-tls-pairing._tcp") {
                            pairAddr = f[2]
                            break
                        }
                    }
                }
            }

            guard !pairAddr.isEmpty else {
                DispatchQueue.main.async {
                    self.manualButton.isEnabled = true
                    self.refreshButton.isEnabled = true
                    self.setStatus("Không tự dò được cổng pairing. Hãy nhập dạng: <mã 6 số> <cổng>", color: .systemRed, spinning: false)
                }
                return
            }

            let pairRes = runCommandWithTimeout(adbPath, ["pair", pairAddr, code], timeoutMs: 15_000)
            let pairedOK = (pairRes.status == 0) || pairRes.output.localizedCaseInsensitiveContains("Successfully paired")
            if pairedOK {
                let pairedIP = splitHostPort(pairAddr)?.host ?? ""
                let conn = self.connectAndRecord(pairedIP: pairedIP, pairedVia: "code")
                DispatchQueue.main.async {
                    self.manualButton.isEnabled = true
                    self.refreshButton.isEnabled = true
                    self.completed = true
                    self.setPollingActive(false)
                    let cb = self.onPairedSuccess
                    self.window.close()
                    cb?(conn.serial, conn.target)
                }
            } else {
                DispatchQueue.main.async {
                    self.manualButton.isEnabled = true
                    self.refreshButton.isEnabled = true
                    let msg = pairRes.output.isEmpty ? "Mã lỗi \(pairRes.status)" : pairRes.output
                    self.setStatus("Ghép nối thất bại: \(msg)", color: .systemRed, spinning: false)
                    if !self.completed && self.window.isVisible {
                        self.setPollingActive(true)
                        self.startPolling()
                    }
                }
            }
        }
    }

    @objc private func onCloseClicked() {
        setPollingActive(false)
        window.close()
    }
}
