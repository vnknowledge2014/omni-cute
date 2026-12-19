import AppKit
import Foundation

// MARK: - Apple-Native UI Components

private func configureTruncatingSingleLine(_ label: NSTextField, lineBreak: NSLineBreakMode = .byTruncatingTail, toolTip: String? = nil) {
    label.usesSingleLineMode = true
    label.maximumNumberOfLines = 1
    label.lineBreakMode = lineBreak
    label.cell?.truncatesLastVisibleLine = true
    label.setContentCompressionResistancePriority(.init(rawValue: 40), for: .horizontal)
    label.setContentHuggingPriority(.init(rawValue: 40), for: .horizontal)
    if let tip = toolTip {
        label.toolTip = tip
    }
}

private func makeFlexibleSpacer() -> NSView {
    let v = NSView()
    v.setContentHuggingPriority(.init(1), for: .horizontal)
    v.setContentCompressionResistancePriority(.init(1), for: .horizontal)
    return v
}

private final class FlippedStackView: NSStackView {
    override var isFlipped: Bool { true }
}

private final class PillBadge: NSView {
    private let textField = NSTextField(labelWithString: "")

    init(icon: String? = nil, dotColor: NSColor? = nil, text: String, textColor: NSColor, bgColor: NSColor, toolTip: String? = nil) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = bgColor.cgColor
        layer?.cornerRadius = 9
        self.toolTip = toolTip

        let font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
        textField.font = font
        textField.textColor = textColor
        textField.usesSingleLineMode = true
        textField.maximumNumberOfLines = 1
        textField.setContentHuggingPriority(.required, for: .horizontal)
        textField.setContentCompressionResistancePriority(.required, for: .horizontal)
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        if let icon {
            textField.attributedStringValue = SvgIcons.attributed(
                icon: icon,
                text: text,
                size: 11,
                font: font,
                tint: textColor,
                textColor: textColor
            )
        } else if let dotColor {
            textField.attributedStringValue = SvgIcons.attributedDot(
                color: dotColor,
                text: text,
                dotSize: 7.5,
                font: font,
                textColor: textColor
            )
        } else {
            textField.stringValue = text
        }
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
        let svgIconName: String
        if selectedMode == .usb {
            svgIconName = device.usbTarget != nil ? "usb" : (device.wifiTarget != nil ? "wifi" : "smartphone")
        } else {
            svgIconName = device.wifiTarget != nil ? "wifi" : (device.usbTarget != nil ? "usb" : "smartphone")
        }
        let iconTint: NSColor = ready ? .systemGreen : (device.isOnline ? .systemOrange : .tertiaryLabelColor)
        phoneIcon.image = SvgIcons.image(svgIconName, size: 22, tint: iconTint)
        phoneIcon.translatesAutoresizingMaskIntoConstraints = false

        let titleLabel = NSTextField(labelWithString: device.model)
        titleLabel.font = NSFont.systemFont(ofSize: 14.5, weight: .semibold)
        titleLabel.textColor = device.isOnline ? .labelColor : .secondaryLabelColor
        configureTruncatingSingleLine(titleLabel, toolTip: device.model)

        var badges: [NSView] = []
        switch selectedMode {
        case .usb:
            if device.usbTarget != nil {
                badges.append(PillBadge(dotColor: .systemGreen, text: "USB", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15), toolTip: "Đã cắm cáp USB"))
            } else if device.wifiTarget != nil {
                badges.append(PillBadge(text: "Chưa USB", textColor: .systemOrange, bgColor: NSColor.systemOrange.withAlphaComponent(0.14), toolTip: "Chưa cắm cáp USB"))
            } else {
                badges.append(PillBadge(dotColor: .secondaryLabelColor, text: "Offline", textColor: .secondaryLabelColor, bgColor: .quaternaryLabelColor))
            }
        case .udp, .scrcpy:
            if device.wifiTarget != nil {
                badges.append(PillBadge(dotColor: .systemGreen, text: "Online", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15)))
                badges.append(PillBadge(text: "Wi-Fi", textColor: .labelColor, bgColor: .quaternaryLabelColor))
            } else if device.usbTarget != nil {
                badges.append(PillBadge(dotColor: .systemGreen, text: "USB", textColor: .systemGreen, bgColor: NSColor.systemGreen.withAlphaComponent(0.15), toolTip: "Đang cắm cáp USB"))
            } else {
                badges.append(PillBadge(dotColor: .secondaryLabelColor, text: "Offline", textColor: .secondaryLabelColor, bgColor: .quaternaryLabelColor))
            }
        }

        if let active = device.activeMode {
            let activeText: String
            let activeTip: String
            switch active {
            case .usb:
                activeText = "USB"
                activeTip = "Đang mở chế độ Có dây (USB)"
            case .udp:
                activeText = "UDP"
                activeTip = "Đang mở chế độ Wi-Fi Mượt (UDP)"
            case .scrcpy:
                activeText = "TCP"
                activeTip = "Đang mở chế độ Wi-Fi Đầy đủ (TCP)"
            }
            badges.append(PillBadge(
                icon: active.iconName,
                text: activeText,
                textColor: .systemBlue,
                bgColor: NSColor.systemBlue.withAlphaComponent(0.15),
                toolTip: activeTip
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

        let metaJoined = meta.joined(separator: " • ")
        let subLabel = NSTextField(labelWithString: metaJoined)
        subLabel.font = NSFont.systemFont(ofSize: 11.5)
        subLabel.textColor = .secondaryLabelColor
        configureTruncatingSingleLine(subLabel, toolTip: metaJoined)

        let infoStack = NSStackView(views: [topRow, subLabel])
        infoStack.orientation = .vertical
        infoStack.alignment = .leading
        infoStack.spacing = 5
        infoStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        infoStack.setContentHuggingPriority(.defaultLow, for: .horizontal)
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
        ctrlBtn.setContentHuggingPriority(.required, for: .horizontal)
        ctrlBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        if primaryAccent {
            ctrlBtn.bezelColor = .controlAccentColor
        }
        ctrlBtn.isEnabled = !device.isMirroring
        buttons.append(ctrlBtn)

        if device.isSaved {
            let delBtn = NSButton()
            delBtn.bezelStyle = .rounded
            delBtn.image = SvgIcons.image("trash-2", size: 13)
            delBtn.toolTip = "Xóa khỏi lịch sử"
            delBtn.target = self
            delBtn.action = #selector(onDeleteBtn)
            delBtn.setContentHuggingPriority(.required, for: .horizontal)
            delBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
            delBtn.widthAnchor.constraint(equalToConstant: 30).isActive = true
            buttons.append(delBtn)
        }

        let actionStack = NSStackView(views: buttons)
        actionStack.orientation = .horizontal
        actionStack.alignment = .centerY
        actionStack.spacing = 6
        actionStack.setContentHuggingPriority(.required, for: .horizontal)
        actionStack.setContentCompressionResistancePriority(.required, for: .horizontal)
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

private final class OmniDropDropCardView: NSView {
    var onFilesDropped: (([URL]) -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func extractURLs(from info: NSDraggingInfo) -> [URL]? {
        let urls = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
        return urls?.filter { !$0.path.isEmpty }
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard let urls = extractURLs(from: sender), !urls.isEmpty else { return [] }
        layer?.borderWidth = 2
        layer?.borderColor = NSColor.controlAccentColor.cgColor
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.separatorColor.cgColor
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.separatorColor.cgColor
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.separatorColor.cgColor
        guard let urls = extractURLs(from: sender), !urls.isEmpty else { return false }
        onFilesDropped?(urls)
        return true
    }
}

private final class OEMGuidePopoverController: NSViewController {
    private var seg: NSSegmentedControl!
    private var bodyLabel: NSTextField!

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 420, height: 256))
        self.view = root

        let titleLbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "book-open",
            text: "Hướng dẫn nhanh OEM (Android 10–16)",
            size: 14.5,
            font: NSFont.systemFont(ofSize: 13.5, weight: .bold),
            tint: .controlAccentColor,
            textColor: .labelColor
        ))

        seg = NSSegmentedControl(
            labels: ["Android 14–16", "Xiaomi", "Oppo/Realme", "Samsung"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onTabChanged)
        )
        seg.controlSize = .small
        seg.segmentStyle = .rounded
        seg.selectedSegment = 0

        bodyLabel = NSTextField(wrappingLabelWithString: "")
        bodyLabel.font = NSFont.systemFont(ofSize: 11.5)
        bodyLabel.textColor = .labelColor

        let stack = NSStackView(views: [titleLbl, seg, bodyLabel])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(stack)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: root.topAnchor, constant: 14),
            stack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -14),
            stack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -16),
            stack.widthAnchor.constraint(equalToConstant: 388),
            seg.widthAnchor.constraint(equalTo: stack.widthAnchor),
            bodyLabel.widthAnchor.constraint(equalTo: stack.widthAnchor),
        ])

        renderTab(0)
    }

    @objc private func onTabChanged() {
        renderTab(max(0, seg.selectedSegment))
    }

    private func renderTab(_ idx: Int) {
        switch idx {
        case 1:
            bodyLabel.stringValue = """
            • Xiaomi / Redmi / POCO (MIUI & HyperOS):
            1. Tùy chọn nhà phát triển → bật "Gỡ lỗi USB" & "Gỡ lỗi không dây".
            2. BẮT BUỘC bật "Gỡ lỗi USB (Cài đặt bảo mật)" / "USB debugging (Security settings)" để Mac chạm & nhập phím được trên máy.
            3. Cài đặt ứng dụng → Omni Agent → Tự khởi chạy (Autostart) + Tiết kiệm pin: "Không hạn chế" để đồng bộ thông báo & OmniDrop ổn định.
            4. Nếu cài Omni Agent qua file APK và bị chặn quyền Thông báo: Thông tin ứng dụng → ⋮ góc trên → Cho phép cài đặt bị hạn chế.
            """
        case 2:
            bodyLabel.stringValue = """
            • Oppo / Realme / OnePlus (ColorOS / OxygenOS):
            1. Tùy chọn nhà phát triển → bật "Gỡ lỗi USB" & "Gỡ lỗi không dây".
            2. Cuộn xuống cuối Tùy chọn nhà phát triển → bật "Tắt giám sát quyền" (Disable Permission Monitoring) để điều khiển cảm ứng qua ADB.
            3. Quản lý pin → Omni Agent → Cho phép chạy nền (Allow background activity) & Cho phép tự khởi chạy.
            4. Bật quyền Truy cập thông báo cho Omni Agent để đồng bộ OTP và Trả lời nhanh lên Mac.
            """
        case 3:
            bodyLabel.stringValue = """
            • Samsung Galaxy (One UI):
            1. Tùy chọn nhà phát triển → bật "Gỡ lỗi USB" & "Gỡ lỗi không dây".
            2. Pin ứng dụng → Omni Agent → Không hạn chế (Unrestricted) để One UI không ngủ đông dịch vụ nền.
            3. Cấp quyền Truy cập thông báo (Notification Access) cho Omni Agent.
            4. Nếu cài APK ngoài Galaxy Store: Thông tin ứng dụng Omni Agent → ⋮ → Cho phép cài đặt bị hạn chế (Allow restricted settings).
            """
        default:
            bodyLabel.stringValue = """
            • Android 10–16 (Pixel / AOSP / Tổng quát):
            1. Mở Tùy chọn nhà phát triển → bật Gỡ lỗi không dây (Wireless debugging) hoặc cắm cáp USB.
            2. Bấm "Quét QR" trên Omni-Cute để ghép nối nhanh không cần dây.
            3. Cài & mở Omni Agent trên điện thoại để:
               • Tự xuất hiện Online trên Mac qua Wi-Fi (:5567) không cần mDNS.
               • Đồng bộ thông báo Android, copy OTP 1 chạm & Trả lời nhanh từ Mac.
               • Gửi/nhận ảnh & tệp OmniDrop 2 chiều + Clipboard ảnh tức thì.
            """
        }
    }
}

// MARK: - GraphProtocol AI Agent (GAP) Dark Graphite Panel

private final class GapFlippedClipContentView: NSView {
    override var isFlipped: Bool { true }
}

private final class GapSplitView: NSSplitView {
    override var dividerThickness: CGFloat { 7 }

    override var dividerColor: NSColor {
        NSColor(srgbRed: 0.22, green: 0.26, blue: 0.33, alpha: 1.0)
    }

    override func drawDivider(in rect: NSRect) {
        let midY = rect.midY.rounded()
        NSColor(srgbRed: 0.19, green: 0.22, blue: 0.27, alpha: 0.9).setFill()
        NSRect(x: rect.minX + 12, y: midY - 0.5, width: max(0, rect.width - 24), height: 1).fill()

        let pillW: CGFloat = min(36, max(16, rect.width - 40))
        let pillRect = NSRect(x: rect.minX + (rect.width - pillW) * 0.5, y: midY - 1.5, width: pillW, height: 3)
        let path = NSBezierPath(roundedRect: pillRect, xRadius: 1.5, yRadius: 1.5)
        NSColor(srgbRed: 0.38, green: 0.44, blue: 0.54, alpha: 0.85).setFill()
        path.fill()
    }
}

private final class GapAgentPanelView: NSView, NSTextFieldDelegate, NSSplitViewDelegate {
    var onProfileChanged: ((GapSafetyProfile) -> Void)?
    var onGatewayUrlChanged: ((String) -> Void)?
    var onPrefsMutated: ((@escaping (inout MirrorPreferences) -> Void) -> Void)?
    var onSecretsMutated: ((GapSecretStore.Secrets) -> Void)?
    var onStartSidecar: (() -> Void)?
    var onStopSidecar: (() -> Void)?
    var onRestartSidecar: (() -> Void)?
    var onTestLlmRequested: (() -> Void)?
    var onTestS1Requested: (() -> Void)?
    var onStatusFooter: ((String, Bool) -> Void)?

    private var gatewayField: NSTextField!
    private var statusBadgeLabel: NSTextField!
    private var startStopBtn: NSButton!
    private var applyRestartBtn: NSButton!
    private var autoStartCheck: NSButton!

    private var llmPopup: NSPopUpButton!
    private var llmEndpointField: NSTextField!
    private var llmEndpointGroup: NSStackView!
    private var llmRowSpacer: NSView!
    private var llmModelField: NSTextField!
    private var llmKeyEnvField: NSTextField!
    private var llmSecretField: NSSecureTextField!
    private var llmAuthGroup: NSStackView!
    private var testLlmBtn: NSButton!
    private var llmDetailRow2: NSStackView!

    private var s1Popup: NSPopUpButton!
    private var s1EndpointField: NSTextField!
    private var s1EndpointGroup: NSStackView!
    private var s1RowSpacer: NSView!
    private var s1ModelField: NSTextField!
    private var s1KeyEnvField: NSTextField!
    private var s1SecretField: NSSecureTextField!
    private var s1AuthGroup: NSStackView!
    private var testS1Btn: NSButton!
    private var s1DetailRow2: NSStackView!
    private var s1HintLabel: NSTextField!

    private var profileSegment: NSSegmentedControl!
    private var profileDescLabel: NSTextField!
    private var promptField: NSTextField!
    private var sendBtn: NSButton!
    private var outputTextView: NSTextView!

    private var splitView: GapSplitView!
    private var topScroll: NSScrollView!
    private var topDocView: GapFlippedClipContentView!
    private var consoleContainer: NSView!
    private var consoleCard: NSView!
    private var expandLogBtn: NSButton!
    private var isConsoleExpanded = false
    private var userDraggedDivider = false
    private var isAdjustingSplitProgrammatically = false
    private var pendingSplitSync = false
    private var lastSplitBoundsHeight: CGFloat = 0

    private static let logTimeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "HH:mm:ss"
        return f
    }()

    private static let consoleParagraphStyle: NSParagraphStyle = {
        let p = NSMutableParagraphStyle()
        p.lineBreakMode = .byCharWrapping
        return p
    }()

    private var currentProfile: GapSafetyProfile = .standard
    private var sidecarState: GapSidecarManager.State = .stopped
    private var currentPrefs: MirrorPreferences
    private var currentSecrets: GapSecretStore.Secrets

    private let bgOuter = NSColor(srgbRed: 0.08, green: 0.09, blue: 0.11, alpha: 1.0)      // #14171C Dark Graphite
    private let bgCard = NSColor(srgbRed: 0.11, green: 0.125, blue: 0.15, alpha: 1.0)      // #1C2026
    private let bgConsole = NSColor(srgbRed: 0.055, green: 0.065, blue: 0.08, alpha: 1.0)  // #0E1014
    private let borderGraphite = NSColor(srgbRed: 0.19, green: 0.22, blue: 0.27, alpha: 1.0)
    private let accentCyan = NSColor(srgbRed: 0.22, green: 0.74, blue: 0.97, alpha: 1.0)
    private let accentEmerald = NSColor(srgbRed: 0.20, green: 0.83, blue: 0.60, alpha: 1.0)
    private let accentAmber = NSColor(srgbRed: 0.96, green: 0.62, blue: 0.04, alpha: 1.0)

    init(prefs: MirrorPreferences, secrets: GapSecretStore.Secrets) {
        self.currentProfile = prefs.resolvedGapSafetyProfile
        self.currentPrefs = prefs
        self.currentSecrets = secrets
        super.init(frame: .zero)
        self.appearance = NSAppearance(named: .darkAqua)
        buildUI(initialPrefs: prefs, initialSecrets: secrets)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func makeGraphiteCard() -> NSView {
        let v = NSView()
        v.wantsLayer = true
        v.layer?.backgroundColor = bgCard.cgColor
        v.layer?.cornerRadius = 10
        v.layer?.borderWidth = 1
        v.layer?.borderColor = borderGraphite.cgColor
        v.translatesAutoresizingMaskIntoConstraints = false
        return v
    }

    private func makeMonoField(_ value: String, placeholder: String, action: Selector) -> NSTextField {
        let f = NSTextField(string: value)
        f.font = NSFont.monospacedSystemFont(ofSize: 10.5, weight: .regular)
        f.controlSize = .small
        f.placeholderString = placeholder
        f.usesSingleLineMode = true
        f.maximumNumberOfLines = 1
        f.cell?.isScrollable = true
        f.setContentHuggingPriority(.defaultLow, for: .horizontal)
        f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        f.target = self
        f.action = action
        f.delegate = self
        return f
    }

    private func makeSecureMonoField(_ value: String, placeholder: String, action: Selector) -> NSSecureTextField {
        let f = NSSecureTextField(string: value)
        f.font = NSFont.monospacedSystemFont(ofSize: 10.5, weight: .regular)
        f.controlSize = .small
        f.placeholderString = placeholder
        f.usesSingleLineMode = true
        f.maximumNumberOfLines = 1
        f.cell?.isScrollable = true
        f.setContentHuggingPriority(.defaultLow, for: .horizontal)
        f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        f.target = self
        f.action = action
        f.delegate = self
        return f
    }

    private func makeSmallLabel(_ text: String, minWidth: CGFloat? = nil) -> NSTextField {
        let l = NSTextField(labelWithString: text)
        l.font = NSFont.systemFont(ofSize: 10.5, weight: .medium)
        l.textColor = NSColor(srgbRed: 0.72, green: 0.76, blue: 0.82, alpha: 1.0)
        l.setContentHuggingPriority(.required, for: .horizontal)
        l.setContentCompressionResistancePriority(.required, for: .horizontal)
        if let minWidth {
            l.widthAnchor.constraint(greaterThanOrEqualToConstant: minWidth).isActive = true
        }
        return l
    }

    private func buildUI(initialPrefs: MirrorPreferences, initialSecrets: GapSecretStore.Secrets) {
        wantsLayer = true
        layer?.backgroundColor = bgOuter.cgColor
        layer?.cornerRadius = 12
        layer?.borderWidth = 1
        layer?.borderColor = borderGraphite.cgColor
        translatesAutoresizingMaskIntoConstraints = false

        splitView = GapSplitView()
        splitView.isVertical = false
        splitView.dividerStyle = .thin
        splitView.delegate = self
        splitView.translatesAutoresizingMaskIntoConstraints = false

        topScroll = NSScrollView()
        topScroll.hasVerticalScroller = true
        topScroll.scrollerStyle = .overlay
        topScroll.autohidesScrollers = true
        topScroll.drawsBackground = false
        topScroll.borderType = .noBorder
        topScroll.translatesAutoresizingMaskIntoConstraints = false

        topDocView = GapFlippedClipContentView()
        topDocView.translatesAutoresizingMaskIntoConstraints = false
        topScroll.documentView = topDocView

        // 1. Header + Sidecar Control Card
        let headerCard = makeGraphiteCard()
        let cpuIcon = NSImageView(image: SvgIcons.image("cpu", size: 20, tint: accentCyan))
        cpuIcon.translatesAutoresizingMaskIntoConstraints = false
        cpuIcon.widthAnchor.constraint(equalToConstant: 22).isActive = true
        cpuIcon.heightAnchor.constraint(equalToConstant: 22).isActive = true

        let titleLbl = NSTextField(labelWithString: "GraphProtocol AI Agent (GAP v1.4.1)")
        titleLbl.font = NSFont.systemFont(ofSize: 13.5, weight: .bold)
        titleLbl.textColor = .white
        configureTruncatingSingleLine(titleLbl, toolTip: "GraphProtocol AI Agent (GAP v1.4.1)")

        let subFull = "Dual-Brain (S1 Decision + S2 LLM Planner) • A2A • GraphQL • Cedar"
        let subLbl = NSTextField(labelWithString: "Dual-Brain S1/S2 • A2A • GraphQL • Cedar")
        subLbl.font = NSFont.systemFont(ofSize: 10.5)
        subLbl.textColor = NSColor(srgbRed: 0.62, green: 0.67, blue: 0.74, alpha: 1.0)
        configureTruncatingSingleLine(subLbl, toolTip: subFull)

        let titleCol = NSStackView(views: [titleLbl, subLbl])
        titleCol.orientation = .vertical
        titleCol.alignment = .leading
        titleCol.spacing = 1
        titleCol.setContentHuggingPriority(.defaultLow, for: .horizontal)
        titleCol.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        statusBadgeLabel = NSTextField(labelWithAttributedString: SvgIcons.attributedDot(
            color: accentAmber,
            text: "Offline :5577",
            dotSize: 7.5,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold),
            textColor: accentAmber
        ))
        statusBadgeLabel.usesSingleLineMode = true
        statusBadgeLabel.setContentHuggingPriority(.required, for: .horizontal)
        statusBadgeLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        startStopBtn = NSButton(title: "Khởi chạy", target: self, action: #selector(onStartStopClicked))
        startStopBtn.bezelStyle = .rounded
        startStopBtn.controlSize = .small
        startStopBtn.bezelColor = accentEmerald
        startStopBtn.toolTip = "Khởi chạy / Dừng GAP AI Agent Sidecar"
        startStopBtn.setContentHuggingPriority(.required, for: .horizontal)
        startStopBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(startStopBtn, icon: "power", title: "Khởi chạy", size: 11.5, tint: .white)

        applyRestartBtn = NSButton(title: "Áp dụng", target: self, action: #selector(onRestartSidecarClicked))
        applyRestartBtn.bezelStyle = .rounded
        applyRestartBtn.controlSize = .small
        applyRestartBtn.isHidden = true
        applyRestartBtn.toolTip = "Áp dụng cấu hình Model & khởi động lại GAP Sidecar"
        applyRestartBtn.setContentHuggingPriority(.required, for: .horizontal)
        applyRestartBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(applyRestartBtn, icon: "refresh-cw", title: "Áp dụng", size: 11, tint: accentCyan)

        autoStartCheck = NSButton(checkboxWithTitle: "Tự mở", target: self, action: #selector(onAutoStartToggled))
        autoStartCheck.controlSize = .small
        autoStartCheck.font = NSFont.systemFont(ofSize: 10.5)
        autoStartCheck.state = initialPrefs.gapAutoStart ? .on : .off
        autoStartCheck.setContentHuggingPriority(.required, for: .horizontal)
        autoStartCheck.setContentCompressionResistancePriority(.required, for: .horizontal)

        let topTitleRow = NSStackView(views: [cpuIcon, titleCol, makeFlexibleSpacer(), statusBadgeLabel, autoStartCheck, applyRestartBtn, startStopBtn])
        topTitleRow.orientation = .horizontal
        topTitleRow.alignment = .centerY
        topTitleRow.spacing = 5

        let urlLbl = makeSmallLabel("Gateway:")
        gatewayField = makeMonoField(initialPrefs.gapGatewayUrl, placeholder: GapGatewayClient.defaultBaseURL, action: #selector(onGatewayEdited))

        let pingBtn = NSButton(title: "Agent Card", target: self, action: #selector(onCheckAgentCard))
        pingBtn.bezelStyle = .rounded
        pingBtn.controlSize = .small
        pingBtn.setContentHuggingPriority(.required, for: .horizontal)
        pingBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(pingBtn, icon: "refresh-cw", title: "Agent Card", size: 11.5, tint: accentCyan)

        let gqlDevicesBtn = NSButton(title: "GQL Devices", target: self, action: #selector(onQueryDevicesGql))
        gqlDevicesBtn.bezelStyle = .rounded
        gqlDevicesBtn.controlSize = .small
        gqlDevicesBtn.setContentHuggingPriority(.required, for: .horizontal)
        gqlDevicesBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(gqlDevicesBtn, icon: "terminal", title: "GQL Devices", size: 11.5, tint: accentEmerald)

        let gqlConfigBtn = NSButton(title: "GQL Config", target: self, action: #selector(onQueryConfigGql))
        gqlConfigBtn.bezelStyle = .rounded
        gqlConfigBtn.controlSize = .small
        gqlConfigBtn.setContentHuggingPriority(.required, for: .horizontal)
        gqlConfigBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(gqlConfigBtn, icon: "sliders", title: "GQL Config", size: 11.5, tint: accentCyan)

        let urlRow = NSStackView(views: [urlLbl, gatewayField, pingBtn, gqlDevicesBtn, gqlConfigBtn])
        urlRow.orientation = .horizontal
        urlRow.alignment = .centerY
        urlRow.spacing = 5

        let headerStack = NSStackView(views: [topTitleRow, urlRow])
        headerStack.orientation = .vertical
        headerStack.alignment = .width
        headerStack.spacing = 7
        headerStack.translatesAutoresizingMaskIntoConstraints = false
        headerCard.addSubview(headerStack)

        // 2. Dual-Brain AI Models Card (System-2 LLM Planner + System-1 Decision Router)
        let modelCard = makeGraphiteCard()
        let modelHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "zap",
            text: "Dual-Brain AI Models (S2 LLM Planner + S1 Decision Model)",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            tint: accentCyan,
            textColor: .white
        ))
        configureTruncatingSingleLine(modelHdr, toolTip: "Dual-Brain AI Models (S2 LLM Planner + S1 Decision Model)")

        // 2a. System-2 LLM Planner Section
        llmPopup = NSPopUpButton(frame: .zero, pullsDown: false)
        llmPopup.controlSize = .small
        llmPopup.lineBreakMode = .byTruncatingTail
        llmPopup.setContentHuggingPriority(.required, for: .horizontal)
        llmPopup.setContentCompressionResistancePriority(.required, for: .horizontal)
        for p in GapLlmProviderPreset.allPresets {
            llmPopup.addItem(withTitle: p.label)
        }
        let llmPreset = GapLlmProviderPreset.preset(for: initialPrefs.gapLlmProvider)
        if let idx = GapLlmProviderPreset.allPresets.firstIndex(of: llmPreset) {
            llmPopup.selectItem(at: idx)
        }
        llmPopup.target = self
        llmPopup.action = #selector(onLlmPresetChanged)

        llmEndpointField = makeMonoField(
            initialPrefs.gapLlmEndpoint,
            placeholder: llmPreset.defaultEndpoint.isEmpty ? "http://127.0.0.1:4000/v1" : llmPreset.defaultEndpoint,
            action: #selector(onModelFieldCommitted)
        )
        llmEndpointGroup = NSStackView(views: [makeSmallLabel("Endpoint:"), llmEndpointField])
        llmEndpointGroup.orientation = .horizontal
        llmEndpointGroup.alignment = .centerY
        llmEndpointGroup.spacing = 5
        llmEndpointGroup.setContentHuggingPriority(.defaultLow, for: .horizontal)
        llmEndpointGroup.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        llmRowSpacer = makeFlexibleSpacer()

        testLlmBtn = NSButton(title: "Test LLM", target: self, action: #selector(onTestLlmClicked))
        testLlmBtn.bezelStyle = .rounded
        testLlmBtn.controlSize = .small
        testLlmBtn.setContentHuggingPriority(.required, for: .horizontal)
        testLlmBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(testLlmBtn, icon: "activity", title: "Test LLM", size: 11, tint: accentEmerald)

        let llmRow1 = NSStackView(views: [
            makeSmallLabel("LLM Planner:", minWidth: 74), llmPopup,
            llmEndpointGroup, llmRowSpacer, testLlmBtn
        ])
        llmRow1.orientation = .horizontal
        llmRow1.alignment = .centerY
        llmRow1.spacing = 5

        llmModelField = makeMonoField(
            initialPrefs.gapLlmModel,
            placeholder: llmPreset.defaultModel.isEmpty ? "model-name" : llmPreset.defaultModel,
            action: #selector(onModelFieldCommitted)
        )

        llmKeyEnvField = makeMonoField(
            initialPrefs.gapLlmApiKeyEnv,
            placeholder: llmPreset.defaultApiKeyEnv.isEmpty ? "API_KEY_ENV" : llmPreset.defaultApiKeyEnv,
            action: #selector(onModelFieldCommitted)
        )

        llmSecretField = makeSecureMonoField(initialSecrets.llmApiKey, placeholder: "API Key (0o600)", action: #selector(onSecretFieldCommitted))

        llmAuthGroup = NSStackView(views: [
            makeSmallLabel("Env:"), llmKeyEnvField,
            makeSmallLabel("Key:"), llmSecretField
        ])
        llmAuthGroup.orientation = .horizontal
        llmAuthGroup.alignment = .centerY
        llmAuthGroup.spacing = 5
        llmAuthGroup.setContentHuggingPriority(.required, for: .horizontal)
        llmAuthGroup.setContentCompressionResistancePriority(.required, for: .horizontal)

        llmDetailRow2 = NSStackView(views: [
            makeSmallLabel("Model:", minWidth: 74), llmModelField,
            llmAuthGroup
        ])
        llmDetailRow2.orientation = .horizontal
        llmDetailRow2.alignment = .centerY
        llmDetailRow2.spacing = 5

        let brainDivider = NSView()
        brainDivider.wantsLayer = true
        brainDivider.layer?.backgroundColor = borderGraphite.withAlphaComponent(0.7).cgColor
        brainDivider.translatesAutoresizingMaskIntoConstraints = false
        brainDivider.heightAnchor.constraint(equalToConstant: 1).isActive = true

        // 2b. System-1 Decision Model Section
        s1Popup = NSPopUpButton(frame: .zero, pullsDown: false)
        s1Popup.controlSize = .small
        s1Popup.lineBreakMode = .byTruncatingTail
        s1Popup.setContentHuggingPriority(.required, for: .horizontal)
        s1Popup.setContentCompressionResistancePriority(.required, for: .horizontal)
        for p in GapS1ProviderPreset.allPresets {
            s1Popup.addItem(withTitle: p.label)
        }
        let s1Preset = GapS1ProviderPreset.preset(for: initialPrefs.gapS1Provider)
        if let idx = GapS1ProviderPreset.allPresets.firstIndex(of: s1Preset) {
            s1Popup.selectItem(at: idx)
        }
        s1Popup.target = self
        s1Popup.action = #selector(onS1PresetChanged)

        s1EndpointField = makeMonoField(
            initialPrefs.gapS1Endpoint,
            placeholder: s1Preset.needsEndpoint
                ? (s1Preset.defaultEndpoint.isEmpty ? "http://127.0.0.1:11434" : s1Preset.defaultEndpoint)
                : "Built-in (không cần Endpoint)",
            action: #selector(onModelFieldCommitted)
        )
        s1EndpointGroup = NSStackView(views: [makeSmallLabel("Endpoint:"), s1EndpointField])
        s1EndpointGroup.orientation = .horizontal
        s1EndpointGroup.alignment = .centerY
        s1EndpointGroup.spacing = 5
        s1EndpointGroup.setContentHuggingPriority(.defaultLow, for: .horizontal)
        s1EndpointGroup.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        s1RowSpacer = makeFlexibleSpacer()

        testS1Btn = NSButton(title: "Test S1", target: self, action: #selector(onTestS1Clicked))
        testS1Btn.bezelStyle = .rounded
        testS1Btn.controlSize = .small
        testS1Btn.setContentHuggingPriority(.required, for: .horizontal)
        testS1Btn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(testS1Btn, icon: "activity", title: "Test S1", size: 11, tint: accentCyan)

        let s1Row1 = NSStackView(views: [
            makeSmallLabel("S1 Decision:", minWidth: 74), s1Popup,
            s1EndpointGroup, s1RowSpacer, testS1Btn
        ])
        s1Row1.orientation = .horizontal
        s1Row1.alignment = .centerY
        s1Row1.spacing = 5

        s1ModelField = makeMonoField(
            initialPrefs.gapS1Model,
            placeholder: s1Preset.id == "laya_candle"
                ? "trống = built-in F16 (hoặc .safetensors)"
                : (s1Preset.defaultModel.isEmpty ? "s1-model" : s1Preset.defaultModel),
            action: #selector(onModelFieldCommitted)
        )

        s1KeyEnvField = makeMonoField(
            initialPrefs.gapS1ApiKeyEnv,
            placeholder: s1Preset.defaultApiKeyEnv.isEmpty ? "S1_KEY_ENV" : s1Preset.defaultApiKeyEnv,
            action: #selector(onModelFieldCommitted)
        )

        s1SecretField = makeSecureMonoField(initialSecrets.s1ApiKey, placeholder: "S1 Key (0o600)", action: #selector(onSecretFieldCommitted))

        s1AuthGroup = NSStackView(views: [
            makeSmallLabel("Env:"), s1KeyEnvField,
            makeSmallLabel("Key:"), s1SecretField
        ])
        s1AuthGroup.orientation = .horizontal
        s1AuthGroup.alignment = .centerY
        s1AuthGroup.spacing = 5
        s1AuthGroup.setContentHuggingPriority(.required, for: .horizontal)
        s1AuthGroup.setContentCompressionResistancePriority(.required, for: .horizontal)

        s1DetailRow2 = NSStackView(views: [
            makeSmallLabel("S1 Model:", minWidth: 74), s1ModelField,
            s1AuthGroup
        ])
        s1DetailRow2.orientation = .horizontal
        s1DetailRow2.alignment = .centerY
        s1DetailRow2.spacing = 5

        s1HintLabel = NSTextField(wrappingLabelWithString: s1Preset.hintText)
        s1HintLabel.font = NSFont.systemFont(ofSize: 10)
        s1HintLabel.textColor = NSColor(srgbRed: 0.62, green: 0.68, blue: 0.76, alpha: 1.0)
        s1HintLabel.setContentCompressionResistancePriority(.init(rawValue: 40), for: .horizontal)
        s1HintLabel.setContentHuggingPriority(.init(rawValue: 40), for: .horizontal)

        let modelStack = NSStackView(views: [modelHdr, llmRow1, llmDetailRow2, brainDivider, s1Row1, s1DetailRow2, s1HintLabel])
        modelStack.orientation = .vertical
        modelStack.alignment = .width
        modelStack.spacing = 6
        modelStack.translatesAutoresizingMaskIntoConstraints = false
        modelCard.addSubview(modelStack)

        NSLayoutConstraint.activate([
            llmPopup.widthAnchor.constraint(equalToConstant: 146),
            s1Popup.widthAnchor.constraint(equalToConstant: 146),
            llmEndpointField.widthAnchor.constraint(greaterThanOrEqualToConstant: 105),
            s1EndpointField.widthAnchor.constraint(greaterThanOrEqualToConstant: 105),
            llmModelField.widthAnchor.constraint(greaterThanOrEqualToConstant: 105),
            llmKeyEnvField.widthAnchor.constraint(equalToConstant: 92),
            llmSecretField.widthAnchor.constraint(equalToConstant: 106),
            s1ModelField.widthAnchor.constraint(greaterThanOrEqualToConstant: 105),
            s1KeyEnvField.widthAnchor.constraint(equalToConstant: 92),
            s1SecretField.widthAnchor.constraint(equalToConstant: 106),
        ])

        // 3. Cedar Safety Profile Card
        let policyCard = makeGraphiteCard()
        let policyHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "shield",
            text: "Cedar Safety Profile",
            size: 12.5,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            tint: accentCyan,
            textColor: .white
        ))
        configureTruncatingSingleLine(policyHdr, toolTip: "Cedar Safety Profile")

        profileSegment = NSSegmentedControl(
            labels: ["Strict", "Standard", "AllowSecure"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onProfileSegmentChanged)
        )
        profileSegment.controlSize = .small
        profileSegment.segmentStyle = .rounded
        profileSegment.setContentHuggingPriority(.required, for: .horizontal)
        profileSegment.setContentCompressionResistancePriority(.required, for: .horizontal)
        switch currentProfile {
        case .strict: profileSegment.selectedSegment = 0
        case .standard: profileSegment.selectedSegment = 1
        case .allowSecure: profileSegment.selectedSegment = 2
        }

        profileDescLabel = NSTextField(wrappingLabelWithString: currentProfile.summaryText)
        profileDescLabel.font = NSFont.systemFont(ofSize: 11)
        profileDescLabel.textColor = NSColor(srgbRed: 0.72, green: 0.78, blue: 0.85, alpha: 1.0)
        profileDescLabel.setContentCompressionResistancePriority(.init(rawValue: 40), for: .horizontal)
        profileDescLabel.setContentHuggingPriority(.init(rawValue: 40), for: .horizontal)

        let policyTop = NSStackView(views: [policyHdr, makeFlexibleSpacer(), profileSegment])
        policyTop.orientation = .horizontal
        policyTop.alignment = .centerY
        policyTop.spacing = 8

        let policyStack = NSStackView(views: [policyTop, profileDescLabel])
        policyStack.orientation = .vertical
        policyStack.alignment = .width
        policyStack.spacing = 5
        policyStack.translatesAutoresizingMaskIntoConstraints = false
        policyCard.addSubview(policyStack)

        // 4. Prompt & Quick Presets Card
        let promptCard = makeGraphiteCard()
        promptField = NSTextField(string: "")
        promptField.placeholderString = "Nhập lệnh tự do (LLM) hoặc lệnh nhanh (vd: kiểm tra pin, mở cài đặt)..."
        promptField.font = NSFont.systemFont(ofSize: 12)
        promptField.usesSingleLineMode = true
        promptField.maximumNumberOfLines = 1
        promptField.cell?.isScrollable = true
        promptField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        promptField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        promptField.delegate = self

        sendBtn = NSButton(title: "Gửi A2A", target: self, action: #selector(onSendPromptClicked))
        sendBtn.bezelStyle = .rounded
        sendBtn.bezelColor = .controlAccentColor
        sendBtn.setContentHuggingPriority(.required, for: .horizontal)
        sendBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(sendBtn, icon: "send", title: "Gửi A2A", size: 12, tint: .white)

        let promptRow = NSStackView(views: [promptField, sendBtn])
        promptRow.orientation = .horizontal
        promptRow.alignment = .centerY
        promptRow.spacing = 6

        let pBattery = makePresetBtn(icon: "battery", title: "Kiểm tra pin", action: #selector(onPresetBattery))
        let pNotif = makePresetBtn(icon: "bell", title: "Đọc thông báo", action: #selector(onPresetNotif))
        let pSettings = makePresetBtn(icon: "settings", title: "Mở Settings", action: #selector(onPresetSettings))
        let pLock = makePresetBtn(icon: "shield", title: "Kiểm tra Pay (Guard)", action: #selector(onPresetGuardTest))
        let presetRow = NSStackView(views: [pBattery, pNotif, pSettings, pLock, makeFlexibleSpacer()])
        presetRow.orientation = .horizontal
        presetRow.alignment = .centerY
        presetRow.spacing = 5

        let promptStack = NSStackView(views: [promptRow, presetRow])
        promptStack.orientation = .vertical
        promptStack.alignment = .width
        promptStack.spacing = 6
        promptStack.translatesAutoresizingMaskIntoConstraints = false
        promptCard.addSubview(promptStack)

        // 5. Live JSON / Audit Console (resizable bottom split pane)
        consoleContainer = NSView()
        consoleContainer.translatesAutoresizingMaskIntoConstraints = false

        consoleCard = makeGraphiteCard()
        consoleCard.layer?.backgroundColor = bgConsole.cgColor

        let consoleHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "terminal",
            text: "Live JSON, LLM & Cedar Audit Responses",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            tint: accentEmerald,
            textColor: NSColor(srgbRed: 0.85, green: 0.90, blue: 0.95, alpha: 1.0)
        ))
        configureTruncatingSingleLine(consoleHdr, toolTip: "Live JSON, LLM & Cedar Audit Responses")
        expandLogBtn = makePresetBtn(icon: "maximize-2", title: "Mở rộng", action: #selector(onToggleExpandConsoleClicked))
        expandLogBtn.toolTip = "Mở rộng / thu gọn khung hiển thị log (hoặc kéo thanh chia phía trên)"
        let copyJsonBtn = makePresetBtn(icon: "clipboard", title: "Copy", action: #selector(onCopyOutputClicked))
        let clearJsonBtn = makePresetBtn(icon: "trash-2", title: "Clear", action: #selector(onClearOutputClicked))
        let consoleTop = NSStackView(views: [consoleHdr, makeFlexibleSpacer(), expandLogBtn, copyJsonBtn, clearJsonBtn])
        consoleTop.orientation = .horizontal
        consoleTop.alignment = .centerY
        consoleTop.spacing = 6
        consoleTop.translatesAutoresizingMaskIntoConstraints = false

        let textScroll = NSScrollView()
        textScroll.hasVerticalScroller = true
        textScroll.hasHorizontalScroller = false
        textScroll.scrollerStyle = .overlay
        textScroll.autohidesScrollers = true
        textScroll.drawsBackground = true
        textScroll.backgroundColor = bgConsole
        textScroll.borderType = .noBorder
        textScroll.translatesAutoresizingMaskIntoConstraints = false

        let consoleFont = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        let consoleTextColor = NSColor(srgbRed: 0.86, green: 0.91, blue: 0.96, alpha: 1.0)
        outputTextView = NSTextView()
        outputTextView.isEditable = false
        outputTextView.isSelectable = true
        outputTextView.drawsBackground = true
        outputTextView.backgroundColor = bgConsole
        outputTextView.textColor = consoleTextColor
        outputTextView.font = consoleFont
        outputTextView.defaultParagraphStyle = Self.consoleParagraphStyle
        outputTextView.typingAttributes = [
            .font: consoleFont,
            .foregroundColor: consoleTextColor,
            .paragraphStyle: Self.consoleParagraphStyle,
        ]
        outputTextView.textContainerInset = NSSize(width: 6, height: 6)
        outputTextView.minSize = .zero
        outputTextView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        outputTextView.isVerticallyResizable = true
        outputTextView.isHorizontallyResizable = false
        outputTextView.autoresizingMask = [.width]
        outputTextView.textContainer?.containerSize = NSSize(width: 520, height: CGFloat.greatestFiniteMagnitude)
        outputTextView.textContainer?.widthTracksTextView = true
        textScroll.documentView = outputTextView

        consoleCard.addSubview(consoleTop)
        consoleCard.addSubview(textScroll)
        consoleContainer.addSubview(consoleCard)

        topDocView.addSubview(headerCard)
        topDocView.addSubview(modelCard)
        topDocView.addSubview(policyCard)
        topDocView.addSubview(promptCard)

        splitView.addArrangedSubview(topScroll)
        splitView.addArrangedSubview(consoleContainer)
        splitView.setHoldingPriority(.defaultHigh, forSubviewAt: 0)
        splitView.setHoldingPriority(.defaultLow, forSubviewAt: 1)
        addSubview(splitView)

        NSLayoutConstraint.activate([
            splitView.topAnchor.constraint(equalTo: topAnchor),
            splitView.leadingAnchor.constraint(equalTo: leadingAnchor),
            splitView.trailingAnchor.constraint(equalTo: trailingAnchor),
            splitView.bottomAnchor.constraint(equalTo: bottomAnchor),

            topDocView.topAnchor.constraint(equalTo: topScroll.contentView.topAnchor),
            topDocView.leadingAnchor.constraint(equalTo: topScroll.contentView.leadingAnchor),
            topDocView.trailingAnchor.constraint(equalTo: topScroll.contentView.trailingAnchor),
            topDocView.widthAnchor.constraint(equalTo: topScroll.contentView.widthAnchor),

            headerCard.topAnchor.constraint(equalTo: topDocView.topAnchor, constant: 10),
            headerCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            headerCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            headerStack.topAnchor.constraint(equalTo: headerCard.topAnchor, constant: 9),
            headerStack.bottomAnchor.constraint(equalTo: headerCard.bottomAnchor, constant: -9),
            headerStack.leadingAnchor.constraint(equalTo: headerCard.leadingAnchor, constant: 11),
            headerStack.trailingAnchor.constraint(equalTo: headerCard.trailingAnchor, constant: -11),

            modelCard.topAnchor.constraint(equalTo: headerCard.bottomAnchor, constant: 7),
            modelCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            modelCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            modelStack.topAnchor.constraint(equalTo: modelCard.topAnchor, constant: 8),
            modelStack.bottomAnchor.constraint(equalTo: modelCard.bottomAnchor, constant: -8),
            modelStack.leadingAnchor.constraint(equalTo: modelCard.leadingAnchor, constant: 11),
            modelStack.trailingAnchor.constraint(equalTo: modelCard.trailingAnchor, constant: -11),

            policyCard.topAnchor.constraint(equalTo: modelCard.bottomAnchor, constant: 7),
            policyCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            policyCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            policyStack.topAnchor.constraint(equalTo: policyCard.topAnchor, constant: 8),
            policyStack.bottomAnchor.constraint(equalTo: policyCard.bottomAnchor, constant: -8),
            policyStack.leadingAnchor.constraint(equalTo: policyCard.leadingAnchor, constant: 11),
            policyStack.trailingAnchor.constraint(equalTo: policyCard.trailingAnchor, constant: -11),

            promptCard.topAnchor.constraint(equalTo: policyCard.bottomAnchor, constant: 7),
            promptCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            promptCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            promptCard.bottomAnchor.constraint(equalTo: topDocView.bottomAnchor, constant: -6),
            promptStack.topAnchor.constraint(equalTo: promptCard.topAnchor, constant: 8),
            promptStack.bottomAnchor.constraint(equalTo: promptCard.bottomAnchor, constant: -8),
            promptStack.leadingAnchor.constraint(equalTo: promptCard.leadingAnchor, constant: 11),
            promptStack.trailingAnchor.constraint(equalTo: promptCard.trailingAnchor, constant: -11),

            consoleCard.topAnchor.constraint(equalTo: consoleContainer.topAnchor, constant: 4),
            consoleCard.leadingAnchor.constraint(equalTo: consoleContainer.leadingAnchor, constant: 12),
            consoleCard.trailingAnchor.constraint(equalTo: consoleContainer.trailingAnchor, constant: -12),
            consoleCard.bottomAnchor.constraint(equalTo: consoleContainer.bottomAnchor, constant: -10),

            consoleTop.topAnchor.constraint(equalTo: consoleCard.topAnchor, constant: 7),
            consoleTop.leadingAnchor.constraint(equalTo: consoleCard.leadingAnchor, constant: 10),
            consoleTop.trailingAnchor.constraint(equalTo: consoleCard.trailingAnchor, constant: -10),

            textScroll.topAnchor.constraint(equalTo: consoleTop.bottomAnchor, constant: 5),
            textScroll.leadingAnchor.constraint(equalTo: consoleCard.leadingAnchor, constant: 8),
            textScroll.trailingAnchor.constraint(equalTo: consoleCard.trailingAnchor, constant: -8),
            textScroll.bottomAnchor.constraint(equalTo: consoleCard.bottomAnchor, constant: -8),
        ])

        appendLogEntry(
            title: "GAP Gateway Ready",
            body: """
            {
              "gateway": "\(GapGatewayClient.normalizedBaseURL(initialPrefs.gapGatewayUrl))",
              "endpoints": ["/a2a", "/graphql", "/mcp", "/.well-known/agent-card.json"],
              "cedarSafetyProfile": "\(initialPrefs.resolvedGapSafetyProfile.rawValue)",
              "llmProvider": "\(llmPreset.id)",
              "s1Provider": "\(s1Preset.id)"
            }
            """
        )
        refreshPolicyUI()
        refreshModelVisibility()
        updateSidecarState(.stopped)
    }

    func updateSidecarState(_ newState: GapSidecarManager.State) {
        sidecarState = newState
        let port = URL(string: currentBaseUrl)?.port ?? 5577
        switch newState {
        case .stopped:
            setGatewayBadge(connected: false, label: "Offline :\(port)")
            startStopBtn.isEnabled = true
            startStopBtn.bezelColor = accentEmerald
            SvgIcons.configureButton(startStopBtn, icon: "power", title: "Khởi chạy", size: 11.5, tint: .white)
            applyRestartBtn.isHidden = true
        case .starting:
            setGatewayBadge(connected: false, label: "Starting :\(port)...")
            startStopBtn.isEnabled = false
            SvgIcons.configureButton(startStopBtn, icon: "refresh-cw", title: "Đang bật...", size: 11.5, tint: .white)
            applyRestartBtn.isHidden = true
        case .runningManaged:
            setGatewayBadge(connected: true, label: "Online :\(port)")
            startStopBtn.isEnabled = true
            startStopBtn.bezelColor = nil
            SvgIcons.configureButton(startStopBtn, icon: "square", title: "Dừng", size: 11.5, tint: accentAmber)
            applyRestartBtn.isHidden = false
        case .runningExternal:
            setGatewayBadge(connected: true, label: "External :\(port)")
            startStopBtn.isEnabled = true
            startStopBtn.bezelColor = nil
            SvgIcons.configureButton(startStopBtn, icon: "refresh-cw", title: "Kiểm tra lại", size: 11.5, tint: accentCyan)
            applyRestartBtn.isHidden = true
        }
    }

    func appendExternalLog(title: String, body: String) {
        appendLogEntry(title: title, body: body)
    }

    private func refreshModelVisibility() {
        let llmPreset = GapLlmProviderPreset.preset(for: currentPrefs.gapLlmProvider)
        let showLlm = llmPreset.id != "disabled"
        llmEndpointField.isEnabled = showLlm
        llmEndpointGroup.isHidden = !showLlm
        llmRowSpacer.isHidden = showLlm
        testLlmBtn.isEnabled = showLlm
        llmDetailRow2.isHidden = !showLlm
        let showLlmAuth = showLlm && llmPreset.id != "ollama_local"
        llmKeyEnvField.isEnabled = showLlmAuth
        llmSecretField.isEnabled = showLlmAuth
        llmAuthGroup.isHidden = !showLlmAuth

        let s1Preset = GapS1ProviderPreset.preset(for: currentPrefs.gapS1Provider)
        let showS1 = s1Preset.id != "disabled"
        s1EndpointField.isEnabled = s1Preset.needsEndpoint
        s1EndpointGroup.isHidden = !s1Preset.needsEndpoint
        s1RowSpacer.isHidden = s1Preset.needsEndpoint
        s1EndpointField.placeholderString = s1Preset.needsEndpoint
            ? (s1Preset.defaultEndpoint.isEmpty ? "http://127.0.0.1:11434" : s1Preset.defaultEndpoint)
            : (showS1 ? "Built-in (không cần Endpoint)" : "S1 Off (Baseline)")
        testS1Btn.isEnabled = showS1
        s1DetailRow2.isHidden = !s1Preset.showsModelField
        s1ModelField.placeholderString = s1Preset.id == "laya_candle"
            ? "trống = built-in F16 (hoặc .safetensors)"
            : (s1Preset.defaultModel.isEmpty ? "s1-model" : s1Preset.defaultModel)
        s1KeyEnvField.isEnabled = s1Preset.showsAuthFields
        s1SecretField.isEnabled = s1Preset.showsAuthFields
        s1AuthGroup.isHidden = !s1Preset.showsAuthFields
        s1HintLabel.stringValue = s1Preset.hintText
        s1HintLabel.isHidden = s1Preset.hintText.isEmpty
        if !userDraggedDivider && !isConsoleExpanded {
            syncSplitPositionIfNeeded(force: true)
        }
    }

    var debugConsoleCardHeight: CGFloat { consoleCard.frame.height }
    var debugOutputScrollWidth: CGFloat { outputTextView.enclosingScrollView?.contentView.bounds.width ?? 0 }
    var debugOutputContainerWidth: CGFloat { outputTextView.textContainer?.containerSize.width ?? 0 }

    func debugSelectLlmPreset(id: String) {
        if let idx = GapLlmProviderPreset.allPresets.firstIndex(where: { $0.id == id }) {
            llmPopup.selectItem(at: idx)
            onLlmPresetChanged()
        }
    }

    func debugSyncSplitAfterBoundsChange() {
        syncSplitPositionIfNeeded(force: true)
    }

    func debugToggleExpandConsole() {
        onToggleExpandConsoleClicked()
    }

    override func layout() {
        super.layout()
        let curH = splitView.bounds.height
        let heightChanged = abs(curH - lastSplitBoundsHeight) > 0.5
        if heightChanged {
            lastSplitBoundsHeight = curH
        }
        if (!userDraggedDivider && !isConsoleExpanded) || heightChanged {
            scheduleDeferredSplitSync()
        }
    }

    private func scheduleDeferredSplitSync() {
        guard !pendingSplitSync else { return }
        pendingSplitSync = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.pendingSplitSync = false
            self.syncSplitPositionIfNeeded(force: false)
        }
    }

    private func syncSplitPositionIfNeeded(force: Bool) {
        let totalH = splitView.bounds.height
        guard totalH > 200, splitView.bounds.width > 100 else { return }
        if topScroll.frame.width < 100 || (topScroll.frame.height < 1 && consoleContainer.frame.height < 1) {
            splitView.adjustSubviews()
            splitView.layoutSubtreeIfNeeded()
        }
        let maxAllowedTop = max(120, totalH - 125 - splitView.dividerThickness)
        let targetY: CGFloat
        if userDraggedDivider || isConsoleExpanded {
            let curTop = topScroll.frame.height
            guard curTop > maxAllowedTop || isConsoleExpanded else { return }
            targetY = isConsoleExpanded ? max(120, min(175, floor(max(totalH, 320) * 0.25))) : maxAllowedTop
        } else {
            topScroll.layoutSubtreeIfNeeded()
            topDocView.layoutSubtreeIfNeeded()
            let measuredTopH = ceil(topDocView.frame.height)
            let naturalTopH = (measuredTopH >= 120 && measuredTopH <= 620) ? measuredTopH : 390
            targetY = min(max(naturalTopH, 240), max(120, min(maxAllowedTop, totalH - 155)))
        }
        if force || abs(topScroll.frame.height - targetY) > 1.5 {
            isAdjustingSplitProgrammatically = true
            splitView.setPosition(targetY, ofDividerAt: 0)
            splitView.layoutSubtreeIfNeeded()
            topScroll.layoutSubtreeIfNeeded()
            consoleContainer.layoutSubtreeIfNeeded()
            window?.layoutIfNeeded()
            isAdjustingSplitProgrammatically = false
        }
    }

    @objc private func onToggleExpandConsoleClicked() {
        isConsoleExpanded.toggle()
        userDraggedDivider = false
        let totalH = splitView.bounds.height
        if isConsoleExpanded {
            SvgIcons.configureButton(expandLogBtn, icon: "minimize-2", title: "Thu gọn", size: 11, tint: accentCyan)
            let targetY = max(120, min(175, floor(max(totalH, 320) * 0.25)))
            isAdjustingSplitProgrammatically = true
            splitView.setPosition(targetY, ofDividerAt: 0)
            splitView.layoutSubtreeIfNeeded()
            topScroll.layoutSubtreeIfNeeded()
            consoleContainer.layoutSubtreeIfNeeded()
            window?.layoutIfNeeded()
            isAdjustingSplitProgrammatically = false
        } else {
            SvgIcons.configureButton(expandLogBtn, icon: "maximize-2", title: "Mở rộng", size: 11, tint: accentCyan)
            syncSplitPositionIfNeeded(force: true)
        }
    }

    func splitView(_ splitView: NSSplitView, constrainMinCoordinate proposedMinimumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat {
        120
    }

    func splitView(_ splitView: NSSplitView, constrainMaxCoordinate proposedMaximumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat {
        max(120, splitView.bounds.height - 125 - splitView.dividerThickness)
    }

    func splitView(_ splitView: NSSplitView, shouldAdjustSizeOfSubview view: NSView) -> Bool {
        view === consoleContainer
    }

    func splitViewDidResizeSubviews(_ notification: Notification) {
        if !isAdjustingSplitProgrammatically && NSEvent.pressedMouseButtons != 0 {
            userDraggedDivider = true
            if isConsoleExpanded {
                isConsoleExpanded = false
                SvgIcons.configureButton(expandLogBtn, icon: "maximize-2", title: "Mở rộng", size: 11, tint: accentCyan)
            }
        }
    }

    private func commitModelFieldsToStore() {
        let llmEp = llmEndpointField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let llmMdl = llmModelField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let llmEnv = llmKeyEnvField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let s1Ep = s1EndpointField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let s1Mdl = s1ModelField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let s1Env = s1KeyEnvField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        currentPrefs.gapLlmEndpoint = llmEp
        currentPrefs.gapLlmModel = llmMdl
        currentPrefs.gapLlmApiKeyEnv = llmEnv
        currentPrefs.gapS1Endpoint = s1Ep
        currentPrefs.gapS1Model = s1Mdl
        currentPrefs.gapS1ApiKeyEnv = s1Env
        onPrefsMutated? { p in
            p.gapLlmEndpoint = llmEp
            p.gapLlmModel = llmMdl
            p.gapLlmApiKeyEnv = llmEnv
            p.gapS1Endpoint = s1Ep
            p.gapS1Model = s1Mdl
            p.gapS1ApiKeyEnv = s1Env
        }
    }

    private func commitSecretsToStore() {
        currentSecrets.llmApiKey = llmSecretField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        currentSecrets.s1ApiKey = s1SecretField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        onSecretsMutated?(currentSecrets)
    }

    func controlTextDidEndEditing(_ obj: Notification) {
        guard let tf = obj.object as? NSTextField else { return }
        if tf === gatewayField {
            onGatewayEdited()
        } else if tf === llmSecretField || tf === s1SecretField {
            commitSecretsToStore()
        } else if tf === llmEndpointField || tf === llmModelField || tf === llmKeyEnvField
               || tf === s1EndpointField || tf === s1ModelField || tf === s1KeyEnvField {
            commitModelFieldsToStore()
        }
    }

    @objc private func onStartStopClicked() {
        commitModelFieldsToStore()
        commitSecretsToStore()
        if sidecarState == .runningManaged {
            onStopSidecar?()
        } else if sidecarState == .runningExternal {
            probeGateway()
        } else {
            onStartSidecar?()
        }
    }

    @objc private func onRestartSidecarClicked() {
        commitModelFieldsToStore()
        commitSecretsToStore()
        onRestartSidecar?()
    }

    @objc private func onAutoStartToggled() {
        let on = (autoStartCheck.state == .on)
        currentPrefs.gapAutoStart = on
        onPrefsMutated? { p in
            p.gapAutoStart = on
        }
    }

    @objc private func onLlmPresetChanged() {
        let idx = max(0, min(GapLlmProviderPreset.allPresets.count - 1, llmPopup.indexOfSelectedItem))
        let preset = GapLlmProviderPreset.allPresets[idx]
        currentPrefs.gapLlmProvider = preset.id
        currentPrefs.gapLlmEndpoint = preset.defaultEndpoint
        currentPrefs.gapLlmModel = preset.defaultModel
        currentPrefs.gapLlmApiKeyEnv = preset.defaultApiKeyEnv

        llmEndpointField.stringValue = preset.defaultEndpoint
        llmEndpointField.placeholderString = preset.defaultEndpoint.isEmpty ? "http://127.0.0.1:4000/v1" : preset.defaultEndpoint
        llmModelField.stringValue = preset.defaultModel
        llmModelField.placeholderString = preset.defaultModel.isEmpty ? "model-name" : preset.defaultModel
        llmKeyEnvField.stringValue = preset.defaultApiKeyEnv
        llmKeyEnvField.placeholderString = preset.defaultApiKeyEnv.isEmpty ? "API_KEY_ENV" : preset.defaultApiKeyEnv

        onPrefsMutated? { p in
            p.gapLlmProvider = preset.id
            p.gapLlmEndpoint = preset.defaultEndpoint
            p.gapLlmModel = preset.defaultModel
            p.gapLlmApiKeyEnv = preset.defaultApiKeyEnv
        }
        refreshModelVisibility()
        if sidecarState == .runningManaged {
            onStatusFooter?("Đã đổi LLM -> \(preset.label). Bấm 'Áp dụng' để khởi động lại GAP.", false)
        }
    }

    @objc private func onS1PresetChanged() {
        let idx = max(0, min(GapS1ProviderPreset.allPresets.count - 1, s1Popup.indexOfSelectedItem))
        let preset = GapS1ProviderPreset.allPresets[idx]
        currentPrefs.gapS1Provider = preset.id
        currentPrefs.gapS1Endpoint = preset.defaultEndpoint
        currentPrefs.gapS1Model = preset.defaultModel
        currentPrefs.gapS1ApiKeyEnv = preset.defaultApiKeyEnv

        s1EndpointField.stringValue = preset.defaultEndpoint
        s1ModelField.stringValue = preset.defaultModel
        s1KeyEnvField.stringValue = preset.defaultApiKeyEnv
        s1KeyEnvField.placeholderString = preset.defaultApiKeyEnv.isEmpty ? "S1_KEY_ENV" : preset.defaultApiKeyEnv

        onPrefsMutated? { p in
            p.gapS1Provider = preset.id
            p.gapS1Endpoint = preset.defaultEndpoint
            p.gapS1Model = preset.defaultModel
            p.gapS1ApiKeyEnv = preset.defaultApiKeyEnv
        }
        refreshModelVisibility()
        if sidecarState == .runningManaged {
            onStatusFooter?("Đã đổi S1 -> \(preset.label). Bấm 'Áp dụng' để khởi động lại GAP.", false)
        }
    }

    @objc private func onModelFieldCommitted() {
        commitModelFieldsToStore()
    }

    @objc private func onSecretFieldCommitted() {
        commitSecretsToStore()
    }

    @objc private func onTestLlmClicked() {
        commitModelFieldsToStore()
        commitSecretsToStore()
        appendLogEntry(
            title: "Probing LLM Connection",
            body: "{\"provider\":\"\(currentPrefs.gapLlmProvider)\",\"model\":\"\(currentPrefs.gapLlmModel)\",\"endpoint\":\"\(currentPrefs.gapLlmEndpoint)\"}"
        )
        onTestLlmRequested?()
    }

    @objc private func onTestS1Clicked() {
        commitModelFieldsToStore()
        commitSecretsToStore()
        appendLogEntry(
            title: "Probing S1 Decision Model",
            body: "{\"s1Provider\":\"\(currentPrefs.gapS1Provider)\",\"model\":\"\(currentPrefs.gapS1Model)\",\"endpoint\":\"\(currentPrefs.gapS1Endpoint)\"}"
        )
        onTestS1Requested?()
    }

    @objc private func onQueryConfigGql() {
        let base = currentBaseUrl
        GapGatewayClient.fetchAgentConfig(baseURL: base, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                if !self.isManagedOrExternal(ok: ok) {
                    self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                }
                self.appendLogEntry(title: "POST /graphql agentConfig", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(title: "POST /graphql agentConfig error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    private func isManagedOrExternal(ok: Bool) -> Bool {
        ok && (sidecarState == .runningManaged || sidecarState == .runningExternal)
    }

    private func makePresetBtn(icon: String, title: String, action: Selector) -> NSButton {
        let b = NSButton(title: title, target: self, action: action)
        b.bezelStyle = .rounded
        b.controlSize = .small
        b.setContentHuggingPriority(.required, for: .horizontal)
        b.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(b, icon: icon, title: title, size: 11, tint: accentCyan)
        return b
    }

    private func refreshPolicyUI() {
        profileDescLabel.stringValue = currentProfile.summaryText
        switch currentProfile {
        case .strict:
            profileDescLabel.textColor = accentAmber
        case .standard:
            profileDescLabel.textColor = accentCyan
        case .allowSecure:
            profileDescLabel.textColor = accentEmerald
        }
    }

    private func setGatewayBadge(connected: Bool, label: String) {
        let col = connected ? accentEmerald : accentAmber
        statusBadgeLabel.attributedStringValue = SvgIcons.attributedDot(
            color: col,
            text: label,
            dotSize: 7.5,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold),
            textColor: col
        )
    }

    private func appendLogEntry(title: String, body: String) {
        let ts = Self.logTimeFormatter.string(from: Date())
        let entry = "[\(ts)] \(title)\n\(body)\n\n"
        let consoleFont = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        let consoleTextColor = NSColor(srgbRed: 0.86, green: 0.91, blue: 0.96, alpha: 1.0)
        let attr = NSAttributedString(
            string: entry,
            attributes: [
                .font: consoleFont,
                .foregroundColor: consoleTextColor,
                .paragraphStyle: Self.consoleParagraphStyle,
            ]
        )
        if let storage = outputTextView.textStorage {
            storage.append(attr)
            let maxChars = 200_000
            if storage.length > maxChars {
                storage.deleteCharacters(in: NSRange(location: 0, length: storage.length - maxChars))
            }
        } else {
            outputTextView.string += entry
        }
        outputTextView.scrollToEndOfDocument(nil)
    }

    private var currentBaseUrl: String {
        let normalized = GapGatewayClient.normalizedBaseURL(gatewayField.stringValue)
        return normalized
    }

    func probeGateway() {
        onCheckAgentCard()
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        guard control === promptField else { return false }
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            onSendPromptClicked()
            return true
        }
        return false
    }

    @objc private func onGatewayEdited() {
        onGatewayUrlChanged?(currentBaseUrl)
    }

    @objc private func onProfileSegmentChanged() {
        let profiles: [GapSafetyProfile] = [.strict, .standard, .allowSecure]
        let idx = max(0, min(profiles.count - 1, profileSegment.selectedSegment))
        currentProfile = profiles[idx]
        refreshPolicyUI()
        onProfileChanged?(currentProfile)
        appendLogEntry(
            title: "Cedar Policy Switched -> \(currentProfile.rawValue)",
            body: "{\"safetyProfile\":\"\(currentProfile.rawValue)\",\"rule\":\"\(currentProfile.summaryText)\"}"
        )
    }

    @objc private func onCheckAgentCard() {
        let base = currentBaseUrl
        onGatewayUrlChanged?(base)
        setGatewayBadge(connected: false, label: "Probing...")
        GapGatewayClient.fetchAgentCard(baseURL: base) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                self.setGatewayBadge(connected: ok, label: ok ? "Connected :\(URL(string: base)?.port ?? 5577)" : "HTTP \(snap.httpStatus)")
                self.appendLogEntry(title: snap.summary, body: snap.bodyPrettyJson)
                self.onStatusFooter?("GAP Agent Card: \(snap.summary)", !ok)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(
                    title: "GET /.well-known/agent-card.json failed",
                    body: "{\"error\":\"\(err.localizedDescription)\",\"gateway\":\"\(base)\"}"
                )
                self.onStatusFooter?("GAP Gateway chưa phản hồi tại \(base)", true)
            }
        }
    }

    @objc private func onQueryDevicesGql() {
        let base = currentBaseUrl
        let query = "{ devices { serial name model ip port online batteryPct tempTenthsC freeRamMb codec fps } }"
        GapGatewayClient.executeGraphQL(baseURL: base, query: query, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                self.appendLogEntry(title: "POST /graphql [\(self.currentProfile.rawValue)]", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(title: "POST /graphql error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    private func sendPrompt(_ prompt: String) {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let base = currentBaseUrl
        onGatewayUrlChanged?(base)
        GapGatewayClient.sendA2aPrompt(baseURL: base, prompt: trimmed, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                self.appendLogEntry(
                    title: "POST /a2a [\(self.currentProfile.rawValue)] \"\(trimmed)\" -> \(snap.summary)",
                    body: snap.bodyPrettyJson
                )
                self.onStatusFooter?(snap.summary, !ok)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(
                    title: "POST /a2a failed [\(self.currentProfile.rawValue)]",
                    body: "{\"prompt\":\"\(trimmed)\",\"error\":\"\(err.localizedDescription)\"}"
                )
                self.onStatusFooter?("GAP A2A lỗi: \(err.localizedDescription)", true)
            }
        }
    }

    @objc private func onSendPromptClicked() {
        let text = promptField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        sendPrompt(text)
    }

    @objc private func onPresetBattery() { sendPrompt("kiểm tra pin") }
    @objc private func onPresetNotif() { sendPrompt("đọc thông báo") }
    @objc private func onPresetSettings() { sendPrompt("mở com.android.settings") }
    @objc private func onPresetGuardTest() { sendPrompt("chạm vào Thanh toán") }

    @objc private func onCopyOutputClicked() {
        let text = outputTextView.string
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        onStatusFooter?("Đã sao chép log JSON/Audit vào Clipboard.", false)
    }

    @objc private func onClearOutputClicked() {
        outputTextView.string = ""
    }
}

// MARK: - Main Hub + Menu Bar Delegate

final class MirrorHubAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let store = HistoryStore()
    private lazy var scanner = DeviceScanner(store: store)
    private let overlayManager = EcosystemOverlayManager()
    private let qrOnlyMode: Bool
    private let pairOnlyMode: Bool
    private let selfTestReportPath: String?
    private let autoConnectTarget: String?
    private let cliMode: String?
    private let qaPanel: String?
    private let interopPort: UInt16
    private let interopOutPath: String?
    private var autoConnectController: UDPMirrorWindowController?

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
    private var autoCopyOtpCheck: NSButton!
    private var prefsRow2: NSStackView!
    private var audioCheck: NSButton!
    private var smoothCheck: NSButton!
    private var abrCheck: NSButton!
    private var multicastCheck: NSButton!
    private var scrcpyFallbackCheck: NSButton!
    private var awdlRow: NSStackView!
    private var awdlStatusLabel: NSTextField!
    private var awdlButton: NSButton!
    private var oemGuideBtn: NSButton!
    private var oemPopover: NSPopover?
    private var fleetGridBtn: NSButton!
    private var agentToggleBtn: NSButton!
    private var addQRBtn: NSButton!
    private var refreshBtn: NSButton!
    private var contentHost: NSView!
    private var devicesContainer: NSView!
    private var gapAgentPanel: GapAgentPanelView!
    private var devicesPanelConstraints: [NSLayoutConstraint] = []
    private var agentPanelConstraints: [NSLayoutConstraint] = []
    private var isAgentPanelShown = false

    private var qrController: QRPairingWindowController?
    private var continuity: ContinuityPeer?
    private var lanRelay: LanRelayServer?
    private let gapSidecar = GapSidecarManager()
    private var gapSecrets = GapSecretStore.load()
    private var continuityPeers: [ContinuityPeerInfo] = []
    private var recentNotifications: [MirroredNotification] = []
    private var recentTransfers: [OmniDropTransferRecord] = []
    private var clipPollTimer: Timer?
    private var lastPasteChangeCount = NSPasteboard.general.changeCount
    private var lastSyncedClipboard = ""
    private var lastSyncedImageHash = ""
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
        autoConnectTarget: String? = nil,
        cliMode: String? = nil,
        qaPanel: String? = nil,
        interopPort: UInt16 = 0,
        interopOutPath: String? = nil
    ) {
        self.qrOnlyMode = qrOnlyMode
        self.pairOnlyMode = pairOnlyMode
        self.selfTestReportPath = selfTestReportPath
        self.autoConnectTarget = autoConnectTarget
        self.cliMode = cliMode
        self.qaPanel = qaPanel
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

        if let target = autoConnectTarget {
            runAutoConnect(target: target)
            return
        }

        setupStatusBarItem()

        if qrOnlyMode && pairOnlyMode {
            openQRWindow(exitOnFinish: true)
            return
        }

        buildMainWindow()
        startContinuity()
        startClipboardMonitor()
        refreshDevicesAsync(force: true)

        scanTimer = Timer.scheduledTimer(withTimeInterval: 2.5, repeats: true) { [weak self] _ in
            self?.refreshDevicesAsync()
        }

        if !qrOnlyMode && !pairOnlyMode && qaPanel == nil && store.load().preferences.gapAutoStart {
            startGapSidecarFromDashboard()
        }

        if qrOnlyMode {
            openQRWindow(exitOnFinish: false)
        } else if let qa = qaPanel {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { [weak self] in
                guard let self else { return }
                switch qa {
                case "modes-usb":
                    self.modeSegment.selectedSegment = 0
                    self.onModeChanged()
                case "modes-tcp":
                    self.modeSegment.selectedSegment = 2
                    self.onModeChanged()
                case "qr":
                    self.openQRWindow(exitOnFinish: false)
                case "oem":
                    self.onOEMGuideClicked()
                case "multicast":
                    self.onWatchMulticastClicked()
                case "agent", "gap":
                    self.setAgentPanelVisible(true, probeGateway: false)
                case "fleet":
                    self.onFleetGridClicked()
                default:
                    break
                }
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        qrOnlyMode && pairOnlyMode
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if sender === window {
            sender.orderOut(nil)
            return false
        }
        return true
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showDashboard()
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        clipPollTimer?.invalidate()
        clipPollTimer = nil
        overlayManager.dismissAll()
        continuity?.stop()
        lanRelay?.stop()
        lanRelay = nil
        gapSidecar.stop()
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
        appMenu.addItem(NSMenuItem(title: "Thoát Omni-Cute", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
        appMenuItem.submenu = appMenu

        let editMenuItem = NSMenuItem()
        mainMenu.addItem(editMenuItem)
        let editMenu = NSMenu(title: "Sửa")
        editMenu.addItem(NSMenuItem(title: "Hoàn tác", action: Selector(("undo:")), keyEquivalent: "z"))
        let redoItem = NSMenuItem(title: "Làm lại", action: Selector(("redo:")), keyEquivalent: "Z")
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(redoItem)
        editMenu.addItem(NSMenuItem.separator())
        editMenu.addItem(NSMenuItem(title: "Cắt", action: #selector(NSText.cut(_:)), keyEquivalent: "x"))
        editMenu.addItem(NSMenuItem(title: "Sao chép", action: #selector(NSText.copy(_:)), keyEquivalent: "c"))
        editMenu.addItem(NSMenuItem(title: "Dán", action: #selector(NSText.paste(_:)), keyEquivalent: "v"))
        editMenu.addItem(NSMenuItem(title: "Chọn tất cả", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a"))
        editMenuItem.submenu = editMenu

        let fileMenuItem = NSMenuItem()
        mainMenu.addItem(fileMenuItem)
        let fileMenu = NSMenu(title: "Tác vụ")
        fileMenu.addItem(NSMenuItem(title: "Làm mới thiết bị", action: #selector(onRefreshClicked), keyEquivalent: "r"))
        fileMenu.addItem(NSMenuItem(title: "Quét QR thêm máy", action: #selector(onAddQRClicked), keyEquivalent: "n"))
        fileMenu.addItem(NSMenuItem(title: "Fleet Grid (Xếp lưới thiết bị)", action: #selector(onFleetGridClicked), keyEquivalent: "g"))
        fileMenu.addItem(NSMenuItem(title: "Mở AI Agent (GAP)", action: #selector(onToggleAgentPanelClicked), keyEquivalent: "k"))
        fileMenu.addItem(NSMenuItem.separator())
        fileMenu.addItem(NSMenuItem(title: "Toàn màn hình", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f"))
        fileMenu.addItem(NSMenuItem(title: "Đóng cửa sổ", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w"))
        fileMenuItem.submenu = fileMenu

        let winMenuItem = NSMenuItem()
        mainMenu.addItem(winMenuItem)
        let winMenu = NSMenu(title: "Cửa sổ")
        winMenu.addItem(NSMenuItem(title: "Thu nhỏ", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m"))
        winMenuItem.submenu = winMenu

        NSApp.mainMenu = mainMenu
    }

    private func setupStatusBarItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let btn = item.button {
            btn.image = SvgIcons.image("smartphone", size: 15)
            btn.toolTip = "Omni-Cute"
        }
        statusItem = item
        rebuildStatusMenu(devices: [])
    }

    private func rebuildStatusMenu(devices: [DisplayDevice]) {
        guard let statusItem else { return }
        let prefs = store.load().preferences
        let currentMode = prefs.resolvedMode
        let menu = NSMenu()

        let openItem = NSMenuItem(title: "Mở bảng điều khiển Omni-Cute", action: #selector(onShowDashboardClicked), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)

        let qrItem = NSMenuItem(title: "Quét QR thêm máy", action: #selector(onAddQRClicked), keyEquivalent: "")
        qrItem.target = self
        menu.addItem(qrItem)

        let mcastItem = NSMenuItem(title: "Xem Multicast (1→N)", action: #selector(onWatchMulticastClicked), keyEquivalent: "")
        mcastItem.target = self
        mcastItem.image = SvgIcons.image("radio", size: 14)
        menu.addItem(mcastItem)

        let fleetItem = NSMenuItem(title: "Fleet Grid (Sắp xếp nhiều máy)", action: #selector(onFleetGridClicked), keyEquivalent: "")
        fleetItem.target = self
        fleetItem.image = SvgIcons.image("layout-grid", size: 14)
        menu.addItem(fleetItem)

        let gapItem = NSMenuItem(title: "GraphProtocol AI Agent (GAP)", action: #selector(onOpenGapAgentFromMenu), keyEquivalent: "")
        gapItem.target = self
        gapItem.image = SvgIcons.image("cpu", size: 14)
        menu.addItem(gapItem)

        menu.addItem(NSMenuItem.separator())
        let devHdr = NSMenuItem(title: "Thiết bị Android", action: nil, keyEquivalent: "")
        devHdr.isEnabled = false
        menu.addItem(devHdr)

        if devices.isEmpty {
            let empty = NSMenuItem(title: "   Chưa có thiết bị", action: nil, keyEquivalent: "")
            empty.isEnabled = false
            menu.addItem(empty)
        } else {
            for dev in devices {
                let sub = dev.usbTarget != nil ? "USB" : (dev.wifiTarget != nil ? "Wi-Fi" : "Offline")
                let mItem = NSMenuItem(title: "\(dev.model) (\(sub))", action: #selector(onStatusMenuDeviceClicked(_:)), keyEquivalent: "")
                mItem.target = self
                mItem.representedObject = dev.serial
                mItem.image = SvgIcons.dotImage(color: dev.isOnline ? .systemGreen : .tertiaryLabelColor, size: 8)
                menu.addItem(mItem)
            }
        }

        menu.addItem(NSMenuItem.separator())
        let notifHdr = NSMenuItem(title: "Thông báo gần đây", action: nil, keyEquivalent: "")
        notifHdr.isEnabled = false
        menu.addItem(notifHdr)
        if recentNotifications.isEmpty {
            let emptyNotif = NSMenuItem(title: "   Chưa có thông báo mới", action: nil, keyEquivalent: "")
            emptyNotif.isEnabled = false
            menu.addItem(emptyNotif)
        } else {
            for (idx, n) in recentNotifications.prefix(5).enumerated() {
                let rawTitle = n.title.isEmpty ? n.text : "\(n.title) — \(n.text)"
                let clipped = rawTitle.count > 44 ? String(rawTitle.prefix(44)) + "…" : rawTitle
                let item = NSMenuItem(title: "   [\(n.appName)] \(clipped)", action: #selector(onStatusMenuNotifClicked(_:)), keyEquivalent: "")
                item.target = self
                item.tag = idx
                menu.addItem(item)
            }
        }

        menu.addItem(NSMenuItem.separator())
        let dropHdr = NSMenuItem(title: "OmniDrop", action: nil, keyEquivalent: "")
        dropHdr.isEnabled = false
        menu.addItem(dropHdr)

        let sendDropItem = NSMenuItem(title: "Gửi tệp qua OmniDrop...", action: #selector(onSendOmniDropFromMenuClicked), keyEquivalent: "")
        sendDropItem.target = self
        sendDropItem.image = SvgIcons.image("upload", size: 14)
        menu.addItem(sendDropItem)

        let openDropFolderItem = NSMenuItem(title: "Mở thư mục OmniDrop", action: #selector(onOpenOmniDropClicked), keyEquivalent: "")
        openDropFolderItem.target = self
        openDropFolderItem.image = SvgIcons.image("folder-open", size: 14)
        menu.addItem(openDropFolderItem)

        for (idx, rec) in recentTransfers.prefix(5).enumerated() {
            let clipped = rec.title.count > 36 ? String(rec.title.prefix(36)) + "…" : rec.title
            let tItem = NSMenuItem(title: "\(clipped) (\(rec.fromName))", action: #selector(onStatusMenuTransferClicked(_:)), keyEquivalent: "")
            tItem.target = self
            tItem.tag = idx
            tItem.image = SvgIcons.image("download", size: 13)
            menu.addItem(tItem)
        }

        menu.addItem(NSMenuItem.separator())
        let otpToggle = NSMenuItem(title: "Tự động chép mã OTP", action: #selector(onStatusMenuToggleOtpClicked), keyEquivalent: "")
        otpToggle.target = self
        otpToggle.image = SvgIcons.image("key", size: 14)
        otpToggle.state = prefs.autoCopyOtp ? .on : .off
        menu.addItem(otpToggle)

        let clipToggle = NSMenuItem(title: "Đồng bộ Clipboard", action: #selector(onStatusMenuToggleClipClicked), keyEquivalent: "")
        clipToggle.target = self
        clipToggle.image = SvgIcons.image("clipboard", size: 14)
        clipToggle.state = prefs.autoSyncClipboard ? .on : .off
        menu.addItem(clipToggle)

        let modeSubParent = NSMenuItem(title: "Chế độ kết nối", action: nil, keyEquivalent: "")
        let modeSub = NSMenu()
        for mode in [ConnectionMode.usb, ConnectionMode.udp, ConnectionMode.scrcpy] {
            let mItem = NSMenuItem(title: mode.displayName, action: #selector(onStatusMenuModeClicked(_:)), keyEquivalent: "")
            mItem.target = self
            mItem.representedObject = mode.rawValue
            mItem.image = SvgIcons.image(mode.iconName, size: 14)
            mItem.state = (mode == currentMode) ? .on : .off
            modeSub.addItem(mItem)
        }
        modeSubParent.submenu = modeSub
        menu.addItem(modeSubParent)

        menu.addItem(NSMenuItem.separator())
        let quitItem = NSMenuItem(title: "Thoát Omni-Cute", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(quitItem)

        statusItem.menu = menu
    }

    private func buildMainWindow() {
        let winSize = NSSize(width: 710, height: 660)
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: winSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Omni-Cute"
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 640, height: 540)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()

        let root = NSVisualEffectView(frame: NSRect(origin: .zero, size: winSize))
        root.material = .underWindowBackground
        root.blendingMode = .behindWindow
        root.state = .followsWindowActiveState
        window.contentView = root

        // Header
        let emblem = NSImageView()
        if let appIcon = NSImage(named: NSImage.Name("AppIcon")) ?? NSApp.applicationIconImage {
            emblem.image = appIcon
            emblem.wantsLayer = true
            emblem.layer?.cornerRadius = 7
            emblem.layer?.masksToBounds = true
            emblem.translatesAutoresizingMaskIntoConstraints = false
            NSLayoutConstraint.activate([
                emblem.widthAnchor.constraint(equalToConstant: 28),
                emblem.heightAnchor.constraint(equalToConstant: 28),
            ])
        } else {
            emblem.image = SvgIcons.image("smartphone", size: 22, tint: .controlAccentColor)
        }

        let titleLabel = NSTextField(labelWithString: "Omni-Cute")
        titleLabel.font = NSFont.systemFont(ofSize: 17.5, weight: .bold)
        configureTruncatingSingleLine(titleLabel, toolTip: "Omni-Cute")

        countLabel = NSTextField(labelWithString: "Đang quét thiết bị...")
        countLabel.font = NSFont.systemFont(ofSize: 12)
        countLabel.textColor = .secondaryLabelColor
        configureTruncatingSingleLine(countLabel, toolTip: "Trạng thái thiết bị")

        let titleTextStack = NSStackView(views: [titleLabel, countLabel])
        titleTextStack.orientation = .vertical
        titleTextStack.alignment = .leading
        titleTextStack.spacing = 1
        titleTextStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        titleTextStack.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let headerLeft = NSStackView(views: [emblem, titleTextStack])
        headerLeft.orientation = .horizontal
        headerLeft.alignment = .centerY
        headerLeft.spacing = 9
        headerLeft.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        headerLeft.setContentHuggingPriority(.defaultLow, for: .horizontal)

        fleetGridBtn = NSButton(title: "Fleet", target: self, action: #selector(onFleetGridClicked))
        fleetGridBtn.bezelStyle = .rounded
        fleetGridBtn.controlSize = .small
        fleetGridBtn.toolTip = "Mở và xếp lưới nhiều thiết bị Android (Multi-Device Fleet Grid)"
        fleetGridBtn.setContentHuggingPriority(.required, for: .horizontal)
        fleetGridBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(fleetGridBtn, icon: "layout-grid", title: "Fleet", size: 12)

        agentToggleBtn = NSButton(title: "AI Agent", target: self, action: #selector(onToggleAgentPanelClicked))
        agentToggleBtn.bezelStyle = .rounded
        agentToggleBtn.controlSize = .small
        agentToggleBtn.toolTip = "GraphProtocol AI Agent (GAP) — A2A / GraphQL / Cedar Policy"
        agentToggleBtn.setContentHuggingPriority(.required, for: .horizontal)
        agentToggleBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(agentToggleBtn, icon: "cpu", title: "AI Agent", size: 12)

        let watchMulticastBtn = NSButton(title: "Multicast", target: self, action: #selector(onWatchMulticastClicked))
        watchMulticastBtn.bezelStyle = .rounded
        watchMulticastBtn.controlSize = .small
        watchMulticastBtn.toolTip = "Xem & nghe luồng LAN UDP Multicast (239.255.42.1:5600/5601) không cần ADB"
        watchMulticastBtn.setContentHuggingPriority(.required, for: .horizontal)
        watchMulticastBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(watchMulticastBtn, icon: "radio", title: "Multicast", size: 12)

        oemGuideBtn = NSButton(title: "OEM", target: self, action: #selector(onOEMGuideClicked))
        oemGuideBtn.bezelStyle = .rounded
        oemGuideBtn.controlSize = .small
        oemGuideBtn.toolTip = "Hướng dẫn bật quyền cho Xiaomi / Oppo / Samsung / Android 14–16"
        oemGuideBtn.setContentHuggingPriority(.required, for: .horizontal)
        oemGuideBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(oemGuideBtn, icon: "book-open", title: "OEM", size: 12)

        addQRBtn = NSButton(title: "Quét QR", target: self, action: #selector(onAddQRClicked))
        addQRBtn.bezelStyle = .rounded
        addQRBtn.controlSize = .small
        addQRBtn.bezelColor = .controlAccentColor
        addQRBtn.toolTip = "Ghép nối thiết bị Android qua mã QR (⌘N)"
        addQRBtn.setContentHuggingPriority(.required, for: .horizontal)
        addQRBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(addQRBtn, icon: "qr-code", title: "Quét QR", size: 12, tint: .white)

        refreshBtn = NSButton()
        refreshBtn.bezelStyle = .rounded
        refreshBtn.controlSize = .small
        SvgIcons.configureButton(refreshBtn, icon: "refresh-cw", title: "", size: 12)
        refreshBtn.toolTip = "Làm mới thiết bị hoặc kiểm tra GAP Gateway (⌘R)"
        refreshBtn.target = self
        refreshBtn.action = #selector(onRefreshClicked)
        refreshBtn.setContentHuggingPriority(.required, for: .horizontal)
        refreshBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        let headerRight = NSStackView(views: [fleetGridBtn, agentToggleBtn, watchMulticastBtn, oemGuideBtn, addQRBtn, refreshBtn])
        headerRight.orientation = .horizontal
        headerRight.spacing = 4
        headerRight.setContentHuggingPriority(.required, for: .horizontal)
        headerRight.setContentCompressionResistancePriority(.required, for: .horizontal)

        let headerRow = NSStackView(views: [headerLeft, makeFlexibleSpacer(), headerRight])
        headerRow.orientation = .horizontal
        headerRow.alignment = .centerY
        headerRow.spacing = 8
        headerRow.translatesAutoresizingMaskIntoConstraints = false

        contentHost = NSView()
        contentHost.translatesAutoresizingMaskIntoConstraints = false

        devicesContainer = NSView()
        devicesContainer.translatesAutoresizingMaskIntoConstraints = false

        let initPrefs = store.load().preferences
        gapSecrets = GapSecretStore.load()
        gapAgentPanel = GapAgentPanelView(prefs: initPrefs, secrets: gapSecrets)
        gapAgentPanel.isHidden = false
        gapAgentPanel.onProfileChanged = { [weak self] profile in
            _ = self?.store.updatePreferences { p in
                p.gapSafetyProfile = profile.rawValue
            }
        }
        gapAgentPanel.onGatewayUrlChanged = { [weak self] url in
            _ = self?.store.updatePreferences { p in
                p.gapGatewayUrl = url
            }
        }
        gapAgentPanel.onPrefsMutated = { [weak self] mutate in
            _ = self?.store.updatePreferences(mutate)
        }
        gapAgentPanel.onSecretsMutated = { [weak self] sec in
            self?.gapSecrets = sec
            _ = GapSecretStore.save(sec)
        }
        gapAgentPanel.onStartSidecar = { [weak self] in
            self?.startGapSidecarFromDashboard()
        }
        gapAgentPanel.onStopSidecar = { [weak self] in
            self?.stopGapSidecarFromDashboard()
        }
        gapAgentPanel.onRestartSidecar = { [weak self] in
            self?.restartGapSidecarFromDashboard()
        }
        gapAgentPanel.onTestLlmRequested = { [weak self] in
            self?.testGapLlmFromDashboard()
        }
        gapAgentPanel.onTestS1Requested = { [weak self] in
            self?.testGapS1FromDashboard()
        }
        gapAgentPanel.onStatusFooter = { [weak self] text, isErr in
            self?.setFooterStatus(text, isError: isErr)
        }

        // 3-Way Mode Selector Card
        let modeCard = NSView()
        modeCard.wantsLayer = true
        modeCard.layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.65).cgColor
        modeCard.layer?.cornerRadius = 11
        modeCard.layer?.borderWidth = 1
        modeCard.layer?.borderColor = NSColor.separatorColor.cgColor
        modeCard.translatesAutoresizingMaskIntoConstraints = false

        modeSegment = NSSegmentedControl(
            labels: ["Có dây (USB)", "Wi-Fi Mượt", "Wi-Fi Đầy đủ"],
            trackingMode: .selectOne,
            target: self,
            action: #selector(onModeChanged)
        )
        modeSegment.segmentStyle = .rounded
        modeSegment.setImage(SvgIcons.image("usb", size: 12.5), forSegment: 0)
        modeSegment.setImage(SvgIcons.image("zap", size: 12.5), forSegment: 1)
        modeSegment.setImage(SvgIcons.image("film", size: 12.5), forSegment: 2)
        modeSegment.translatesAutoresizingMaskIntoConstraints = false

        modeDescLabel = NSTextField(wrappingLabelWithString: "")
        modeDescLabel.font = NSFont.systemFont(ofSize: 11.5)
        modeDescLabel.textColor = .secondaryLabelColor
        modeDescLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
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

        // OmniDrop & Continuity Peers Card (AirDrop / Universal Clipboard :5567)
        let contCard = OmniDropDropCardView()
        contCard.wantsLayer = true
        contCard.layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.60).cgColor
        contCard.layer?.cornerRadius = 11
        contCard.layer?.borderWidth = 1
        contCard.layer?.borderColor = NSColor.separatorColor.cgColor
        contCard.translatesAutoresizingMaskIntoConstraints = false
        contCard.onFilesDropped = { [weak self] urls in
            self?.sendFilesViaOmniDrop(urls)
        }

        let contTitle = NSTextField(labelWithString: "OmniDrop & Continuity (AirDrop / Clipboard)")
        contTitle.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
        configureTruncatingSingleLine(contTitle, toolTip: "OmniDrop & Continuity (AirDrop / Clipboard)")
        let contSubFull = "Nhận tại: ~/Downloads/OmniDrop — Kéo-thả tệp vào đây để gửi nhanh"
        let contSub = NSTextField(labelWithString: contSubFull)
        contSub.font = NSFont.systemFont(ofSize: 10.5)
        contSub.textColor = .secondaryLabelColor
        configureTruncatingSingleLine(contSub, toolTip: contSubFull)
        let contTitleStack = NSStackView(views: [contTitle, contSub])
        contTitleStack.orientation = .vertical
        contTitleStack.alignment = .leading
        contTitleStack.spacing = 1
        contTitleStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        contTitleStack.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let addPeerIPBtn = NSButton(title: "+ Nhập IP", target: self, action: #selector(onAddPeerIPClicked))
        addPeerIPBtn.bezelStyle = .rounded
        addPeerIPBtn.controlSize = .small
        addPeerIPBtn.setContentHuggingPriority(.required, for: .horizontal)
        addPeerIPBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        let scanPeerBtn = NSButton(title: "Dò peer", target: self, action: #selector(onAnnouncePeersClicked))
        scanPeerBtn.bezelStyle = .rounded
        scanPeerBtn.controlSize = .small
        scanPeerBtn.setContentHuggingPriority(.required, for: .horizontal)
        scanPeerBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(scanPeerBtn, icon: "refresh-cw", title: "Dò peer", size: 11.5)
        let openDropBtn = NSButton(title: "OmniDrop", target: self, action: #selector(onOpenOmniDropClicked))
        openDropBtn.bezelStyle = .rounded
        openDropBtn.controlSize = .small
        openDropBtn.setContentHuggingPriority(.required, for: .horizontal)
        openDropBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(openDropBtn, icon: "folder-open", title: "OmniDrop", size: 11.5)
        let contHdrBtns = NSStackView(views: [addPeerIPBtn, scanPeerBtn, openDropBtn])
        contHdrBtns.orientation = .horizontal
        contHdrBtns.spacing = 4
        contHdrBtns.setContentHuggingPriority(.required, for: .horizontal)
        contHdrBtns.setContentCompressionResistancePriority(.required, for: .horizontal)

        let contHeader = NSStackView(views: [contTitleStack, makeFlexibleSpacer(), contHdrBtns])
        contHeader.orientation = .horizontal
        contHeader.alignment = .centerY
        contHeader.spacing = 6
        contHeader.translatesAutoresizingMaskIntoConstraints = false

        let contScrollView = NSScrollView()
        contScrollView.hasVerticalScroller = true
        contScrollView.hasHorizontalScroller = false
        contScrollView.scrollerStyle = .overlay
        contScrollView.autohidesScrollers = true
        contScrollView.drawsBackground = false
        contScrollView.borderType = .noBorder
        contScrollView.translatesAutoresizingMaskIntoConstraints = false

        continuityStack = FlippedStackView()
        continuityStack.orientation = .vertical
        continuityStack.alignment = .width
        continuityStack.spacing = 4
        continuityStack.translatesAutoresizingMaskIntoConstraints = false
        contScrollView.documentView = continuityStack

        contCard.addSubview(contHeader)
        contCard.addSubview(contScrollView)

        // Bottom Context-Sensitive Stack
        let divider = NSBox()
        divider.boxType = .separator
        divider.translatesAutoresizingMaskIntoConstraints = false

        screenOffCheck = NSButton(checkboxWithTitle: "Tắt màn hình máy", target: self, action: #selector(onPrefChanged))
        floatCheck = NSButton(checkboxWithTitle: "Luôn nổi", target: self, action: #selector(onPrefChanged))
        syncClipCheck = NSButton(checkboxWithTitle: "Đồng bộ Clipboard", target: self, action: #selector(onPrefChanged))
        autoCopyOtpCheck = NSButton(checkboxWithTitle: "Tự chép OTP", target: self, action: #selector(onPrefChanged))
        audioCheck = NSButton(checkboxWithTitle: "Âm thanh", target: self, action: #selector(onPrefChanged))
        smoothCheck = NSButton(checkboxWithTitle: "Chống rung 30ms", target: self, action: #selector(onPrefChanged))
        abrCheck = NSButton(checkboxWithTitle: "ABR/FEC", target: self, action: #selector(onPrefChanged))
        SvgIcons.setCheckbox(abrCheck, icon: "rocket", title: "ABR/FEC", size: 12, font: abrCheck.font)
        multicastCheck = NSButton(checkboxWithTitle: "Multicast 1→N", target: self, action: #selector(onPrefChanged))
        SvgIcons.setCheckbox(multicastCheck, icon: "radio", title: "Multicast 1→N", size: 12, font: multicastCheck.font)
        scrcpyFallbackCheck = NSButton(checkboxWithTitle: "Dùng scrcpy Pro (dự phòng)", target: self, action: #selector(onPrefChanged))

        let prefsRow1 = NSStackView(views: [screenOffCheck, floatCheck, syncClipCheck, autoCopyOtpCheck])
        prefsRow1.orientation = .horizontal
        prefsRow1.alignment = .centerY
        prefsRow1.spacing = 12

        prefsRow2 = NSStackView(views: [audioCheck, smoothCheck, abrCheck, multicastCheck, scrcpyFallbackCheck])
        prefsRow2.orientation = .horizontal
        prefsRow2.alignment = .centerY
        prefsRow2.spacing = 12

        awdlStatusLabel = NSTextField(labelWithString: "Wi-Fi Mac đang chia sẻ kênh AirDrop")
        awdlStatusLabel.font = NSFont.systemFont(ofSize: 11)
        awdlStatusLabel.textColor = .secondaryLabelColor
        configureTruncatingSingleLine(awdlStatusLabel, toolTip: awdlStatusLabel.stringValue)

        awdlButton = NSButton(title: "Tối ưu Wi-Fi", target: self, action: #selector(onToggleAWDLClicked))
        awdlButton.bezelStyle = .rounded
        awdlButton.controlSize = .small
        awdlButton.setContentHuggingPriority(.required, for: .horizontal)
        awdlButton.setContentCompressionResistancePriority(.required, for: .horizontal)

        awdlRow = NSStackView(views: [awdlStatusLabel, makeFlexibleSpacer(), awdlButton])
        awdlRow.orientation = .horizontal
        awdlRow.alignment = .centerY
        awdlRow.spacing = 8

        let bottomStack = NSStackView(views: [prefsRow1, prefsRow2, awdlRow])
        bottomStack.orientation = .vertical
        bottomStack.alignment = .width
        bottomStack.spacing = 8
        bottomStack.translatesAutoresizingMaskIntoConstraints = false

        let footerDivider = NSBox()
        footerDivider.boxType = .separator
        footerDivider.translatesAutoresizingMaskIntoConstraints = false

        statusLabel = NSTextField(labelWithString: "Sẵn sàng. Bấm vào thiết bị để điều khiển.")
        statusLabel.font = NSFont.systemFont(ofSize: 11.5)
        statusLabel.textColor = .secondaryLabelColor
        configureTruncatingSingleLine(statusLabel, toolTip: statusLabel.stringValue)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        root.addSubview(headerRow)
        root.addSubview(contentHost)
        root.addSubview(footerDivider)
        root.addSubview(statusLabel)

        devicesContainer.addSubview(modeCard)
        devicesContainer.addSubview(scrollView)
        devicesContainer.addSubview(contCard)
        devicesContainer.addSubview(divider)
        devicesContainer.addSubview(bottomStack)

        devicesPanelConstraints = [
            devicesContainer.topAnchor.constraint(equalTo: contentHost.topAnchor),
            devicesContainer.leadingAnchor.constraint(equalTo: contentHost.leadingAnchor),
            devicesContainer.trailingAnchor.constraint(equalTo: contentHost.trailingAnchor),
            devicesContainer.bottomAnchor.constraint(equalTo: contentHost.bottomAnchor),
        ]
        agentPanelConstraints = [
            gapAgentPanel.topAnchor.constraint(equalTo: contentHost.topAnchor),
            gapAgentPanel.leadingAnchor.constraint(equalTo: contentHost.leadingAnchor),
            gapAgentPanel.trailingAnchor.constraint(equalTo: contentHost.trailingAnchor),
            gapAgentPanel.bottomAnchor.constraint(equalTo: contentHost.bottomAnchor),
        ]

        contentHost.addSubview(devicesContainer)

        let contHeightPreferred = contScrollView.heightAnchor.constraint(equalTo: continuityStack.heightAnchor)
        contHeightPreferred.priority = .defaultHigh

        NSLayoutConstraint.activate([
            headerRow.topAnchor.constraint(equalTo: root.topAnchor, constant: 32),
            headerRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            headerRow.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),

            contentHost.topAnchor.constraint(equalTo: headerRow.bottomAnchor, constant: 12),
            contentHost.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            contentHost.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            contentHost.bottomAnchor.constraint(equalTo: footerDivider.topAnchor, constant: -8),

            footerDivider.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            footerDivider.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            footerDivider.bottomAnchor.constraint(equalTo: statusLabel.topAnchor, constant: -6),

            statusLabel.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
            statusLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
            statusLabel.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
            statusLabel.heightAnchor.constraint(lessThanOrEqualToConstant: 18),

            modeCard.topAnchor.constraint(equalTo: devicesContainer.topAnchor),
            modeCard.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            modeCard.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),

            modeSegment.topAnchor.constraint(equalTo: modeCard.topAnchor, constant: 10),
            modeSegment.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 12),
            modeSegment.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -12),

            modeDescLabel.topAnchor.constraint(equalTo: modeSegment.bottomAnchor, constant: 6),
            modeDescLabel.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 14),
            modeDescLabel.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -14),
            modeDescLabel.bottomAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: -10),

            scrollView.topAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: 12),
            scrollView.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            scrollView.bottomAnchor.constraint(equalTo: contCard.topAnchor, constant: -10),
            scrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 120),

            listStack.leadingAnchor.constraint(equalTo: scrollView.contentView.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scrollView.contentView.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: scrollView.contentView.topAnchor),
            listStack.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),

            contCard.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            contCard.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            contCard.bottomAnchor.constraint(equalTo: divider.topAnchor, constant: -10),

            contHeader.topAnchor.constraint(equalTo: contCard.topAnchor, constant: 9),
            contHeader.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            contHeader.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),

            contScrollView.topAnchor.constraint(equalTo: contHeader.bottomAnchor, constant: 6),
            contScrollView.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            contScrollView.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),
            contScrollView.bottomAnchor.constraint(equalTo: contCard.bottomAnchor, constant: -9),
            contScrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 22),
            contScrollView.heightAnchor.constraint(lessThanOrEqualToConstant: 110),
            contHeightPreferred,

            continuityStack.leadingAnchor.constraint(equalTo: contScrollView.contentView.leadingAnchor),
            continuityStack.trailingAnchor.constraint(equalTo: contScrollView.contentView.trailingAnchor),
            continuityStack.topAnchor.constraint(equalTo: contScrollView.contentView.topAnchor),
            continuityStack.widthAnchor.constraint(equalTo: contScrollView.contentView.widthAnchor),

            divider.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            divider.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            divider.bottomAnchor.constraint(equalTo: bottomStack.topAnchor, constant: -10),

            bottomStack.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            bottomStack.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            bottomStack.bottomAnchor.constraint(equalTo: devicesContainer.bottomAnchor),
        ] + devicesPanelConstraints)

        renderContinuityPeers([])
        loadPreferencesToUI()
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
        autoCopyOtpCheck.state = prefs.autoCopyOtp ? .on : .off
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
            modeDescLabel.stringValue = "Không dây Omni-Cute v7.0 (HEVC + Cauchy RS-FEC + VRR + Thermal ABR + Gamepad + Multicast 1→N) — kéo thả 2 chiều."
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
            modeDescLabel.stringValue = "Không dây sắc nét (Native TCP 16 Mbps) — video không mất gói, âm thanh 3 chế độ & xoay độc lập."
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
            prefs.autoCopyOtp = (autoCopyOtpCheck.state == .on)
            let wantAudio = (audioCheck.state == .on)
            let prevEnable = prefs.enableAudio
            prefs.enableAudio = wantAudio
            if wantAudio && !prevEnable && prefs.mediaAudioMode == 0 && prefs.callAudioMode == 0 && !prefs.micUplinkEnabled {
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
        rebuildStatusMenu(devices: lastRenderedDevices)
        setFooterStatus("Đã lưu tùy chọn.", isError: false)
    }

    private func syncPreferencesFromMirror(_ updated: MirrorPreferences) {
        audioCheck?.state = updated.enableAudio ? .on : .off
        screenOffCheck?.state = updated.turnScreenOff ? .on : .off
        floatCheck?.state = updated.alwaysOnTop ? .on : .off
        syncClipCheck?.state = updated.autoSyncClipboard ? .on : .off
        autoCopyOtpCheck?.state = updated.autoCopyOtp ? .on : .off
        abrCheck?.state = updated.adaptiveBitrate ? .on : .off
        multicastCheck?.state = updated.multicastEnabled ? .on : .off
    }

    // MARK: - Continuity (OmniDrop / Universal Clipboard / Notification Mirroring :5567)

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
                guard let self else { return }
                self.scanner.updateAgentPeers(peers)
                let prevAgentKeys = Set(self.continuityPeers.filter { $0.role.lowercased() == "agent" }.map { "\($0.id)|\($0.ip)|\($0.adbPort)" })
                let nextAgentKeys = Set(peers.filter { $0.role.lowercased() == "agent" }.map { "\($0.id)|\($0.ip)|\($0.adbPort)" })
                self.renderContinuityPeers(peers)
                if prevAgentKeys != nextAgentKeys {
                    self.refreshDevicesAsync(force: true)
                }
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
                self.setFooterStatus("Nhận clipboard từ \(fromName)", isError: false)
            }
        }
        cp.onImageClipboardReceived = { [weak self] fromName, pngData, width, height in
            DispatchQueue.main.async {
                guard let self, self.store.load().preferences.autoSyncClipboard, !pngData.isEmpty else { return }
                let hash = ContinuityPeer.sha256Hex(pngData)
                guard hash != self.lastSyncedImageHash else { return }
                self.lastSyncedImageHash = hash
                if PasteboardImageHelper.writePNG(pngData, to: .general) {
                    self.lastPasteChangeCount = NSPasteboard.general.changeCount
                }
                self.setFooterStatus("Nhận ảnh Clipboard (\(width)×\(height)) từ \(fromName)", isError: false)
                self.overlayManager.showClipboardImageReceived(
                    fromName: fromName,
                    pngData: pngData,
                    width: width,
                    height: height,
                    onSaveToOmniDrop: { data in
                        let dir = ContinuityPeer.defaultDownloadDir()
                        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                        let dst = dir.appendingPathComponent("clipboard_\(Int(Date().timeIntervalSince1970)).png")
                        do {
                            try data.write(to: dst)
                            return dst
                        } catch {
                            return nil
                        }
                    },
                    onCopyAgain: { [weak self] data in
                        guard let self else { return }
                        self.lastSyncedImageHash = ContinuityPeer.sha256Hex(data)
                        if PasteboardImageHelper.writePNG(data, to: .general) {
                            self.lastPasteChangeCount = NSPasteboard.general.changeCount
                        }
                    }
                )
            }
        }
        cp.onFileReceived = { [weak self] fromName, url, size in
            DispatchQueue.main.async {
                guard let self else { return }
                let kb = max(1, size / 1024)
                self.setFooterStatus("Nhận \(url.lastPathComponent) (\(kb) KB) từ \(fromName) -> OmniDrop", isError: false)
                let isImage = ["png", "jpg", "jpeg", "webp", "heic", "gif"].contains(url.pathExtension.lowercased())
                let rec = OmniDropTransferRecord(
                    id: UUID().uuidString,
                    fromName: fromName,
                    title: url.lastPathComponent,
                    subtitle: "\(kb) KB",
                    fileURL: url,
                    urlString: nil,
                    isImage: isImage,
                    sizeBytes: size,
                    receivedAt: Date()
                )
                self.recentTransfers.insert(rec, at: 0)
                if self.recentTransfers.count > 10 {
                    self.recentTransfers.removeLast(self.recentTransfers.count - 10)
                }
                self.rebuildStatusMenu(devices: self.lastRenderedDevices)
                self.overlayManager.showFileReceived(fromName: fromName, fileURL: url, size: size) { [weak self] copiedURL in
                    guard let self else { return }
                    if isImage, let img = NSImage(contentsOf: copiedURL), let png = PasteboardImageHelper.imageToPNG(img) {
                        self.lastSyncedImageHash = ContinuityPeer.sha256Hex(png.data)
                        _ = PasteboardImageHelper.writePNG(png.data, to: .general)
                    } else {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.writeObjects([copiedURL as NSURL])
                    }
                    self.lastPasteChangeCount = NSPasteboard.general.changeCount
                }
            }
        }
        cp.onUrlHandoffReceived = { [weak self] ev in
            DispatchQueue.main.async {
                guard let self else { return }
                let rec = OmniDropTransferRecord(
                    id: UUID().uuidString,
                    fromName: ev.fromName,
                    title: ev.title.isEmpty ? ev.url : ev.title,
                    subtitle: ev.url,
                    fileURL: nil,
                    urlString: ev.url,
                    isImage: false,
                    sizeBytes: 0,
                    receivedAt: Date()
                )
                self.recentTransfers.insert(rec, at: 0)
                if self.recentTransfers.count > 10 {
                    self.recentTransfers.removeLast(self.recentTransfers.count - 10)
                }
                self.rebuildStatusMenu(devices: self.lastRenderedDevices)

                if ev.autoOpen, let safeUrl = EcosystemOverlayManager.validatedWebURL(ev.url) {
                    NSWorkspace.shared.open(safeUrl)
                    self.setFooterStatus("Đã mở liên kết từ \(ev.fromName): \(ev.url)", isError: false)
                    return
                }
                self.setFooterStatus("Nhận liên kết từ \(ev.fromName): \(ev.url)", isError: false)
                self.overlayManager.showUrlHandoff(
                    ev,
                    onOpenUrl: { url in
                        NSWorkspace.shared.open(url)
                    },
                    onCopyUrl: { [weak self] urlStr in
                        self?.lastSyncedClipboard = urlStr
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(urlStr, forType: .string)
                        self?.lastPasteChangeCount = NSPasteboard.general.changeCount
                    }
                )
            }
        }
        cp.onNotifPostReceived = { [weak self] notif in
            DispatchQueue.main.async {
                guard let self else { return }
                self.recentNotifications.removeAll { !$0.notifKey.isEmpty && $0.notifKey == notif.notifKey }
                self.recentNotifications.insert(notif, at: 0)
                if self.recentNotifications.count > 12 {
                    self.recentNotifications.removeLast(self.recentNotifications.count - 12)
                }
                self.rebuildStatusMenu(devices: self.lastRenderedDevices)

                let autoOtp = self.store.load().preferences.autoCopyOtp
                self.overlayManager.showMirroredNotification(
                    notif,
                    autoCopyOtp: autoOtp,
                    onCopyOtp: { [weak self] otp in
                        guard let self else { return }
                        self.lastSyncedClipboard = otp
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(otp, forType: .string)
                        self.lastPasteChangeCount = NSPasteboard.general.changeCount
                        self.setFooterStatus("Đã chép mã OTP: \(otp)", isError: false)
                    },
                    onReply: { [weak self] targetNotif, replyText in
                        self?.sendQuickReply(for: targetNotif, replyText: replyText)
                    },
                    onOpenApp: { [weak self] targetNotif in
                        self?.openNotificationInMirror(targetNotif)
                    },
                    onDismiss: { [weak self] targetNotif in
                        self?.dismissNotificationTwoWay(targetNotif)
                    }
                )
            }
        }
        cp.onNotifRemoveReceived = { [weak self] _, notifKey in
            DispatchQueue.main.async {
                guard let self else { return }
                self.recentNotifications.removeAll { $0.notifKey == notifKey }
                self.overlayManager.dismissNotification(notifKey: notifKey)
                self.rebuildStatusMenu(devices: self.lastRenderedDevices)
            }
        }
        cp.onSecureUiReceived = { [weak self] _, fromIP, snapshot in
            DispatchQueue.main.async {
                self?.findActiveMirrorController(forPeerIP: fromIP)?.handleSecureUiUpdate(snapshot)
            }
        }
        cp.onHapticEventReceived = { ev in
            guard ev.durationMs > 0 && ev.intensity > 0 else { return }
            DispatchQueue.main.async {
                let pattern: NSHapticFeedbackManager.FeedbackPattern = (ev.kind == 3) ? .alignment : .generic
                NSHapticFeedbackManager.defaultPerformer.perform(pattern, performanceTime: .now)
            }
        }

        cp.start()
        if let relay = try? LanRelayServer(port: LanRelayServer.defaultPort) {
            relay.start()
            self.lanRelay = relay
            cp.setRelayPort(relay.boundPort)
        }
        self.continuity = cp
    }

    private func sendQuickReply(for notif: MirroredNotification, replyText: String) {
        guard let cp = continuity, !notif.fromIP.isEmpty else { return }
        let port = notif.fromPort > 0 ? notif.fromPort : ContinuityPeer.defaultPort
        setFooterStatus("Đang gửi trả lời nhanh tới \(notif.appName)...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                try cp.sendNotifAction(
                    toIP: notif.fromIP,
                    port: port,
                    notifKey: notif.notifKey,
                    pkg: notif.pkg,
                    action: "reply",
                    replyText: replyText
                )
                DispatchQueue.main.async {
                    self?.setFooterStatus("Đã gửi trả lời nhanh qua \(notif.appName).", isError: false)
                }
            } catch {
                DispatchQueue.main.async {
                    self?.setFooterStatus("Lỗi gửi trả lời nhanh: \(error.localizedDescription)", isError: true)
                }
            }
        }
    }

    private func dismissNotificationTwoWay(_ notif: MirroredNotification) {
        recentNotifications.removeAll { $0.notifKey == notif.notifKey }
        rebuildStatusMenu(devices: lastRenderedDevices)
        guard !notif.notifKey.isEmpty else { return }

        if let cp = continuity, !notif.fromIP.isEmpty {
            let port = notif.fromPort > 0 ? notif.fromPort : ContinuityPeer.defaultPort
            let key = notif.notifKey
            DispatchQueue.global(qos: .userInitiated).async {
                try? cp.sendNotifRemove(toIP: notif.fromIP, port: port, notifKey: key)
            }
        }

        if let matchingCtrl = findActiveMirrorController(forPeerIP: notif.adbHost) ?? findActiveMirrorController(forPeerIP: notif.fromIP) {
            matchingCtrl.sendDismissNotif(notif.notifKey)
        }
    }

    private func openNotificationInMirror(_ notif: MirroredNotification) {
        let targetHost = notif.adbHost.isEmpty ? notif.fromIP : notif.adbHost
        if let cp = continuity, !notif.fromIP.isEmpty {
            let port = notif.fromPort > 0 ? notif.fromPort : ContinuityPeer.defaultPort
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                do {
                    try cp.sendNotifAction(
                        toIP: notif.fromIP,
                        port: port,
                        notifKey: notif.notifKey,
                        pkg: notif.pkg,
                        action: "open",
                        replyText: nil
                    )
                    DispatchQueue.main.async {
                        self?.launchDeviceAndOpenApp(
                            peerIp: targetHost,
                            adbPort: notif.adbPort,
                            pkg: "",
                            notifKey: ""
                        )
                    }
                } catch {
                    DispatchQueue.main.async {
                        self?.launchDeviceAndOpenApp(
                            peerIp: targetHost,
                            adbPort: notif.adbPort,
                            pkg: notif.pkg,
                            notifKey: notif.notifKey
                        )
                    }
                }
            }
            return
        }
        launchDeviceAndOpenApp(
            peerIp: targetHost,
            adbPort: notif.adbPort,
            pkg: notif.pkg,
            notifKey: notif.notifKey
        )
    }

    private func findActiveMirrorController(forPeerIP ip: String) -> UDPMirrorWindowController? {
        guard !ip.isEmpty else { return nil }
        procLock.lock()
        let snapshot = activeUDP
        procLock.unlock()

        if let dev = lastRenderedDevices.first(where: { $0.ip == ip || splitHostPort($0.wifiTarget ?? "")?.host == ip }),
           let match = snapshot[dev.serial] {
            return match
        }
        if let saved = store.load().devices.first(where: { $0.lastIP == ip }),
           let match = snapshot[saved.serial] {
            return match
        }
        if let direct = snapshot.values.first(where: { !$0.watchOnlyMulticast && $0.debugControlClient() != nil }) {
            if snapshot.count == 1 && direct.device.ip.isEmpty {
                return direct
            }
        }
        return nil
    }

    func launchDeviceAndOpenApp(peerIp: String, adbPort: Int, pkg: String, notifKey: String) {
        if let existing = findActiveMirrorController(forPeerIP: peerIp) {
            existing.bringToFront()
            if !pkg.isEmpty || !notifKey.isEmpty {
                existing.sendLaunchPackage(pkg, notifKey: notifKey)
            }
            return
        }

        let prefs = store.load().preferences
        var chosenDevice = lastRenderedDevices.first(where: { $0.ip == peerIp || splitHostPort($0.wifiTarget ?? "")?.host == peerIp })
        if chosenDevice == nil, let saved = store.load().devices.first(where: { $0.lastIP == peerIp }) {
            let effPort = adbPort > 0 ? adbPort : (saved.lastPort > 0 ? saved.lastPort : 5555)
            chosenDevice = DisplayDevice(
                serial: saved.serial,
                model: saved.model,
                androidVersion: saved.androidVersion,
                hardware: saved.hardware,
                ip: peerIp,
                port: effPort,
                usbTarget: nil,
                wifiTarget: formatAdbTarget(host: peerIp, port: effPort),
                wifiNeedsConnect: true,
                wifiTransport: (effPort == 5555) ? .tcpip : .tls,
                lastSeen: saved.lastSeen,
                pairedVia: saved.pairedVia,
                isSaved: true,
                activeMode: nil
            )
        }
        if chosenDevice == nil, !peerIp.isEmpty {
            let effPort = adbPort > 0 ? adbPort : 5555
            let peerName = continuityPeers.first(where: { $0.ip == peerIp })?.name ?? peerIp
            chosenDevice = DisplayDevice(
                serial: "agent-\(peerIp)",
                model: peerName,
                androidVersion: "",
                hardware: "",
                ip: peerIp,
                port: effPort,
                usbTarget: nil,
                wifiTarget: formatAdbTarget(host: peerIp, port: effPort),
                wifiNeedsConnect: true,
                wifiTransport: (effPort == 5555) ? .tcpip : .tls,
                lastSeen: "",
                pairedVia: "omni-agent",
                isSaved: false,
                activeMode: nil
            )
        }

        guard let dev = chosenDevice else {
            setFooterStatus("Không tìm thấy thiết bị (\(peerIp)) để mở \(pkg).", isError: true)
            return
        }

        let mode = prefs.resolvedMode
        if mode == .usb, let usb = dev.usbTarget {
            launchNativeEngine(
                device: dev,
                adbTarget: usb,
                needsConnect: false,
                transportMode: .usbLocalStream,
                prefs: prefs,
                pendingLaunchPackage: pkg,
                pendingLaunchNotifKey: notifKey
            )
        } else {
            let effPort = adbPort > 0 ? adbPort : (dev.port > 0 ? dev.port : 5555)
            let wifiTarget = dev.wifiTarget ?? formatAdbTarget(host: peerIp, port: effPort)
            let tMode: MirrorTransportMode = (mode == .scrcpy && !prefs.wifiFullUseScrcpy) ? .tcpWifiLocalStream : .udpWifi
            launchNativeEngine(
                device: dev,
                adbTarget: wifiTarget,
                needsConnect: dev.wifiNeedsConnect || dev.wifiTarget == nil,
                transportMode: tMode,
                prefs: prefs,
                pendingLaunchPackage: pkg,
                pendingLaunchNotifKey: notifKey
            )
        }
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
        let pb = NSPasteboard.general
        let cc = pb.changeCount
        guard cc != lastPasteChangeCount else { return }
        lastPasteChangeCount = cc

        let types = pb.types ?? []
        if types.contains(.fileURL) {
            return
        }

        var syncedText = false
        if let text = pb.string(forType: .string), !text.isEmpty {
            syncedText = true
            if text != lastSyncedClipboard {
                lastSyncedClipboard = text
                pushClipboardToActiveUDP(text)
                continuity?.broadcastClipboard(text)
            }
        }

        if !syncedText && (types.contains(.png) || types.contains(.tiff)),
           let img = PasteboardImageHelper.extractPNG(from: pb) {
            let hash = ContinuityPeer.sha256Hex(img.data)
            guard hash != lastSyncedImageHash else { return }
            lastSyncedImageHash = hash
            continuity?.broadcastImageClipboard(img.data, width: img.width, height: img.height)
            setFooterStatus("Đã đồng bộ ảnh Clipboard (\(img.width)×\(img.height))", isError: false)
        }
    }

    private func handleIncomingRemoteClipboard(_ text: String, excludingIP: String = "") {
        guard store.load().preferences.autoSyncClipboard, !text.isEmpty else { return }
        lastSyncedClipboard = text
        lastPasteChangeCount = NSPasteboard.general.changeCount
        continuity?.broadcastClipboard(text, excludingIP: excludingIP)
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
            let emptyFull = "Chưa thấy máy khác. Mở Omni-Cute / Omni Agent trên Android / Linux / Windows cùng Wi-Fi."
            let empty = NSTextField(labelWithString: emptyFull)
            empty.font = NSFont.systemFont(ofSize: 11)
            empty.textColor = .secondaryLabelColor
            configureTruncatingSingleLine(empty, toolTip: emptyFull)
            continuityStack.addArrangedSubview(empty)
            return
        }
        for (idx, p) in peers.enumerated() {
            let roleTag = p.role.isEmpty ? p.os.uppercased() : "\(p.os.uppercased())/\(p.role.uppercased())"
            let peerText = "\(p.name) [\(roleTag) • \(p.ip)]"
            let lblFont = NSFont.systemFont(ofSize: 11.5, weight: .medium)
            let lbl = NSTextField(labelWithAttributedString: SvgIcons.attributedDot(
                color: .systemGreen,
                text: peerText,
                dotSize: 7.5,
                font: lblFont,
                textColor: .systemGreen
            ))
            configureTruncatingSingleLine(lbl, toolTip: peerText)

            let fileBtn = NSButton(title: "Gửi tệp", target: self, action: #selector(onSendPeerFileClicked(_:)))
            fileBtn.bezelStyle = .rounded
            fileBtn.controlSize = .small
            fileBtn.setContentHuggingPriority(.required, for: .horizontal)
            fileBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
            SvgIcons.configureButton(fileBtn, icon: "folder", title: "Gửi tệp", size: 11.5)
            fileBtn.tag = idx

            let clipBtn = NSButton(title: "Clip", target: self, action: #selector(onSendPeerClipClicked(_:)))
            clipBtn.bezelStyle = .rounded
            clipBtn.controlSize = .small
            clipBtn.setContentHuggingPriority(.required, for: .horizontal)
            clipBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
            SvgIcons.configureButton(clipBtn, icon: "clipboard", title: "Clip", size: 11.5)
            clipBtn.tag = idx

            let btns = NSStackView(views: [fileBtn, clipBtn])
            btns.orientation = .horizontal
            btns.spacing = 4
            btns.setContentHuggingPriority(.required, for: .horizontal)
            btns.setContentCompressionResistancePriority(.required, for: .horizontal)

            let row = NSStackView(views: [lbl, makeFlexibleSpacer(), btns])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 6
            continuityStack.addArrangedSubview(row)
        }
    }

    @objc private func onAnnouncePeersClicked() {
        continuity?.announceNow()
        setFooterStatus("Đã phát tín hiệu OmniDrop / Continuity trên Wi-Fi.", isError: false)
    }

    @objc private func onOpenOmniDropClicked() {
        let dir = ContinuityPeer.defaultDownloadDir()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        NSWorkspace.shared.open(dir)
    }

    @objc private func onOEMGuideClicked() {
        if let pop = oemPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        let anchorView: NSView? = oemGuideBtn ?? window?.contentView
        guard let anchor = anchorView else { return }
        let vc = OEMGuidePopoverController()
        let pop = NSPopover()
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .minY)
        self.oemPopover = pop
    }

    @objc private func onSendOmniDropFromMenuClicked() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.prompt = "Gửi qua OmniDrop"
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }
        sendFilesViaOmniDrop(panel.urls)
    }

    private func sendFilesViaOmniDrop(_ urls: [URL]) {
        guard !urls.isEmpty else { return }
        let peers = continuity?.getPeers() ?? continuityPeers
        guard let cp = continuity, !peers.isEmpty else {
            setFooterStatus("Chưa có máy nhận OmniDrop trực tuyến trên Wi-Fi (:5567).", isError: true)
            return
        }

        let targets = peers
        setFooterStatus("Đang gửi \(urls.count) tệp qua OmniDrop tới \(targets.count) máy...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var ok = 0
            var lastErr = ""
            for peer in targets {
                for u in urls {
                    do {
                        try cp.sendFile(to: peer, fileURL: u)
                        ok += 1
                    } catch {
                        lastErr = error.localizedDescription
                    }
                }
            }
            DispatchQueue.main.async {
                if ok > 0 && lastErr.isEmpty {
                    self?.setFooterStatus("Đã gửi \(urls.count) tệp qua OmniDrop.", isError: false)
                } else if ok > 0 {
                    self?.setFooterStatus("Gửi một phần qua OmniDrop (\(ok)): \(lastErr)", isError: true)
                } else {
                    self?.setFooterStatus("Lỗi gửi OmniDrop: \(lastErr)", isError: true)
                }
            }
        }
    }

    @objc private func onAddPeerIPClicked() {
        let prefs = store.load().preferences
        let alert = NSAlert()
        alert.messageText = "Thêm OmniDrop / Continuity Peer & P2P Relay"
        alert.informativeText = "Nhập địa chỉ IP thiết bị LAN và tùy chọn đích P2P Relay (cho kết nối xuyên mạng):"
        alert.addButton(withTitle: "Kết nối")
        alert.addButton(withTitle: "Hủy")

        let accessory = NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 64))
        let ipLabel = NSTextField(labelWithString: "IP LAN:")
        ipLabel.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        ipLabel.frame = NSRect(x: 0, y: 36, width: 78, height: 20)
        let input = NSTextField(frame: NSRect(x: 82, y: 34, width: 238, height: 24))
        input.placeholderString = "192.168.1.100 hoặc 192.168.1.100:5555"

        let relayLabel = NSTextField(labelWithString: "P2P Relay:")
        relayLabel.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        relayLabel.frame = NSRect(x: 0, y: 4, width: 78, height: 20)
        let relayInput = NSTextField(frame: NSRect(x: 82, y: 2, width: 238, height: 24))
        relayInput.stringValue = prefs.relayTarget
        relayInput.placeholderString = "relay://host:port/token hoặc host:port"

        accessory.addSubview(ipLabel)
        accessory.addSubview(input)
        accessory.addSubview(relayLabel)
        accessory.addSubview(relayInput)
        alert.accessoryView = accessory

        if alert.runModal() == .alertFirstButtonReturn {
            let rawRelay = relayInput.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            _ = store.updatePreferences { p in
                p.relayTarget = rawRelay
            }
            if !rawRelay.isEmpty {
                if RelayEndpoint.parse(rawRelay) != nil {
                    procLock.lock()
                    let ctrls = Array(activeUDP.values)
                    procLock.unlock()
                    for c in ctrls {
                        c.pushRelayTarget(rawRelay)
                    }
                    setFooterStatus("Đã lưu P2P Relay: \(rawRelay)", isError: false)
                } else {
                    setFooterStatus("P2P Relay không đúng định dạng host:port hoặc relay://host:port/token", isError: true)
                }
            }

            let rawInput = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if !rawInput.isEmpty {
                let parsed = splitHostPort(rawInput)
                let host = parsed?.host ?? rawInput
                let adbPort = (parsed?.port ?? 0) > 0 ? (parsed?.port ?? 5555) : 5555
                continuity?.addHintIP(host)
                continuity?.addManualPeer(
                    id: "manual_\(host)",
                    name: host,
                    os: "lan",
                    ip: host,
                    tcpPort: ContinuityPeer.defaultPort
                )
                continuity?.announceNow()
                let target = formatAdbTarget(host: host, port: adbPort)
                setFooterStatus("Đang dò OmniDrop & ADB tại \(target)...", isError: false)
                DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                    if checkTCPOpen(host: host, port: adbPort, timeoutMs: 350) {
                        _ = runCommand(adbPath, ["connect", target])
                        if let props = queryDeviceProps(target: target) {
                            self?.store.upsertDevice(
                                serial: props.serial,
                                model: props.model,
                                androidVersion: props.androidVersion,
                                hardware: props.hardware,
                                ip: host,
                                port: adbPort,
                                transport: (adbPort == 5555) ? "Wi-Fi TCP" : "Wi-Fi TLS"
                            )
                        } else {
                            self?.store.upsertDevice(
                                serial: target,
                                model: "Android (\(host))",
                                androidVersion: "",
                                hardware: "",
                                ip: host,
                                port: adbPort,
                                transport: (adbPort == 5555) ? "Wi-Fi TCP" : "Wi-Fi TLS"
                            )
                        }
                        DispatchQueue.main.async {
                            self?.refreshDevicesAsync(force: true)
                        }
                    }
                }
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
        panel.prompt = "Gửi qua OmniDrop"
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
                    self?.setFooterStatus("Đã gửi \(ok) tệp tới \(peer.name).", isError: false)
                } else {
                    self?.setFooterStatus("Gửi \(ok)/\(urls.count) tệp tới \(peer.name): \(lastErr)", isError: true)
                }
            }
        }
    }

    @objc private func onSendPeerClipClicked(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < continuityPeers.count, let cp = continuity else { return }
        let peer = continuityPeers[sender.tag]
        let pb = NSPasteboard.general
        if let img = PasteboardImageHelper.extractPNG(from: pb) {
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                do {
                    try cp.sendImageClipboard(to: peer, pngData: img.data, width: img.width, height: img.height)
                    DispatchQueue.main.async {
                        self?.setFooterStatus("Đã gửi ảnh Clipboard tới \(peer.name).", isError: false)
                    }
                } catch {
                    DispatchQueue.main.async {
                        self?.setFooterStatus("Lỗi gửi ảnh Clipboard: \(error.localizedDescription)", isError: true)
                    }
                }
            }
            return
        }
        guard let str = pb.string(forType: .string), !str.isEmpty else {
            setFooterStatus("Clipboard Mac đang trống.", isError: true)
            return
        }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                try cp.sendClipboard(to: peer, text: str)
                DispatchQueue.main.async {
                    self?.setFooterStatus("Đã gửi clipboard tới \(peer.name).", isError: false)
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
        }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        refreshDevicesAsync(force: true)
    }

    @objc private func onRefreshClicked() {
        if isAgentPanelShown {
            gapAgentPanel?.probeGateway()
            setFooterStatus("Đang kiểm tra GAP Gateway...", isError: false)
            return
        }
        scanner.resetProbeCache()
        setFooterStatus("Đang làm mới danh sách...", isError: false)
        refreshDevicesAsync(force: true)
    }

    @objc private func onAddQRClicked() {
        openQRWindow(exitOnFinish: false)
    }

    @objc private func onToggleAgentPanelClicked() {
        setAgentPanelVisible(!isAgentPanelShown, probeGateway: !isAgentPanelShown)
    }

    @objc private func onOpenGapAgentFromMenu() {
        showDashboard()
        setAgentPanelVisible(true, probeGateway: true)
    }

    private func setAgentPanelVisible(_ visible: Bool, probeGateway: Bool) {
        isAgentPanelShown = visible
        if visible {
            NSLayoutConstraint.deactivate(devicesPanelConstraints)
            devicesContainer?.removeFromSuperview()
            if gapAgentPanel.superview !== contentHost {
                contentHost?.addSubview(gapAgentPanel)
            }
            NSLayoutConstraint.activate(agentPanelConstraints)
            gapAgentPanel?.isHidden = false
            gapAgentPanel?.debugSyncSplitAfterBoundsChange()
        } else {
            NSLayoutConstraint.deactivate(agentPanelConstraints)
            gapAgentPanel?.removeFromSuperview()
            if devicesContainer.superview !== contentHost {
                contentHost?.addSubview(devicesContainer)
            }
            NSLayoutConstraint.activate(devicesPanelConstraints)
            devicesContainer?.isHidden = false
        }
        if let btn = agentToggleBtn {
            if visible {
                btn.bezelColor = nil
                SvgIcons.configureButton(btn, icon: "smartphone", title: "Thiết bị", size: 12, tint: .controlAccentColor)
                btn.toolTip = "Quay lại danh sách thiết bị"
            } else {
                btn.bezelColor = nil
                SvgIcons.configureButton(btn, icon: "cpu", title: "AI Agent", size: 12)
                btn.toolTip = "GraphProtocol AI Agent (GAP) — A2A / GraphQL / Cedar Policy"
            }
        }
        if visible && probeGateway {
            gapAgentPanel?.probeGateway()
        }
    }

    private func startGapSidecarFromDashboard() {
        let p = store.load().preferences
        gapSecrets = GapSecretStore.load()
        gapAgentPanel?.updateSidecarState(.starting)
        setFooterStatus("Đang khởi chạy GAP AI Agent...", isError: false)
        gapSidecar.start(
            prefs: p,
            secrets: gapSecrets,
            onLog: { [weak self] logLine in
                self?.gapAgentPanel?.appendExternalLog(title: "GAP Sidecar", body: logLine)
            },
            completion: { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let st):
                    self.gapAgentPanel?.updateSidecarState(st)
                    self.gapAgentPanel?.probeGateway()
                    let msg = (st == .runningExternal)
                        ? "GAP Gateway đang chạy sẵn ngoài app trên \(p.gapGatewayUrl)"
                        : "Đã khởi chạy GAP AI Agent thành công (\(p.gapGatewayUrl))"
                    self.setFooterStatus(msg, isError: false)
                case .failure(let err):
                    self.gapAgentPanel?.updateSidecarState(.stopped)
                    self.gapAgentPanel?.appendExternalLog(
                        title: "GAP Sidecar Start Failed",
                        body: "{\"error\":\"\(err.localizedDescription)\"}"
                    )
                    self.setFooterStatus("Lỗi khởi chạy GAP: \(err.localizedDescription)", isError: true)
                }
            }
        )
    }

    private func stopGapSidecarFromDashboard() {
        gapSidecar.stop()
        gapAgentPanel?.updateSidecarState(.stopped)
        gapAgentPanel?.appendExternalLog(title: "GAP Sidecar Stopped", body: "{\"status\":\"stopped\"}")
        setFooterStatus("Đã dừng GAP AI Agent.", isError: false)
    }

    private func restartGapSidecarFromDashboard() {
        let p = store.load().preferences
        gapSecrets = GapSecretStore.load()
        gapAgentPanel?.updateSidecarState(.starting)
        setFooterStatus("Đang áp dụng cấu hình Model & khởi động lại GAP...", isError: false)
        gapSidecar.restart(
            prefs: p,
            secrets: gapSecrets,
            onLog: { [weak self] logLine in
                self?.gapAgentPanel?.appendExternalLog(title: "GAP Sidecar", body: logLine)
            },
            completion: { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let st):
                    self.gapAgentPanel?.updateSidecarState(st)
                    self.gapAgentPanel?.probeGateway()
                    self.setFooterStatus("Đã áp dụng Model mới cho GAP AI Agent.", isError: false)
                case .failure(let err):
                    self.gapAgentPanel?.updateSidecarState(.stopped)
                    self.gapAgentPanel?.appendExternalLog(
                        title: "GAP Restart Failed",
                        body: "{\"error\":\"\(err.localizedDescription)\"}"
                    )
                    self.setFooterStatus("Lỗi khởi động lại GAP: \(err.localizedDescription)", isError: true)
                }
            }
        )
    }

    private func testGapLlmFromDashboard() {
        let p = store.load().preferences
        gapSecrets = GapSecretStore.load()
        if GapSidecarManager.resolveBinaryPath() != nil {
            setFooterStatus("Đang test kết nối LLM (\(p.gapLlmProvider))...", isError: false)
            GapSidecarManager.testLlmDirect(prefs: p, secrets: gapSecrets) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let jsonOut):
                    self.gapAgentPanel?.appendExternalLog(title: "Test LLM OK", body: jsonOut)
                    self.setFooterStatus("LLM kết nối thành công (\(p.gapLlmProvider)).", isError: false)
                case .failure(let err):
                    self.gapAgentPanel?.appendExternalLog(
                        title: "Test LLM Failed",
                        body: "{\"error\":\"\(err.localizedDescription)\"}"
                    )
                    self.setFooterStatus("Test LLM thất bại: \(err.localizedDescription)", isError: true)
                }
            }
            return
        }
        GapGatewayClient.testLlmViaA2a(baseURL: p.gapGatewayUrl, safetyProfile: p.resolvedGapSafetyProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.gapAgentPanel?.appendExternalLog(title: snap.summary, body: snap.bodyPrettyJson)
                self.setFooterStatus(snap.summary, isError: !(200...299).contains(snap.httpStatus))
            case .failure(let err):
                self.gapAgentPanel?.appendExternalLog(title: "Test LLM Error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                self.setFooterStatus("Test LLM lỗi: \(err.localizedDescription)", isError: true)
            }
        }
    }

    private func testGapS1FromDashboard() {
        let p = store.load().preferences
        gapSecrets = GapSecretStore.load()
        if GapSidecarManager.resolveBinaryPath() != nil {
            setFooterStatus("Đang test S1 Decision (\(p.gapS1Provider))...", isError: false)
            GapSidecarManager.testS1Direct(prefs: p, secrets: gapSecrets) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let jsonOut):
                    self.gapAgentPanel?.appendExternalLog(title: "Test S1 OK", body: jsonOut)
                    self.setFooterStatus("S1 Decision hoạt động (\(p.gapS1Provider)).", isError: false)
                case .failure(let err):
                    self.gapAgentPanel?.appendExternalLog(
                        title: "Test S1 Failed",
                        body: "{\"error\":\"\(err.localizedDescription)\"}"
                    )
                    self.setFooterStatus("Test S1 thất bại: \(err.localizedDescription)", isError: true)
                }
            }
            return
        }
        GapGatewayClient.testS1ViaA2a(baseURL: p.gapGatewayUrl, safetyProfile: p.resolvedGapSafetyProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.gapAgentPanel?.appendExternalLog(title: snap.summary, body: snap.bodyPrettyJson)
                self.setFooterStatus(snap.summary, isError: !(200...299).contains(snap.httpStatus))
            case .failure(let err):
                self.gapAgentPanel?.appendExternalLog(title: "Test S1 Error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                self.setFooterStatus("Test S1 lỗi: \(err.localizedDescription)", isError: true)
            }
        }
    }

    @objc private func onFleetGridClicked() {
        if isAgentPanelShown {
            setAgentPanelVisible(false, probeGateway: false)
        }
        procLock.lock()
        let openMirrors = activeUDP.sorted(by: { $0.key < $1.key }).map(\.value)
        procLock.unlock()

        if openMirrors.isEmpty {
            let onlineDevices = lastRenderedDevices.filter(\.isOnline)
            if onlineDevices.isEmpty {
                setFooterStatus("Fleet Grid sẵn sàng: kết nối >=1 thiết bị hoặc mở cửa sổ mirror để tự xếp lưới.", isError: false)
                return
            }
            let targets = Array(onlineDevices.prefix(4))
            for dev in targets {
                launchControl(for: dev, modeOverride: nil)
            }
            setFooterStatus("Fleet Grid: đang khởi chạy \(targets.count) thiết bị...", isError: false)
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak self] in
                self?.arrangeFleetGrid()
            }
            return
        }

        // Launch any additional online devices not yet open (up to 4 total)
        let activeSerials = Set(openMirrors.map(\.device.serial))
        let extraOnline = lastRenderedDevices.filter { $0.isOnline && !activeSerials.contains($0.serial) }
        if !extraOnline.isEmpty && openMirrors.count < 4 {
            for dev in extraOnline.prefix(4 - openMirrors.count) {
                launchControl(for: dev, modeOverride: nil)
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak self] in
                self?.arrangeFleetGrid()
            }
        } else {
            arrangeFleetGrid()
        }
    }

    private func arrangeFleetGrid() {
        procLock.lock()
        let ctrls = activeUDP.sorted(by: { $0.key < $1.key }).map(\.value)
        procLock.unlock()
        guard !ctrls.isEmpty else { return }

        let vis = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let count = ctrls.count
        let prefCols = store.load().preferences.fleetGridCols
        let cols: Int
        if prefCols > 0 {
            cols = min(count, prefCols)
        } else if count <= 2 {
            cols = count
        } else if count <= 4 {
            cols = 2
        } else {
            cols = Int(ceil(sqrt(Double(count))))
        }
        let rows = Int(ceil(Double(count) / Double(max(1, cols))))
        let pad: CGFloat = 10
        let cellW = floor((vis.width - pad * CGFloat(cols + 1)) / CGFloat(cols))
        let cellH = floor((vis.height - pad * CGFloat(rows + 1)) / CGFloat(rows))

        for (idx, ctrl) in ctrls.enumerated() {
            let r = idx / cols
            let c = idx % cols
            let x = vis.minX + pad + CGFloat(c) * (cellW + pad)
            let y = vis.maxY - pad - CGFloat(r + 1) * cellH - CGFloat(r) * pad
            ctrl.setWindowFrame(NSRect(x: x, y: y, width: max(380, cellW), height: max(380, cellH)))
            ctrl.bringToFront()
        }
        setFooterStatus("Fleet Grid: đã xếp \(count) cửa sổ (\(cols)x\(rows)).", isError: false)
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
            setFooterStatus("Đang xem Multicast \(group):\(vPort)/\(aPort) (không cần ADB).", isError: false)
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

    @objc private func onStatusMenuNotifClicked(_ sender: NSMenuItem) {
        let idx = sender.tag
        guard idx >= 0 && idx < recentNotifications.count else { return }
        openNotificationInMirror(recentNotifications[idx])
    }

    @objc private func onStatusMenuTransferClicked(_ sender: NSMenuItem) {
        let idx = sender.tag
        guard idx >= 0 && idx < recentTransfers.count else { return }
        let rec = recentTransfers[idx]
        if let url = rec.fileURL {
            NSWorkspace.shared.open(url)
        } else if let rawUrl = rec.urlString, let url = EcosystemOverlayManager.validatedWebURL(rawUrl) {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func onStatusMenuToggleOtpClicked() {
        let updated = store.updatePreferences { prefs in
            prefs.autoCopyOtp.toggle()
        }
        autoCopyOtpCheck?.state = updated.autoCopyOtp ? .on : .off
        rebuildStatusMenu(devices: lastRenderedDevices)
    }

    @objc private func onStatusMenuToggleClipClicked() {
        let updated = store.updatePreferences { prefs in
            prefs.autoSyncClipboard.toggle()
        }
        syncClipCheck?.state = updated.autoSyncClipboard ? .on : .off
        rebuildStatusMenu(devices: lastRenderedDevices)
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
            let msg = "Wi-Fi Mac đang chia sẻ kênh AirDrop (có thể gây khựng nhẹ)"
            awdlStatusLabel.stringValue = msg
            awdlStatusLabel.toolTip = msg
            awdlStatusLabel.textColor = .secondaryLabelColor
            awdlButton.title = "Tối ưu Wi-Fi"
        } else {
            let msg = "Wi-Fi đã tối ưu (tạm tắt AirDrop)"
            awdlStatusLabel.stringValue = msg
            awdlStatusLabel.toolTip = msg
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
        let countText = onlineCount > 0 ? "\(onlineCount) thiết bị sẵn sàng" : "Chưa có thiết bị trực tuyến"
        countLabel.stringValue = countText
        countLabel.toolTip = countText

        if devices.isEmpty {
            let emptyLabel = NSTextField(wrappingLabelWithString: "Chưa có thiết bị nào. Bấm \"Quét QR\" hoặc cắm cáp USB để thêm máy mới.")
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
            if let agentMatch = self.continuity?.getPeers().first(where: {
                $0.role.lowercased() == "agent" && !$0.ip.isEmpty && $0.name.caseInsensitiveCompare(device.model) == .orderedSame
            }) {
                let port = agentMatch.adbPort > 0 ? agentMatch.adbPort : 5555
                let candidate = formatAdbTarget(host: agentMatch.ip, port: port)
                let res = runCommand(adbPath, ["connect", candidate])
                if res.status == 0 && (res.output.contains("connected") || res.output.contains("already")) {
                    connectedTarget = candidate
                }
            }
            if connectedTarget.isEmpty && !device.ip.isEmpty {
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
        prefs: MirrorPreferences,
        pendingLaunchPackage: String? = nil,
        pendingLaunchNotifKey: String? = nil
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
            if let realSerial = props?.serial, !realSerial.isEmpty {
                effectiveDevice.serial = realSerial
            }
            if let realModel = props?.model, !realModel.isEmpty {
                effectiveDevice.model = realModel
            }
            if transportMode == .udpWifi && device.ip.contains(":") {
                if let wlanIP = props?.wlanIP, !wlanIP.isEmpty {
                    effectiveDevice.ip = wlanIP
                } else {
                    effectiveMode = .tcpWifiLocalStream
                }
            }
            let effectiveModeName = effectiveMode.connectionMode.displayName
            self.store.upsertDevice(
                serial: effectiveDevice.serial,
                model: effectiveDevice.model,
                androidVersion: props?.androidVersion ?? device.androidVersion,
                hardware: props?.hardware ?? device.hardware,
                ip: effectiveDevice.ip,
                port: device.port,
                transport: effectiveMode == .usbLocalStream ? "USB" : device.wifiTransport.label
            )

            DispatchQueue.main.async {
                let ctrl = UDPMirrorWindowController(
                    device: effectiveDevice,
                    adbTarget: adbTarget,
                    prefs: prefs,
                    transportMode: effectiveMode,
                    store: self.store,
                    pendingLaunchPackage: pendingLaunchPackage,
                    pendingLaunchNotifKey: pendingLaunchNotifKey
                )
                ctrl.onClosed = { [weak self] serial in
                    self?.procLock.lock()
                    self?.activeUDP.removeValue(forKey: serial)
                    self?.procLock.unlock()
                    self?.setFooterStatus("Đã đóng \(effectiveDevice.model).", isError: false)
                    self?.refreshDevicesAsync(force: true)
                }
                ctrl.onError = { [weak self] msg in
                    self?.setFooterStatus(msg, isError: true)
                }
                ctrl.onRemoteClipboardForContinuity = { [weak self] text in
                    self?.handleIncomingRemoteClipboard(text, excludingIP: effectiveDevice.ip)
                }
                ctrl.onPreferencesUpdated = { [weak self] updated in
                    DispatchQueue.main.async {
                        self?.syncPreferencesFromMirror(updated)
                    }
                }
                ctrl.onForwardDroppedFilesToContinuity = { [weak self] urls, devIP in
                    guard let self, let cp = self.continuity else { return false }
                    let peers = cp.getPeers()
                    let androidPeers = peers.filter { $0.os.lowercased() == "android" }
                    let matchedPeer: ContinuityPeerInfo? = !devIP.isEmpty
                        ? peers.first(where: { $0.ip == devIP })
                        : (androidPeers.count == 1 ? androidPeers.first : nil)
                    guard let peer = matchedPeer else {
                        return false
                    }
                    DispatchQueue.global(qos: .userInitiated).async {
                        var lastErr = ""
                        for u in urls {
                            do {
                                try cp.sendFile(to: peer, fileURL: u)
                            } catch {
                                lastErr = error.localizedDescription
                            }
                        }
                        if !lastErr.isEmpty {
                            DispatchQueue.main.async {
                                self.setFooterStatus("Lỗi gửi OmniDrop tới \(peer.name): \(lastErr)", isError: true)
                            }
                        }
                    }
                    return true
                }
                ctrl.onForwardDroppedImageToContinuity = { [weak self] pngData, w, h, devIP in
                    guard let self, let cp = self.continuity else { return false }
                    let peers = cp.getPeers()
                    let androidPeers = peers.filter { $0.os.lowercased() == "android" }
                    let matchedPeer: ContinuityPeerInfo? = !devIP.isEmpty
                        ? peers.first(where: { $0.ip == devIP })
                        : (androidPeers.count == 1 ? androidPeers.first : nil)
                    guard let peer = matchedPeer else {
                        return false
                    }
                    DispatchQueue.global(qos: .userInitiated).async {
                        do {
                            try cp.sendImageClipboard(to: peer, pngData: pngData, width: w, height: h)
                        } catch {
                            DispatchQueue.main.async {
                                self.setFooterStatus("Lỗi gửi ảnh OmniDrop tới \(peer.name): \(error.localizedDescription)", isError: true)
                            }
                        }
                    }
                    return true
                }
                ctrl.onSendSecureUiAction = { [weak self] devIP, action, nodeId, nx, ny, submit, globalAction, secret in
                    guard let self, let cp = self.continuity else { return }
                    let peers = cp.getPeers()
                    let androidAgents = peers.filter { $0.role.lowercased() == "agent" || $0.os.lowercased() == "android" }
                    let match: ContinuityPeerInfo? = !devIP.isEmpty
                        ? peers.first(where: { $0.ip == devIP })
                        : (androidAgents.count == 1 ? androidAgents.first : nil)
                    guard let targetPeer = match else {
                        if !devIP.isEmpty && devIP != "127.0.0.1" {
                            DispatchQueue.global(qos: .userInitiated).async {
                                do {
                                    try cp.sendSecureUiAction(
                                        toIP: devIP,
                                        port: ContinuityPeer.defaultPort,
                                        action: action,
                                        nodeId: nodeId,
                                        nx: nx,
                                        ny: ny,
                                        submit: submit,
                                        globalAction: globalAction,
                                        secretText: secret
                                    )
                                } catch {
                                    DispatchQueue.main.async {
                                        self.setFooterStatus("Không gửi được Secure UI tới \(devIP): \(error.localizedDescription)", isError: true)
                                    }
                                }
                            }
                        } else {
                            DispatchQueue.main.async {
                                self.setFooterStatus("Không xác định được OmniAgent đúng thiết bị cho Secure UI.", isError: true)
                            }
                        }
                        return
                    }
                    DispatchQueue.global(qos: .userInitiated).async {
                        do {
                            try cp.sendSecureUiAction(
                                toIP: targetPeer.ip,
                                port: targetPeer.tcpPort,
                                action: action,
                                nodeId: nodeId,
                                nx: nx,
                                ny: ny,
                                submit: submit,
                                globalAction: globalAction,
                                secretText: secret
                            )
                        } catch {
                            DispatchQueue.main.async {
                                self.setFooterStatus("Lỗi Secure UI (\(targetPeer.name)): \(error.localizedDescription)", isError: true)
                            }
                        }
                    }
                }

                self.procLock.lock()
                self.activeUDP[effectiveDevice.serial] = ctrl
                self.procLock.unlock()

                if ctrl.start() {
                    let note = (effectiveMode != transportMode)
                        ? "Đang điều khiển \(effectiveDevice.model) (IPv6 TCP fallback)."
                        : "Đang điều khiển \(effectiveDevice.model) (\(effectiveModeName))."
                    self.setFooterStatus(note, isError: false)
                } else {
                    self.procLock.lock()
                    self.activeUDP.removeValue(forKey: effectiveDevice.serial)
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
        let modeTitle = isUSB ? "scrcpy Pro (USB)" : "scrcpy Pro (Wi-Fi)"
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
            let effectiveSerial = (props?.serial.isEmpty == false) ? props!.serial : device.serial
            let effectiveModel = (props?.model.isEmpty == false) ? props!.model : device.model
            self.store.upsertDevice(
                serial: effectiveSerial,
                model: effectiveModel,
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
                    self.activeScrcpy.removeValue(forKey: effectiveSerial)
                    self.procLock.unlock()
                    if proc.terminationStatus != 0 && proc.terminationStatus != 15 && !errText.isEmpty {
                        let tail = errText.split(whereSeparator: \.isNewline).last.map(String.init) ?? errText
                        self.setFooterStatus("scrcpy (\(effectiveModel)) thoát: \(tail)", isError: true)
                    } else {
                        self.setFooterStatus("Đã đóng \(effectiveModel).", isError: false)
                    }
                    self.refreshDevicesAsync(force: true)
                }
            }

            do {
                self.procLock.lock()
                self.activeScrcpy[effectiveSerial] = (proc: process, mode: mode)
                self.procLock.unlock()

                try process.run()
                DispatchQueue.main.async {
                    self.setFooterStatus("Đang điều khiển \(effectiveModel) (\(modeTitle)).", isError: false)
                    self.refreshDevicesAsync(force: true)
                }
            } catch {
                self.procLock.lock()
                self.activeScrcpy.removeValue(forKey: effectiveSerial)
                self.procLock.unlock()
                DispatchQueue.main.async {
                    self.setFooterStatus("Không khởi chạy được scrcpy: \(error.localizedDescription)", isError: true)
                    self.refreshDevicesAsync(force: true)
                }
            }
        }
    }

    private func setFooterStatus(_ text: String, isError: Bool) {
        statusLabel?.toolTip = text
        statusLabel?.stringValue = GapGatewayClient.singleLineTruncated(text, maxLength: 160)
        statusLabel?.textColor = isError ? .systemRed : .secondaryLabelColor
    }

    private func runAutoConnect(target: String) {
        if cliMode == "multicast" {
            startContinuity()
            DispatchQueue.main.async { [weak self] in
                self?.onWatchMulticastClicked()
            }
            return
        }
        startContinuity()
        startClipboardMonitor()
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            _ = runCommand(adbPath, ["start-server"])
            _ = runCommand(adbPath, ["connect", target])
            let devices = self.scanner.scan(activeModes: [:])
            let parsed = splitHostPort(target)
            let ip = parsed?.host ?? target
            let port = (parsed?.port ?? 0) > 0 ? (parsed?.port ?? 5555) : 5555
            let dev = devices.first(where: { $0.wifiTarget == target || $0.ip == ip })
                ?? DisplayDevice(
                    serial: "",
                    model: "Android (\(ip))",
                    androidVersion: "",
                    hardware: "",
                    ip: ip,
                    port: port,
                    usbTarget: nil,
                    wifiTarget: target,
                    wifiNeedsConnect: false,
                    wifiTransport: .tcpip,
                    lastSeen: "",
                    pairedVia: "Direct",
                    isSaved: false,
                    activeMode: nil
                )
            let prefs = self.store.load().preferences
            let transportMode: MirrorTransportMode = {
                switch self.cliMode?.lowercased() {
                case "tcp", "wifi-full", "wififull": return .tcpWifiLocalStream
                case "usb": return .usbLocalStream
                default: return .udpWifi
                }
            }()
            DispatchQueue.main.async {
                let ctrl = UDPMirrorWindowController(
                    device: dev,
                    adbTarget: target,
                    prefs: prefs,
                    transportMode: transportMode,
                    store: self.store
                )
                self.autoConnectController = ctrl
                self.procLock.lock()
                self.activeUDP[dev.serial] = ctrl
                self.procLock.unlock()
                ctrl.onClosed = { [weak self] serial in
                    self?.procLock.lock()
                    self?.activeUDP.removeValue(forKey: serial)
                    self?.procLock.unlock()
                    self?.autoConnectController = nil
                    NSApp.terminate(nil)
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
                ctrl.onForwardDroppedFilesToContinuity = { [weak self] urls, devIP in
                    guard let self, let cp = self.continuity else { return false }
                    let peers = cp.getPeers()
                    guard let peer = peers.first(where: { $0.ip == devIP }) ?? peers.first(where: { $0.os.lowercased() == "android" }) else {
                        return false
                    }
                    DispatchQueue.global(qos: .userInitiated).async {
                        for u in urls { try? cp.sendFile(to: peer, fileURL: u) }
                    }
                    return true
                }
                ctrl.onForwardDroppedImageToContinuity = { [weak self] pngData, w, h, devIP in
                    guard let self, let cp = self.continuity else { return false }
                    let peers = cp.getPeers()
                    guard let peer = peers.first(where: { $0.ip == devIP }) ?? peers.first(where: { $0.os.lowercased() == "android" }) else {
                        return false
                    }
                    DispatchQueue.global(qos: .userInitiated).async {
                        try? cp.sendImageClipboard(to: peer, pngData: pngData, width: w, height: h)
                    }
                    return true
                }
                ctrl.onSendSecureUiAction = { [weak self] devIP, action, nodeId, nx, ny, submit, globalAction, secret in
                    guard let self, let cp = self.continuity else { return }
                    let peers = cp.getPeers()
                    let match = peers.first(where: { !$0.ip.isEmpty && !devIP.isEmpty && $0.ip == devIP })
                        ?? peers.first(where: { $0.role.lowercased() == "agent" })
                        ?? peers.first(where: { $0.os.lowercased() == "android" })
                    let targetIP = match?.ip ?? devIP
                    let targetPort = match?.tcpPort ?? ContinuityPeer.defaultPort
                    guard !targetIP.isEmpty, targetIP != "127.0.0.1" else { return }
                    DispatchQueue.global(qos: .userInitiated).async {
                        try? cp.sendSecureUiAction(
                            toIP: targetIP,
                            port: targetPort,
                            action: action,
                            nodeId: nodeId,
                            nx: nx,
                            ny: ny,
                            submit: submit,
                            globalAction: globalAction,
                            secretText: secret
                        )
                    }
                }
                if let qa = self.qaPanel {
                    ctrl.onControlReady = { [weak ctrl] in
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) {
                            ctrl?.triggerQAAction(qa)
                        }
                    }
                }
                _ = ctrl.start()
                NSApp.activate(ignoringOtherApps: true)
            }
        }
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
                                let psList = runCommand(adbPath, ["-s", adbTarget, "shell", "ps -Af | grep '[u]dp-mirror-server-swift\\.jar' || true"]).output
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
            guard runProtocolV6Check() else {
                fputs("ERROR: v6.0 wire protocol (UDPH/UDPB/Cmds26-30) check failed\n", stderr)
                exit(1)
            }
            guard runProtocolV7Check() else {
                fputs("ERROR: v7.0 wire protocol (HEVC/RS-FEC/Gamepad/Prefs) check failed\n", stderr)
                exit(1)
            }
            var staleCandlePrefs = MirrorPreferences.default
            staleCandlePrefs.gapS1Provider = "laya_candle"
            staleCandlePrefs.gapS1Model = "f16"
            staleCandlePrefs.gapS1ApiKeyEnv = "LAYA_API_KEY"
            let staleCandleArgs = GapSidecarManager.buildServeArgs(prefs: staleCandlePrefs)
            guard GapLlmProviderPreset.allPresets.count == 9,
                  GapS1ProviderPreset.allPresets.count == 7,
                  GapS1ProviderPreset.canonicalId("ollama") == "ollama_local",
                  GapS1ProviderPreset.canonicalId("ollama-cloud") == "ollama_cloud",
                  !staleCandleArgs.contains("--s1-key-env"),
                  !staleCandleArgs.contains("--s1-endpoint"),
                  !staleCandleArgs.contains("f16"),
                  GapLlmProviderPreset.canonicalId("llmlite") == "litellm",
                  GapLlmProviderPreset.canonicalId("9routers") == "9router",
                  let a2aTestBody = GapGatewayClient.buildA2aSendMessagePayload(prompt: "kiểm tra pin", safetyProfile: .strict),
                  let a2aStr = String(data: a2aTestBody, encoding: .utf8),
                  a2aStr.contains("SendMessage"),
                  a2aStr.contains("Strict") else {
                fputs("ERROR: GAP A2A / Dual-Brain presets check failed\n", stderr)
                exit(1)
            }
            let tmpSecUrl = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("omni-cute-swift-gap-sec-\(ProcessInfo.processInfo.processIdentifier).json")
            let testSec = GapSecretStore.Secrets(llmApiKey: "test-llm-sec", s1ApiKey: "test-s1-sec")
            guard !testSec.description.contains("test-llm-sec"),
                  GapSecretStore.save(testSec, to: tmpSecUrl),
                  GapSecretStore.load(from: tmpSecUrl) == testSec else {
                try? FileManager.default.removeItem(at: tmpSecUrl)
                fputs("ERROR: GapSecretStore round-trip check failed\n", stderr)
                exit(1)
            }
            try? FileManager.default.removeItem(at: tmpSecUrl)
            guard runContinuityLoopbackCheck() else {
                fputs("ERROR: Continuity PXDR v2 loopback check failed\n", stderr)
                exit(1)
            }
            guard runAdbTlsTargetCheck() else {
                fputs("ERROR: IPv4/IPv6 ADB TLS target format/parse check failed\n", stderr)
                exit(1)
            }
            guard runSvgIconsCheck() else {
                fputs("ERROR: SvgIcons vector icon check failed\n", stderr)
                exit(1)
            }
            guard verifyLanRelaySelfTest() else {
                fputs("ERROR: LanRelayServer self-check failed\n", stderr)
                exit(1)
            }
            do {
                // 1. Long A2A summary sanitization & capping (no raw 3000-char multiline payload in footer)
                let longNotifPayload = Array(repeating: "<gap:untrusted source=\"android:notif\">app=Google | title=Msg\nline2</gap:untrusted>", count: 40).joined(separator: "; ")
                let mockA2aJson: [String: Any] = [
                    "result": [
                        "task": [
                            "status": [
                                "state": "TASK_STATE_COMPLETED",
                                "message": [
                                    "parts": [["text": longNotifPayload]]
                                ]
                            ]
                        ]
                    ]
                ]
                let mockData = (try? JSONSerialization.data(withJSONObject: mockA2aJson, options: [])) ?? Data()
                let cappedSummary = GapGatewayClient.extractSummary(from: mockData, status: 200, endpoint: "/a2a")
                guard !cappedSummary.isEmpty,
                      !cappedSummary.contains("\n"),
                      cappedSummary.count <= 145 else {
                    fputs("ERROR: GapGatewayClient.extractSummary cap check failed (len=\(cappedSummary.count))\n", stderr)
                    exit(1)
                }

                // 2. Shared footer + GapAgentPanelView must NOT explode horizontally beyond 640px min window
                let testWin = NSWindow(
                    contentRect: NSRect(x: 0, y: 0, width: 640, height: 540),
                    styleMask: [.titled, .closable, .miniaturizable, .resizable],
                    backing: .buffered,
                    defer: false
                )
                let testRoot = NSView(frame: NSRect(x: 0, y: 0, width: 640, height: 540))
                testWin.contentView = testRoot
                let gapPanel = GapAgentPanelView(prefs: MirrorPreferences.default, secrets: GapSecretStore.Secrets())
                let footerStatus = NSTextField(labelWithString: GapGatewayClient.singleLineTruncated(longNotifPayload, maxLength: 160))
                footerStatus.font = NSFont.systemFont(ofSize: 11.5)
                configureTruncatingSingleLine(footerStatus, toolTip: longNotifPayload)
                footerStatus.translatesAutoresizingMaskIntoConstraints = false
                testRoot.addSubview(gapPanel)
                testRoot.addSubview(footerStatus)
                NSLayoutConstraint.activate([
                    gapPanel.topAnchor.constraint(equalTo: testRoot.topAnchor, constant: 12),
                    gapPanel.leadingAnchor.constraint(equalTo: testRoot.leadingAnchor, constant: 20),
                    gapPanel.trailingAnchor.constraint(equalTo: testRoot.trailingAnchor, constant: -20),
                    gapPanel.bottomAnchor.constraint(equalTo: footerStatus.topAnchor, constant: -10),
                    footerStatus.leadingAnchor.constraint(equalTo: testRoot.leadingAnchor, constant: 20),
                    footerStatus.trailingAnchor.constraint(equalTo: testRoot.trailingAnchor, constant: -20),
                    footerStatus.bottomAnchor.constraint(equalTo: testRoot.bottomAnchor, constant: -12),
                    footerStatus.heightAnchor.constraint(lessThanOrEqualToConstant: 18),
                ])

                // Test runningManaged + OpenRouter auth shown + huge raw payload directly assigned
                gapPanel.updateSidecarState(.runningManaged)
                gapPanel.debugSelectLlmPreset(id: "openrouter")
                footerStatus.stringValue = longNotifPayload
                testWin.layoutIfNeeded()
                testRoot.layoutSubtreeIfNeeded()
                let fitMinW = ceil(testRoot.fittingSize.width)
                let winActualW = ceil(testWin.frame.width)
                let footerH = ceil(footerStatus.frame.height)
                guard fitMinW <= 640, winActualW <= 640, footerH <= 18 else {
                    fputs("ERROR: GapAgentPanelView + long footer overflowed 640px min width or 18px height (fitW=\(fitMinW), winW=\(winActualW), footerH=\(footerH))\n", stderr)
                    exit(1)
                }
                footerStatus.stringValue = GapGatewayClient.singleLineTruncated(longNotifPayload, maxLength: 160)

                // 3. Output console wraps long unbroken tokens within viewport
                let unbrokenJson = "{\"payload\":\"" + String(repeating: "x", count: 1500) + "\"}"
                gapPanel.appendExternalLog(title: "Long Wrap Test", body: unbrokenJson)
                testWin.setContentSize(NSSize(width: 710, height: 620))
                testWin.layoutIfNeeded()
                testRoot.layoutSubtreeIfNeeded()
                gapPanel.debugSyncSplitAfterBoundsChange()
                testWin.layoutIfNeeded()
                let scrollW = gapPanel.debugOutputScrollWidth
                let containerW = gapPanel.debugOutputContainerWidth
                guard scrollW > 100, containerW <= scrollW + 2.0 else {
                    fputs("ERROR: GapAgentPanelView outputTextView wrapping failed (scrollW=\(scrollW), containerW=\(containerW))\n", stderr)
                    exit(1)
                }

                // 4. Console resize + shrink safety + toggle expand
                let hSmall = gapPanel.debugConsoleCardHeight
                testWin.setContentSize(NSSize(width: 710, height: 920))
                testWin.layoutIfNeeded()
                testRoot.layoutSubtreeIfNeeded()
                gapPanel.debugSyncSplitAfterBoundsChange()
                testWin.layoutIfNeeded()
                let hTall = gapPanel.debugConsoleCardHeight
                guard hSmall >= 120, hTall >= hSmall + 200 else {
                    fputs("ERROR: GapAgentPanelView console resize check failed (hSmall=\(hSmall), hTall=\(hTall), topH=\(ceil(gapPanel.frame.height)))\n", stderr)
                    exit(1)
                }
                gapPanel.debugToggleExpandConsole()
                testWin.layoutIfNeeded()
                testRoot.layoutSubtreeIfNeeded()
                let hExpanded = gapPanel.debugConsoleCardHeight
                guard hExpanded > hTall else {
                    fputs("ERROR: GapAgentPanelView console expand check failed (hTall=\(hTall), hExpanded=\(hExpanded))\n", stderr)
                    exit(1)
                }
                testWin.setContentSize(NSSize(width: 640, height: 540))
                testWin.layoutIfNeeded()
                testRoot.layoutSubtreeIfNeeded()
                gapPanel.debugSyncSplitAfterBoundsChange()
                testWin.layoutIfNeeded()
                let hShrunk = gapPanel.debugConsoleCardHeight
                guard hShrunk >= 120 else {
                    fputs("ERROR: GapAgentPanelView shrink floor check failed (hShrunk=\(hShrunk))\n", stderr)
                    exit(1)
                }
                testWin.close()
            }
            let store = HistoryStore()
            let history = store.load()
            print("OK: omni-cute v7.1 verified (QR 280x280, Cauchy RS-FEC + LMAX 16-slot XOR FEC OK, sequence-gap IDR gate OK, LMAX input conflation OK, video-rect 4-angle mapping OK, IMA-ADPCM/AudioRing OK, Wire v4.0-v6.0 OK, Aeron v5.0/v7.0 HEVC/DSCP/Relay OK, GAP A2A/GQL OK, Continuity PXDR v2 loopback OK, ORLY v1 LAN Relay OK, SvgIcons \(SvgIcons.allNames.count) OK, \(history.devices.count) saved device(s))")
            exit(0)
        }

        func argValue(_ name: String) -> String? {
            let prefix = "\(name)="
            if let eqArg = args.first(where: { $0.hasPrefix(prefix) }) {
                return String(eqArg.dropFirst(prefix.count))
            }
            if let idx = args.firstIndex(of: name), idx + 1 < args.count {
                return args[idx + 1]
            }
            return nil
        }

        let qrMode = args.contains("--qr")
        let pairOnly = args.contains("--pair-only")
        let reportPath = argValue("--self-test-live")
        let autoConnectTarget = argValue("--connect")
        let cliMode = argValue("--mode")
        let qaPanel = argValue("--qa-panel")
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
            autoConnectTarget: autoConnectTarget,
            cliMode: cliMode,
            qaPanel: qaPanel,
            interopPort: interopPort,
            interopOutPath: interopOutPath
        )
        delegateRef = del
        app.delegate = del
        app.run()
    }
}
