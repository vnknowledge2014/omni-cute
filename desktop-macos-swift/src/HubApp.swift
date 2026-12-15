import AppKit
import Foundation

// MARK: - Apple-Native UI Components

private final class FlippedStackView: NSStackView {
    override var isFlipped: Bool { true }
}

private final class PillBadge: NSView {
    private let textField = NSTextField(labelWithString: "")

    init(text: String, textColor: NSColor, bgColor: NSColor) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = bgColor.cgColor
        layer?.cornerRadius = 9

        textField.stringValue = text
        textField.font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
        textField.textColor = textColor
        textField.translatesAutoresizingMaskIntoConstraints = false
        addSubview(textField)

        NSLayoutConstraint.activate([
            textField.topAnchor.constraint(equalTo: topAnchor, constant: 2.5),
            textField.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -2.5),
            textField.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
            textField.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
        ])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }
}

private final class DeviceCardView: NSView {
    private let device: DisplayDevice
    private let selectedMode: ConnectionMode
    private let onPrimary: (DisplayDevice) -> Void
    private let onLaunchSpecificMode: (DisplayDevice, ConnectionMode) -> Void
    private let onLaunchScrcpyPro: (DisplayDevice, Bool) -> Void
    private let onTcpip: (DisplayDevice) -> Void
    private let onDelete: (DisplayDevice) -> Void
    private var trackingArea: NSTrackingArea?
    private var isHovered = false

    init(
        device: DisplayDevice,
        selectedMode: ConnectionMode,
        onPrimary: @escaping (DisplayDevice) -> Void,
        onLaunchSpecificMode: @escaping (DisplayDevice, ConnectionMode) -> Void,
        onLaunchScrcpyPro: @escaping (DisplayDevice, Bool) -> Void,
        onTcpip: @escaping (DisplayDevice) -> Void,
        onDelete: @escaping (DisplayDevice) -> Void
    ) {
        self.device = device
        self.selectedMode = selectedMode
        self.onPrimary = onPrimary
        self.onLaunchSpecificMode = onLaunchSpecificMode
        self.onLaunchScrcpyPro = onLaunchScrcpyPro
        self.onTcpip = onTcpip
        self.onDelete = onDelete
        super.init(frame: .zero)
        setupUI()
        setupContextMenu()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let existing = trackingArea {
            removeTrackingArea(existing)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeInKeyWindow],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        updateAppearance()
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        updateAppearance()
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if let hit = hitTest(pt), hit is NSButton {
            super.mouseDown(with: event)
            return
        }
        onPrimary(device)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateAppearance()
    }

    private func isReadyForSelectedMode() -> Bool {
        switch selectedMode {
        case .usb: return device.usbTarget != nil
        case .udp, .scrcpy: return device.wifiTarget != nil
        }
    }

    private func updateAppearance() {
        if isHovered {
            layer?.backgroundColor = NSColor.selectedContentBackgroundColor.withAlphaComponent(0.11).cgColor
        } else {
            layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.85).cgColor
        }
        if isReadyForSelectedMode() {
            layer?.borderColor = NSColor.systemGreen.withAlphaComponent(0.42).cgColor
        } else if device.isOnline {
            layer?.borderColor = NSColor.systemOrange.withAlphaComponent(0.32).cgColor
        } else {
            layer?.borderColor = NSColor.separatorColor.cgColor
        }
    }

    private func setupUI() {
        wantsLayer = true
        layer?.cornerRadius = 12
        layer?.borderWidth = 1
        translatesAutoresizingMaskIntoConstraints = false
        updateAppearance()

        let phoneIcon = NSImageView()
        let ready = isReadyForSelectedMode()
        let iconName: String
        if selectedMode == .usb {
            iconName = device.usbTarget != nil ? "cable.connector" : (device.wifiTarget != nil ? "wifi" : "iphone.slash")
        } else {
            iconName = device.wifiTarget != nil ? "iphone.radiowaves.left.and.right" : (device.usbTarget != nil ? "cable.connector" : "iphone.slash")
        }
        if let sym = NSImage(systemSymbolName: iconName, accessibilityDescription: nil) {
            phoneIcon.image = sym
            phoneIcon.contentTintColor = ready ? .systemGreen : (device.isOnline ? .systemOrange : .tertiaryLabelColor)
        }
        phoneIcon.symbolConfiguration = NSImage.SymbolConfiguration(pointSize: 21, weight: .regular)
        phoneIcon.translatesAutoresizingMaskIntoConstraints = false

        let titleLabel = NSTextField(labelWithString: device.model)
        titleLabel.font = NSFont.systemFont(ofSize: 14.5, weight: .semibold)
        titleLabel.textColor = device.isOnline ? .labelColor : .secondaryLabelColor
        titleLabel.lineBreakMode = .byTruncatingTail

        var badges: [NSView] = []
        switch selectedMode {
        case .usb:
            if device.usbTarget != nil {
                badges.append(PillBadge(text: "● Đã cắm USB", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15)))
            } else if device.wifiTarget != nil {
                badges.append(PillBadge(text: "Chưa cắm cáp USB", textColor: .systemOrange, bgColor: NSColor.systemOrange.withAlphaComponent(0.14)))
            } else {
                badges.append(PillBadge(text: "● Offline", textColor: .secondaryLabelColor, bgColor: .quaternaryLabelColor))
            }
        case .udp, .scrcpy:
            if device.wifiTarget != nil {
                badges.append(PillBadge(text: "● Online", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15)))
                badges.append(PillBadge(text: "Wi-Fi", textColor: .labelColor, bgColor: .quaternaryLabelColor))
            } else if device.usbTarget != nil {
                badges.append(PillBadge(text: "● Đang cắm USB", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15)))
            } else {
                badges.append(PillBadge(text: "● Offline", textColor: .secondaryLabelColor, bgColor: .quaternaryLabelColor))
            }
        }

        if let active = device.activeMode {
            let activeText: String
            switch active {
            case .usb: activeText = "🔌 USB đang mở"
            case .udp: activeText = "⚡ Wi-Fi Mượt đang mở"
            case .scrcpy: activeText = "🎬 Wi-Fi Đầy đủ đang mở"
            }
            badges.append(PillBadge(
                text: activeText,
                textColor: .systemBlue,
                bgColor: NSColor.systemBlue.withAlphaComponent(0.15)
            ))
        }

        let topRow = NSStackView(views: [titleLabel] + badges)
        topRow.orientation = .horizontal
        topRow.alignment = .centerY
        topRow.spacing = 6

        var meta: [String] = []
        if !device.androidVersion.isEmpty { meta.append("Android \(device.androidVersion)") }
        if !device.ip.isEmpty { meta.append(device.ip) }
        if !device.isOnline && !device.lastSeen.isEmpty {
            meta.append("Lần cuối: \(formatRelativeOrShortDate(device.lastSeen))")
        }
        if meta.isEmpty { meta.append(device.serial) }

        let subLabel = NSTextField(labelWithString: meta.joined(separator: " • "))
        subLabel.font = NSFont.systemFont(ofSize: 11.5)
        subLabel.textColor = .secondaryLabelColor
        subLabel.lineBreakMode = .byTruncatingTail

        let infoStack = NSStackView(views: [topRow, subLabel])
        infoStack.orientation = .vertical
        infoStack.alignment = .leading
        infoStack.spacing = 5
        infoStack.translatesAutoresizingMaskIntoConstraints = false

        var buttons: [NSView] = []
        let primaryTitle: String
        let primaryAccent: Bool
        if device.isMirroring {
            primaryTitle = "Đang mở"
            primaryAccent = false
        } else {
            switch selectedMode {
            case .usb:
                if device.usbTarget != nil {
                    primaryTitle = "Điều khiển"
                    primaryAccent = true
                } else if device.wifiTarget != nil {
                    primaryTitle = "Dùng Wi-Fi"
                    primaryAccent = false
                } else {
                    primaryTitle = "Thử lại"
                    primaryAccent = false
                }
            case .udp, .scrcpy:
                if device.wifiTarget != nil {
                    primaryTitle = "Điều khiển"
                    primaryAccent = true
                } else if device.usbTarget != nil {
                    primaryTitle = "Bật Wi-Fi"
                    primaryAccent = true
                } else {
                    primaryTitle = "Thử lại"
                    primaryAccent = false
                }
            }
        }

        let ctrlBtn = NSButton(title: primaryTitle, target: self, action: #selector(onPrimaryBtn))
        ctrlBtn.bezelStyle = .rounded
        if primaryAccent {
            ctrlBtn.bezelColor = .controlAccentColor
        }
        ctrlBtn.isEnabled = !device.isMirroring
        buttons.append(ctrlBtn)

        if device.isSaved {
            let delBtn = NSButton()
            delBtn.bezelStyle = .rounded
            delBtn.image = NSImage(systemSymbolName: "trash", accessibilityDescription: "Xóa")
            delBtn.toolTip = "Xóa khỏi lịch sử"
            delBtn.target = self
            delBtn.action = #selector(onDeleteBtn)
            delBtn.widthAnchor.constraint(equalToConstant: 30).isActive = true
            buttons.append(delBtn)
        }

        let actionStack = NSStackView(views: buttons)
        actionStack.orientation = .horizontal
        actionStack.alignment = .centerY
        actionStack.spacing = 6
        actionStack.translatesAutoresizingMaskIntoConstraints = false

        addSubview(phoneIcon)
        addSubview(infoStack)
        addSubview(actionStack)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(greaterThanOrEqualToConstant: 74),

            phoneIcon.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            phoneIcon.centerYAnchor.constraint(equalTo: centerYAnchor),
            phoneIcon.widthAnchor.constraint(equalToConstant: 28),

            infoStack.leadingAnchor.constraint(equalTo: phoneIcon.trailingAnchor, constant: 12),
            infoStack.centerYAnchor.constraint(equalTo: centerYAnchor),
            infoStack.trailingAnchor.constraint(lessThanOrEqualTo: actionStack.leadingAnchor, constant: -12),

            actionStack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            actionStack.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    private func setupContextMenu() {
        let menu = NSMenu()
        let usbItem = NSMenuItem(title: "Điều khiển Có dây (USB)", action: #selector(onCtxUSB), keyEquivalent: "")
        usbItem.target = self
        usbItem.isEnabled = (device.usbTarget != nil) && !device.isMirroring
        menu.addItem(usbItem)

        let udpItem = NSMenuItem(title: "Điều khiển Wi-Fi Mượt", action: #selector(onCtxUDP), keyEquivalent: "")
        udpItem.target = self
        udpItem.isEnabled = (device.wifiTarget != nil) && !device.isMirroring
        menu.addItem(udpItem)

        let scrcpyItem = NSMenuItem(title: "Điều khiển Wi-Fi Đầy đủ (Native TCP)", action: #selector(onCtxScrcpy), keyEquivalent: "")
        scrcpyItem.target = self
        scrcpyItem.isEnabled = (device.wifiTarget != nil) && !device.isMirroring
        menu.addItem(scrcpyItem)

        menu.addItem(NSMenuItem.separator())
        let scrcpyUsbItem = NSMenuItem(title: "Mở qua scrcpy Pro (USB)", action: #selector(onCtxScrcpyUSB), keyEquivalent: "")
        scrcpyUsbItem.target = self
        scrcpyUsbItem.isEnabled = (device.usbTarget != nil) && !device.isMirroring
        menu.addItem(scrcpyUsbItem)

        let scrcpyWifiItem = NSMenuItem(title: "Mở qua scrcpy Pro (Wi-Fi)", action: #selector(onCtxScrcpyWifi), keyEquivalent: "")
        scrcpyWifiItem.target = self
        scrcpyWifiItem.isEnabled = (device.wifiTarget != nil) && !device.isMirroring
        menu.addItem(scrcpyWifiItem)

        menu.addItem(NSMenuItem.separator())
        let tcpItem = NSMenuItem(title: "Chuyển Wi-Fi sang TCP 5555", action: #selector(onTcpipBtn), keyEquivalent: "")
        tcpItem.target = self
        tcpItem.isEnabled = device.isOnline
        menu.addItem(tcpItem)

        if device.isSaved {
            let delItem = NSMenuItem(title: "Xóa khỏi lịch sử", action: #selector(onDeleteBtn), keyEquivalent: "")
            delItem.target = self
            menu.addItem(delItem)
        }
        self.menu = menu
    }

    @objc private func onPrimaryBtn() { onPrimary(device) }
    @objc private func onTcpipBtn() { onTcpip(device) }
    @objc private func onDeleteBtn() { onDelete(device) }
    @objc private func onCtxUSB() { onLaunchSpecificMode(device, .usb) }
    @objc private func onCtxUDP() { onLaunchSpecificMode(device, .udp) }
    @objc private func onCtxScrcpy() { onLaunchSpecificMode(device, .scrcpy) }
    @objc private func onCtxScrcpyUSB() { onLaunchScrcpyPro(device, true) }
    @objc private func onCtxScrcpyWifi() { onLaunchScrcpyPro(device, false) }
}

// MARK: - Main Hub + Menu Bar Delegate

final class MirrorHubAppDelegate: NSObject, NSApplicationDelegate {
    private let store = HistoryStore()
    private lazy var scanner = DeviceScanner(store: store)
    private let qrOnlyMode: Bool
    private let pairOnlyMode: Bool
    private let selfTestReportPath: String?
    private let interopPort: UInt16
    private let interopOutPath: String?

    private var statusItem: NSStatusItem?
    private var window: NSWindow!
    private var countLabel: NSTextField!
    private var modeSegment: NSSegmentedControl!
    private var modeDescLabel: NSTextField!
    private var listStack: FlippedStackView!
    private var continuityStack: NSStackView!
    private var statusLabel: NSTextField!
    private var screenOffCheck: NSButton!
    private var floatCheck: NSButton!
    private var syncClipCheck: NSButton!
    private var prefsRow2: NSStackView!
    private var audioCheck: NSButton!
    private var smoothCheck: NSButton!
    private var abrCheck: NSButton!
    private var multicastCheck: NSButton!
    private var scrcpyFallbackCheck: NSButton!
    private var awdlRow: NSStackView!
    private var awdlStatusLabel: NSTextField!
    private var awdlButton: NSButton!

    private var qrController: QRPairingWindowController?
    private var continuity: ContinuityPeer?
    private var continuityPeers: [ContinuityPeerInfo] = []
    private var clipPollTimer: Timer?
    private var lastPasteChangeCount = NSPasteboard.general.changeCount
    private var lastSyncedClipboard = ""
    private let procLock = NSLock()
    private var activeScrcpy: [String: (proc: Process, mode: ConnectionMode)] = [:]
    private var activeUDP: [String: UDPMirrorWindowController] = [:]
    private var lastRenderedDevices: [DisplayDevice] = []
    private var lastRenderedMode: ConnectionMode?
    private var lastScanTime: Date = .distantPast
    private var isScanning = false
    private var scanTimer: Timer?
    private var awdlActive = true

    init(
        qrOnlyMode: Bool,
        pairOnlyMode: Bool,
        selfTestReportPath: String? = nil,
        interopPort: UInt16 = 0,
        interopOutPath: String? = nil
    ) {
        self.qrOnlyMode = qrOnlyMode
        self.pairOnlyMode = pairOnlyMode
        self.selfTestReportPath = selfTestReportPath
        self.interopPort = interopPort
        self.interopOutPath = interopOutPath
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        setupMenuBar()

        if let outPath = interopOutPath {
            runContinuityInteropListener(port: interopPort, outPath: outPath)
            return
        }

        if let reportPath = selfTestReportPath {
            runSelfTestLive(reportPath: reportPath)
            return
        }

        setupStatusBarItem()

        if qrOnlyMode && pairOnlyMode {
            openQRWindow(exitOnFinish: true)
            return
        }

        buildMainWindow()
        loadPreferencesToUI()
        startContinuity()
        startClipboardMonitor()
        refreshDevicesAsync(force: true)

        scanTimer = Timer.scheduledTimer(withTimeInterval: 2.5, repeats: true) { [weak self] _ in
            self?.refreshDevicesAsync()
        }

        if qrOnlyMode {
            openQRWindow(exitOnFinish: false)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        qrOnlyMode && pairOnlyMode
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showDashboard()
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        clipPollTimer?.invalidate()
        clipPollTimer = nil
        continuity?.stop()
        procLock.lock()
        let udpCtrls = Array(activeUDP.values)
        let scrcpyProcs = Array(activeScrcpy.values.map(\.proc))
        procLock.unlock()

        for c in udpCtrls {
            c.closeMirror()
        }
        for p in scrcpyProcs where p.isRunning {
            p.terminate()
        }
    }

    private func setupMenuBar() {
        let mainMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        mainMenu.addItem(appMenuItem)
        let appMenu = NSMenu()
        appMenu.addItem(NSMenuItem(title: "Thoát Android Mirroring", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
        appMenuItem.submenu = appMenu

        let fileMenuItem = NSMenuItem()
        mainMenu.addItem(fileMenuItem)
        let fileMenu = NSMenu(title: "Tác vụ")
        fileMenu.addItem(NSMenuItem(title: "Làm mới thiết bị", action: #selector(onRefreshClicked), keyEquivalent: "r"))
        fileMenu.addItem(NSMenuItem(title: "Quét QR thêm máy", action: #selector(onAddQRClicked), keyEquivalent: "n"))
        fileMenu.addItem(NSMenuItem.separator())
        fileMenu.addItem(NSMenuItem(title: "Toàn màn hình", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f"))
        fileMenu.addItem(NSMenuItem(title: "Đóng cửa sổ", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w"))
        fileMenuItem.submenu = fileMenu

        NSApp.mainMenu = mainMenu
    }

    private func setupStatusBarItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let btn = item.button {
            btn.image = NSImage(systemSymbolName: "iphone.radiowaves.left.and.right", accessibilityDescription: "Android Mirroring")
            btn.toolTip = "Android Mirroring"
        }
        statusItem = item
        rebuildStatusMenu(devices: [])
    }

    private func rebuildStatusMenu(devices: [DisplayDevice]) {
        guard let statusItem else { return }
        let currentMode = store.load().preferences.resolvedMode
        let menu = NSMenu()

        let openItem = NSMenuItem(title: "Mở bảng điều khiển", action: #selector(onShowDashboardClicked), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)

        let qrItem = NSMenuItem(title: "+ Quét QR thêm máy", action: #selector(onAddQRClicked), keyEquivalent: "")
        qrItem.target = self
        menu.addItem(qrItem)

        let mcastItem = NSMenuItem(title: "📡 Xem Multicast (1→N)", action: #selector(onWatchMulticastClicked), keyEquivalent: "")
        mcastItem.target = self
        menu.addItem(mcastItem)

        menu.addItem(NSMenuItem.separator())
        for mode in [ConnectionMode.usb, ConnectionMode.udp, ConnectionMode.scrcpy] {
            let mItem = NSMenuItem(title: mode.displayName, action: #selector(onStatusMenuModeClicked(_:)), keyEquivalent: "")
            mItem.target = self
            mItem.representedObject = mode.rawValue
            mItem.state = (mode == currentMode) ? .on : .off
            menu.addItem(mItem)
        }

        menu.addItem(NSMenuItem.separator())
        if devices.isEmpty {
            let empty = NSMenuItem(title: "Chưa có thiết bị", action: nil, keyEquivalent: "")
            empty.isEnabled = false
            menu.addItem(empty)
        } else {
            for dev in devices {
                let badge = dev.isOnline ? "🟢" : "⚫"
                let sub = dev.usbTarget != nil ? "USB" : (dev.wifiTarget != nil ? "Wi-Fi" : "Offline")
                let mItem = NSMenuItem(title: "\(badge) \(dev.model) (\(sub))", action: #selector(onStatusMenuDeviceClicked(_:)), keyEquivalent: "")
                mItem.target = self
                mItem.representedObject = dev.serial
                menu.addItem(mItem)
            }
        }

        menu.addItem(NSMenuItem.separator())
        let quitItem = NSMenuItem(title: "Thoát", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quitItem)

        statusItem.menu = menu
    }

    private func buildMainWindow() {
        let winSize = NSSize(width: 630, height: 610)
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: winSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Android Mirroring + Continuity"
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 560, height: 500)
        window.isReleasedWhenClosed = false
        window.center()

        let root = NSVisualEffectView(frame: NSRect(origin: .zero, size: winSize))
        root.material = .underWindowBackground
        root.blendingMode = .behindWindow
        root.state = .followsWindowActiveState
        window.contentView = root

        // Header
        let emblem = NSImageView()
        if let sym = NSImage(systemSymbolName: "iphone.gen3.radiowaves.left.and.right", accessibilityDescription: nil) {
            emblem.image = sym
            emblem.contentTintColor = .controlAccentColor
        }
        emblem.symbolConfiguration = NSImage.SymbolConfiguration(pointSize: 23, weight: .medium)

        let titleLabel = NSTextField(labelWithString: "Android Mirroring")
        titleLabel.font = NSFont.systemFont(ofSize: 17.5, weight: .bold)

        countLabel = NSTextField(labelWithString: "Đang quét thiết bị...")
        countLabel.font = NSFont.systemFont(ofSize: 12)
        countLabel.textColor = .secondaryLabelColor

        let titleTextStack = NSStackView(views: [titleLabel, countLabel])
        titleTextStack.orientation = .vertical
        titleTextStack.alignment = .leading
        titleTextStack.spacing = 1

        let headerLeft = NSStackView(views: [emblem, titleTextStack])
        headerLeft.orientation = .horizontal
        headerLeft.alignment = .centerY
        headerLeft.spacing = 10

        let watchMulticastBtn = NSButton(title: "📡 Xem Multicast (1→N)", target: self, action: #selector(onWatchMulticastClicked))
        watchMulticastBtn.bezelStyle = .rounded
        watchMulticastBtn.toolTip = "Xem & nghe luồng LAN UDP Multicast (239.255.42.1:5600/5601) không cần ADB"

        let addQRBtn = NSButton(title: "+ Quét QR", target: self, action: #selector(onAddQRClicked))
        addQRBtn.bezelStyle = .rounded
        addQRBtn.bezelColor = .controlAccentColor

        let refreshBtn = NSButton()
        refreshBtn.bezelStyle = .rounded
        refreshBtn.image = NSImage(systemSymbolName: "arrow.clockwise", accessibilityDescription: "Làm mới")
        refreshBtn.toolTip = "Làm mới (⌘R)"
        refreshBtn.target = self
        refreshBtn.action = #selector(onRefreshClicked)

        let headerRight = NSStackView(views: [watchMulticastBtn, addQRBtn, refreshBtn])
        headerRight.orientation = .horizontal
        headerRight.spacing = 8

        let headerRow = NSStackView(views: [headerLeft, headerRight])
        headerRow.orientation = .horizontal
        headerRow.alignment = .centerY
        headerRow.distribution = .equalSpacing
        headerRow.translatesAutoresizingMaskIntoConstraints = false

        // 3-Way Mode Selector Card
        let modeCard = NSView()
        modeCard.wantsLayer = true
        modeCard.layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.65).cgColor
        modeCard.layer?.cornerRadius = 11
        modeCard.layer?.borderWidth = 1
        modeCard.layer?.borderColor = NSColor.separatorColor.cgColor
        modeCard.translatesAutoresizingMaskIntoConstraints = false

        modeSegment = NSSegmentedControl(
            labels: ["🔌 Có dây (USB)", "⚡ Wi-Fi Mượt", "🎬 Wi-Fi Đầy đủ"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onModeChanged)
        )
        modeSegment.segmentStyle = .rounded
        modeSegment.translatesAutoresizingMaskIntoConstraints = false

        modeDescLabel = NSTextField(wrappingLabelWithString: "")
        modeDescLabel.font = NSFont.systemFont(ofSize: 11.5)
        modeDescLabel.textColor = .secondaryLabelColor
        modeDescLabel.translatesAutoresizingMaskIntoConstraints = false

        modeCard.addSubview(modeSegment)
        modeCard.addSubview(modeDescLabel)

        // Device List ScrollView (clean overlay scrollbars, no dark right track)
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.scrollerStyle = .overlay
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        scrollView.borderType = .noBorder
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        listStack = FlippedStackView()
        listStack.orientation = .vertical
        listStack.alignment = .width
        listStack.spacing = 8
        listStack.edgeInsets = NSEdgeInsets(top: 2, left: 0, bottom: 2, right: 0)
        listStack.translatesAutoresizingMaskIntoConstraints = false
        scrollView.documentView = listStack

        // Continuity Peers Card (AirDrop / Universal Clipboard :5567)
        let contCard = NSView()
        contCard.wantsLayer = true
        contCard.layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.60).cgColor
        contCard.layer?.cornerRadius = 11
        contCard.layer?.borderWidth = 1
        contCard.layer?.borderColor = NSColor.separatorColor.cgColor
        contCard.translatesAutoresizingMaskIntoConstraints = false

        let contTitle = NSTextField(labelWithString: "Continuity (AirDrop / Clipboard)")
        contTitle.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
        let contSub = NSTextField(labelWithString: "Nhận tại: ~/Downloads/PixelDrop")
        contSub.font = NSFont.systemFont(ofSize: 10.5)
        contSub.textColor = .secondaryLabelColor
        let contTitleStack = NSStackView(views: [contTitle, contSub])
        contTitleStack.orientation = .vertical
        contTitleStack.alignment = .leading
        contTitleStack.spacing = 1

        let addPeerIPBtn = NSButton(title: "+ Nhập IP", target: self, action: #selector(onAddPeerIPClicked))
        addPeerIPBtn.bezelStyle = .rounded
        addPeerIPBtn.controlSize = .small
        let scanPeerBtn = NSButton(title: "↻ Dò peer", target: self, action: #selector(onAnnouncePeersClicked))
        scanPeerBtn.bezelStyle = .rounded
        scanPeerBtn.controlSize = .small
        let openDropBtn = NSButton(title: "📂 PixelDrop", target: self, action: #selector(onOpenPixelDropClicked))
        openDropBtn.bezelStyle = .rounded
        openDropBtn.controlSize = .small
        let contHdrBtns = NSStackView(views: [addPeerIPBtn, scanPeerBtn, openDropBtn])
        contHdrBtns.orientation = .horizontal
        contHdrBtns.spacing = 5

        let contHeader = NSStackView(views: [contTitleStack, contHdrBtns])
        contHeader.orientation = .horizontal
        contHeader.alignment = .centerY
        contHeader.distribution = .equalSpacing
        contHeader.translatesAutoresizingMaskIntoConstraints = false

        continuityStack = NSStackView()
        continuityStack.orientation = .vertical
        continuityStack.alignment = .width
        continuityStack.spacing = 4
        continuityStack.translatesAutoresizingMaskIntoConstraints = false

        contCard.addSubview(contHeader)
        contCard.addSubview(continuityStack)

        // Bottom Context-Sensitive Stack
        let divider = NSBox()
        divider.boxType = .separator
        divider.translatesAutoresizingMaskIntoConstraints = false

        screenOffCheck = NSButton(checkboxWithTitle: "Tắt màn hình máy", target: self, action: #selector(onPrefChanged))
        floatCheck = NSButton(checkboxWithTitle: "Luôn nổi", target: self, action: #selector(onPrefChanged))
        syncClipCheck = NSButton(checkboxWithTitle: "Đồng bộ Clipboard", target: self, action: #selector(onPrefChanged))
        audioCheck = NSButton(checkboxWithTitle: "Âm thanh", target: self, action: #selector(onPrefChanged))
        smoothCheck = NSButton(checkboxWithTitle: "Chống rung 30ms", target: self, action: #selector(onPrefChanged))
        abrCheck = NSButton(checkboxWithTitle: "🚀 ABR/FEC", target: self, action: #selector(onPrefChanged))
        multicastCheck = NSButton(checkboxWithTitle: "📡 Multicast 1→N", target: self, action: #selector(onPrefChanged))
        scrcpyFallbackCheck = NSButton(checkboxWithTitle: "Dùng scrcpy Pro (dự phòng)", target: self, action: #selector(onPrefChanged))

        let prefsRow1 = NSStackView(views: [screenOffCheck, floatCheck, syncClipCheck])
        prefsRow1.orientation = .horizontal
        prefsRow1.alignment = .centerY
        prefsRow1.spacing = 14

        prefsRow2 = NSStackView(views: [audioCheck, smoothCheck, abrCheck, multicastCheck, scrcpyFallbackCheck])
        prefsRow2.orientation = .horizontal
        prefsRow2.alignment = .centerY
        prefsRow2.spacing = 12

        awdlStatusLabel = NSTextField(labelWithString: "Wi-Fi Mac đang chia sẻ kênh AirDrop")
        awdlStatusLabel.font = NSFont.systemFont(ofSize: 11)
        awdlStatusLabel.textColor = .secondaryLabelColor

        awdlButton = NSButton(title: "Tối ưu Wi-Fi", target: self, action: #selector(onToggleAWDLClicked))
        awdlButton.bezelStyle = .rounded
        awdlButton.controlSize = .small

        awdlRow = NSStackView(views: [awdlStatusLabel, awdlButton])
        awdlRow.orientation = .horizontal
        awdlRow.alignment = .centerY
        awdlRow.distribution = .equalSpacing

        statusLabel = NSTextField(labelWithString: "Sẵn sàng. Bấm vào thiết bị để điều khiển.")
        statusLabel.font = NSFont.systemFont(ofSize: 11.5)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.lineBreakMode = .byTruncatingTail

        let bottomStack = NSStackView(views: [prefsRow1, prefsRow2, awdlRow, statusLabel])
        bottomStack.orientation = .vertical
        bottomStack.alignment = .leading
        bottomStack.spacing = 8
        bottomStack.translatesAutoresizingMaskIntoConstraints = false

        root.addSubview(headerRow)
        root.addSubview(modeCard)
        root.addSubview(scrollView)
        root.addSubview(contCard)
        root.addSubview(divider)
        root.addSubview(bottomStack)

        NSLayoutConstraint.activate([
            headerRow.topAnchor.constraint(equalTo: root.topAnchor, constant: 32),
            headerRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            headerRow.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),

            modeCard.topAnchor.constraint(equalTo: headerRow.bottomAnchor, constant: 12),
            modeCard.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            modeCard.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),

            modeSegment.topAnchor.constraint(equalTo: modeCard.topAnchor, constant: 10),
            modeSegment.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 12),
            modeSegment.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -12),

            modeDescLabel.topAnchor.constraint(equalTo: modeSegment.bottomAnchor, constant: 6),
            modeDescLabel.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 14),
            modeDescLabel.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -14),
            modeDescLabel.bottomAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: -10),

            scrollView.topAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: 12),
            scrollView.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            scrollView.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            scrollView.bottomAnchor.constraint(equalTo: contCard.topAnchor, constant: -10),

            listStack.leadingAnchor.constraint(equalTo: scrollView.contentView.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scrollView.contentView.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: scrollView.contentView.topAnchor),

            contCard.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            contCard.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            contCard.bottomAnchor.constraint(equalTo: divider.topAnchor, constant: -10),

            contHeader.topAnchor.constraint(equalTo: contCard.topAnchor, constant: 9),
            contHeader.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            contHeader.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),

            continuityStack.topAnchor.constraint(equalTo: contHeader.bottomAnchor, constant: 6),
            continuityStack.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            continuityStack.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),
            continuityStack.bottomAnchor.constraint(equalTo: contCard.bottomAnchor, constant: -9),

            divider.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            divider.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            divider.bottomAnchor.constraint(equalTo: bottomStack.topAnchor, constant: -10),

            bottomStack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            bottomStack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            bottomStack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -14),

            awdlRow.widthAnchor.constraint(equalTo: bottomStack.widthAnchor),
            statusLabel.widthAnchor.constraint(equalTo: bottomStack.widthAnchor),
        ])

        renderContinuityPeers([])
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func loadPreferencesToUI() {
        let prefs = store.load().preferences
        let mode = prefs.resolvedMode
        switch mode {
        case .usb: modeSegment.selectedSegment = 0
        case .udp: modeSegment.selectedSegment = 1
        case .scrcpy: modeSegment.selectedSegment = 2
        }
        screenOffCheck.state = prefs.turnScreenOff ? .on : .off
        floatCheck.state = prefs.alwaysOnTop ? .on : .off
        syncClipCheck.state = prefs.autoSyncClipboard ? .on : .off
        audioCheck.state = prefs.enableAudio ? .on : .off
        smoothCheck.state = prefs.smoothMode ? .on : .off
        abrCheck.state = prefs.adaptiveBitrate ? .on : .off
        multicastCheck.state = prefs.multicastEnabled ? .on : .off
        applyModeUI(mode, prefs: prefs)
    }

    private func applyModeUI(_ mode: ConnectionMode, prefs: MirrorPreferences? = nil) {
        let curPrefs = prefs ?? store.load().preferences
        switch mode {
        case .usb:
            modeDescLabel.stringValue = "Cắm cáp USB-C (Native LMAX 28 Mbps 2K) — độ trễ ≈ 0, âm thanh PCM 3 chế độ & xoay độc lập."
            prefsRow2.isHidden = false
            audioCheck.isHidden = false
            smoothCheck.isHidden = true
            abrCheck.isHidden = true
            multicastCheck.isHidden = true
            scrcpyFallbackCheck.isHidden = false
            scrcpyFallbackCheck.state = curPrefs.usbUseScrcpyFallback ? .on : .off
            awdlRow.isHidden = true
        case .udp:
            modeDescLabel.stringValue = "Không dây Aeron v5.0 (ABR/FEC + IDR NAK + Multicast 1→N + Âm thanh) — toàn màn hình (⌘F), xoay độc lập, kéo thả 2 chiều."
            prefsRow2.isHidden = false
            audioCheck.isHidden = false
            smoothCheck.isHidden = false
            abrCheck.isHidden = false
            multicastCheck.isHidden = false
            abrCheck.state = curPrefs.adaptiveBitrate ? .on : .off
            multicastCheck.state = curPrefs.multicastEnabled ? .on : .off
            scrcpyFallbackCheck.isHidden = true
            awdlRow.isHidden = false
        case .scrcpy:
            modeDescLabel.stringValue = "Không dây sắc nét (Native TCP 12 Mbps) — video không mất gói, âm thanh 3 chế độ & xoay độc lập."
            prefsRow2.isHidden = false
            audioCheck.isHidden = false
            smoothCheck.isHidden = !curPrefs.wifiFullUseScrcpy
            abrCheck.isHidden = true
            multicastCheck.isHidden = true
            scrcpyFallbackCheck.isHidden = false
            scrcpyFallbackCheck.state = curPrefs.wifiFullUseScrcpy ? .on : .off
            awdlRow.isHidden = false
        }
    }

    private func selectedModeFromSegment() -> ConnectionMode {
        switch modeSegment.selectedSegment {
        case 0: return .usb
        case 2: return .scrcpy
        default: return .udp
        }
    }

    @objc private func onModeChanged() {
        let nextMode = selectedModeFromSegment()
        setSelectedMode(nextMode)
    }

    private func setSelectedMode(_ mode: ConnectionMode) {
        let updated = store.updatePreferences { prefs in
            prefs.engine = mode.rawValue
        }
        switch mode {
        case .usb: modeSegment?.selectedSegment = 0
        case .udp: modeSegment?.selectedSegment = 1
        case .scrcpy: modeSegment?.selectedSegment = 2
        }
        applyModeUI(mode, prefs: updated)
        renderDeviceList(lastRenderedDevices, force: true)
        rebuildStatusMenu(devices: lastRenderedDevices)
        setFooterStatus("Đã chọn chế độ \(mode.displayName).", isError: false)
    }

    @objc private func onPrefChanged() {
        let mode = selectedModeFromSegment()
        let updated = store.updatePreferences { prefs in
            prefs.turnScreenOff = (screenOffCheck.state == .on)
            prefs.alwaysOnTop = (floatCheck.state == .on)
            prefs.autoSyncClipboard = (syncClipCheck.state == .on)
            let wantAudio = (audioCheck.state == .on)
            prefs.enableAudio = wantAudio
            if wantAudio && prefs.mediaAudioMode == 0 {
                prefs.mediaAudioMode = AudioRoutingMode.remoteOnly.rawValue
            }
            prefs.smoothMode = (smoothCheck.state == .on)
            if mode == .udp {
                prefs.adaptiveBitrate = (abrCheck.state == .on)
                prefs.multicastEnabled = (multicastCheck.state == .on)
            } else if mode == .usb {
                prefs.usbUseScrcpyFallback = (scrcpyFallbackCheck.state == .on)
            } else if mode == .scrcpy {
                prefs.wifiFullUseScrcpy = (scrcpyFallbackCheck.state == .on)
            }
        }
        applyModeUI(mode, prefs: updated)
        setFooterStatus("Đã lưu tùy chọn.", isError: false)
    }

    private func syncPreferencesFromMirror(_ updated: MirrorPreferences) {
        audioCheck?.state = updated.enableAudio ? .on : .off
        screenOffCheck?.state = updated.turnScreenOff ? .on : .off
        floatCheck?.state = updated.alwaysOnTop ? .on : .off
        syncClipCheck?.state = updated.autoSyncClipboard ? .on : .off
        abrCheck?.state = updated.adaptiveBitrate ? .on : .off
        multicastCheck?.state = updated.multicastEnabled ? .on : .off
    }

    // MARK: - Continuity (AirDrop / Universal Clipboard :5567)

    private func startContinuity() {
        let host = Host.current().localizedName ?? ProcessInfo.processInfo.hostName
        let cp: ContinuityPeer
        do {
            cp = try ContinuityPeer(
                selfId: store.nodeId(),
                selfName: host,
                tcpPort: ContinuityPeer.defaultPort,
                udpPort: ContinuityPeer.defaultPort
            )
        } catch {
            setFooterStatus("Continuity cảnh báo: \(error.localizedDescription)", isError: false)
            return
        }

        for d in store.load().devices where !d.lastIP.isEmpty {
            cp.addHintIP(d.lastIP)
        }

        cp.onPeersChanged = { [weak self] peers in
            DispatchQueue.main.async {
                self?.renderContinuityPeers(peers)
            }
        }
        cp.onClipboardReceived = { [weak self] fromName, text in
            DispatchQueue.main.async {
                guard let self, self.store.load().preferences.autoSyncClipboard else { return }
                guard !text.isEmpty, text != self.lastSyncedClipboard else { return }
                self.lastSyncedClipboard = text
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(text, forType: .string)
                self.lastPasteChangeCount = NSPasteboard.general.changeCount
                self.pushClipboardToActiveUDP(text)
                self.setFooterStatus("📋 Nhận clipboard từ \(fromName)", isError: false)
            }
        }
        cp.onFileReceived = { [weak self] fromName, url, size in
            DispatchQueue.main.async {
                let kb = max(1, size / 1024)
                self?.setFooterStatus("📥 Nhận \(url.lastPathComponent) (\(kb) KB) từ \(fromName) -> PixelDrop", isError: false)
            }
        }

        cp.start()
        self.continuity = cp
    }

    private func startClipboardMonitor() {
        lastPasteChangeCount = NSPasteboard.general.changeCount
        clipPollTimer?.invalidate()
        clipPollTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] _ in
            self?.pollMacClipboard()
        }
    }

    private func pollMacClipboard() {
        guard store.load().preferences.autoSyncClipboard else { return }
        let cc = NSPasteboard.general.changeCount
        guard cc != lastPasteChangeCount else { return }
        lastPasteChangeCount = cc
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        guard text != lastSyncedClipboard else { return }
        lastSyncedClipboard = text
        pushClipboardToActiveUDP(text)
        continuity?.broadcastClipboard(text)
    }

    private func handleIncomingRemoteClipboard(_ text: String) {
        guard store.load().preferences.autoSyncClipboard, !text.isEmpty else { return }
        lastSyncedClipboard = text
        lastPasteChangeCount = NSPasteboard.general.changeCount
        continuity?.broadcastClipboard(text)
    }

    private func pushClipboardToActiveUDP(_ text: String) {
        procLock.lock()
        let ctrls = Array(activeUDP.values)
        procLock.unlock()
        for c in ctrls {
            c.pushClipboardFromHost(text)
        }
    }

    private func renderContinuityPeers(_ peers: [ContinuityPeerInfo]) {
        guard let continuityStack else { return }
        continuityPeers = peers
        for sub in continuityStack.arrangedSubviews {
            continuityStack.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        if peers.isEmpty {
            let empty = NSTextField(labelWithString: "Chưa thấy máy khác. Mở Pixel Mirror trên Pixel Fold / Linux / Windows cùng Wi-Fi.")
            empty.font = NSFont.systemFont(ofSize: 11)
            empty.textColor = .secondaryLabelColor
            empty.lineBreakMode = .byTruncatingTail
            continuityStack.addArrangedSubview(empty)
            return
        }
        for (idx, p) in peers.enumerated() {
            let lbl = NSTextField(labelWithString: "● \(p.name) [\(p.os.uppercased()) • \(p.ip)]")
            lbl.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
            lbl.textColor = .systemGreen
            lbl.lineBreakMode = .byTruncatingTail

            let fileBtn = NSButton(title: "📁 Gửi tệp", target: self, action: #selector(onSendPeerFileClicked(_:)))
            fileBtn.bezelStyle = .rounded
            fileBtn.controlSize = .small
            fileBtn.tag = idx

            let clipBtn = NSButton(title: "📋 Clip", target: self, action: #selector(onSendPeerClipClicked(_:)))
            clipBtn.bezelStyle = .rounded
            clipBtn.controlSize = .small
            clipBtn.tag = idx

            let btns = NSStackView(views: [fileBtn, clipBtn])
            btns.orientation = .horizontal
            btns.spacing = 4

            let row = NSStackView(views: [lbl, btns])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.distribution = .equalSpacing
            continuityStack.addArrangedSubview(row)
        }
    }

    @objc private func onAnnouncePeersClicked() {
        continuity?.announceNow()
        setFooterStatus("Đã phát tín hiệu Continuity trên Wi-Fi.", isError: false)
    }

    @objc private func onOpenPixelDropClicked() {
        let dir = ContinuityPeer.defaultDownloadDir()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        NSWorkspace.shared.open(dir)
    }

    @objc private func onAddPeerIPClicked() {
        let alert = NSAlert()
        alert.messageText = "Thêm Continuity Peer (IP LAN)"
        alert.informativeText = "Nhập địa chỉ IP máy chạy Pixel Mirror (Pixel Fold / Linux / Windows / Mac):"
        alert.addButton(withTitle: "Kết nối")
        alert.addButton(withTitle: "Hủy")
        let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 240, height: 24))
        input.placeholderString = "Ví dụ: 192.168.1.100"
        alert.accessoryView = input
        if alert.runModal() == .alertFirstButtonReturn {
            let ip = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !ip.isEmpty {
                continuity?.addHintIP(ip)
                continuity?.addManualPeer(
                    id: "manual_\(ip)",
                    name: ip,
                    os: "lan",
                    ip: ip,
                    tcpPort: ContinuityPeer.defaultPort
                )
                continuity?.announceNow()
            }
        }
    }

    @objc private func onSendPeerFileClicked(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < continuityPeers.count, let cp = continuity else { return }
        let peer = continuityPeers[sender.tag]
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.prompt = "Gửi qua Continuity"
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }

        let urls = panel.urls
        setFooterStatus("Đang gửi \(urls.count) tệp tới \(peer.name)...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var ok = 0
            var lastErr = ""
            for u in urls {
                do {
                    try cp.sendFile(to: peer, fileURL: u)
                    ok += 1
                } catch {
                    lastErr = error.localizedDescription
                }
            }
            DispatchQueue.main.async {
                if lastErr.isEmpty {
                    self?.setFooterStatus("✓ Đã gửi \(ok) tệp tới \(peer.name).", isError: false)
                } else {
                    self?.setFooterStatus("Gửi \(ok)/\(urls.count) tệp tới \(peer.name): \(lastErr)", isError: true)
                }
            }
        }
    }

    @objc private func onSendPeerClipClicked(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < continuityPeers.count, let cp = continuity else { return }
        let peer = continuityPeers[sender.tag]
        guard let str = NSPasteboard.general.string(forType: .string), !str.isEmpty else {
            setFooterStatus("Clipboard Mac đang trống.", isError: true)
            return
        }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                try cp.sendClipboard(to: peer, text: str)
                DispatchQueue.main.async {
                    self?.setFooterStatus("✓ Đã gửi clipboard tới \(peer.name).", isError: false)
                }
            } catch {
                DispatchQueue.main.async {
                    self?.setFooterStatus("Lỗi gửi clipboard: \(error.localizedDescription)", isError: true)
                }
            }
        }
    }

    private func runContinuityInteropListener(port: UInt16, outPath: String) {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("swift-interop-\(getpid())", isDirectory: true)
        try? FileManager.default.removeItem(at: tmp)
        guard let cp = try? ContinuityPeer(selfId: "swift_interop", selfName: "SwiftMacInterop", tcpPort: port, udpPort: 0, downloadDir: tmp) else {
            try? "FAIL bind".write(toFile: outPath, atomically: true, encoding: .utf8)
            exit(1)
        }
        let lock = NSLock()
        var clip = ""
        var fileBytes = 0
        var fileName = ""
        let finishIfReady = {
            lock.lock()
            let done = !clip.isEmpty && fileBytes > 0
            let line = "INTEROP_SWIFT_OK clip=\(clip) file=\(fileName) bytes=\(fileBytes)\n"
            lock.unlock()
            if done {
                try? line.write(toFile: outPath, atomically: true, encoding: .utf8)
                cp.stop()
                try? FileManager.default.removeItem(at: tmp)
                DispatchQueue.main.async { exit(0) }
            }
        }
        cp.onClipboardReceived = { _, text in
            lock.lock()
            clip = text
            lock.unlock()
            finishIfReady()
        }
        cp.onFileReceived = { _, url, size in
            lock.lock()
            fileName = url.lastPathComponent
            fileBytes = Int(size)
            lock.unlock()
            finishIfReady()
        }
        cp.start()
        try? "READY port=\(cp.boundTcpPort)\n".write(toFile: outPath + ".ready", atomically: true, encoding: .utf8)
        DispatchQueue.main.asyncAfter(deadline: .now() + 12.0) {
            try? "TIMEOUT clip=\(clip) bytes=\(fileBytes)\n".write(toFile: outPath, atomically: true, encoding: .utf8)
            cp.stop()
            exit(1)
        }
    }

    @objc private func onShowDashboardClicked() {
        showDashboard()
    }

    private func showDashboard() {
        if window == nil {
            buildMainWindow()
            loadPreferencesToUI()
        }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        refreshDevicesAsync(force: true)
    }

    @objc private func onRefreshClicked() {
        scanner.resetProbeCache()
        setFooterStatus("Đang làm mới danh sách...", isError: false)
        refreshDevicesAsync(force: true)
    }

    @objc private func onAddQRClicked() {
        openQRWindow(exitOnFinish: false)
    }

    @objc private func onWatchMulticastClicked() {
        procLock.lock()
        let existingWatch = activeUDP.values.first(where: { $0.watchOnlyMulticast })
        procLock.unlock()
        if let existingWatch {
            existingWatch.bringToFront()
            setFooterStatus("Cửa sổ Xem Multicast (1→N) đang mở sẵn.", isError: false)
            return
        }

        let prefs = store.load().preferences
        let group = isValidMulticastIPv4(prefs.multicastGroup) ? prefs.multicastGroup : defaultMulticastGroup
        let vPort = prefs.multicastVideoPort > 0 ? prefs.multicastVideoPort : Int(defaultMulticastVideoPort)
        let aPort = prefs.multicastAudioPort > 0 ? prefs.multicastAudioPort : Int(defaultMulticastAudioPort)
        let watchKey = "mcast-\(group)-\(vPort)"

        let ctrl = UDPMirrorWindowController(
            multicastGroup: group,
            videoPort: vPort,
            audioPort: aPort,
            prefs: prefs,
            store: store
        )
        ctrl.onClosed = { [weak self] serial in
            self?.procLock.lock()
            self?.activeUDP.removeValue(forKey: serial)
            self?.procLock.unlock()
            self?.setFooterStatus("Đã đóng Xem Multicast (\(group):\(vPort)).", isError: false)
        }
        ctrl.onError = { [weak self] msg in
            self?.setFooterStatus(msg, isError: true)
        }
        ctrl.onPreferencesUpdated = { [weak self] updated in
            DispatchQueue.main.async {
                self?.syncPreferencesFromMirror(updated)
            }
        }

        procLock.lock()
        activeUDP[watchKey] = ctrl
        procLock.unlock()

        if ctrl.start() {
            setFooterStatus("📡 Đang xem Multicast \(group):\(vPort)/\(aPort) (không cần ADB).", isError: false)
        } else {
            procLock.lock()
            activeUDP.removeValue(forKey: watchKey)
            procLock.unlock()
        }
    }

    @objc private func onToggleAWDLClicked() {
        let targetState = !awdlActive
        awdlButton?.isEnabled = false
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let (ok, msg) = toggleAWDLViaOsascript(enabled: targetState)
            DispatchQueue.main.async {
                guard let self else { return }
                self.awdlButton?.isEnabled = true
                self.setFooterStatus(msg, isError: !ok)
                self.refreshDevicesAsync(force: true)
            }
        }
    }

    @objc private func onStatusMenuModeClicked(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String, let mode = ConnectionMode(rawValue: raw) else { return }
        setSelectedMode(mode)
    }

    @objc private func onStatusMenuDeviceClicked(_ sender: NSMenuItem) {
        guard let serial = sender.representedObject as? String else { return }
        if let dev = lastRenderedDevices.first(where: { $0.serial == serial }) {
            handlePrimaryAction(dev)
        }
    }

    private func openQRWindow(exitOnFinish: Bool) {
        if let existing = qrController {
            existing.show()
            return
        }
        let ctrl = QRPairingWindowController(store: store)
        ctrl.onPairedSuccess = { [weak self] serial, target in
            self?.qrController = nil
            if exitOnFinish {
                exit(0)
            }
            self?.refreshDevicesAsync(force: true)
            if !serial.isEmpty && !target.isEmpty {
                let history = self?.store.load()
                if let dev = history?.devices.first(where: { $0.serial == serial }) {
                    let disp = DisplayDevice(
                        serial: dev.serial,
                        model: dev.model,
                        androidVersion: dev.androidVersion,
                        hardware: dev.hardware,
                        ip: dev.lastIP,
                        port: dev.lastPort,
                        usbTarget: nil,
                        wifiTarget: target,
                        wifiNeedsConnect: false,
                        wifiTransport: .tls,
                        lastSeen: dev.lastSeen,
                        pairedVia: dev.pairedVia,
                        isSaved: true,
                        activeMode: nil
                    )
                    self?.launchControl(for: disp, modeOverride: nil)
                }
            }
        }
        ctrl.onCancelled = { [weak self] in
            self?.qrController = nil
            if exitOnFinish {
                exit(1)
            }
        }
        qrController = ctrl
        ctrl.show()
    }

    private func currentActiveModes() -> [String: ConnectionMode] {
        procLock.lock()
        defer { procLock.unlock() }
        var map: [String: ConnectionMode] = [:]
        for (serial, entry) in activeScrcpy {
            map[serial] = entry.mode
        }
        for (serial, ctrl) in activeUDP {
            map[serial] = ctrl.connectionMode
        }
        return map
    }

    private func refreshDevicesAsync(force: Bool = false) {
        guard !isScanning else { return }
        let activeMap = currentActiveModes()
        if !force {
            if !activeMap.isEmpty && Date().timeIntervalSince(lastScanTime) < 5.0 {
                return
            }
            if let win = window, !win.isVisible && !activeMap.isEmpty {
                return
            }
        }
        lastScanTime = Date()
        isScanning = true

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            _ = runCommand(adbPath, ["start-server"])
            let awdl = isAWDLActive()
            guard let self else { return }
            let devices = self.scanner.scan(activeModes: activeMap)
            DispatchQueue.main.async {
                self.isScanning = false
                self.awdlActive = awdl
                self.updateAWDLUI(awdl)
                self.renderDeviceList(devices)
                self.rebuildStatusMenu(devices: devices)
            }
        }
    }

    private func updateAWDLUI(_ active: Bool) {
        guard awdlStatusLabel != nil, awdlButton != nil else { return }
        if active {
            awdlStatusLabel.stringValue = "Wi-Fi Mac đang chia sẻ kênh AirDrop (có thể gây khựng nhẹ)"
            awdlStatusLabel.textColor = .secondaryLabelColor
            awdlButton.title = "Tối ưu Wi-Fi"
        } else {
            awdlStatusLabel.stringValue = "Wi-Fi đã tối ưu (tạm tắt AirDrop)"
            awdlStatusLabel.textColor = .systemGreen
            awdlButton.title = "Bật lại AirDrop"
        }
    }

    private func renderDeviceList(_ devices: [DisplayDevice], force: Bool = false) {
        guard let listStack else { return }
        let currentMode = store.load().preferences.resolvedMode
        if !force && devices == lastRenderedDevices && currentMode == lastRenderedMode && !listStack.arrangedSubviews.isEmpty {
            return
        }
        lastRenderedDevices = devices
        lastRenderedMode = currentMode

        for sub in listStack.arrangedSubviews {
            listStack.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }

        let onlineCount = devices.filter(\.isOnline).count
        countLabel.stringValue = onlineCount > 0 ? "\(onlineCount) thiết bị sẵn sàng" : "Chưa có thiết bị trực tuyến"

        if devices.isEmpty {
            let emptyLabel = NSTextField(wrappingLabelWithString: "Chưa có thiết bị nào. Bấm \"+ Quét QR\" hoặc cắm cáp USB để thêm máy mới.")
            emptyLabel.font = NSFont.systemFont(ofSize: 13)
            emptyLabel.textColor = .secondaryLabelColor
            emptyLabel.alignment = .center
            listStack.addArrangedSubview(emptyLabel)
            return
        }

        for dev in devices {
            let card = DeviceCardView(
                device: dev,
                selectedMode: currentMode,
                onPrimary: { [weak self] clicked in
                    self?.handlePrimaryAction(clicked)
                },
                onLaunchSpecificMode: { [weak self] clicked, specificMode in
                    self?.launchControl(for: clicked, modeOverride: specificMode)
                },
                onLaunchScrcpyPro: { [weak self] clicked, isUSB in
                    self?.launchScrcpyDirect(device: clicked, isUSB: isUSB)
                },
                onTcpip: { [weak self] clicked in
                    self?.switchToTCPIP(clicked, autoStartMode: nil)
                },
                onDelete: { [weak self] clicked in
                    self?.store.removeDevice(serial: clicked.serial)
                    self?.setFooterStatus("Đã xóa \(clicked.model) khỏi lịch sử.", isError: false)
                    self?.refreshDevicesAsync(force: true)
                }
            )
            listStack.addArrangedSubview(card)
        }
    }

    private func handlePrimaryAction(_ device: DisplayDevice) {
        let mode = store.load().preferences.resolvedMode
        switch mode {
        case .usb:
            if device.usbTarget != nil {
                launchControl(for: device, modeOverride: .usb)
            } else if device.wifiTarget != nil {
                setSelectedMode(.udp)
                launchControl(for: device, modeOverride: .udp)
            } else {
                retryOfflineDevice(device)
            }
        case .udp, .scrcpy:
            if device.wifiTarget != nil {
                launchControl(for: device, modeOverride: mode)
            } else if device.usbTarget != nil {
                switchToTCPIP(device, autoStartMode: mode)
            } else {
                retryOfflineDevice(device)
            }
        }
    }

    private func retryOfflineDevice(_ device: DisplayDevice) {
        setFooterStatus("Đang thử kết nối lại \(device.model)...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            var connectedTarget = ""
            if !device.ip.isEmpty {
                let port = device.port > 0 ? device.port : 5555
                let candidate = formatAdbTarget(host: device.ip, port: port)
                let res = runCommand(adbPath, ["connect", candidate])
                if res.status == 0 && (res.output.contains("connected") || res.output.contains("already")) {
                    connectedTarget = candidate
                }
            }
            if connectedTarget.isEmpty {
                for entry in discoverBonjourAdbTls() where entry.serial == device.serial {
                    let res = runCommand(adbPath, ["connect", entry.target])
                    if res.status == 0 && (res.output.contains("connected") || res.output.contains("already")) {
                        connectedTarget = entry.target
                        break
                    }
                }
            }
            if connectedTarget.isEmpty {
                let mdns = runCommand(adbPath, ["mdns", "services"])
                for line in mdns.output.split(whereSeparator: \.isNewline) {
                    let f = line.split(whereSeparator: \.isWhitespace).map(String.init)
                    if f.count >= 3, f[1].hasPrefix("_adb-tls-connect._tcp"), f[0].contains(device.serial) {
                        let res = runCommand(adbPath, ["connect", f[2]])
                        if res.status == 0 && (res.output.contains("connected") || res.output.contains("already")) {
                            connectedTarget = f[2]
                            break
                        }
                    }
                }
            }

            DispatchQueue.main.async {
                if !connectedTarget.isEmpty {
                    var updated = device
                    let parsed = splitHostPort(connectedTarget)
                    if let parsed {
                        updated.ip = parsed.host
                        updated.port = parsed.port
                    }
                    updated.wifiTarget = connectedTarget
                    updated.wifiNeedsConnect = false
                    updated.wifiTransport = (parsed?.port == 5555) ? .tcpip : .tls
                    self.launchControl(for: updated, modeOverride: nil)
                    self.refreshDevicesAsync(force: true)
                } else {
                    self.setFooterStatus("\(device.model) chưa sẵn sàng (chưa cắm USB hoặc chưa bật Wireless Debugging).", isError: true)
                    self.refreshDevicesAsync(force: true)
                }
            }
        }
    }

    private func switchToTCPIP(_ device: DisplayDevice, autoStartMode: ConnectionMode?) {
        setFooterStatus("Đang bật Wi-Fi ADB (cổng 5555) cho \(device.model)...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let target = device.usbTarget ?? device.wifiTarget ?? device.connectTarget
            let fallbackHost = splitHostPort(target)?.host ?? device.ip
            if device.usbTarget == nil && device.wifiNeedsConnect {
                _ = runCommand(adbPath, ["connect", target])
            }
            let props = queryDeviceProps(target: target)
            let res = runCommand(adbPath, ["-s", target, "tcpip", "5555"])
            var resolvedIP = ""
            if res.status == 0 {
                Thread.sleep(forTimeInterval: 1.5)
                let wlanIP = props?.wlanIP ?? ""
                if !wlanIP.isEmpty && checkTCPOpen(host: wlanIP, port: 5555, timeoutMs: 400) {
                    resolvedIP = wlanIP
                } else if !fallbackHost.isEmpty && checkTCPOpen(host: fallbackHost, port: 5555, timeoutMs: 400) {
                    resolvedIP = fallbackHost
                } else if !wlanIP.isEmpty {
                    resolvedIP = wlanIP
                } else {
                    resolvedIP = fallbackHost
                }
                if !resolvedIP.isEmpty {
                    let tcpTarget = formatAdbTarget(host: resolvedIP, port: 5555)
                    _ = runCommand(adbPath, ["connect", tcpTarget])
                    self.store.upsertDevice(
                        serial: props?.serial ?? device.serial,
                        model: props?.model ?? device.model,
                        androidVersion: props?.androidVersion ?? device.androidVersion,
                        hardware: props?.hardware ?? device.hardware,
                        ip: resolvedIP,
                        port: 5555,
                        transport: "Wi-Fi TCP"
                    )
                }
            }
            DispatchQueue.main.async {
                if res.status == 0 {
                    self.setFooterStatus("Đã bật Wi-Fi ADB cổng 5555 cho \(device.model).", isError: false)
                    if let nextMode = autoStartMode, !resolvedIP.isEmpty {
                        var updated = device
                        updated.ip = resolvedIP
                        updated.port = 5555
                        updated.wifiTarget = formatAdbTarget(host: resolvedIP, port: 5555)
                        updated.wifiNeedsConnect = false
                        updated.wifiTransport = .tcpip
                        self.launchControl(for: updated, modeOverride: nextMode)
                    }
                } else {
                    self.setFooterStatus("Không bật được Wi-Fi ADB: \(res.output)", isError: true)
                }
                self.refreshDevicesAsync(force: true)
            }
        }
    }

    private func launchScrcpyDirect(device: DisplayDevice, isUSB: Bool) {
        procLock.lock()
        let alreadyOpen = (activeScrcpy[device.serial] != nil) || (activeUDP[device.serial] != nil)
        procLock.unlock()
        if alreadyOpen {
            setFooterStatus("\(device.model) đang được mở điều khiển rồi.", isError: false)
            return
        }
        let prefs = store.load().preferences
        if isUSB {
            guard let usbTarget = device.usbTarget else {
                setFooterStatus("Chưa cắm cáp USB cho \(device.model).", isError: true)
                return
            }
            launchScrcpyEngine(device: device, adbTarget: usbTarget, needsConnect: false, isUSB: true, mode: .usb, prefs: prefs)
        } else {
            guard let wifiTarget = device.wifiTarget else {
                setFooterStatus("Chưa có kết nối Wi-Fi cho \(device.model).", isError: true)
                return
            }
            launchScrcpyEngine(device: device, adbTarget: wifiTarget, needsConnect: device.wifiNeedsConnect, isUSB: false, mode: .scrcpy, prefs: prefs)
        }
    }

    private func launchControl(for device: DisplayDevice, modeOverride: ConnectionMode?) {
        procLock.lock()
        let alreadyOpen = (activeScrcpy[device.serial] != nil) || (activeUDP[device.serial] != nil)
        procLock.unlock()

        if alreadyOpen {
            setFooterStatus("\(device.model) đang được mở điều khiển rồi.", isError: false)
            return
        }

        let prefs = store.load().preferences
        let mode = modeOverride ?? prefs.resolvedMode

        switch mode {
        case .usb:
            guard let usbTarget = device.usbTarget else {
                setFooterStatus("Chưa cắm cáp USB cho \(device.model).", isError: true)
                return
            }
            if prefs.usbUseScrcpyFallback {
                launchScrcpyEngine(device: device, adbTarget: usbTarget, needsConnect: false, isUSB: true, mode: .usb, prefs: prefs)
            } else {
                launchNativeEngine(device: device, adbTarget: usbTarget, needsConnect: false, transportMode: .usbLocalStream, prefs: prefs)
            }
        case .udp:
            guard let wifiTarget = device.wifiTarget, !device.ip.isEmpty else {
                setFooterStatus("Chưa có kết nối Wi-Fi cho \(device.model).", isError: true)
                return
            }
            launchNativeEngine(device: device, adbTarget: wifiTarget, needsConnect: device.wifiNeedsConnect, transportMode: .udpWifi, prefs: prefs)
        case .scrcpy:
            guard let wifiTarget = device.wifiTarget else {
                setFooterStatus("Chưa có kết nối Wi-Fi cho \(device.model).", isError: true)
                return
            }
            if prefs.wifiFullUseScrcpy {
                launchScrcpyEngine(device: device, adbTarget: wifiTarget, needsConnect: device.wifiNeedsConnect, isUSB: false, mode: .scrcpy, prefs: prefs)
            } else {
                launchNativeEngine(device: device, adbTarget: wifiTarget, needsConnect: device.wifiNeedsConnect, transportMode: .tcpWifiLocalStream, prefs: prefs)
            }
        }
    }

    private func launchNativeEngine(
        device: DisplayDevice,
        adbTarget: String,
        needsConnect: Bool,
        transportMode: MirrorTransportMode,
        prefs: MirrorPreferences
    ) {
        let modeName = transportMode.connectionMode.displayName
        setFooterStatus("Đang mở \(modeName) cho \(device.model)...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            if needsConnect {
                let connRes = runCommand(adbPath, ["connect", adbTarget])
                if connRes.status != 0 && !connRes.output.contains("connected") {
                    DispatchQueue.main.async {
                        self.setFooterStatus("Không kết nối được tới \(device.model): \(connRes.output)", isError: true)
                        self.refreshDevicesAsync(force: true)
                    }
                    return
                }
            }

            let props = queryDeviceProps(target: adbTarget)
            var effectiveMode = transportMode
            var effectiveDevice = device
            if transportMode == .udpWifi && device.ip.contains(":") {
                if let wlanIP = props?.wlanIP, !wlanIP.isEmpty {
                    effectiveDevice.ip = wlanIP
                } else {
                    effectiveMode = .tcpWifiLocalStream
                }
            }
            let effectiveModeName = effectiveMode.connectionMode.displayName
            self.store.upsertDevice(
                serial: props?.serial ?? device.serial,
                model: props?.model ?? device.model,
                androidVersion: props?.androidVersion ?? device.androidVersion,
                hardware: props?.hardware ?? device.hardware,
                ip: device.ip,
                port: device.port,
                transport: effectiveMode == .usbLocalStream ? "USB" : device.wifiTransport.label
            )

            DispatchQueue.main.async {
                let ctrl = UDPMirrorWindowController(
                    device: effectiveDevice,
                    adbTarget: adbTarget,
                    prefs: prefs,
                    transportMode: effectiveMode,
                    store: self.store
                )
                ctrl.onClosed = { [weak self] serial in
                    self?.procLock.lock()
                    self?.activeUDP.removeValue(forKey: serial)
                    self?.procLock.unlock()
                    self?.setFooterStatus("Đã đóng \(device.model).", isError: false)
                    self?.refreshDevicesAsync(force: true)
                }
                ctrl.onError = { [weak self] msg in
                    self?.setFooterStatus(msg, isError: true)
                }
                ctrl.onRemoteClipboardForContinuity = { [weak self] text in
                    self?.handleIncomingRemoteClipboard(text)
                }
                ctrl.onPreferencesUpdated = { [weak self] updated in
                    DispatchQueue.main.async {
                        self?.syncPreferencesFromMirror(updated)
                    }
                }

                self.procLock.lock()
                self.activeUDP[device.serial] = ctrl
                self.procLock.unlock()

                if ctrl.start() {
                    let note = (effectiveMode != transportMode)
                        ? "Đang điều khiển \(device.model) (IPv6 TCP fallback)."
                        : "Đang điều khiển \(device.model) (\(effectiveModeName))."
                    self.setFooterStatus(note, isError: false)
                } else {
                    self.procLock.lock()
                    self.activeUDP.removeValue(forKey: device.serial)
                    self.procLock.unlock()
                }
                self.refreshDevicesAsync(force: true)
            }
        }
    }

    private func launchScrcpyEngine(
        device: DisplayDevice,
        adbTarget: String,
        needsConnect: Bool,
        isUSB: Bool,
        mode: ConnectionMode,
        prefs: MirrorPreferences
    ) {
        let modeTitle = isUSB ? "🔌 scrcpy Pro (USB)" : "🎬 scrcpy Pro (Wi-Fi)"
        setFooterStatus("Đang mở \(modeTitle) cho \(device.model)...", isError: false)

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            if needsConnect {
                let connRes = runCommand(adbPath, ["connect", adbTarget])
                if connRes.status != 0 && !connRes.output.contains("connected") {
                    DispatchQueue.main.async {
                        self.setFooterStatus("Không kết nối được tới \(device.model): \(connRes.output)", isError: true)
                        self.refreshDevicesAsync(force: true)
                    }
                    return
                }
            }

            let props = queryDeviceProps(target: adbTarget)
            let hw = props?.hardware ?? device.hardware
            self.store.upsertDevice(
                serial: props?.serial ?? device.serial,
                model: props?.model ?? device.model,
                androidVersion: props?.androidVersion ?? device.androidVersion,
                hardware: hw,
                ip: device.ip,
                port: device.port,
                transport: isUSB ? "USB" : device.wifiTransport.label
            )

            _ = runCommand(adbPath, ["-s", adbTarget, "shell", "input", "keyevent", "KEYCODE_WAKEUP"])

            var args: [String] = [
                "-s", adbTarget,
                "--window-title=\(device.model) (\(isUSB ? "USB" : "Wi-Fi"))",
                "--hwdec=videotoolbox",
                "--render-driver=metal",
                "--video-codec=h264",
                "--max-fps=60",
                "--no-mouse-hover",
                "--prefer-text",
                "--keep-active",
                "--stay-awake",
                "--screen-off-timeout=600",
                "--power-off-on-close",
                "--video-bit-rate=\(isUSB ? "28M" : "12M")",
            ]

            if !isUSB {
                args.append("--max-size=1920")
            }
            if isQualcommHardware(hw) {
                args.append("--video-encoder=c2.qti.avc.encoder")
                args.append("--video-codec-options=low-latency=1,priority=0")
            }
            if prefs.turnScreenOff { args.append("--turn-screen-off") }
            if !isUSB && prefs.smoothMode { args.append("--video-buffer=30") }
            if prefs.alwaysOnTop { args.append("--always-on-top") }

            let effectiveMediaMode = prefs.enableAudio ? prefs.mediaAudioMode : 0
            switch effectiveMediaMode {
            case AudioRoutingMode.syncBoth.rawValue:
                args.append("--audio-codec=opus")
                args.append("--audio-buffer=20")
                args.append("--audio-source=playback")
                args.append("--audio-dup")
            case AudioRoutingMode.remoteOnly.rawValue:
                args.append("--audio-codec=opus")
                args.append("--audio-buffer=20")
                args.append("--audio-source=output")
            default:
                args.append("--no-audio")
            }

            switch prefs.resolvedOrientationMode {
            case .followSource:
                break
            case .independentRemote:
                let deg = (prefs.remoteLocalRot & 3) * 90
                if deg != 0 {
                    args.append("--display-orientation=\(deg)")
                }
            case .forcePortrait:
                args.append("--capture-orientation=@0")
            case .forceLandscape:
                args.append("--capture-orientation=@90")
            case .forceReversePortrait:
                args.append("--capture-orientation=@180")
            case .forceReverseLandscape:
                args.append("--capture-orientation=@270")
            }

            let process = Process()
            process.executableURL = URL(fileURLWithPath: scrcpyPath)
            process.arguments = args

            var env = ProcessInfo.processInfo.environment
            let currentPath = env["PATH"] ?? ""
            env["PATH"] = runtimePATHPrefix + currentPath
            process.environment = env

            let errPipe = Pipe()
            process.standardOutput = FileHandle.nullDevice
            process.standardError = errPipe

            process.terminationHandler = { [weak self] proc in
                let errData = errPipe.fileHandleForReading.readDataToEndOfFile()
                let errText = String(data: errData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.procLock.lock()
                    self.activeScrcpy.removeValue(forKey: device.serial)
                    self.procLock.unlock()
                    if proc.terminationStatus != 0 && proc.terminationStatus != 15 && !errText.isEmpty {
                        let tail = errText.split(whereSeparator: \.isNewline).last.map(String.init) ?? errText
                        self.setFooterStatus("scrcpy (\(device.model)) thoát: \(tail)", isError: true)
                    } else {
                        self.setFooterStatus("Đã đóng \(device.model).", isError: false)
                    }
                    self.refreshDevicesAsync(force: true)
                }
            }

            do {
                self.procLock.lock()
                self.activeScrcpy[device.serial] = (proc: process, mode: mode)
                self.procLock.unlock()

                try process.run()
                DispatchQueue.main.async {
                    self.setFooterStatus("Đang điều khiển \(device.model) (\(modeTitle)).", isError: false)
                    self.refreshDevicesAsync(force: true)
                }
            } catch {
                self.procLock.lock()
                self.activeScrcpy.removeValue(forKey: device.serial)
                self.procLock.unlock()
                DispatchQueue.main.async {
                    self.setFooterStatus("Không khởi chạy được scrcpy: \(error.localizedDescription)", isError: true)
                    self.refreshDevicesAsync(force: true)
                }
            }
        }
    }

    private func setFooterStatus(_ text: String, isError: Bool) {
        statusLabel?.stringValue = text
        statusLabel?.textColor = isError ? .systemRed : .secondaryLabelColor
    }

    private func runSelfTestLive(reportPath: String) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            _ = runCommand(adbPath, ["start-server"])
            let devices = self.scanner.scan(activeModes: [:])
            guard let dev = devices.first(where: { $0.wifiTarget != nil }),
                  let wifiTarget = dev.wifiTarget else {
                let msg = "FAIL: discovery — No online Wi-Fi device found\n"
                try? msg.write(toFile: reportPath, atomically: true, encoding: .utf8)
                DispatchQueue.main.async { exit(1) }
                return
            }

            if dev.wifiNeedsConnect {
                _ = runCommand(adbPath, ["connect", wifiTarget])
            }
            let prefs = self.store.load().preferences

            DispatchQueue.main.async {
                self.executeSelfTestFlow(device: dev, adbTarget: wifiTarget, prefs: prefs, reportPath: reportPath)
            }
        }
    }

    private func executeSelfTestFlow(
        device: DisplayDevice,
        adbTarget: String,
        prefs: MirrorPreferences,
        reportPath: String
    ) {
        let startTime = Date()
        var reportLines: [String] = []
        var allPassed = true

        func record(_ name: String, _ ok: Bool, _ detail: String) {
            let line = "\(ok ? "PASS" : "FAIL"): \(name) — \(detail)"
            reportLines.append(line)
            if !ok { allPassed = false }
        }

        func finishAndExit() {
            let body = reportLines.joined(separator: "\n") + "\n"
            try? body.write(toFile: reportPath, atomically: true, encoding: .utf8)
            exit(allPassed ? 0 : 1)
        }

        let ctrl = UDPMirrorWindowController(device: device, adbTarget: adbTarget, prefs: prefs)
        ctrl.suppressSystemPasteboardSync = true

        var ctrlReady = false
        var closedEarly = false
        var allowCloseNow = false
        var errorMsgs: [String] = []
        var pongSeqs: Set<UInt32> = []
        var syncedClip: String?

        ctrl.onControlReady = {
            ctrlReady = true
        }
        ctrl.onPong = { seq in
            pongSeqs.insert(seq)
        }
        ctrl.onClipboardSynced = { text in
            syncedClip = text
        }
        ctrl.onError = { msg in
            errorMsgs.append(msg)
        }
        ctrl.onClosed = { _ in
            if !allowCloseNow {
                closedEarly = true
            }
        }

        guard ctrl.start() else {
            record("start", false, "ctrl.start() returned false")
            finishAndExit()
            return
        }

        var phase = 0
        var phaseStartedAt = Date()
        var lastStressSwipeAt = Date.distantPast
        var ping1Seq: UInt32 = 0
        var ping2Seq: UInt32 = 0
        var didSendClip = false
        var didFinishAsyncAudit = false

        func triggerGentleSwipe(_ client: ADBControlClient) {
            DispatchQueue.global(qos: .userInitiated).async {
                client.sendTouch(cmd: cmdDown, normX: 32768, normY: 32000)
                for step in 1...5 {
                    Thread.sleep(forTimeInterval: 0.02)
                    client.sendTouch(cmd: cmdMove, normX: 32768, normY: 32000 + step * 800)
                }
                for step in stride(from: 4, through: 0, by: -1) {
                    Thread.sleep(forTimeInterval: 0.02)
                    client.sendTouch(cmd: cmdMove, normX: 32768, normY: 32000 + step * 800)
                }
                client.sendTouch(cmd: cmdUp, normX: 32768, normY: 32000)
            }
        }

        let timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { t in
            let now = Date()
            let totalElapsed = now.timeIntervalSince(startTime)
            let phaseElapsed = now.timeIntervalSince(phaseStartedAt)

            if closedEarly && phase < 7 {
                t.invalidate()
                record("unexpected_close", false, "Closed early at \(String(format: "%.2f", totalElapsed))s errors=\(errorMsgs)")
                finishAndExit()
                return
            }

            switch phase {
            case 0:
                // Wait for loopback handshake + first rendered non-black video frame
                if ctrlReady, let px = ctrl.displayedPixelBufferInfo(), px.nonBlack > 0,
                   let client = ctrl.debugControlClient() {
                    let f = ctrl.currentWindowFrame
                    record("window_size", f.height >= 950.0, "frame=\(Int(f.width))x\(Int(f.height))")
                    record("initial_video_render", px.nonBlack > 10000, "px=\(px.width)x\(px.height) nonBlack=\(px.nonBlack)/50000")

                    ping1Seq = client.sendPing()
                    phase = 1
                    phaseStartedAt = now
                } else if phaseElapsed > 10.0 {
                    t.invalidate()
                    record("handshake_or_render", false, "ctrlReady=\(ctrlReady) px=\(String(describing: ctrl.displayedPixelBufferInfo())) err=\(errorMsgs)")
                    allowCloseNow = true
                    ctrl.closeMirror()
                    finishAndExit()
                }

            case 1:
                // Wait for ping1 pong, then inject touch, pinch, scroll, key, clipboard
                if pongSeqs.contains(ping1Seq) || phaseElapsed > 1.2 {
                    record("control_ping1", pongSeqs.contains(ping1Seq), "pong=\(pongSeqs.contains(ping1Seq)) seq=\(ping1Seq)")
                    if let client = ctrl.debugControlClient() {
                        // Rapid 10-event back-to-back MOVE burst + 3-event SCROLL burst testing LMAX conflation
                        client.sendTouch(cmd: cmdDown, normX: 32768, normY: 4000)
                        for step in 1...10 {
                            client.sendTouch(cmd: cmdMove, normX: 32768 + step * 50, normY: 4000)
                        }
                        client.sendTouch(cmd: cmdUp, normX: 33268, normY: 4000)
                        client.sendPinch(cmd: cmdPinchDown, nx0: 28000, ny0: 4000, nx1: 37500, ny1: 4000)
                        client.sendPinch(cmd: cmdPinchMove, nx0: 25000, ny0: 4000, nx1: 40500, ny1: 4000)
                        client.sendPinch(cmd: cmdPinchUp, nx0: 25000, ny0: 4000, nx1: 40500, ny1: 4000)
                        client.sendScroll(normX: 32768, normY: 4000, vDeltaMilli: -40, hDeltaMilli: 0)
                        client.sendScroll(normX: 32768, normY: 4000, vDeltaMilli: -35, hDeltaMilli: 0)
                        client.sendScroll(normX: 32768, normY: 4000, vDeltaMilli: -25, hDeltaMilli: 0)
                        client.sendKey(keyCode: 59, actionMode: 2, metaState: 0) // KEYCODE_SHIFT_LEFT

                        syncedClip = nil
                        client.sendSetClipboard("pixel3_clip_ok_35")
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) {
                            client.sendGetClipboard()
                        }
                        didSendClip = true
                    }
                    phase = 2
                    phaseStartedAt = now
                }

            case 2:
                // Verify clipboard sync, then enter fullscreen
                if didSendClip && (syncedClip == "pixel3_clip_ok_35" || phaseElapsed > 1.5) {
                    record("clipboard_sync", syncedClip == "pixel3_clip_ok_35", "got=\(syncedClip ?? "nil")")
                    ctrl.debugToggleFullScreen()
                    phase = 3
                    phaseStartedAt = now
                }

            case 3:
                // Wait for fullscreen entry animation (~1.4s)
                if phaseElapsed >= 1.5 {
                    let fsOK = ctrl.isCurrentlyFullScreen && ctrl.isToolbarHidden
                    record("fullscreen_enter", fsOK, "isFS=\(ctrl.isCurrentlyFullScreen) toolbarHidden=\(ctrl.isToolbarHidden)")
                    ctrl.debugToggleFullScreen()
                    phase = 4
                    phaseStartedAt = now
                }

            case 4:
                // Wait for fullscreen exit animation (~1.6s), verify float restoration, and run animation swipe stress
                if phaseElapsed >= 1.6 {
                    let floatOK = !prefs.alwaysOnTop || (ctrl.currentWindowLevel == .floating)
                    let exitOK = !ctrl.isCurrentlyFullScreen && !ctrl.isToolbarHidden && floatOK
                    record("fullscreen_exit_refloat", exitOK, "isFS=\(ctrl.isCurrentlyFullScreen) toolbarHidden=\(ctrl.isToolbarHidden) float=\(ctrl.currentWindowLevel == .floating)")
                    if let client = ctrl.debugControlClient() {
                        lastStressSwipeAt = now
                        triggerGentleSwipe(client)
                    }
                    phase = 5
                    phaseStartedAt = now
                }

            case 5:
                // Keep SurfaceFlinger periodically active during stability window until 15.4s, then sample at 15.8s
                if totalElapsed <= 15.4, now.timeIntervalSince(lastStressSwipeAt) >= 1.2,
                   let client = ctrl.debugControlClient() {
                    lastStressSwipeAt = now
                    triggerGentleSwipe(client)
                }
                if totalElapsed >= 15.8 {
                    if let client = ctrl.debugControlClient() {
                        ping2Seq = client.sendPing()
                    }
                    phase = 6
                    phaseStartedAt = now
                }

            case 6:
                if pongSeqs.contains(ping2Seq) || phaseElapsed > 1.2 {
                    let px = ctrl.displayedPixelBufferInfo()
                    let fps = ctrl.lastMeasuredFPS
                    let peakFPS = ctrl.peakMeasuredFPS
                    let fec = ctrl.currentFECRecovered
                    let drops = ctrl.currentDroppedFrames
                    let gaps = ctrl.currentCorruptGaps
                    let delivered = ctrl.currentDeliveredFrames
                    let dropRatio = Double(drops) / Double(max(1, delivered + drops))
                    let aliveOK = !closedEarly
                        && errorMsgs.isEmpty
                        && pongSeqs.contains(ping2Seq)
                        && (px?.nonBlack ?? 0) > 10000
                        && fps >= 10
                        && peakFPS >= 20
                        && delivered >= 150
                        && gaps <= 12
                        && dropRatio < 0.15
                    record(
                        "stability_16s",
                        aliveOK,
                        "elapsed=\(String(format: "%.1f", totalElapsed))s ping2=\(pongSeqs.contains(ping2Seq)) fps=\(fps) peakFps=\(peakFPS) delivered=\(delivered) fec=\(fec) drops=\(drops) gaps=\(gaps) dropPct=\(String(format: "%.1f", dropRatio * 100.0))% nonBlack=\(px?.nonBlack ?? 0) err=\(errorMsgs)"
                    )

                    ctrl.debugControlClient()?.sendKey(keyCode: 59, actionMode: 2, metaState: 0) // Ensure recent KeyEvent sits alongside swipe MotionEvents
                    let sockName = ctrl.debugControlSocketName
                    phase = 7
                    phaseStartedAt = now
                    DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 0.15) {
                        let rq = runCommand(adbPath, ["-s", adbTarget, "shell", "dumpsys input | grep -A 15 'RecentQueue:'"]).output
                        let hasMotion = rq.contains("MotionEvent")
                        let hasKey = rq.contains("KeyEvent")

                        DispatchQueue.main.async {
                            record("dumpsys_input_queue", hasMotion && hasKey, "MotionEvent=\(hasMotion) KeyEvent=\(hasKey)")
                            allowCloseNow = true
                            ctrl.closeMirror()
                            DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 0.6) {
                                let fwdList = runCommand(adbPath, ["-s", adbTarget, "forward", "--list"]).output
                                let psList = runCommand(adbPath, ["-s", adbTarget, "shell", "ps -A | grep app_process || true"]).output
                                DispatchQueue.main.async {
                                    let fwdClean = !fwdList.contains(sockName)
                                    let psClean = psList.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                    record("clean_shutdown", fwdClean && psClean, "fwdClean=\(fwdClean) psClean=\(psClean)")
                                    didFinishAsyncAudit = true
                                }
                            }
                        }
                    }
                }

            default:
                if didFinishAsyncAudit {
                    t.invalidate()
                    finishAndExit()
                }
            }
        }
        RunLoop.main.add(timer, forMode: .common)
    }
}

// MARK: - Entry Point

@main
struct MirrorHubEntry {
    private static var delegateRef: MirrorHubAppDelegate?

    static func main() {
        let args = CommandLine.arguments
        if args.contains("--check") {
            let payload = "WIFI:T:ADB;S:studio-check12345;P:testpass1234;;"
            guard let img = makeQRCardImage(payload: payload), img.size.width == 280, img.size.height == 280 else {
                fputs("ERROR: QR generation check failed\n", stderr)
                exit(1)
            }
            guard runXORFECCheck() else {
                fputs("ERROR: XOR FEC recovery check failed\n", stderr)
                exit(1)
            }
            guard runSequenceIntegrityCheck() else {
                fputs("ERROR: Sequence-gap IDR gate check failed\n", stderr)
                exit(1)
            }
            guard runCoordinateMappingCheck() else {
                fputs("ERROR: Video-rect coordinate mapping check failed\n", stderr)
                exit(1)
            }
            guard runInputCoalescingCheck() else {
                fputs("ERROR: LMAX input coalescing check failed\n", stderr)
                exit(1)
            }
            guard runAudioCodecSelfCheck() else {
                fputs("ERROR: Audio IMA-ADPCM / jitter ring check failed\n", stderr)
                exit(1)
            }
            guard runProtocolV4Check() else {
                fputs("ERROR: v4.0 wire protocol / prefs compatibility check failed\n", stderr)
                exit(1)
            }
            guard runAeronV5SelfCheck() else {
                fputs("ERROR: Aeron v5.0 transport / NAK / multicast check failed\n", stderr)
                exit(1)
            }
            guard runContinuityLoopbackCheck() else {
                fputs("ERROR: Continuity PXDR loopback check failed\n", stderr)
                exit(1)
            }
            guard runAdbTlsTargetCheck() else {
                fputs("ERROR: IPv4/IPv6 ADB TLS target format/parse check failed\n", stderr)
                exit(1)
            }
            let store = HistoryStore()
            let history = store.load()
            print("OK: mirror-hub v5.0 verified (QR 280x280, LMAX 16-slot XOR FEC OK, sequence-gap IDR gate OK, LMAX input conflation OK, video-rect 4-angle mapping OK, IMA-ADPCM/AudioRing OK, Wire v4.0 UDPV/UDPE/UDPC OK, Aeron v5.0 ABR/NAK/Multicast OK, Continuity PXDR loopback OK, \(history.devices.count) saved device(s))")
            exit(0)
        }

        let qrMode = args.contains("--qr")
        let pairOnly = args.contains("--pair-only")
        var reportPath: String?
        if let idx = args.firstIndex(of: "--self-test-live"), idx + 1 < args.count {
            reportPath = args[idx + 1]
        }
        var interopPort: UInt16 = 0
        var interopOutPath: String?
        if let idx = args.firstIndex(of: "--continuity-interop-test"), idx + 2 < args.count {
            interopPort = UInt16(args[idx + 1]) ?? 0
            interopOutPath = args[idx + 2]
        }

        let app = NSApplication.shared
        let del = MirrorHubAppDelegate(
            qrOnlyMode: qrMode,
            pairOnlyMode: pairOnly,
            selfTestReportPath: reportPath,
            interopPort: interopPort,
            interopOutPath: interopOutPath
        )
        delegateRef = del
        app.delegate = del
        app.run()
    }
}
