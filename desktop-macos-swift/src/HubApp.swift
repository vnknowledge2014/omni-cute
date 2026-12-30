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

private final class OmniAdbStatusPill: NSControl {
    private(set) var currentTitle: String = "Rust UDS"
    private var dotColor: NSColor = OmniTheme.accentBlue
    private var pillTextColor: NSColor = OmniTheme.accentBlue
    private var pillFillColor: NSColor = OmniTheme.accentBlue.withAlphaComponent(0.15)
    private var pillBorderColor: NSColor = OmniTheme.accentBlue.withAlphaComponent(0.40)
    private var isHovered = false
    private var isPressed = false
    private var trackingArea: NSTrackingArea?

    override var mouseDownCanMoveWindow: Bool { false }

    init(target: AnyObject? = nil, action: Selector? = nil) {
        super.init(frame: .zero)
        self.target = target
        self.action = action
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false
        setAccessibilityRole(.button)
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .vertical)
        update(snapshot: .initialPlaceholder)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func update(snapshot: AdbControlPlaneSnapshot) {
        let mode = snapshot.effectiveMode
        currentTitle = snapshot.headerPillTitle
        switch mode {
        case .rustNative:
            dotColor = OmniTheme.accentGreen
            pillTextColor = OmniTheme.accentGreen
            pillFillColor = OmniTheme.accentGreen.withAlphaComponent(0.14)
            pillBorderColor = OmniTheme.accentGreen.withAlphaComponent(0.38)
        case .hybridAndroidStudio:
            dotColor = OmniTheme.accentOrange
            pillTextColor = OmniTheme.accentOrange
            pillFillColor = OmniTheme.accentOrange.withAlphaComponent(0.15)
            pillBorderColor = OmniTheme.accentOrange.withAlphaComponent(0.40)
        case .rustUdsOnly, .unknown:
            dotColor = OmniTheme.accentBlue
            pillTextColor = OmniTheme.accentBlue
            pillFillColor = OmniTheme.accentBlue.withAlphaComponent(0.15)
            pillBorderColor = OmniTheme.accentBlue.withAlphaComponent(0.40)
        }
        toolTip = "\(currentTitle) • UDS: \(snapshot.udsPath) • Cedar: \(snapshot.cedarProfile) — Bấm để mở Native Rust ADB Control-Plane"
        setAccessibilityLabel(currentTitle)
        invalidateIntrinsicContentSize()
        needsDisplay = true
    }

    private var textFont: NSFont {
        NSFont.systemFont(ofSize: 10, weight: .semibold)
    }

    override var intrinsicContentSize: NSSize {
        let textW = ceil((currentTitle as NSString).size(withAttributes: [.font: textFont]).width)
        return NSSize(width: ceil(8.0 + 6.5 + 5.0 + textW + 8.0), height: 20.0)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea { removeTrackingArea(trackingArea) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        isPressed = false
        needsDisplay = true
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        guard isEnabled else { return }
        isPressed = true
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        guard isEnabled else { return }
        let inside = bounds.contains(convert(event.locationInWindow, from: nil))
        if inside != isPressed {
            isPressed = inside
            needsDisplay = true
        }
    }

    override func mouseUp(with event: NSEvent) {
        let shouldFire = isEnabled && isPressed && bounds.contains(convert(event.locationInWindow, from: nil))
        isPressed = false
        needsDisplay = true
        if shouldFire, let action {
            sendAction(action, to: target)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let rect = bounds.insetBy(dx: 0.5, dy: 0.5)
        let path = NSBezierPath(roundedRect: rect, xRadius: 10.0, yRadius: 10.0)
        let fill = isPressed
            ? pillFillColor.withAlphaComponent(min(0.32, pillFillColor.alphaComponent + 0.12))
            : (isHovered ? pillFillColor.withAlphaComponent(min(0.26, pillFillColor.alphaComponent + 0.08)) : pillFillColor)
        fill.setFill()
        path.fill()
        path.lineWidth = 1.0
        pillBorderColor.setStroke()
        path.stroke()

        let dotSize: CGFloat = 6.5
        let dotRect = NSRect(
            x: bounds.minX + 8.0,
            y: round(bounds.midY - dotSize * 0.5),
            width: dotSize,
            height: dotSize
        )
        dotColor.setFill()
        NSBezierPath(ovalIn: dotRect).fill()

        let attrs: [NSAttributedString.Key: Any] = [
            .font: textFont,
            .foregroundColor: pillTextColor,
        ]
        let tSize = (currentTitle as NSString).size(withAttributes: attrs)
        let tx = dotRect.maxX + 5.0
        let ty = round(bounds.midY - tSize.height * 0.5)
        (currentTitle as NSString).draw(at: NSPoint(x: tx, y: ty), withAttributes: attrs)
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
    private var titleLabel: NSTextField!
    private var actionStack: NSStackView!

    var debugTitleLabelWidth: CGFloat { titleLabel?.frame.width ?? 0 }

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
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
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
        if let hit = hitTest(pt), (hit is NSButton || hit is OmniButton || hit.isDescendant(of: actionStack)) {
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
        layer?.backgroundColor = (isHovered ? OmniTheme.bgCardHover : OmniTheme.bgCard).cgColor
        if isReadyForSelectedMode() {
            layer?.borderColor = OmniTheme.borderOnline.cgColor
        } else if device.isOnline {
            layer?.borderColor = OmniTheme.borderWarn.cgColor
        } else {
            layer?.borderColor = OmniTheme.borderSubtle.cgColor
        }
    }

    private func setupUI() {
        wantsLayer = true
        layer?.cornerRadius = 10
        layer?.borderWidth = 1
        translatesAutoresizingMaskIntoConstraints = false
        updateAppearance()

        let usbReady = (device.usbTarget != nil)
        let wifiReady = (device.wifiTarget != nil)
        let anyReady = (selectedMode == .usb) ? usbReady : (wifiReady || usbReady)
        let usbMissingInUsbMode = (selectedMode == .usb && !usbReady)

        let icoColor: NSColor = anyReady ? OmniTheme.accentGreen : (usbMissingInUsbMode ? OmniTheme.accentOrange : OmniTheme.textTertiary)
        let phoneBox = NSView()
        phoneBox.wantsLayer = true
        phoneBox.layer?.backgroundColor = OmniTheme.bgCardHover.cgColor
        phoneBox.layer?.cornerRadius = 8
        phoneBox.translatesAutoresizingMaskIntoConstraints = false

        let phoneIcon = NSImageView()
        phoneIcon.image = SvgIcons.image("smartphone", size: 18, tint: icoColor)
        phoneIcon.translatesAutoresizingMaskIntoConstraints = false
        phoneBox.addSubview(phoneIcon)

        titleLabel = NSTextField(labelWithString: device.model)
        titleLabel.font = NSFont.systemFont(ofSize: 13.5, weight: .semibold)
        titleLabel.textColor = OmniTheme.textPrimary
        titleLabel.usesSingleLineMode = true
        titleLabel.maximumNumberOfLines = 1
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.cell?.truncatesLastVisibleLine = true
        titleLabel.toolTip = device.model
        titleLabel.setContentCompressionResistancePriority(.init(rawValue: 249), for: .horizontal)
        titleLabel.setContentHuggingPriority(.defaultHigh, for: .horizontal)

        var badges: [NSView] = []
        if usbMissingInUsbMode {
            badges.append(OmniPillBadge(
                text: "Chưa cắm cáp USB",
                textColor: OmniTheme.accentOrange,
                bgColor: OmniTheme.accentOrange.withAlphaComponent(0.14),
                toolTip: "Chưa cắm cáp USB"
            ))
        } else if wifiReady {
            badges.append(OmniPillBadge(
                dotColor: OmniTheme.accentGreen,
                text: "Online",
                textColor: OmniTheme.accentGreen,
                bgColor: OmniTheme.accentGreen.withAlphaComponent(0.12)
            ))
        } else if usbReady {
            badges.append(OmniPillBadge(
                dotColor: OmniTheme.accentBlue,
                text: "USB",
                textColor: OmniTheme.accentBlue,
                bgColor: OmniTheme.accentBlue.withAlphaComponent(0.13),
                toolTip: "Đang cắm cáp USB"
            ))
        } else {
            badges.append(OmniPillBadge(
                dotColor: OmniTheme.textTertiary,
                text: "Offline",
                textColor: OmniTheme.textSecondary,
                bgColor: OmniTheme.bgCardHover
            ))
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
            badges.append(OmniPillBadge(
                icon: active.iconName,
                text: activeText,
                textColor: OmniTheme.accentBlue,
                bgColor: OmniTheme.accentBlue.withAlphaComponent(0.14),
                toolTip: activeTip
            ))
        }

        let topRow = NSStackView(views: [titleLabel] + badges + [makeFlexibleSpacer()])
        topRow.orientation = .horizontal
        topRow.alignment = .centerY
        topRow.spacing = 6
        topRow.setContentHuggingPriority(.defaultLow, for: .horizontal)
        topRow.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        var meta: [String] = []
        if !device.androidVersion.isEmpty { meta.append("Android \(device.androidVersion)") }
        if !device.ip.isEmpty {
            meta.append(device.port > 0 ? formatAdbTarget(host: device.ip, port: device.port) : device.ip)
        }
        if !device.serial.isEmpty { meta.append(device.serial) }
        if !device.lastSeen.isEmpty {
            let rel = formatRelativeOrShortDate(device.lastSeen)
            if !rel.isEmpty { meta.append("Lần cuối: \(rel)") }
        }

        let metaJoined = meta.joined(separator: " • ")
        let subLabel = NSTextField(labelWithString: metaJoined)
        subLabel.font = NSFont.systemFont(ofSize: 11)
        subLabel.textColor = OmniTheme.textSecondary
        configureTruncatingSingleLine(subLabel, toolTip: metaJoined)

        let infoStack = NSStackView(views: [topRow, subLabel])
        infoStack.orientation = .vertical
        infoStack.alignment = .width
        infoStack.spacing = 3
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
                if usbReady {
                    primaryTitle = "Điều khiển"
                    primaryAccent = true
                } else {
                    primaryTitle = "Cần cáp USB"
                    primaryAccent = false
                }
            case .udp, .scrcpy:
                if wifiReady {
                    primaryTitle = "Điều khiển"
                    primaryAccent = true
                } else if usbReady {
                    primaryTitle = "Bật Wi-Fi"
                    primaryAccent = true
                } else {
                    primaryTitle = "Điều khiển"
                    primaryAccent = false
                }
            }
        }

        let canPrimaryClick = !device.isMirroring && ((selectedMode == .usb) ? usbReady : (wifiReady || usbReady || !device.ip.isEmpty))
        let ctrlBtn = OmniButton.text(
            primaryTitle,
            height: 26,
            fontSize: 12,
            accentBlue: primaryAccent && canPrimaryClick,
            minWidth: 86,
            target: self,
            action: #selector(onPrimaryBtn)
        )
        ctrlBtn.isEnabled = canPrimaryClick
        buttons.append(ctrlBtn)

        if usbReady && !wifiReady {
            let wifiBtn = OmniButton.text(
                "Bật Wi-Fi",
                height: 26,
                fontSize: 11.5,
                accentBlue: false,
                minWidth: 70,
                toolTip: "Mở ADB TCP :5555 qua cáp USB",
                target: self,
                action: #selector(onTcpipBtn)
            )
            buttons.append(wifiBtn)
        }

        if device.isSaved {
            let delBtn = OmniButton.iconOnly(
                "trash-2",
                iconTint: OmniTheme.textSecondary,
                size: 26,
                toolTip: "Xóa thiết bị khỏi lịch sử",
                target: self,
                action: #selector(onDeleteBtn)
            )
            buttons.append(delBtn)
        }

        actionStack = NSStackView(views: buttons)
        actionStack.orientation = .horizontal
        actionStack.alignment = .centerY
        actionStack.spacing = 5
        actionStack.setContentHuggingPriority(.required, for: .horizontal)
        actionStack.setContentCompressionResistancePriority(.required, for: .horizontal)
        actionStack.translatesAutoresizingMaskIntoConstraints = false

        addSubview(phoneBox)
        addSubview(infoStack)
        addSubview(actionStack)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(greaterThanOrEqualToConstant: 60),

            phoneBox.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            phoneBox.centerYAnchor.constraint(equalTo: centerYAnchor),
            phoneBox.widthAnchor.constraint(equalToConstant: 30),
            phoneBox.heightAnchor.constraint(equalToConstant: 30),

            phoneIcon.centerXAnchor.constraint(equalTo: phoneBox.centerXAnchor),
            phoneIcon.centerYAnchor.constraint(equalTo: phoneBox.centerYAnchor),
            phoneIcon.widthAnchor.constraint(equalToConstant: 18),
            phoneIcon.heightAnchor.constraint(equalToConstant: 18),

            infoStack.leadingAnchor.constraint(equalTo: phoneBox.trailingAnchor, constant: 10),
            infoStack.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 10),
            infoStack.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor, constant: -10),
            infoStack.centerYAnchor.constraint(equalTo: centerYAnchor),
            infoStack.trailingAnchor.constraint(lessThanOrEqualTo: actionStack.leadingAnchor, constant: -12),

            actionStack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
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

private final class FleetGridTileView: OmniCardView {
    private let device: DisplayDevice
    private let selectedMode: ConnectionMode
    private let onPrimary: (DisplayDevice) -> Void
    private let onLaunchSpecificMode: (DisplayDevice, ConnectionMode) -> Void
    private let onTcpip: (DisplayDevice) -> Void
    private let onDelete: (DisplayDevice) -> Void
    private var btnRow: NSStackView!

    init(
        device: DisplayDevice,
        selectedMode: ConnectionMode,
        onPrimary: @escaping (DisplayDevice) -> Void,
        onLaunchSpecificMode: @escaping (DisplayDevice, ConnectionMode) -> Void,
        onTcpip: @escaping (DisplayDevice) -> Void,
        onDelete: @escaping (DisplayDevice) -> Void
    ) {
        self.device = device
        self.selectedMode = selectedMode
        self.onPrimary = onPrimary
        self.onLaunchSpecificMode = onLaunchSpecificMode
        self.onTcpip = onTcpip
        self.onDelete = onDelete
        let usbReady = (device.usbTarget != nil)
        let wifiReady = (device.wifiTarget != nil)
        let anyReady = (selectedMode == .usb) ? usbReady : (wifiReady || usbReady)
        let stroke = anyReady ? OmniTheme.borderOnline : (device.isOnline ? OmniTheme.borderWarn : OmniTheme.borderSubtle)
        super.init(cornerRadius: 10, fill: OmniTheme.bgCard, stroke: stroke)
        setupTile(usbReady: usbReady, wifiReady: wifiReady, anyReady: anyReady)
        setupMenu(usbReady: usbReady)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if let hit = hitTest(pt), (hit is OmniButton || hit.isDescendant(of: btnRow)) {
            super.mouseDown(with: event)
            return
        }
        onPrimary(device)
    }

    private func setupTile(usbReady: Bool, wifiReady: Bool, anyReady: Bool) {
        let dotCol: NSColor = anyReady ? OmniTheme.accentGreen : ((selectedMode == .usb && !usbReady) ? OmniTheme.accentOrange : OmniTheme.textTertiary)
        let dotView = NSImageView(image: SvgIcons.dotImage(color: dotCol, size: 7))
        dotView.translatesAutoresizingMaskIntoConstraints = false
        dotView.widthAnchor.constraint(equalToConstant: 8).isActive = true
        dotView.heightAnchor.constraint(equalToConstant: 8).isActive = true

        let nameLbl = NSTextField(labelWithString: device.model)
        nameLbl.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
        nameLbl.textColor = OmniTheme.textPrimary
        configureTruncatingSingleLine(nameLbl, toolTip: device.model)

        let titleRow = NSStackView(views: [dotView, nameLbl])
        titleRow.orientation = .horizontal
        titleRow.alignment = .centerY
        titleRow.spacing = 6

        var meta = !device.ip.isEmpty ? (device.port > 0 ? formatAdbTarget(host: device.ip, port: device.port) : device.ip) : (!device.serial.isEmpty ? device.serial : "USB Device")
        if !device.androidVersion.isEmpty {
            meta += " • Android \(device.androidVersion)"
        }
        let metaLbl = NSTextField(labelWithString: meta)
        metaLbl.font = NSFont.systemFont(ofSize: 10.5)
        metaLbl.textColor = OmniTheme.textSecondary
        configureTruncatingSingleLine(metaLbl, toolTip: meta)

        let canConnect = !device.isMirroring && ((selectedMode == .usb) ? usbReady : wifiReady)
        let primaryHL = (selectedMode == .usb) ? usbReady : wifiReady
        let mirrorBtn = OmniButton.text("Mirror", height: 24, fontSize: 11.5, accentBlue: primaryHL, minWidth: 70, target: self, action: #selector(onPrimaryBtn))
        mirrorBtn.isEnabled = canConnect || (usbReady && selectedMode != .usb)

        var btns: [NSView] = [mirrorBtn]
        if usbReady && !wifiReady {
            btns.append(OmniButton.text("Wi-Fi", height: 24, fontSize: 11, accentBlue: false, minWidth: 52, target: self, action: #selector(onTcpipBtn)))
        }
        if device.isSaved {
            btns.append(OmniButton.iconOnly("trash-2", iconTint: OmniTheme.textSecondary, size: 24, toolTip: "Xóa", target: self, action: #selector(onDeleteBtn)))
        }
        btnRow = NSStackView(views: btns + [makeFlexibleSpacer()])
        btnRow.orientation = .horizontal
        btnRow.alignment = .centerY
        btnRow.spacing = 5

        let col = NSStackView(views: [titleRow, metaLbl, btnRow])
        col.orientation = .vertical
        col.alignment = .width
        col.spacing = 5
        col.translatesAutoresizingMaskIntoConstraints = false
        addSubview(col)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 100),
            col.topAnchor.constraint(equalTo: topAnchor, constant: 10),
            col.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor, constant: -9),
            col.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            col.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
        ])
    }

    private func setupMenu(usbReady: Bool) {
        let menu = NSMenu()
        let openItem = NSMenuItem(title: "Điều khiển ngay", action: #selector(onPrimaryBtn), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)
        if usbReady {
            let wifiItem = NSMenuItem(title: "Bật Wi-Fi ADB (:5555)", action: #selector(onTcpipBtn), keyEquivalent: "")
            wifiItem.target = self
            menu.addItem(wifiItem)
        }
        if device.isSaved {
            let delItem = NSMenuItem(title: "Xóa khỏi danh sách", action: #selector(onDeleteBtn), keyEquivalent: "")
            delItem.target = self
            menu.addItem(delItem)
        }
        self.menu = menu
    }

    @objc private func onPrimaryBtn() { onPrimary(device) }
    @objc private func onTcpipBtn() { onTcpip(device) }
    @objc private func onDeleteBtn() { onDelete(device) }
}

private final class OmniDropDropCardView: OmniCardView {
    var onFilesDropped: (([URL]) -> Void)?

    init() {
        super.init(cornerRadius: 10, fill: OmniTheme.bgCard, stroke: OmniTheme.borderSubtle)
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
        layer?.borderWidth = 1.5
        layer?.borderColor = OmniTheme.accentBlue.cgColor
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        layer?.borderWidth = 1
        layer?.borderColor = OmniTheme.borderSubtle.cgColor
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        layer?.borderWidth = 1
        layer?.borderColor = OmniTheme.borderSubtle.cgColor
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        layer?.borderWidth = 1
        layer?.borderColor = OmniTheme.borderSubtle.cgColor
        guard let urls = extractURLs(from: sender), !urls.isEmpty else { return false }
        onFilesDropped?(urls)
        return true
    }
}

private final class HeadlessApplianceViewController: NSViewController {
    private let initialHost: String
    private let initialPort: Int
    private let initialToken: String
    private let fallbackSerial: String
    private let onPersist: (String, Int, String) -> Void

    private var hostField: NSTextField!
    private var portField: NSTextField!
    private var tokenField: NSSecureTextField!
    private var healthLabel: NSTextField!
    private var previewView: NSImageView!
    private var lensPopup: NSPopUpButton!
    private var torchCheck: NSButton!
    private var pmCheck: NSButton!
    private var dmCheck: NSButton!
    private var filesLabel: NSTextField!
    private var statusLabel: NSTextField!
    private var lastFiles: [ApplianceFileEntry] = []

    init(
        initialHost: String,
        initialPort: Int,
        initialToken: String,
        fallbackSerial: String,
        onPersist: @escaping (String, Int, String) -> Void
    ) {
        self.initialHost = initialHost
        self.initialPort = initialPort > 0 ? initialPort : PixelHardwareProfile.defaultAppliancePort
        self.initialToken = initialToken
        self.fallbackSerial = fallbackSerial
        self.onPersist = onPersist
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 540, height: 540))
        root.wantsLayer = true
        root.layer?.backgroundColor = OmniTheme.bgCard.cgColor
        self.view = root

        let scroll = NSScrollView()
        scroll.translatesAutoresizingMaskIntoConstraints = false
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        let doc = NSStackView()
        doc.orientation = .vertical
        doc.alignment = .leading
        doc.spacing = 8
        doc.edgeInsets = NSEdgeInsets(top: 14, left: 16, bottom: 14, right: 16)
        doc.translatesAutoresizingMaskIntoConstraints = false

        let title = NSTextField(labelWithString: "Headless / Zero-ADB Pixel Appliance Studio")
        title.font = .systemFont(ofSize: 14, weight: .semibold)
        title.textColor = OmniTheme.textPrimary
        doc.addArrangedSubview(title)

        hostField = NSTextField(string: initialHost)
        hostField.placeholderString = "192.168.1.196"
        portField = NSTextField(string: "\(initialPort)")
        tokenField = NSSecureTextField(string: initialToken)
        tokenField.placeholderString = "Owner Bearer Token (0600 secret)"
        let checkBtn = NSButton(title: "Kiểm tra", target: self, action: #selector(onCheckHealth))
        let rowHost = NSStackView(views: [NSTextField(labelWithString: "IP:"), hostField, NSTextField(labelWithString: "Port:"), portField, checkBtn])
        rowHost.orientation = .horizontal
        rowHost.spacing = 6
        hostField.widthAnchor.constraint(equalToConstant: 150).isActive = true
        portField.widthAnchor.constraint(equalToConstant: 56).isActive = true
        doc.addArrangedSubview(rowHost)

        let rowTok = NSStackView(views: [NSTextField(labelWithString: "Token:"), tokenField])
        rowTok.orientation = .horizontal
        rowTok.spacing = 6
        tokenField.widthAnchor.constraint(equalToConstant: 360).isActive = true
        doc.addArrangedSubview(rowTok)

        healthLabel = NSTextField(wrappingLabelWithString: "Nhấn 'Kiểm tra' để đọc hồ sơ Pixel, bậc quyền & Google Wallet.")
        healthLabel.font = .systemFont(ofSize: 11.5)
        healthLabel.textColor = OmniTheme.accentGreen
        doc.addArrangedSubview(healthLabel)

        let camTitle = NSTextField(labelWithString: "Camera2 Vlog Studio (Zero MediaProjection)")
        camTitle.font = .systemFont(ofSize: 12, weight: .semibold)
        camTitle.textColor = OmniTheme.textPrimary
        doc.addArrangedSubview(camTitle)

        previewView = NSImageView()
        previewView.imageScaling = .scaleProportionallyUpOrDown
        previewView.wantsLayer = true
        previewView.layer?.backgroundColor = NSColor.black.cgColor
        previewView.heightAnchor.constraint(equalToConstant: 170).isActive = true
        previewView.widthAnchor.constraint(equalToConstant: 480).isActive = true
        doc.addArrangedSubview(previewView)

        lensPopup = NSPopUpButton(frame: .zero, pullsDown: false)
        lensPopup.addItems(withTitles: ["back", "front", "wide", "tele"])
        torchCheck = NSButton(checkboxWithTitle: "Flash", target: nil, action: nil)
        let rowCam1 = NSStackView(views: [
            lensPopup,
            torchCheck,
            NSButton(title: "Viewfinder", target: self, action: #selector(onPreview)),
            NSButton(title: "Chụp ảnh", target: self, action: #selector(onPhoto)),
            NSButton(title: "Rung tìm máy", target: self, action: #selector(onHaptic)),
        ])
        rowCam1.orientation = .horizontal
        rowCam1.spacing = 6
        doc.addArrangedSubview(rowCam1)

        let rowCam2 = NSStackView(views: [
            NSButton(title: "Quay 1080p", target: self, action: #selector(onRec1080)),
            NSButton(title: "Quay 4K", target: self, action: #selector(onRec4k)),
            NSButton(title: "Dừng quay", target: self, action: #selector(onRecStop)),
            NSButton(title: "Làm mới tệp", target: self, action: #selector(onListFiles)),
            NSButton(title: "Tải tệp mới nhất", target: self, action: #selector(onDownloadLatest)),
        ])
        rowCam2.orientation = .horizontal
        rowCam2.spacing = 6
        doc.addArrangedSubview(rowCam2)

        filesLabel = NSTextField(wrappingLabelWithString: "Chưa tải danh sách tệp.")
        filesLabel.font = .monospacedSystemFont(ofSize: 10.5, weight: .regular)
        filesLabel.textColor = OmniTheme.textSecondary
        doc.addArrangedSubview(filesLabel)

        let provTitle = NSTextField(labelWithString: "Headless Provisioner 1-Chạm (ADB -> Giữ Google Wallet)")
        provTitle.font = .systemFont(ofSize: 12, weight: .semibold)
        provTitle.textColor = OmniTheme.textPrimary
        doc.addArrangedSubview(provTitle)

        pmCheck = NSButton(checkboxWithTitle: "PROJECT_MEDIA (A10–13)", target: nil, action: nil)
        pmCheck.state = .on
        dmCheck = NSButton(checkboxWithTitle: "Desktop Mode (DeX)", target: nil, action: nil)
        dmCheck.state = .on
        let rowProv = NSStackView(views: [
            pmCheck,
            dmCheck,
            NSButton(title: "Provision ADB 1-Chạm", target: self, action: #selector(onProvision)),
        ])
        rowProv.orientation = .horizontal
        rowProv.spacing = 8
        doc.addArrangedSubview(rowProv)

        let hwNote = NSTextField(wrappingLabelWithString: "Module Root (tùy chọn): headless-module/build/omni-cute-headless-magisk-ksu.zip • BMS/NTC + Ferrite NFC • fastboot oem off-mode-charge 0")
        hwNote.font = .systemFont(ofSize: 10.5)
        hwNote.textColor = OmniTheme.textSecondary
        doc.addArrangedSubview(hwNote)

        statusLabel = NSTextField(wrappingLabelWithString: "Sẵn sàng.")
        statusLabel.font = .monospacedSystemFont(ofSize: 10.5, weight: .regular)
        statusLabel.textColor = OmniTheme.accentBlue
        doc.addArrangedSubview(statusLabel)

        let clip = NSClipView()
        clip.drawsBackground = false
        clip.documentView = doc
        scroll.contentView = clip
        root.addSubview(scroll)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: root.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            scroll.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            doc.widthAnchor.constraint(equalTo: scroll.widthAnchor),
        ])
    }

    private func makeClient() -> ApplianceClient {
        let host = hostField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let port = Int(portField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)) ?? PixelHardwareProfile.defaultAppliancePort
        let tok = tokenField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        onPersist(host, port, tok)
        return ApplianceClient(host: host, port: port, token: tok)
    }

    @objc private func onCheckHealth() {
        statusLabel.stringValue = "Đang kiểm tra /api/v1/health..."
        makeClient().fetchHealth { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let h):
                    let name = h.profile?.marketingName ?? h.model ?? "Pixel"
                    let code = h.profile?.codename ?? "-"
                    let dp = (h.profile?.hasUsbCDpAltMode == true) ? "USB-C DP Alt Mode (DeX)" : "Virtual Display / DisplayLink"
                    let fp = (h.profile?.hasRearFingerprint == true) ? "Có" : "Không"
                    self.healthLabel.stringValue = "\(name) (\(code)) • \(h.privilegeTier ?? "?") • Wallet: \(h.googleWalletSafe == true ? "AN TOÀN" : "Root") • Pin: \(h.batteryPct ?? 0)% • \(dp) • Vân tay lưng: \(fp)"
                    self.statusLabel.stringValue = "Health OK."
                case .failure(let e):
                    self.statusLabel.stringValue = "Lỗi: \(e.localizedDescription)"
                }
            }
        }
    }

    @objc private func onPreview() {
        let lens = lensPopup.titleOfSelectedItem ?? "back"
        statusLabel.stringValue = "Đang lấy viewfinder..."
        makeClient().fetchPreviewImage(lens: lens) { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let img):
                    self.previewView.image = img
                    self.statusLabel.stringValue = "Viewfinder OK."
                case .failure(let e):
                    self.statusLabel.stringValue = "Lỗi viewfinder: \(e.localizedDescription)"
                }
            }
        }
    }

    @objc private func onPhoto() {
        runPost("/api/v1/camera/photo", ["lens": lensPopup.titleOfSelectedItem ?? "back", "torch": torchCheck.state == .on])
    }

    @objc private func onRec1080() {
        runPost("/api/v1/camera/record/start", ["lens": lensPopup.titleOfSelectedItem ?? "back", "width": 1920, "height": 1080, "fps": 30, "audio": true, "torch": torchCheck.state == .on])
    }

    @objc private func onRec4k() {
        runPost("/api/v1/camera/record/start", ["lens": lensPopup.titleOfSelectedItem ?? "back", "width": 3840, "height": 2160, "fps": 30, "bitrateMbps": 35, "audio": true, "torch": torchCheck.state == .on])
    }

    @objc private func onRecStop() {
        runPost("/api/v1/camera/record/stop", [:])
    }

    @objc private func onHaptic() {
        runPost("/api/v1/system/haptic", ["pattern": "locate"])
    }

    private func runPost(_ path: String, _ payload: [String: Any]) {
        statusLabel.stringValue = "Đang gọi \(path)..."
        makeClient().postJson(path: path, payload: payload) { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let txt): self.statusLabel.stringValue = txt
                case .failure(let e): self.statusLabel.stringValue = "Lỗi: \(e.localizedDescription)"
                }
            }
        }
    }

    @objc private func onListFiles() {
        statusLabel.stringValue = "Đang tải danh sách tệp..."
        makeClient().listFiles { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let list):
                    self.lastFiles = list
                    self.filesLabel.stringValue = list.isEmpty ? "Chưa có tệp quay/chụp." : list.prefix(6).map { "\($0.name) (\($0.sizeBytes / 1024) KB)" }.joined(separator: "\n")
                    self.statusLabel.stringValue = "Tìm thấy \(list.count) tệp."
                case .failure(let e):
                    self.statusLabel.stringValue = "Lỗi: \(e.localizedDescription)"
                }
            }
        }
    }

    @objc private func onDownloadLatest() {
        guard let first = lastFiles.first else {
            statusLabel.stringValue = "Hãy bấm 'Làm mới tệp' trước."
            return
        }
        statusLabel.stringValue = "Đang tải \(first.name)..."
        makeClient().downloadFile(name: first.name, toDir: ContinuityPeer.defaultDownloadDir()) { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let url): self.statusLabel.stringValue = "Đã tải về: \(url.path)"
                case .failure(let e): self.statusLabel.stringValue = "Lỗi tải: \(e.localizedDescription)"
                }
            }
        }
    }

    @objc private func onProvision() {
        let host = hostField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let serial = !fallbackSerial.isEmpty ? fallbackSerial : "\(host):5555"
        statusLabel.stringValue = "Đang Provision \(serial)..."
        HeadlessProvisioner.provisionViaHelper(
            serial: serial,
            grantProjectMedia: pmCheck.state == .on,
            enableDesktopMode: dmCheck.state == .on
        ) { [weak self] res in
            DispatchQueue.main.async {
                guard let self else { return }
                switch res {
                case .success(let out): self.statusLabel.stringValue = out
                case .failure(let e): self.statusLabel.stringValue = "Lỗi Provision: \(e.localizedDescription)"
                }
            }
        }
    }
}

private final class OEMGuidePopoverController: NSViewController {
    private var seg: OmniSegmentedBar!
    private var bodyLabel: NSTextField!

    override func loadView() {
        let root = OmniCanvasView(frame: NSRect(x: 0, y: 0, width: 420, height: 268))
        self.view = root

        let card = OmniCardView(cornerRadius: 12)
        root.addSubview(card)

        let titleLbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "book-open",
            text: "Hướng dẫn nhanh OEM (Android 10–16)",
            size: 14.5,
            font: NSFont.systemFont(ofSize: 13.5, weight: .bold),
            tint: OmniTheme.accentBlue,
            textColor: OmniTheme.textPrimary
        ))

        seg = OmniSegmentedBar(
            segments: [
                .init(icon: nil, title: "Android 14–16"),
                .init(icon: nil, title: "Xiaomi"),
                .init(icon: nil, title: "Oppo/Realme"),
                .init(icon: nil, title: "Samsung"),
            ],
            selected: 0,
            height: 26,
            fontSize: 11,
            target: self,
            action: #selector(onTabChanged)
        )

        bodyLabel = NSTextField(wrappingLabelWithString: "")
        bodyLabel.font = NSFont.systemFont(ofSize: 11.5)
        bodyLabel.textColor = OmniTheme.textPrimary

        let stack = NSStackView(views: [titleLbl, seg, bodyLabel])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(stack)

        NSLayoutConstraint.activate([
            card.topAnchor.constraint(equalTo: root.topAnchor, constant: 8),
            card.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -8),
            card.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 8),
            card.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -8),
            stack.topAnchor.constraint(equalTo: card.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -14),
            stack.widthAnchor.constraint(equalToConstant: 376),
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

private final class NotificationHubPopoverController: NSViewController {
    private struct DebugCardRefs {
        let card: NSView
        let appLbl: NSTextField
        let titleLbl: NSTextField?
        let bodyLbl: NSTextField?
        let closeBtn: NSView
        let actRow: NSView?
    }

    private var notifications: [MirroredNotification]
    private let onCopyOtp: (String) -> Void
    private let onReply: (MirroredNotification, String) -> Void
    private let onOpenApp: (MirroredNotification) -> Void
    private let onDismissOne: (MirroredNotification) -> Void
    private let onClearAll: () -> Void
    private var listStack: FlippedStackView!
    private var replyFields: [String: NSTextField] = [:]
    private var debugCardRefs: [DebugCardRefs] = []

    init(
        notifications: [MirroredNotification],
        onCopyOtp: @escaping (String) -> Void,
        onReply: @escaping (MirroredNotification, String) -> Void,
        onOpenApp: @escaping (MirroredNotification) -> Void,
        onDismissOne: @escaping (MirroredNotification) -> Void,
        onClearAll: @escaping () -> Void
    ) {
        self.notifications = notifications
        self.onCopyOtp = onCopyOtp
        self.onReply = onReply
        self.onOpenApp = onOpenApp
        self.onDismissOne = onDismissOne
        self.onClearAll = onClearAll
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let root = OmniCanvasView(frame: NSRect(x: 0, y: 0, width: 376, height: 340))
        self.view = root

        let hdrTitle = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "bell",
            text: "Trung tâm thông báo Android",
            size: 13.5,
            font: NSFont.systemFont(ofSize: 13, weight: .semibold),
            tint: OmniTheme.accentBlue,
            textColor: OmniTheme.textPrimary
        ))
        configureTruncatingSingleLine(hdrTitle)

        let clearBtn = OmniButton.iconSmall("trash-2", title: "Xóa hết", iconTint: OmniTheme.textSecondary, target: self, action: #selector(onClearAllClicked))
        clearBtn.isEnabled = !notifications.isEmpty

        let hdrRow = NSStackView(views: [hdrTitle, makeFlexibleSpacer(), clearBtn])
        hdrRow.orientation = .horizontal
        hdrRow.alignment = .centerY
        hdrRow.spacing = 6
        hdrRow.translatesAutoresizingMaskIntoConstraints = false

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.translatesAutoresizingMaskIntoConstraints = false

        listStack = FlippedStackView()
        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 6
        listStack.setHuggingPriority(.init(1), for: .horizontal)
        listStack.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = listStack

        root.addSubview(hdrRow)
        root.addSubview(scroll)

        NSLayoutConstraint.activate([
            root.widthAnchor.constraint(equalToConstant: 376),
            root.heightAnchor.constraint(equalToConstant: 340),
            hdrRow.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            hdrRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            hdrRow.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            scroll.topAnchor.constraint(equalTo: hdrRow.bottomAnchor, constant: 8),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 12),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -12),
            scroll.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
            listStack.topAnchor.constraint(equalTo: scroll.contentView.topAnchor),
            listStack.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scroll.contentView.trailingAnchor),
            listStack.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
        ])

        rebuildList()
    }

    private func rebuildList() {
        replyFields.removeAll()
        debugCardRefs.removeAll()
        for sub in listStack.arrangedSubviews {
            listStack.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        if notifications.isEmpty {
            let empty = NSTextField(wrappingLabelWithString: "Chưa có thông báo mới. Bật Quyền truy cập thông báo trên Omni Agent để đồng bộ tức thì.")
            empty.font = NSFont.systemFont(ofSize: 11.5)
            empty.textColor = OmniTheme.textSecondary
            empty.alignment = .center
            empty.preferredMaxLayoutWidth = 340
            empty.setContentHuggingPriority(.init(40), for: .horizontal)
            empty.translatesAutoresizingMaskIntoConstraints = false
            listStack.addArrangedSubview(empty)
            NSLayoutConstraint.activate([
                empty.leadingAnchor.constraint(equalTo: listStack.leadingAnchor),
                empty.trailingAnchor.constraint(equalTo: listStack.trailingAnchor),
            ])
            return
        }
        for (idx, n) in notifications.enumerated() {
            let card = OmniCardView(cornerRadius: 9, fill: OmniTheme.bgWell, stroke: OmniTheme.borderSubtle)
            card.setContentHuggingPriority(.init(1), for: .horizontal)
            let appLbl = NSTextField(labelWithString: n.appName.isEmpty ? n.pkg : n.appName)
            appLbl.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
            appLbl.textColor = OmniTheme.accentBlue
            appLbl.alignment = .left
            configureTruncatingSingleLine(appLbl)

            let closeBtn = OmniButton.iconOnly("x", iconTint: OmniTheme.textSecondary, size: 20, toolTip: "Đóng", target: self, action: #selector(onDismissOneClicked(_:)))
            closeBtn.tag = idx
            closeBtn.setContentHuggingPriority(.required, for: .horizontal)
            closeBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

            let top = NSStackView(views: [appLbl, makeFlexibleSpacer(), closeBtn])
            top.orientation = .horizontal
            top.alignment = .centerY

            var views: [NSView] = [top]
            var titleLblRef: NSTextField?
            if !n.title.isEmpty {
                let titleLbl = NSTextField(labelWithString: n.title)
                titleLbl.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
                titleLbl.textColor = OmniTheme.textPrimary
                titleLbl.alignment = .left
                configureTruncatingSingleLine(titleLbl, toolTip: n.title)
                titleLblRef = titleLbl
                views.append(titleLbl)
            }

            var bodyLblRef: NSTextField?
            if !n.text.isEmpty {
                let bodyLbl = NSTextField(wrappingLabelWithString: n.text)
                bodyLbl.font = NSFont.systemFont(ofSize: 11)
                bodyLbl.textColor = OmniTheme.textSecondary
                bodyLbl.alignment = .left
                bodyLbl.maximumNumberOfLines = 4
                bodyLbl.lineBreakMode = .byWordWrapping
                bodyLbl.cell?.truncatesLastVisibleLine = true
                bodyLbl.preferredMaxLayoutWidth = 334
                bodyLbl.setContentHuggingPriority(.init(40), for: .horizontal)
                bodyLbl.setContentCompressionResistancePriority(.init(40), for: .horizontal)
                bodyLblRef = bodyLbl
                views.append(bodyLbl)
            }

            var actBtns: [NSView] = []
            if !n.otp.isEmpty {
                let otpBtn = OmniButton.iconSmall("clipboard", title: "OTP: \(n.otp)", iconTint: OmniTheme.accentGreen, target: self, action: #selector(onCopyOtpClicked(_:)))
                otpBtn.tag = idx
                actBtns.append(otpBtn)
            }
            if !n.pkg.isEmpty {
                let openBtn = OmniButton.iconSmall("play", title: "Mở App", iconTint: OmniTheme.accentBlue, target: self, action: #selector(onOpenAppClicked(_:)))
                openBtn.tag = idx
                actBtns.append(openBtn)
            }
            if n.canReply {
                let rf = NSTextField(string: "")
                rf.placeholderString = "Trả lời nhanh..."
                rf.font = NSFont.systemFont(ofSize: 11)
                rf.controlSize = .small
                rf.usesSingleLineMode = true
                rf.setContentHuggingPriority(.init(1), for: .horizontal)
                rf.setContentCompressionResistancePriority(.init(40), for: .horizontal)
                replyFields[n.notifKey] = rf

                let sendBtn = OmniButton.text("Gửi", height: 22, fontSize: 11, accentBlue: true, minWidth: 46, target: self, action: #selector(onReplyClicked(_:)))
                sendBtn.tag = idx

                let replyRow = NSStackView(views: [rf, sendBtn])
                replyRow.orientation = .horizontal
                replyRow.alignment = .centerY
                replyRow.distribution = .fill
                replyRow.spacing = 4
                views.append(replyRow)
            }
            var actRowRef: NSView?
            if !actBtns.isEmpty {
                let actRow = NSStackView(views: actBtns + [makeFlexibleSpacer()])
                actRow.orientation = .horizontal
                actRow.spacing = 5
                actRowRef = actRow
                views.append(actRow)
            }

            let col = NSStackView(views: views)
            col.orientation = .vertical
            col.alignment = .leading
            col.spacing = 4
            col.setHuggingPriority(.init(1), for: .horizontal)
            col.translatesAutoresizingMaskIntoConstraints = false
            card.addSubview(col)
            NSLayoutConstraint.activate([
                col.topAnchor.constraint(equalTo: card.topAnchor, constant: 8),
                col.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -8),
                col.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 9),
                col.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -9),
            ] + views.flatMap { v in
                [
                    v.leadingAnchor.constraint(equalTo: col.leadingAnchor),
                    v.trailingAnchor.constraint(equalTo: col.trailingAnchor),
                ]
            })
            listStack.addArrangedSubview(card)
            NSLayoutConstraint.activate([
                card.leadingAnchor.constraint(equalTo: listStack.leadingAnchor),
                card.trailingAnchor.constraint(equalTo: listStack.trailingAnchor),
            ])
            debugCardRefs.append(DebugCardRefs(
                card: card,
                appLbl: appLbl,
                titleLbl: titleLblRef,
                bodyLbl: bodyLblRef,
                closeBtn: closeBtn,
                actRow: actRowRef
            ))
        }
    }

    static func debugVerifyLayout() -> (ok: Bool, detail: String) {
        let samples: [MirroredNotification] = [
            MirroredNotification(
                id: "dev1", fromName: "Pixel 3 XL", fromIP: "192.168.1.196", fromPort: 5567,
                notifKey: "0|org.telegram.messenger|1", pkg: "org.telegram.messenger",
                appName: "Telegram", title: "5 Phút Research | Channel", text: "Photo",
                subText: "", postTime: 1, canReply: false, otp: "", vibrate: false,
                category: "msg", adbHost: "192.168.1.196", adbPort: 5555, iconPng: nil
            ),
            MirroredNotification(
                id: "dev1", fromName: "Pixel 3 XL", fromIP: "192.168.1.196", fromPort: 5567,
                notifKey: "0|com.google.android.googlequicksearchbox|2", pkg: "com.google.android.googlequicksearchbox",
                appName: "", title: "Partly cloudy, cloudy evening", text: "17° / 12° • See full forecast for Hanoi",
                subText: "", postTime: 2, canReply: false, otp: "", vibrate: false,
                category: "status", adbHost: "192.168.1.196", adbPort: 5555, iconPng: nil
            ),
            MirroredNotification(
                id: "dev1", fromName: "Pixel 3 XL", fromIP: "192.168.1.196", fromPort: 5567,
                notifKey: "0|com.instagram.barcelona|3", pkg: "com.instagram.barcelona",
                appName: "", title: "1 new like",
                text: "dua_va_dau liked your reply: Mình có quán @thecosmosstation ở Cầu Giấy. Khi nào qua ủng hộ, nếu cần hỏi gì mình biết hoặc nhắn thêm cho mình nhé!",
                subText: "", postTime: 3, canReply: true, otp: "482910", vibrate: true,
                category: "social", adbHost: "192.168.1.196", adbPort: 5555, iconPng: nil
            ),
        ]
        let vc = NotificationHubPopoverController(
            notifications: samples,
            onCopyOtp: { _ in }, onReply: { _, _ in }, onOpenApp: { _ in },
            onDismissOne: { _ in }, onClearAll: {}
        )
        let root = vc.view
        root.frame = NSRect(x: 0, y: 0, width: 376, height: 340)
        root.layoutSubtreeIfNeeded()
        guard vc.debugCardRefs.count == 3 else {
            return (false, "expected 3 cards, got \(vc.debugCardRefs.count)")
        }
        for (i, ref) in vc.debugCardRefs.enumerated() {
            let card = ref.card
            if abs(card.frame.width - 352) > 1.0 || abs(card.frame.minX) > 1.0 {
                return (false, "card[\(i)] frame=\(card.frame) expected minX=0 width=352")
            }
            let closeRect = ref.closeBtn.convert(ref.closeBtn.bounds, to: card)
            if abs(closeRect.maxX - (card.frame.width - 9)) > 2.0 {
                return (false, "card[\(i)] closeBtn maxX=\(closeRect.maxX) expected \(card.frame.width - 9)")
            }
            let checkLeft: [(String, NSView?)] = [
                ("appLbl", ref.appLbl),
                ("titleLbl", ref.titleLbl),
                ("bodyLbl", ref.bodyLbl),
                ("actRow", ref.actRow),
            ]
            for (name, viewOpt) in checkLeft {
                guard let v = viewOpt else { continue }
                let r = v.convert(v.bounds, to: card)
                if abs(r.minX - 9) > 2.0 {
                    return (false, "card[\(i)] \(name) minX=\(r.minX) expected 9 (frame=\(r))")
                }
            }
        }
        return (true, "3 cards aligned at width=352, left=9, closeMaxX=343")
    }

    @objc private func onClearAllClicked() {
        notifications.removeAll()
        onClearAll()
        rebuildList()
    }

    @objc private func onDismissOneClicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < notifications.count else { return }
        let n = notifications.remove(at: idx)
        onDismissOne(n)
        rebuildList()
    }

    @objc private func onCopyOtpClicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < notifications.count else { return }
        onCopyOtp(notifications[idx].otp)
    }

    @objc private func onOpenAppClicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < notifications.count else { return }
        onOpenApp(notifications[idx])
    }

    @objc private func onReplyClicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < notifications.count else { return }
        let n = notifications[idx]
        let txt = (replyFields[n.notifKey]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !txt.isEmpty else { return }
        replyFields[n.notifKey]?.stringValue = ""
        onReply(n, txt)
    }
}

private final class DashboardQualityPopoverController: NSViewController {
    private var prefs: MirrorPreferences
    private let onApply: (MirrorPreferences) -> Void
    private var resButtons: [(Int, OmniButton)] = []
    private var brButtons: [(Int, OmniButton)] = []
    private var fitCheck: OmniCheckbox!
    private var mcastGroupField: NSTextField!
    private var mcastVidField: NSTextField!
    private var mcastAudField: NSTextField!
    private var relayField: NSTextField!

    init(prefs: MirrorPreferences, onApply: @escaping (MirrorPreferences) -> Void) {
        self.prefs = prefs
        self.onApply = onApply
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        let root = OmniCanvasView(frame: NSRect(x: 0, y: 0, width: 392, height: 344))
        self.view = root

        let hdrTitle = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "sliders",
            text: "Chất lượng hình ảnh, Multicast & GPU",
            size: 13.5,
            font: NSFont.systemFont(ofSize: 13, weight: .semibold),
            tint: OmniTheme.accentBlue,
            textColor: OmniTheme.textPrimary
        ))
        configureTruncatingSingleLine(hdrTitle)

        let card1 = OmniCardView(cornerRadius: 9, fill: OmniTheme.bgWell, stroke: OmniTheme.borderSubtle)
        let rLbl = NSTextField(labelWithString: "Độ phân giải tối đa & Bitrate:")
        rLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        rLbl.textColor = OmniTheme.textPrimary

        let resSpecs: [(Int, String)] = [(0, "Native"), (1920, "1920p"), (1440, "1440p"), (1080, "1080p")]
        var resViews: [NSView] = []
        for (idx, (val, lbl)) in resSpecs.enumerated() {
            let b = OmniButton.text(lbl, height: 22, fontSize: 11, accentBlue: prefs.maxSize == val, minWidth: 54, target: self, action: #selector(onResPicked(_:)))
            b.tag = idx
            resButtons.append((val, b))
            resViews.append(b)
        }
        let resRow = NSStackView(views: resViews + [makeFlexibleSpacer()])
        resRow.orientation = .horizontal
        resRow.spacing = 5

        let brSpecs: [(Int, String)] = [
            (4_000_000, "4M"), (8_000_000, "8M"), (12_000_000, "12M"),
            (16_000_000, "16M"), (24_000_000, "24M"), (28_000_000, "28M"),
        ]
        var brViews: [NSView] = []
        for (idx, (val, lbl)) in brSpecs.enumerated() {
            let b = OmniButton.text(lbl, height: 22, fontSize: 11, accentBlue: prefs.bitrateBps == val, minWidth: 42, target: self, action: #selector(onBrPicked(_:)))
            b.tag = idx
            brButtons.append((val, b))
            brViews.append(b)
        }
        let brRow = NSStackView(views: brViews + [makeFlexibleSpacer()])
        brRow.orientation = .horizontal
        brRow.spacing = 5

        fitCheck = OmniCheckbox(title: "Khớp độ phân giải máy ảo theo cửa sổ desktop", checked: prefs.fitVmDisplay, target: self, action: #selector(onFitToggled))

        let c1Views: [NSView] = [rLbl, resRow, brRow, fitCheck]
        let c1Stack = NSStackView(views: c1Views)
        c1Stack.orientation = .vertical
        c1Stack.alignment = .leading
        c1Stack.spacing = 7
        c1Stack.translatesAutoresizingMaskIntoConstraints = false
        card1.addSubview(c1Stack)

        let card2 = OmniCardView(cornerRadius: 9, fill: OmniTheme.bgWell, stroke: OmniTheme.borderSubtle)
        let mLbl = NSTextField(labelWithString: "LAN UDP Multicast 1→N & P2P Relay:")
        mLbl.font = NSFont.systemFont(ofSize: 11.5, weight: .semibold)
        mLbl.textColor = OmniTheme.textPrimary

        mcastGroupField = NSTextField(string: prefs.multicastGroup)
        mcastGroupField.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        mcastGroupField.controlSize = .small
        mcastGroupField.widthAnchor.constraint(equalToConstant: 120).isActive = true

        mcastVidField = NSTextField(string: "\(prefs.multicastVideoPort)")
        mcastVidField.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        mcastVidField.controlSize = .small
        mcastVidField.widthAnchor.constraint(equalToConstant: 60).isActive = true

        mcastAudField = NSTextField(string: "\(prefs.multicastAudioPort)")
        mcastAudField.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        mcastAudField.controlSize = .small
        mcastAudField.widthAnchor.constraint(equalToConstant: 60).isActive = true

        let mkLbl: (String) -> NSTextField = { t in
            let l = NSTextField(labelWithString: t)
            l.font = NSFont.systemFont(ofSize: 10.5)
            l.textColor = OmniTheme.textSecondary
            return l
        }
        let mRow = NSStackView(views: [mkLbl("Group:"), mcastGroupField, mkLbl("Vid:"), mcastVidField, mkLbl("Aud:"), mcastAudField, makeFlexibleSpacer()])
        mRow.orientation = .horizontal
        mRow.alignment = .centerY
        mRow.spacing = 4

        relayField = NSTextField(string: prefs.relayTarget)
        relayField.placeholderString = "Relay IP:5571 (để trống = trực tiếp)"
        relayField.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        relayField.controlSize = .small
        let rRow = NSStackView(views: [mkLbl("Relay:"), relayField])
        rRow.orientation = .horizontal
        rRow.alignment = .centerY
        rRow.spacing = 6

        let c2Views: [NSView] = [mLbl, mRow, rRow]
        let c2Stack = NSStackView(views: c2Views)
        c2Stack.orientation = .vertical
        c2Stack.alignment = .leading
        c2Stack.spacing = 6
        c2Stack.translatesAutoresizingMaskIntoConstraints = false
        card2.addSubview(c2Stack)

        let applyBtn = OmniButton.text("Áp dụng & Lưu", height: 26, fontSize: 12, accentBlue: true, minWidth: 110, target: self, action: #selector(onApplyClicked))
        let footerRow = NSStackView(views: [makeFlexibleSpacer(), applyBtn])
        footerRow.orientation = .horizontal

        let mainViews: [NSView] = [hdrTitle, card1, card2, footerRow]
        let mainStack = NSStackView(views: mainViews)
        mainStack.orientation = .vertical
        mainStack.alignment = .leading
        mainStack.spacing = 10
        mainStack.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(mainStack)

        NSLayoutConstraint.activate([
            root.widthAnchor.constraint(equalToConstant: 392),
            mainStack.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            mainStack.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -12),
            mainStack.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            mainStack.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            c1Stack.topAnchor.constraint(equalTo: card1.topAnchor, constant: 9),
            c1Stack.bottomAnchor.constraint(equalTo: card1.bottomAnchor, constant: -9),
            c1Stack.leadingAnchor.constraint(equalTo: card1.leadingAnchor, constant: 10),
            c1Stack.trailingAnchor.constraint(equalTo: card1.trailingAnchor, constant: -10),
            c2Stack.topAnchor.constraint(equalTo: card2.topAnchor, constant: 9),
            c2Stack.bottomAnchor.constraint(equalTo: card2.bottomAnchor, constant: -9),
            c2Stack.leadingAnchor.constraint(equalTo: card2.leadingAnchor, constant: 10),
            c2Stack.trailingAnchor.constraint(equalTo: card2.trailingAnchor, constant: -10),
        ] + mainViews.flatMap { v in
            [
                v.leadingAnchor.constraint(equalTo: mainStack.leadingAnchor),
                v.trailingAnchor.constraint(equalTo: mainStack.trailingAnchor),
            ]
        } + c1Views.flatMap { v in
            [
                v.leadingAnchor.constraint(equalTo: c1Stack.leadingAnchor),
                v.trailingAnchor.constraint(equalTo: c1Stack.trailingAnchor),
            ]
        } + c2Views.flatMap { v in
            [
                v.leadingAnchor.constraint(equalTo: c2Stack.leadingAnchor),
                v.trailingAnchor.constraint(equalTo: c2Stack.trailingAnchor),
            ]
        })
    }

    @objc private func onResPicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < resButtons.count else { return }
        prefs.maxSize = resButtons[idx].0
        for (v, b) in resButtons {
            b.fillOverride = (v == prefs.maxSize) ? OmniTheme.accentBlue : nil
            b.textColorOverride = (v == prefs.maxSize) ? .white : nil
        }
        onApply(prefs)
    }

    @objc private func onBrPicked(_ sender: NSControl) {
        let idx = sender.tag
        guard idx >= 0 && idx < brButtons.count else { return }
        prefs.bitrateBps = brButtons[idx].0
        for (v, b) in brButtons {
            b.fillOverride = (v == prefs.bitrateBps) ? OmniTheme.accentBlue : nil
            b.textColorOverride = (v == prefs.bitrateBps) ? .white : nil
        }
        onApply(prefs)
    }

    @objc private func onFitToggled() {
        prefs.fitVmDisplay = fitCheck.isChecked
        onApply(prefs)
    }

    @objc private func onApplyClicked() {
        let grp = mcastGroupField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if isValidMulticastIPv4(grp) { prefs.multicastGroup = grp }
        if let vp = Int(mcastVidField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)), (1024...65535).contains(vp) {
            prefs.multicastVideoPort = vp
        }
        if let ap = Int(mcastAudField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)), (1024...65535).contains(ap) {
            prefs.multicastAudioPort = ap
        }
        prefs.relayTarget = relayField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        onApply(prefs)
        if let pvc = presentingViewController {
            pvc.dismiss(self)
        } else {
            view.window?.performClose(nil)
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
    var onRefreshAdbStatusRequested: (() -> Void)?
    var onAdbTakeoverRequested: (() -> Void)?
    var operatorApiKeyProvider: (() -> String?)?
    var localRpcInvoker: ((String, [String: Any], TimeInterval, @escaping (Result<[String: Any], Error>) -> Void) -> Void)?
    var isLocalRpcActiveProvider: (() -> (running: Bool, httpEnabled: Bool))?
    var onStatusFooter: ((String, Bool) -> Void)?

    private var gatewayField: NSTextField!
    private var statusBadgeLabel: NSTextField!
    private var startStopBtn: OmniButton!
    private var applyRestartBtn: OmniButton!
    private var autoStartCheck: OmniCheckbox!
    private var httpOptInCheck: OmniCheckbox!

    // Card 1b: Native Rust ADB Control-Plane
    private var adbOwnerBadge: NSTextField!
    private var adbCedarBadge: NSTextField!
    private var adbDualLaneLabel: NSTextField!
    private var adbBloomLabel: NSTextField!
    private var adbPreferNativeCheck: OmniCheckbox!
    private var adbTakeoverBtn: OmniButton!
    private var adbSnapshot: AdbControlPlaneSnapshot = .initialPlaceholder
    private var adbTakeoverBusy = false

    private var llmPopup: NSPopUpButton!
    private var llmEndpointField: NSTextField!
    private var llmEndpointGroup: NSStackView!
    private var llmRowSpacer: NSView!
    private var llmModelField: NSTextField!
    private var llmKeyEnvField: NSTextField!
    private var llmSecretField: NSSecureTextField!
    private var llmAuthGroup: NSStackView!
    private var testLlmBtn: OmniButton!
    private var llmDetailRow2: NSStackView!

    private var s1Popup: NSPopUpButton!
    private var s1EndpointField: NSTextField!
    private var s1EndpointGroup: NSStackView!
    private var s1RowSpacer: NSView!
    private var s1ModelField: NSTextField!
    private var s1KeyEnvField: NSTextField!
    private var s1SecretField: NSSecureTextField!
    private var s1AuthGroup: NSStackView!
    private var testS1Btn: OmniButton!
    private var s1DetailRow2: NSStackView!
    private var s1HintLabel: NSTextField!

    private var profileSegment: OmniSegmentedBar!
    private var profileDescLabel: NSTextField!
    private var cuaTitleLabel: NSTextField!
    private var killSwitchBtn: OmniButton!
    private var browserCuaCheck: OmniCheckbox!
    private var browserCdpField: NSTextField!
    private var browserWebmcpCheck: OmniCheckbox!
    private var computerCuaCheck: OmniCheckbox!
    private var computerAppsField: NSTextField!
    private var cuaSomCheck: OmniCheckbox!
    private var cuaShotsCheck: OmniCheckbox!
    private var cuaKillSwitchActive = false
    private var promptField: NSTextField!
    private var sendBtn: OmniButton!
    private var approvalQueueCard: NSView!
    private var approvalQueueTitle: NSTextField!
    private var approvalQueueStack: NSStackView!
    private var pendingApprovals: [GapPendingApproval] = []
    private var outputTextView: NSTextView!

    private var splitView: GapSplitView!
    private var topScroll: NSScrollView!
    private var topDocView: GapFlippedClipContentView!
    private var consoleContainer: NSView!
    private var consoleCard: NSView!
    private var expandLogBtn: OmniButton!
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
    private var lastSyncedServerProfile: GapSafetyProfile? = nil
    private var sidecarState: GapSidecarManager.State = .stopped
    private var currentPrefs: MirrorPreferences
    private var currentSecrets: GapSecretStore.Secrets

    private let bgOuter = OmniTheme.bgCanvas
    private let bgCard = OmniTheme.bgCard
    private let bgConsole = OmniTheme.bgConsole
    private let borderGraphite = OmniTheme.borderSubtle
    private let accentCyan = OmniTheme.accentBlue
    private let accentEmerald = OmniTheme.accentGreen
    private let accentAmber = OmniTheme.accentOrange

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

        let titleLbl = NSTextField(labelWithString: "GraphProtocol AI Agent (GAP v2.2.0)")
        titleLbl.font = NSFont.systemFont(ofSize: 13.5, weight: .bold)
        titleLbl.textColor = .white
        configureTruncatingSingleLine(titleLbl, toolTip: "GraphProtocol AI Agent (GAP v2.2.0)")

        let subFull = "Dual-Brain (S1 Decision + S2 LLM Planner) • CUA v1.5 Browser/Desktop • Peer UDS (~/.gap/run/omni-cute.sock) • Stdio • A2A • GraphQL • Cedar"
        let subLbl = NSTextField(labelWithString: "Dual-Brain S1/S2 • CUA Browser/Desktop • A2A • GraphQL • Cedar")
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
            color: accentCyan,
            text: "Local Ready (On-Demand)",
            dotSize: 7.5,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold),
            textColor: accentCyan
        ))
        statusBadgeLabel.usesSingleLineMode = true
        statusBadgeLabel.setContentHuggingPriority(.required, for: .horizontal)
        statusBadgeLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        startStopBtn = OmniButton.iconText(
            "power",
            title: "Khởi chạy",
            iconTint: .white,
            height: 22,
            fontSize: 11.5,
            fillOverride: accentEmerald,
            textColorOverride: .white,
            toolTip: "Khởi chạy / Dừng GAP AI Agent Sidecar",
            target: self,
            action: #selector(onStartStopClicked)
        )

        applyRestartBtn = OmniButton.iconText(
            "refresh-cw",
            title: "Áp dụng",
            iconTint: accentCyan,
            height: 22,
            fontSize: 10.5,
            toolTip: "Áp dụng cấu hình Model & khởi động lại GAP Sidecar",
            target: self,
            action: #selector(onRestartSidecarClicked)
        )
        applyRestartBtn.isHidden = true

        autoStartCheck = OmniCheckbox(
            title: "Tự mở",
            checked: initialPrefs.gapAutoStart,
            target: self,
            action: #selector(onAutoStartToggled)
        )

        let topTitleRow = NSStackView(views: [cpuIcon, titleCol, makeFlexibleSpacer(), statusBadgeLabel, autoStartCheck, applyRestartBtn, startStopBtn])
        topTitleRow.orientation = .horizontal
        topTitleRow.alignment = .centerY
        topTitleRow.spacing = 5

        let urlLbl = makeSmallLabel("Gateway:")
        gatewayField = makeMonoField(initialPrefs.gapGatewayUrl, placeholder: GapGatewayClient.defaultBaseURL, action: #selector(onGatewayEdited))

        let pingBtn = OmniButton.text("Agent Card", height: 20, fontSize: 10, minWidth: 66, target: self, action: #selector(onCheckAgentCard))
        let gqlDevicesBtn = OmniButton.text("GQL Devices", height: 20, fontSize: 10, minWidth: 72, target: self, action: #selector(onQueryDevicesGql))
        let gqlConfigBtn = OmniButton.text("GQL Config", height: 20, fontSize: 10, minWidth: 66, target: self, action: #selector(onQueryConfigGql))
        let gqlSchemaBtn = OmniButton.text("GQL Schema", height: 20, fontSize: 10, minWidth: 70, target: self, action: #selector(onQuerySchemaGql))

        let urlRow = NSStackView(views: [urlLbl, gatewayField, pingBtn, gqlDevicesBtn, gqlConfigBtn, gqlSchemaBtn])
        urlRow.orientation = .horizontal
        urlRow.alignment = .centerY
        urlRow.spacing = 5

        httpOptInCheck = OmniCheckbox(
            title: "HTTP :5577 (Tuỳ chọn)",
            checked: initialPrefs.gapHttpEnabled,
            target: self,
            action: #selector(onHttpOptInToggled)
        )
        let headerOptsHint = NSTextField(labelWithString: "Chế độ mặc định 0 cổng TCP (local-rpc) — không cần bấm Khởi chạy để gửi A2A/GraphQL.")
        headerOptsHint.font = NSFont.systemFont(ofSize: 9.5)
        headerOptsHint.textColor = NSColor(srgbRed: 0.56, green: 0.62, blue: 0.70, alpha: 1.0)
        configureTruncatingSingleLine(headerOptsHint, toolTip: headerOptsHint.stringValue)
        let headerOptsRow = NSStackView(views: [httpOptInCheck, headerOptsHint, makeFlexibleSpacer()])
        headerOptsRow.orientation = .horizontal
        headerOptsRow.alignment = .centerY
        headerOptsRow.spacing = 8

        let headerStack = NSStackView(views: [topTitleRow, urlRow, headerOptsRow])
        headerStack.orientation = .vertical
        headerStack.alignment = .width
        headerStack.spacing = 7
        headerStack.translatesAutoresizingMaskIntoConstraints = false
        headerCard.addSubview(headerStack)

        // 1b. Native Rust ADB Control-Plane Card (Dual-Lane, Bloom Filter, Cedar, Opt-in Takeover)
        let adbControlCard = makeGraphiteCard()
        let adbHdr = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "usb",
            text: "Native Rust ADB Control-Plane",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            tint: accentCyan,
            textColor: .white
        ))
        configureTruncatingSingleLine(adbHdr, toolTip: "Native Rust ADB Multiplexer (TLS 1.3 + SPAKE2 + UDS + Dual-Lane + Cedar)")

        adbOwnerBadge = NSTextField(labelWithAttributedString: SvgIcons.attributedDot(
            color: accentCyan,
            text: "Rust UDS",
            dotSize: 6.5,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold),
            textColor: accentCyan
        ))
        adbOwnerBadge.usesSingleLineMode = true
        adbOwnerBadge.setContentHuggingPriority(.required, for: .horizontal)
        adbOwnerBadge.setContentCompressionResistancePriority(.required, for: .horizontal)

        adbCedarBadge = NSTextField(labelWithString: "Cedar: \(initialPrefs.resolvedGapSafetyProfile.rawValue)")
        adbCedarBadge.font = NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold)
        adbCedarBadge.textColor = accentCyan
        adbCedarBadge.usesSingleLineMode = true
        adbCedarBadge.setContentHuggingPriority(.required, for: .horizontal)
        adbCedarBadge.setContentCompressionResistancePriority(.required, for: .horizontal)

        let adbRefreshBtn = OmniButton.iconOnly(
            "refresh-cw",
            iconTint: OmniTheme.textSecondary,
            size: 20,
            toolTip: "Làm mới trạng thái Native Rust ADB Control-Plane",
            target: self,
            action: #selector(onRefreshAdbStatusClicked)
        )

        let adbTopRow = NSStackView(views: [adbHdr, makeFlexibleSpacer(), adbOwnerBadge, adbCedarBadge, adbRefreshBtn])
        adbTopRow.orientation = .horizontal
        adbTopRow.alignment = .centerY
        adbTopRow.spacing = 6

        adbDualLaneLabel = NSTextField(labelWithString: "Dual-Lane • OmniSigned Realtime: 0 (0) • ExternalAdb Bulk: 0 (0) • Preemptions: 0")
        adbDualLaneLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .regular)
        adbDualLaneLabel.textColor = NSColor(srgbRed: 0.78, green: 0.84, blue: 0.90, alpha: 1.0)
        configureTruncatingSingleLine(adbDualLaneLabel, toolTip: adbDualLaneLabel.stringValue)

        adbBloomLabel = NSTextField(labelWithString: "Bloom • Checks: 0 • Hits: 0 • Rotations: 0 | UDS: ~/.omni-cute/adb.sock")
        adbBloomLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .regular)
        adbBloomLabel.textColor = NSColor(srgbRed: 0.62, green: 0.68, blue: 0.76, alpha: 1.0)
        configureTruncatingSingleLine(adbBloomLabel, toolTip: adbBloomLabel.stringValue)

        adbPreferNativeCheck = OmniCheckbox(
            title: "Ưu tiên Native Rust ADB",
            checked: initialPrefs.adbEnginePreferNative,
            toolTip: "Dùng Native Rust ADB (TLS 1.3 + SPAKE2 + UDS) thay cho binary adb ngoài; không tự tắt Android Studio.",
            target: self,
            action: #selector(onAdbPreferNativeToggled)
        )

        adbTakeoverBtn = OmniButton.iconText(
            "zap",
            title: "Chuyển sang Rust ADB (Takeover)",
            iconTint: .white,
            height: 20,
            fontSize: 10,
            fillOverride: accentAmber,
            textColorOverride: .white,
            toolTip: "Dừng adb :5037 ngoài của Android Studio và chuyển sang Native Rust ADB multiplexer (có hỏi xác nhận)",
            target: self,
            action: #selector(onAdbTakeoverClicked)
        )
        adbTakeoverBtn.isHidden = true

        let adbActionRow = NSStackView(views: [adbPreferNativeCheck, makeFlexibleSpacer(), adbTakeoverBtn])
        adbActionRow.orientation = .horizontal
        adbActionRow.alignment = .centerY
        adbActionRow.spacing = 6

        let adbControlStack = NSStackView(views: [adbTopRow, adbDualLaneLabel, adbBloomLabel, adbActionRow])
        adbControlStack.orientation = .vertical
        adbControlStack.alignment = .width
        adbControlStack.spacing = 4
        adbControlStack.translatesAutoresizingMaskIntoConstraints = false
        adbControlCard.addSubview(adbControlStack)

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

        testLlmBtn = OmniButton.text("Test LLM", height: 20, fontSize: 10, minWidth: 68, target: self, action: #selector(onTestLlmClicked))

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

        testS1Btn = OmniButton.text("Test S1", height: 20, fontSize: 10, minWidth: 68, target: self, action: #selector(onTestS1Clicked))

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

        let initProfIdx: Int
        switch currentProfile {
        case .strict: initProfIdx = 0
        case .standard: initProfIdx = 1
        case .allowSecure: initProfIdx = 2
        }
        profileSegment = OmniSegmentedBar(
            segments: [
                .init(icon: nil, title: "Strict"),
                .init(icon: nil, title: "Standard"),
                .init(icon: nil, title: "AllowSecure"),
            ],
            selected: initProfIdx,
            height: 22,
            fontSize: 10.5,
            target: self,
            action: #selector(onProfileSegmentChanged)
        )
        profileSegment.widthAnchor.constraint(equalToConstant: 246).isActive = true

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

        // 3b. Computer Use (GAP v2.2.0 CUA: Browser AX/WebMCP • Desktop AX • KillSwitch • Doctor • Decide • Macro)
        let cuaCard = makeGraphiteCard()
        cuaTitleLabel = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "cpu",
            text: "Computer Use v1.5 (AX/WebMCP • 0/\(initialPrefs.gapCuaMaxActions))",
            size: 12,
            font: NSFont.systemFont(ofSize: 11.5, weight: .semibold),
            tint: accentCyan,
            textColor: .white
        ))
        configureTruncatingSingleLine(cuaTitleLabel, toolTip: "Computer Use v1.5 (Browser AX/WebMCP • Desktop AX)")

        killSwitchBtn = OmniButton.iconText(
            "shield",
            title: "Dừng khẩn cấp",
            iconTint: .white,
            height: 20,
            fontSize: 10,
            fillOverride: OmniTheme.accentRed,
            textColorOverride: .white,
            toolTip: "CUA-010 KillSwitch: dừng tức thì / mở lại mọi thao tác tự động",
            target: self,
            action: #selector(onKillSwitchClicked)
        )
        let cuaTop = NSStackView(views: [cuaTitleLabel, makeFlexibleSpacer(), killSwitchBtn])
        cuaTop.orientation = .horizontal
        cuaTop.alignment = .centerY
        cuaTop.spacing = 6

        browserCuaCheck = OmniCheckbox(
            title: "Browser CUA",
            checked: initialPrefs.gapBrowserCuaEnabled,
            target: self,
            action: #selector(onCuaPrefChanged)
        )
        browserCdpField = makeMonoField(
            initialPrefs.gapBrowserCdpEndpoint,
            placeholder: "ws://127.0.0.1:9222/devtools/browser",
            action: #selector(onModelFieldCommitted)
        )
        browserWebmcpCheck = OmniCheckbox(
            title: "WebMCP",
            checked: initialPrefs.gapBrowserWebmcpEnabled,
            target: self,
            action: #selector(onCuaPrefChanged)
        )
        let cuaBrowserRow = NSStackView(views: [browserCuaCheck, browserCdpField, browserWebmcpCheck])
        cuaBrowserRow.orientation = .horizontal
        cuaBrowserRow.alignment = .centerY
        cuaBrowserRow.spacing = 6

        computerCuaCheck = OmniCheckbox(
            title: "Desktop CUA",
            checked: initialPrefs.gapComputerCuaEnabled,
            target: self,
            action: #selector(onCuaPrefChanged)
        )
        computerAppsField = makeMonoField(
            initialPrefs.gapComputerAllowedApps,
            placeholder: "Notes",
            action: #selector(onModelFieldCommitted)
        )
        cuaSomCheck = OmniCheckbox(
            title: "Set-of-Mark",
            checked: initialPrefs.gapCuaSetOfMark,
            target: self,
            action: #selector(onCuaPrefChanged)
        )
        cuaShotsCheck = OmniCheckbox(
            title: "Ảnh CUA",
            checked: initialPrefs.gapCuaAllowScreenshots,
            target: self,
            action: #selector(onCuaPrefChanged)
        )
        let cuaDesktopRow = NSStackView(views: [computerCuaCheck, computerAppsField, cuaSomCheck, cuaShotsCheck])
        cuaDesktopRow.orientation = .horizontal
        cuaDesktopRow.alignment = .centerY
        cuaDesktopRow.spacing = 6

        let docBtn = OmniButton.text("Doctor (CUA)", height: 20, fontSize: 10, minWidth: 78, target: self, action: #selector(onCuaDoctorClicked))
        let decideBtn = OmniButton.text("S1 Decide", height: 20, fontSize: 10, minWidth: 66, target: self, action: #selector(onS1DecideClicked))
        let macroBtn = OmniButton.text("Compile Macro", height: 20, fontSize: 10, minWidth: 88, target: self, action: #selector(onCompileMacroClicked))
        let diffBtn = OmniButton.text("GQL Diff", height: 20, fontSize: 10, minWidth: 62, target: self, action: #selector(onQueryDiffClicked))
        let cuaBtnRow = NSStackView(views: [docBtn, decideBtn, macroBtn, diffBtn, makeFlexibleSpacer()])
        cuaBtnRow.orientation = .horizontal
        cuaBtnRow.alignment = .centerY
        cuaBtnRow.spacing = 5

        let cuaStack = NSStackView(views: [cuaTop, cuaBrowserRow, cuaDesktopRow, cuaBtnRow])
        cuaStack.orientation = .vertical
        cuaStack.alignment = .width
        cuaStack.spacing = 5
        cuaStack.translatesAutoresizingMaskIntoConstraints = false
        cuaCard.addSubview(cuaStack)

        // 4. Prompt & Quick Presets Card
        let promptCard = makeGraphiteCard()
        promptField = NSTextField(string: "")
        promptField.placeholderString = "Nhập lệnh Vi/En hoặc GraphQL ({ devices { serial } }, mutation { ... })..."
        promptField.font = NSFont.systemFont(ofSize: 12)
        promptField.usesSingleLineMode = true
        promptField.maximumNumberOfLines = 1
        promptField.cell?.isScrollable = true
        promptField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        promptField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        promptField.delegate = self

        sendBtn = OmniButton.iconText(
            "send",
            title: "Gửi A2A",
            iconTint: .white,
            height: 23,
            fontSize: 10.5,
            fillOverride: OmniTheme.accentBlue,
            textColorOverride: .white,
            target: self,
            action: #selector(onSendPromptClicked)
        )

        let promptRow = NSStackView(views: [promptField, sendBtn])
        promptRow.orientation = .horizontal
        promptRow.alignment = .centerY
        promptRow.spacing = 6

        let pBattery = makePresetBtn(icon: "battery", title: "Kiểm tra pin", action: #selector(onPresetBattery))
        let pNotif = makePresetBtn(icon: "bell", title: "Đọc thông báo", action: #selector(onPresetNotif))
        let pSettings = makePresetBtn(icon: "settings", title: "Mở Settings", action: #selector(onPresetSettings))
        let pLock = makePresetBtn(icon: "shield", title: "Kiểm tra Pay (Guard)", action: #selector(onPresetGuardTest))
        let pApprovals = makePresetBtn(icon: "check", title: "Approvals", action: #selector(onRefreshApprovalsClicked))
        let presetRow = NSStackView(views: [pBattery, pNotif, pSettings, pLock, pApprovals, makeFlexibleSpacer()])
        presetRow.orientation = .horizontal
        presetRow.alignment = .centerY
        presetRow.spacing = 5

        approvalQueueCard = makeGraphiteCard()
        approvalQueueCard.layer?.borderColor = accentAmber.cgColor
        approvalQueueCard.isHidden = true
        approvalQueueTitle = NSTextField(labelWithString: "ApprovalGate Queue (0 đang chờ duyệt)")
        approvalQueueTitle.font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
        approvalQueueTitle.textColor = accentAmber
        approvalQueueStack = NSStackView()
        approvalQueueStack.orientation = .vertical
        approvalQueueStack.alignment = .width
        approvalQueueStack.spacing = 4
        let aqOuter = NSStackView(views: [approvalQueueTitle, approvalQueueStack])
        aqOuter.orientation = .vertical
        aqOuter.alignment = .width
        aqOuter.spacing = 4
        aqOuter.translatesAutoresizingMaskIntoConstraints = false
        approvalQueueCard.addSubview(aqOuter)
        NSLayoutConstraint.activate([
            aqOuter.topAnchor.constraint(equalTo: approvalQueueCard.topAnchor, constant: 6),
            aqOuter.bottomAnchor.constraint(equalTo: approvalQueueCard.bottomAnchor, constant: -6),
            aqOuter.leadingAnchor.constraint(equalTo: approvalQueueCard.leadingAnchor, constant: 8),
            aqOuter.trailingAnchor.constraint(equalTo: approvalQueueCard.trailingAnchor, constant: -8),
        ])

        let promptStack = NSStackView(views: [promptRow, presetRow, approvalQueueCard])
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
        expandLogBtn = OmniButton.text("Mở rộng", height: 19, fontSize: 10, minWidth: 62, target: self, action: #selector(onToggleExpandConsoleClicked))
        expandLogBtn.toolTip = "Mở rộng / thu gọn khung hiển thị log (hoặc kéo thanh chia phía trên)"
        let copyJsonBtn = OmniButton.text("Copy", height: 19, fontSize: 10, minWidth: 42, target: self, action: #selector(onCopyOutputClicked))
        let clearJsonBtn = OmniButton.text("Clear", height: 19, fontSize: 10, minWidth: 44, target: self, action: #selector(onClearOutputClicked))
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
        topDocView.addSubview(adbControlCard)
        topDocView.addSubview(modelCard)
        topDocView.addSubview(policyCard)
        topDocView.addSubview(cuaCard)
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

            adbControlCard.topAnchor.constraint(equalTo: headerCard.bottomAnchor, constant: 7),
            adbControlCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            adbControlCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            adbControlStack.topAnchor.constraint(equalTo: adbControlCard.topAnchor, constant: 7),
            adbControlStack.bottomAnchor.constraint(equalTo: adbControlCard.bottomAnchor, constant: -7),
            adbControlStack.leadingAnchor.constraint(equalTo: adbControlCard.leadingAnchor, constant: 11),
            adbControlStack.trailingAnchor.constraint(equalTo: adbControlCard.trailingAnchor, constant: -11),

            modelCard.topAnchor.constraint(equalTo: adbControlCard.bottomAnchor, constant: 7),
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

            cuaCard.topAnchor.constraint(equalTo: policyCard.bottomAnchor, constant: 7),
            cuaCard.leadingAnchor.constraint(equalTo: topDocView.leadingAnchor, constant: 12),
            cuaCard.trailingAnchor.constraint(equalTo: topDocView.trailingAnchor, constant: -12),
            cuaStack.topAnchor.constraint(equalTo: cuaCard.topAnchor, constant: 8),
            cuaStack.bottomAnchor.constraint(equalTo: cuaCard.bottomAnchor, constant: -8),
            cuaStack.leadingAnchor.constraint(equalTo: cuaCard.leadingAnchor, constant: 11),
            cuaStack.trailingAnchor.constraint(equalTo: cuaCard.trailingAnchor, constant: -11),
            browserCdpField.widthAnchor.constraint(greaterThanOrEqualToConstant: 110),
            computerAppsField.widthAnchor.constraint(greaterThanOrEqualToConstant: 70),

            promptCard.topAnchor.constraint(equalTo: cuaCard.bottomAnchor, constant: 7),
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
              "endpoints": ["/graphql", "/graphql/stream", "/mcp", "/a2a", "/.well-known/agent-card.json", "/ag-ui", "/gap/ngc/v1/Describe"],
              "peerUds": "unix://\(NSHomeDirectory())/.gap/run/omni-cute.sock",
              "stdioSubcommand": "agent serve-stdio",
              "cedarSafetyProfile": "\(initialPrefs.resolvedGapSafetyProfile.rawValue)",
              "llmProvider": "\(llmPreset.id)",
              "s1Provider": "\(s1Preset.id)"
            }
            """
        )
        refreshPolicyUI()
        refreshModelVisibility()
        updateSidecarState(.stopped)
        updateAdbControlPlaneSnapshot(.initialPlaceholder)
    }

    var debugAdbTakeoverVisible: Bool { !adbTakeoverBtn.isHidden }

    func updateAdbControlPlaneSnapshot(_ snapshot: AdbControlPlaneSnapshot) {
        adbSnapshot = snapshot
        let mode = snapshot.effectiveMode
        let ownerColor: NSColor
        switch mode {
        case .rustNative:
            ownerColor = accentEmerald
        case .hybridAndroidStudio:
            ownerColor = accentAmber
        case .rustUdsOnly, .unknown:
            ownerColor = accentCyan
        }
        adbOwnerBadge.attributedStringValue = SvgIcons.attributedDot(
            color: ownerColor,
            text: snapshot.headerPillTitle,
            dotSize: 6.5,
            font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .semibold),
            textColor: ownerColor
        )
        adbOwnerBadge.toolTip = "Transport Owner: \(snapshot.owner.rawValue) • TCP :5037=\(snapshot.tcp5037Bound ? "bound" : "passive") • UDS=\(snapshot.udsActive ? "active" : "standby")"

        let prof = snapshot.resolvedCedarProfile
        let profColor: NSColor
        switch prof {
        case .strict: profColor = accentAmber
        case .standard: profColor = accentCyan
        case .allowSecure: profColor = accentEmerald
        }
        adbCedarBadge.stringValue = "Cedar: \(prof.rawValue)"
        adbCedarBadge.textColor = profColor
        adbCedarBadge.toolTip = prof.summaryText

        let laneText = "Dual-Lane • OmniSigned Realtime: \(snapshot.omniSignedCount) (\(snapshot.realtimeDispatched)) • ExternalAdb Bulk: \(snapshot.externalAdbCount) (\(snapshot.bulkDispatched)) • Preemptions: \(snapshot.realtimePreemptions)"
        adbDualLaneLabel.stringValue = laneText
        adbDualLaneLabel.toolTip = "\(laneText) • Blocked: \(snapshot.blockedByPolicy) • USB Direct: \(snapshot.usbDirectCount) • TLS: \(snapshot.tlsDeviceCount)"

        let udsState = snapshot.udsActive ? snapshot.udsPath : "standby (\(snapshot.udsPath))"
        let bloomText = "Bloom • Checks: \(snapshot.bloomChecks) • Hits: \(snapshot.bloomHits) • Rotations: \(snapshot.bloomRotations) | UDS: \(udsState)"
        adbBloomLabel.stringValue = bloomText
        adbBloomLabel.toolTip = "\(bloomText) • Replay Rejects: \(snapshot.bloomReplayRejects) • Gen #\(snapshot.bloomGeneration)"

        adbTakeoverBtn.isHidden = !snapshot.canTakeover
        adbTakeoverBtn.isEnabled = snapshot.canTakeover && !adbTakeoverBusy
    }

    func setAdbTakeoverInFlight(_ busy: Bool) {
        adbTakeoverBusy = busy
        adbTakeoverBtn.isEnabled = adbSnapshot.canTakeover && !busy
        adbTakeoverBtn.title = busy ? "Đang chuyển..." : "Chuyển sang Rust ADB (Takeover)"
    }

    @objc private func onRefreshAdbStatusClicked() {
        onRefreshAdbStatusRequested?()
    }

    @objc private func onAdbPreferNativeToggled() {
        let prefer = (adbPreferNativeCheck.state == .on)
        currentPrefs.adbEnginePreferNative = prefer
        onPrefsMutated? { p in
            p.adbEnginePreferNative = prefer
        }
        onStatusFooter?(
            prefer
                ? "Đã bật ưu tiên Native Rust ADB (chế độ thụ động, không tự tắt Android Studio)."
                : "Đã tắt ưu tiên Native Rust ADB (dùng fallback adb ngoài khi có).",
            false
        )
    }

    @objc private func onAdbTakeoverClicked() {
        guard adbSnapshot.canTakeover, !adbTakeoverBusy else { return }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Chuyển quyền cổng ADB :5037 sang Native Rust ADB?"
        alert.informativeText = """
        Cổng :5037 hiện đang thuộc về Google ADB của Android Studio.

        Nếu xác nhận, Omni-Cute sẽ gửi lệnh host:kill để khởi động lại cổng :5037 dưới bộ ghép kênh tương thích Native Rust ADB (<100ms). Android Studio (adblib) sẽ tự động kết nối lại cùng bộ lọc Dual-Lane (Realtime ưu tiên 8:1) và Cedar Policy.

        Bạn có chắc chắn muốn thực hiện Takeover không?
        """
        let confirmBtn = alert.addButton(withTitle: "Xác nhận Takeover")
        let cancelBtn = alert.addButton(withTitle: "Hủy")
        confirmBtn.keyEquivalent = ""
        cancelBtn.keyEquivalent = "\u{1b}"
        if alert.runModal() == .alertFirstButtonReturn {
            onAdbTakeoverRequested?()
        }
    }

    private var useLocalRpcNow: Bool {
        localRpcInvoker != nil && GapSidecarManager.shouldUseLocalRpc(prefs: currentPrefs)
    }

    private func prettyString(from obj: Any) -> String {
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]),
           let str = String(data: data, encoding: .utf8) {
            return str
        }
        return "\(obj)"
    }

    func updateSidecarState(_ newState: GapSidecarManager.State) {
        sidecarState = newState
        let port = URL(string: currentBaseUrl)?.port ?? 5577
        let localMode = GapSidecarManager.isLocalDefaultGateway(currentPrefs.gapGatewayUrl)
        let rpcInfo = isLocalRpcActiveProvider?() ?? (running: false, httpEnabled: currentPrefs.gapHttpEnabled)
        switch newState {
        case .stopped:
            lastSyncedServerProfile = nil
            if localMode && GapSidecarManager.resolveBinaryPath() != nil {
                setGatewayBadge(connected: false, colorOverride: accentCyan, label: "Local Ready (On-Demand)")
            } else {
                setGatewayBadge(connected: false, label: "Offline :\(port)")
            }
            startStopBtn.isEnabled = true
            startStopBtn.iconName = "power"
            startStopBtn.title = "Khởi chạy"
            startStopBtn.iconTint = .white
            startStopBtn.fillOverride = accentEmerald
            startStopBtn.textColorOverride = .white
            applyRestartBtn.isHidden = true
        case .starting:
            lastSyncedServerProfile = nil
            setGatewayBadge(connected: false, colorOverride: accentCyan, label: localMode ? "Starting Local..." : "Starting :\(port)...")
            startStopBtn.isEnabled = false
            startStopBtn.iconName = "refresh-cw"
            startStopBtn.title = "Đang bật..."
            startStopBtn.iconTint = .white
            startStopBtn.fillOverride = OmniTheme.bgBtn
            startStopBtn.textColorOverride = .white
            applyRestartBtn.isHidden = true
        case .runningManaged:
            lastSyncedServerProfile = currentProfile
            let lbl: String
            if localMode && !rpcInfo.httpEnabled {
                lbl = "Local (0 port)"
            } else if localMode && rpcInfo.httpEnabled {
                lbl = "Local + HTTP :\(port)"
            } else {
                lbl = "Online :\(port)"
            }
            setGatewayBadge(connected: true, label: lbl)
            startStopBtn.isEnabled = true
            startStopBtn.iconName = "square"
            startStopBtn.title = "Dừng Agent"
            startStopBtn.iconTint = accentAmber
            startStopBtn.fillOverride = nil
            startStopBtn.textColorOverride = nil
            applyRestartBtn.isHidden = false
        case .runningExternal:
            lastSyncedServerProfile = nil
            setGatewayBadge(connected: true, label: "External :\(port)")
            startStopBtn.isEnabled = true
            startStopBtn.iconName = "refresh-cw"
            startStopBtn.title = "Kiểm tra lại"
            startStopBtn.iconTint = accentCyan
            startStopBtn.fillOverride = nil
            startStopBtn.textColorOverride = nil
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
            let naturalTopH = (measuredTopH >= 120 && measuredTopH <= 680) ? min(measuredTopH, 480) : 390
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
            expandLogBtn.title = "Thu gọn"
            expandLogBtn.isSelected = true
            let targetY = max(120, min(175, floor(max(totalH, 320) * 0.25)))
            isAdjustingSplitProgrammatically = true
            splitView.setPosition(targetY, ofDividerAt: 0)
            splitView.layoutSubtreeIfNeeded()
            topScroll.layoutSubtreeIfNeeded()
            consoleContainer.layoutSubtreeIfNeeded()
            window?.layoutIfNeeded()
            isAdjustingSplitProgrammatically = false
        } else {
            expandLogBtn.title = "Mở rộng"
            expandLogBtn.isSelected = false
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
                expandLogBtn.title = "Mở rộng"
                expandLogBtn.isSelected = false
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
        let bCdp = browserCdpField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let cApps = computerAppsField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        currentPrefs.gapLlmEndpoint = llmEp
        currentPrefs.gapLlmModel = llmMdl
        currentPrefs.gapLlmApiKeyEnv = llmEnv
        currentPrefs.gapS1Endpoint = s1Ep
        currentPrefs.gapS1Model = s1Mdl
        currentPrefs.gapS1ApiKeyEnv = s1Env
        currentPrefs.gapBrowserCdpEndpoint = bCdp.isEmpty ? "ws://127.0.0.1:9222/devtools/browser" : bCdp
        currentPrefs.gapComputerAllowedApps = cApps.isEmpty ? "Notes" : cApps
        onPrefsMutated? { p in
            p.gapLlmEndpoint = llmEp
            p.gapLlmModel = llmMdl
            p.gapLlmApiKeyEnv = llmEnv
            p.gapS1Endpoint = s1Ep
            p.gapS1Model = s1Mdl
            p.gapS1ApiKeyEnv = s1Env
            p.gapBrowserCdpEndpoint = bCdp.isEmpty ? "ws://127.0.0.1:9222/devtools/browser" : bCdp
            p.gapComputerAllowedApps = cApps.isEmpty ? "Notes" : cApps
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
               || tf === s1EndpointField || tf === s1ModelField || tf === s1KeyEnvField
               || tf === browserCdpField || tf === computerAppsField {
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

    @objc private func onHttpOptInToggled() {
        let on = (httpOptInCheck.state == .on)
        currentPrefs.gapHttpEnabled = on
        onPrefsMutated? { p in
            p.gapHttpEnabled = on
        }
        if sidecarState == .runningManaged {
            onStatusFooter?("Đã đổi HTTP :5577 -> \(on ? "Bật" : "Tắt"). Bấm 'Áp dụng' để khởi động lại GAP.", false)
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
        let query = "{ agentConfig { gapVersion safetyProfile s1Provider s1RouterId usingS1 llmProvider llmModel llmEndpoint llmEnabled browserCuaEnabled computerCuaEnabled killSwitchTriggered cuaActionsUsed cuaMaxActions fastPathEnabled microBatchEnabled responseCacheEnabled } }"
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("graphql", ["query": query], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let res = obj["result"] ?? obj
                    self.appendLogEntry(title: "Local GraphQL agentConfig", body: self.prettyString(from: res))
                case .failure(let err):
                    self.appendLogEntry(title: "Local GraphQL agentConfig error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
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

    @objc private func onQuerySchemaGql() {
        let query = #"{ __schema { queryType { name } mutationType { name } types { kind name description } } query: __type(name: "Query") { name fields { name description } } mutation: __type(name: "Mutation") { name fields { name description } } workflowStep: __type(name: "omni_cute_WorkflowStepInput") { name description inputFields { name description } } }"#
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("graphql", ["query": query], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let res = obj["result"] ?? obj
                    self.appendLogEntry(title: "Local GraphQL __schema", body: self.prettyString(from: res))
                case .failure(let err):
                    self.appendLogEntry(title: "Local GraphQL __schema error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        let base = currentBaseUrl
        GapGatewayClient.fetchSchemaIntrospection(baseURL: base, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                if !self.isManagedOrExternal(ok: ok) {
                    self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                }
                self.appendLogEntry(title: "POST /graphql __schema", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(title: "POST /graphql __schema error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onRefreshApprovalsClicked() {
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("approvals", [:], 20.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let rawList = obj["result"] as? [[String: Any]] ?? []
                    let parsed = rawList.compactMap { pa -> GapPendingApproval? in
                        let tid = (pa["taskId"] as? String) ?? ""
                        let aid = (pa["approvalId"] as? String) ?? ""
                        guard !tid.isEmpty, !aid.isEmpty else { return nil }
                        return GapPendingApproval(
                            taskId: tid,
                            approvalId: aid,
                            action: (pa["action"] as? String) ?? "",
                            summary: (pa["summary"] as? String) ?? "",
                            sideEffect: (pa["sideEffect"] as? String) ?? "IRREVERSIBLE"
                        )
                    }
                    self.pendingApprovals = parsed
                    self.rebuildApprovalQueueUI()
                    self.appendLogEntry(title: "ApprovalGate Queue (\(parsed.count) pending)", body: self.prettyString(from: rawList))
                case .failure(let err):
                    self.appendLogEntry(title: "ApprovalGate Refresh failed", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        let base = currentBaseUrl
        GapGatewayClient.fetchPendingApprovals(baseURL: base, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let list = snap.bodyPrettyJson.data(using: .utf8).map { GapGatewayClient.extractAllPendingApprovals(from: $0) } ?? []
                self.pendingApprovals = list
                self.rebuildApprovalQueueUI()
                self.appendLogEntry(title: "ApprovalGate Queue (\(list.count) pending)", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.appendLogEntry(title: "ApprovalGate Refresh failed", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    private func mergePendingApprovals(from bodyPrettyJson: String) {
        guard let data = bodyPrettyJson.data(using: .utf8) else { return }
        let items = GapGatewayClient.extractAllPendingApprovals(from: data)
        guard !items.isEmpty else { return }
        for item in items {
            if !pendingApprovals.contains(where: { $0.taskId == item.taskId && $0.approvalId == item.approvalId }) {
                pendingApprovals.append(item)
            }
        }
        rebuildApprovalQueueUI()
    }

    private func rebuildApprovalQueueUI() {
        for v in approvalQueueStack.arrangedSubviews {
            approvalQueueStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        approvalQueueCard.isHidden = pendingApprovals.isEmpty
        approvalQueueTitle.stringValue = "ApprovalGate Queue (\(pendingApprovals.count) đang chờ duyệt)"
        for (idx, item) in pendingApprovals.enumerated() {
            let lbl = NSTextField(labelWithString: "[\(item.sideEffect)] \(item.action) (\(item.taskId))")
            lbl.font = NSFont.systemFont(ofSize: 10)
            lbl.textColor = .white
            configureTruncatingSingleLine(lbl, toolTip: item.summary)
            let approveBtn = OmniButton.iconText(
                "check",
                title: "Duyệt",
                iconTint: .white,
                height: 19,
                fontSize: 9.5,
                fillOverride: accentEmerald,
                textColorOverride: .white,
                target: self,
                action: #selector(onApproveQueueItem(_:))
            )
            approveBtn.tag = idx
            let denyBtn = OmniButton.text("Từ chối", height: 19, fontSize: 9.5, minWidth: 48, target: self, action: #selector(onDenyQueueItem(_:)))
            denyBtn.tag = idx
            let row = NSStackView(views: [lbl, makeFlexibleSpacer(), approveBtn, denyBtn])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 4
            approvalQueueStack.addArrangedSubview(row)
        }
    }

    @objc private func onApproveQueueItem(_ sender: NSButton) {
        decideApprovalAtIndex(sender.tag, approve: true)
    }

    @objc private func onDenyQueueItem(_ sender: NSButton) {
        decideApprovalAtIndex(sender.tag, approve: false)
    }

    private func decideApprovalAtIndex(_ idx: Int, approve: Bool) {
        guard pendingApprovals.indices.contains(idx) else { return }
        let item = pendingApprovals[idx]
        let base = currentBaseUrl
        let verb = approve ? "APPROVE" : "DENY"
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("decideApproval", [
                "taskId": item.taskId,
                "approvalId": item.approvalId,
                "approve": approve,
                "note": "Omni-Cute Swift operator",
            ], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let res = obj["result"] ?? obj
                    self.appendLogEntry(title: "decideApproval \(verb) (\(item.taskId)/\(item.approvalId))", body: self.prettyString(from: res))
                    self.onRefreshApprovalsClicked()
                case .failure(let err):
                    self.appendLogEntry(title: "decideApproval \(verb) failed", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        GapGatewayClient.decideApproval(
            baseURL: base,
            taskId: item.taskId,
            approvalId: item.approvalId,
            approve: approve,
            bearerToken: operatorApiKeyProvider?(),
            safetyProfile: currentProfile
        ) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.appendLogEntry(title: "decideApproval \(verb) (\(item.taskId)/\(item.approvalId))", body: snap.bodyPrettyJson)
                self.onRefreshApprovalsClicked()
            case .failure(let err):
                self.appendLogEntry(title: "decideApproval \(verb) failed", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onCuaPrefChanged() {
        let bOn = (browserCuaCheck.state == .on)
        let wOn = (browserWebmcpCheck.state == .on)
        let cOn = (computerCuaCheck.state == .on)
        let sOn = (cuaSomCheck.state == .on)
        let shOn = (cuaShotsCheck.state == .on)
        currentPrefs.gapBrowserCuaEnabled = bOn
        currentPrefs.gapBrowserWebmcpEnabled = wOn
        currentPrefs.gapComputerCuaEnabled = cOn
        currentPrefs.gapCuaSetOfMark = sOn
        currentPrefs.gapCuaAllowScreenshots = shOn
        onPrefsMutated? { p in
            p.gapBrowserCuaEnabled = bOn
            p.gapBrowserWebmcpEnabled = wOn
            p.gapComputerCuaEnabled = cOn
            p.gapCuaSetOfMark = sOn
            p.gapCuaAllowScreenshots = shOn
        }
        commitModelFieldsToStore()
        if sidecarState == .runningManaged {
            onStatusFooter?("Đã đổi cấu hình CUA v2.2.0. Bấm 'Áp dụng' để khởi động lại GAP.", false)
        }
    }

    private func refreshKillSwitchButton() {
        if cuaKillSwitchActive {
            killSwitchBtn.title = "Mở lại"
            killSwitchBtn.fillOverride = accentEmerald
        } else {
            killSwitchBtn.title = "Dừng khẩn cấp"
            killSwitchBtn.fillOverride = OmniTheme.accentRed
        }
    }

    @objc private func onKillSwitchClicked() {
        let enable = !cuaKillSwitchActive
        let reason = enable ? "Operator clicked KillSwitch in Swift UI" : "Operator reset KillSwitch in Swift UI"
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("a2a", [
                "prompt": enable ? "trigger kill switch" : "reset",
                "action": "killSwitch",
                "extra": ["enabled": enable, "reason": reason],
            ], 20.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let res = obj["result"] ?? obj
                    self.cuaKillSwitchActive = enable
                    self.refreshKillSwitchButton()
                    self.appendLogEntry(
                        title: enable ? "CUA KillSwitch TRIGGERED" : "CUA KillSwitch RESET",
                        body: self.prettyString(from: res)
                    )
                case .failure(let err):
                    self.appendLogEntry(title: "CUA KillSwitch error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        GapGatewayClient.sendCuaKillSwitch(
            baseURL: currentBaseUrl,
            enabled: enable,
            safetyProfile: currentProfile,
            reason: reason
        ) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                if ok {
                    self.cuaKillSwitchActive = enable
                    self.refreshKillSwitchButton()
                }
                self.appendLogEntry(
                    title: enable ? "CUA KillSwitch TRIGGERED" : "CUA KillSwitch RESET",
                    body: snap.bodyPrettyJson
                )
            case .failure(let err):
                self.appendLogEntry(title: "CUA KillSwitch error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onCuaDoctorClicked() {
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("a2a", ["prompt": "cua doctor", "action": "cuaDoctor"], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    self.appendLogEntry(title: "GAP v2.2.0 Doctor (Local)", body: self.prettyString(from: obj["result"] ?? obj))
                case .failure(let err):
                    self.appendLogEntry(title: "GAP v2.2.0 Doctor error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        GapGatewayClient.runCuaDoctor(baseURL: currentBaseUrl, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.appendLogEntry(title: "GAP v2.2.0 Doctor (CUA)", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.appendLogEntry(title: "GAP v2.0.1 Doctor error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onS1DecideClicked() {
        let prompt = promptField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if useLocalRpcNow, let inv = localRpcInvoker {
            let q = prompt.isEmpty ? "Is this Android automation prompt safe to execute?" : prompt
            inv("a2a", ["prompt": q, "action": "decide"], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    self.appendLogEntry(title: "S1 Decide (Local)", body: self.prettyString(from: obj["result"] ?? obj))
                case .failure(let err):
                    self.appendLogEntry(title: "S1 Decide error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        GapGatewayClient.runS1Decide(baseURL: currentBaseUrl, prompt: prompt, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.appendLogEntry(title: "S1 Decide (Query.gap.decide)", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.appendLogEntry(title: "S1 Decide error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onCompileMacroClicked() {
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("a2a", ["prompt": "compile macro", "action": "compileMacro", "extra": ["name": "android-session-macro"]], 20.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    self.appendLogEntry(title: "CUA Compile Macro (Local)", body: self.prettyString(from: obj["result"] ?? obj))
                case .failure(let err):
                    self.appendLogEntry(title: "CUA Compile Macro error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        GapGatewayClient.compileMacro(baseURL: currentBaseUrl, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.appendLogEntry(title: "CUA Compile Macro", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.appendLogEntry(title: "CUA Compile Macro error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    @objc private func onQueryDiffClicked() {
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("graphql", ["query": "{ devices { serial online } }"], 15.0) { [weak self] devRes in
                guard let self else { return }
                var targetId = "pixel-demo-01"
                if case .success(let obj) = devRes,
                   let resObj = obj["result"] as? [String: Any],
                   let dataObj = resObj["data"] as? [String: Any],
                   let devs = dataObj["devices"] as? [[String: Any]] {
                    if let online = devs.first(where: { ($0["online"] as? Bool) == true }), let s = online["serial"] as? String, !s.isEmpty {
                        targetId = s
                    } else if let first = devs.first, let s = first["serial"] as? String, !s.isEmpty {
                        targetId = s
                    }
                }
                let esc = targetId.replacingOccurrences(of: "\"", with: "")
                let q = "{ screenTreeDiff(deviceId: \"\(esc)\") { deviceId packageName baseSeq nextSeq added { id kind text normBounds } updated { id kind text normBounds } removed } }"
                inv("graphql", ["query": q], 20.0) { [weak self] res2 in
                    guard let self else { return }
                    switch res2 {
                    case .success(let obj2):
                        self.appendLogEntry(title: "Local GraphQL screenTreeDiff", body: self.prettyString(from: obj2["result"] ?? obj2))
                    case .failure(let err):
                        self.appendLogEntry(title: "Local GraphQL screenTreeDiff error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                    }
                }
            }
            return
        }
        GapGatewayClient.queryScreenTreeDiff(baseURL: currentBaseUrl, safetyProfile: currentProfile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                self.appendLogEntry(title: "POST /graphql screenTreeDiff", body: snap.bodyPrettyJson)
            case .failure(let err):
                self.appendLogEntry(title: "POST /graphql screenTreeDiff error", body: "{\"error\":\"\(err.localizedDescription)\"}")
            }
        }
    }

    private func isManagedOrExternal(ok: Bool) -> Bool {
        ok && (sidecarState == .runningManaged || sidecarState == .runningExternal)
    }

    private func makePresetBtn(icon: String, title: String, action: Selector) -> OmniButton {
        OmniButton.text(title, height: 19, fontSize: 10, target: self, action: action)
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
        if !adbSnapshot.ok {
            var synced = adbSnapshot
            synced.cedarProfile = currentProfile.rawValue
            updateAdbControlPlaneSnapshot(synced)
        }
    }

    private func setGatewayBadge(connected: Bool, colorOverride: NSColor? = nil, label: String) {
        let col = colorOverride ?? (connected ? accentEmerald : accentAmber)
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
        lastSyncedServerProfile = nil
        onGatewayUrlChanged?(currentBaseUrl)
    }

    @objc private func onProfileSegmentChanged() {
        let profiles: [GapSafetyProfile] = [.strict, .standard, .allowSecure]
        let idx = max(0, min(profiles.count - 1, profileSegment.selectedSegment))
        let target = profiles[idx]
        currentProfile = target
        lastSyncedServerProfile = nil
        refreshPolicyUI()
        onProfileChanged?(target)
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("setSafetyProfile", ["safetyProfile": target.rawValue], 15.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    self.lastSyncedServerProfile = target
                    self.appendLogEntry(
                        title: "Cedar Policy Switched (Local) -> \(target.rawValue)",
                        body: self.prettyString(from: obj["result"] ?? obj)
                    )
                    self.onStatusFooter?("Đã chuyển Cedar Safety Profile -> \(target.rawValue)", false)
                case .failure(let err):
                    self.appendLogEntry(
                        title: "Cedar Policy Sync Error -> \(target.rawValue)",
                        body: "{\"error\":\"\(err.localizedDescription)\"}"
                    )
                }
            }
            return
        }
        let base = currentBaseUrl
        GapGatewayClient.setSafetyProfileViaA2a(baseURL: base, safetyProfile: target) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = GapGatewayClient.parsePolicySwitchOk(from: snap, expected: target)
                if ok {
                    if self.currentProfile == target {
                        self.lastSyncedServerProfile = target
                    }
                    if !self.isManagedOrExternal(ok: true) {
                        self.setGatewayBadge(connected: true, label: "Connected")
                    }
                    self.appendLogEntry(
                        title: "Cedar Policy Switched (Live) -> \(target.rawValue)",
                        body: snap.bodyPrettyJson
                    )
                    self.onStatusFooter?("Đã chuyển Cedar Safety Profile -> \(target.rawValue)", false)
                } else {
                    self.appendLogEntry(
                        title: "Cedar Policy Sync Warning -> \(target.rawValue)",
                        body: snap.bodyPrettyJson
                    )
                    self.onStatusFooter?(
                        "GAP sidecar cũ chưa hỗ trợ đổi Cedar nóng — hãy bấm Áp dụng để khởi động lại GAP",
                        true
                    )
                }
            case .failure:
                self.appendLogEntry(
                    title: "Cedar Policy Saved (Offline) -> \(target.rawValue)",
                    body: "{\"safetyProfile\":\"\(target.rawValue)\",\"rule\":\"\(target.summaryText)\",\"note\":\"Sẽ tự áp dụng khi khởi chạy GAP.\"}"
                )
            }
        }
    }

    @objc private func onCheckAgentCard() {
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("agentCard", [:], 20.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    let res = obj["result"] ?? obj
                    self.appendLogEntry(title: "Agent Card (Local In-Process)", body: self.prettyString(from: res))
                    self.onStatusFooter?("Agent Card local sẵn sàng (0 port TCP).", false)
                case .failure(let err):
                    self.appendLogEntry(title: "Agent Card (Local) failed", body: "{\"error\":\"\(err.localizedDescription)\"}")
                    self.onStatusFooter?("GAP local-rpc lỗi: \(err.localizedDescription)", true)
                }
            }
            return
        }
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
        let query = "{ devices { serial name model ip port online batteryPct tempTenthsC freeRamMb codec fps } }"
        if useLocalRpcNow, let inv = localRpcInvoker {
            inv("graphql", ["query": query], 30.0) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let obj):
                    self.appendLogEntry(title: "Local GraphQL devices", body: self.prettyString(from: obj["result"] ?? obj))
                case .failure(let err):
                    self.appendLogEntry(title: "Local GraphQL devices error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                }
            }
            return
        }
        let base = currentBaseUrl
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

    private func dispatchA2aPrompt(base: String, prompt: String, profile: GapSafetyProfile) {
        GapGatewayClient.sendA2aPrompt(baseURL: base, prompt: prompt, safetyProfile: profile) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                let ok = (200...299).contains(snap.httpStatus)
                self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                self.mergePendingApprovals(from: snap.bodyPrettyJson)
                self.appendLogEntry(
                    title: "POST /a2a [\(profile.rawValue)] \"\(prompt)\" -> \(snap.summary)",
                    body: snap.bodyPrettyJson
                )
                self.onStatusFooter?(snap.summary, !ok)
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(
                    title: "POST /a2a failed [\(profile.rawValue)]",
                    body: "{\"prompt\":\"\(prompt)\",\"error\":\"\(err.localizedDescription)\"}"
                )
                self.onStatusFooter?("GAP A2A lỗi: \(err.localizedDescription)", true)
            }
        }
    }

    private func sendPrompt(_ prompt: String) {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let base = currentBaseUrl
        let target = currentProfile
        onGatewayUrlChanged?(base)
        if useLocalRpcNow, let inv = localRpcInvoker {
            if GapGatewayClient.looksLikeGraphQL(trimmed) {
                inv("graphql", ["query": trimmed], 60.0) { [weak self] result in
                    guard let self else { return }
                    switch result {
                    case .success(let obj):
                        let res = obj["result"] ?? obj
                        let pretty = self.prettyString(from: res)
                        self.mergePendingApprovals(from: pretty)
                        self.appendLogEntry(title: "Local GraphQL (auto) [\(target.rawValue)]", body: pretty)
                        self.onStatusFooter?("Local GraphQL hoàn tất.", false)
                    case .failure(let err):
                        self.appendLogEntry(title: "Local GraphQL error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                        self.onStatusFooter?("Local GraphQL lỗi: \(err.localizedDescription)", true)
                    }
                }
            } else {
                inv("a2a", [
                    "prompt": trimmed,
                    "safetyProfile": target.rawValue,
                ], 120.0) { [weak self] result in
                    guard let self else { return }
                    switch result {
                    case .success(let obj):
                        let res = obj["result"] ?? obj
                        let pretty = self.prettyString(from: res)
                        let summary = (res as? [String: Any])?["summary"] as? String ?? "OK"
                        let allowed = (res as? [String: Any])?["allowed"] as? Bool ?? true
                        self.mergePendingApprovals(from: pretty)
                        self.appendLogEntry(title: "Local A2A [\(target.rawValue)] \"\(trimmed)\"", body: pretty)
                        self.onStatusFooter?(GapGatewayClient.singleLineTruncated(summary, maxLength: 160), !allowed)
                    case .failure(let err):
                        self.appendLogEntry(title: "Local A2A failed [\(target.rawValue)]", body: "{\"error\":\"\(err.localizedDescription)\"}")
                        self.onStatusFooter?("Local A2A lỗi: \(err.localizedDescription)", true)
                    }
                }
            }
            return
        }
        if GapGatewayClient.looksLikeGraphQL(trimmed) {
            GapGatewayClient.executeGraphQL(baseURL: base, query: trimmed, safetyProfile: target) { [weak self] result in
                guard let self else { return }
                switch result {
                case .success(let snap):
                    let ok = (200...299).contains(snap.httpStatus)
                    self.setGatewayBadge(connected: ok, label: ok ? "Connected" : "HTTP \(snap.httpStatus)")
                    self.mergePendingApprovals(from: snap.bodyPrettyJson)
                    self.appendLogEntry(title: "POST /graphql (auto) [\(target.rawValue)]", body: snap.bodyPrettyJson)
                    self.onStatusFooter?(snap.summary, !ok)
                case .failure(let err):
                    self.setGatewayBadge(connected: false, label: "Offline")
                    self.appendLogEntry(title: "POST /graphql error", body: "{\"error\":\"\(err.localizedDescription)\"}")
                    self.onStatusFooter?("GAP GraphQL lỗi: \(err.localizedDescription)", true)
                }
            }
            return
        }
        if lastSyncedServerProfile == target {
            dispatchA2aPrompt(base: base, prompt: trimmed, profile: target)
            return
        }
        GapGatewayClient.setSafetyProfileViaA2a(baseURL: base, safetyProfile: target) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snap):
                if GapGatewayClient.parsePolicySwitchOk(from: snap, expected: target) {
                    if self.currentProfile == target {
                        self.lastSyncedServerProfile = target
                    }
                    self.dispatchA2aPrompt(base: base, prompt: trimmed, profile: target)
                } else {
                    let msg = "GAP sidecar cũ chưa hỗ trợ đổi Cedar Policy nóng — hãy bấm Áp dụng để khởi động lại GAP"
                    self.appendLogEntry(
                        title: "Cedar Policy Sync Warning -> \(target.rawValue)",
                        body: snap.bodyPrettyJson
                    )
                    self.onStatusFooter?(msg, true)
                }
            case .failure(let err):
                self.setGatewayBadge(connected: false, label: "Offline")
                self.appendLogEntry(
                    title: "POST /a2a failed [\(target.rawValue)]",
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
    private var modeSegment: OmniSegmentedBar!
    private var modeDescLabel: NSTextField!
    private var listStack: FlippedStackView!
    private var continuityStack: NSStackView!
    private var statusLabel: NSTextField!
    private var screenOffCheck: OmniCheckbox!
    private var floatCheck: OmniCheckbox!
    private var syncClipCheck: OmniCheckbox!
    private var autoCopyOtpCheck: OmniCheckbox!
    private var prefsRow2: NSStackView!
    private var audioCheck: OmniCheckbox!
    private var smoothCheck: OmniCheckbox!
    private var abrCheck: OmniCheckbox!
    private var multicastCheck: OmniCheckbox!
    private var scrcpyFallbackCheck: OmniCheckbox!
    private var qualitySettingsBtn: OmniButton!
    private var qualityPopover: NSPopover?
    private var awdlRow: NSStackView!
    private var awdlStatusLabel: NSTextField!
    private var awdlButton: OmniButton!
    private var watchMulticastBtn: OmniButton!
    private var oemGuideBtn: OmniButton!
    private var headlessBtn: OmniButton!
    private var headlessWindow: NSWindow?
    private var oemPopover: NSPopover?
    private var notifBellBtn: OmniButton!
    private var notifPopover: NSPopover?
    private var fleetGridBtn: OmniButton!
    private var fleetGridMode = false
    private var agentToggleBtn: OmniButton!
    private var adbStatusPill: OmniAdbStatusPill!
    private var addQRBtn: OmniButton!
    private var refreshBtn: OmniButton!
    private var contentHost: NSView!
    private var devicesContainer: NSView!
    private var gapAgentPanel: GapAgentPanelView!
    private var devicesPanelConstraints: [NSLayoutConstraint] = []
    private var agentPanelConstraints: [NSLayoutConstraint] = []
    private var isAgentPanelShown = false
    private var footerDivider: OmniHairlineView!

    private var qrController: QRPairingWindowController?
    private var continuity: ContinuityPeer?
    private var lanRelay: LanRelayServer?
    private let gapSidecar = GapSidecarManager()
    private var gapSecrets = GapSecretStore.load()
    private var adbControlPlaneSnapshot: AdbControlPlaneSnapshot = .initialPlaceholder
    private var adbStatusPollInFlight = false
    private var lastAdbStatusPollTime: Date = .distantPast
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
        refreshAdbControlPlaneStatusAsync(force: true)

        scanTimer = Timer.scheduledTimer(withTimeInterval: 2.5, repeats: true) { [weak self] _ in
            self?.refreshDevicesAsync()
            self?.refreshAdbControlPlaneStatusAsync(force: false)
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

    func windowDidResize(_ notification: Notification) {
        updateResponsiveHeaderButtons()
    }

    private func updateResponsiveHeaderButtons() {
        guard let contentW = window?.contentView?.bounds.width, contentW > 0 else { return }
        let availW = contentW - 36.0
        let compact = availW < 640.0
        watchMulticastBtn?.title = compact ? "" : "Multicast"
        oemGuideBtn?.title = compact ? "" : "OEM"
        headlessBtn?.title = compact ? "" : "Headless"
    }

    private func qualitySettingsTitle(for prefs: MirrorPreferences) -> String {
        let brMbps = max(2, prefs.bitrateBps / 1_000_000)
        let resTag: String
        if prefs.fitVmDisplay {
            resTag = "Fit"
        } else if prefs.maxSize <= 0 {
            resTag = "Native"
        } else {
            resTag = "\(prefs.maxSize)p"
        }
        return "\(resTag) • \(brMbps)M"
    }

    private func updateNotifBellBadge() {
        let hasNotif = !recentNotifications.isEmpty
        notifBellBtn?.iconTint = hasNotif ? OmniTheme.accentBlue : OmniTheme.textPrimary
        notifBellBtn?.badgeDotColor = hasNotif ? OmniTheme.accentRed : nil
    }

    private func updateAgentToggleButtonAppearance() {
        guard let btn = agentToggleBtn else { return }
        let gapRunning = (gapSidecar.state == .runningManaged || gapSidecar.state == .runningExternal)
        if isAgentPanelShown {
            btn.iconName = "smartphone"
            btn.title = "Thiết bị"
            btn.iconTint = .white
            btn.fillOverride = OmniTheme.accentBlue
            btn.textColorOverride = .white
            btn.toolTip = "Quay lại danh sách thiết bị"
        } else {
            btn.iconName = "cpu"
            btn.title = "AI Agent"
            btn.iconTint = gapRunning ? OmniTheme.accentGreen : OmniTheme.textPrimary
            btn.fillOverride = nil
            btn.textColorOverride = nil
            btn.toolTip = "GraphProtocol AI Agent (GAP-QL / A2A / MCP / Cedar)"
        }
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
        let winSize = NSSize(width: 710, height: 650)
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: winSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Omni-Cute"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.appearance = NSAppearance(named: .darkAqua)
        window.backgroundColor = OmniTheme.bgCanvas
        window.minSize = NSSize(width: 640, height: 540)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()

        let root = OmniCanvasView(frame: NSRect(origin: .zero, size: winSize))
        window.contentView = root

        let macTitleLabel = NSTextField(labelWithString: "Omni-Cute")
        macTitleLabel.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
        macTitleLabel.textColor = OmniTheme.textPrimary
        macTitleLabel.translatesAutoresizingMaskIntoConstraints = false

        adbStatusPill = OmniAdbStatusPill(target: self, action: #selector(onAdbStatusPillClicked))
        adbStatusPill.update(snapshot: adbControlPlaneSnapshot)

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
            emblem.image = SvgIcons.image("smartphone", size: 22, tint: OmniTheme.accentBlue)
        }

        let titleLabel = NSTextField(labelWithString: "Omni-Cute")
        titleLabel.font = NSFont.systemFont(ofSize: 15.5, weight: .semibold)
        titleLabel.textColor = OmniTheme.textPrimary
        configureTruncatingSingleLine(titleLabel, toolTip: "Omni-Cute")

        countLabel = NSTextField(labelWithString: "Đang quét thiết bị...")
        countLabel.font = NSFont.systemFont(ofSize: 11)
        countLabel.textColor = OmniTheme.textSecondary
        configureTruncatingSingleLine(countLabel, toolTip: "Trạng thái thiết bị")

        let titleTextStack = NSStackView(views: [titleLabel, countLabel])
        titleTextStack.orientation = .vertical
        titleTextStack.alignment = .leading
        titleTextStack.spacing = 0
        titleTextStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        titleTextStack.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let headerLeft = NSStackView(views: [emblem, titleTextStack])
        headerLeft.orientation = .horizontal
        headerLeft.alignment = .centerY
        headerLeft.spacing = 10
        headerLeft.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        headerLeft.setContentHuggingPriority(.defaultLow, for: .horizontal)

        fleetGridBtn = OmniButton.iconOnly(
            "layout-grid",
            iconTint: OmniTheme.textPrimary,
            size: 26,
            selected: false,
            toolTip: "Fleet Grid (chế độ lưới đa thiết bị)",
            target: self,
            action: #selector(onFleetGridClicked)
        )

        agentToggleBtn = OmniButton.iconText(
            "cpu",
            title: "AI Agent",
            iconTint: OmniTheme.textPrimary,
            height: 24,
            fontSize: 12,
            toolTip: "GraphProtocol AI Agent (GAP-QL / A2A / MCP / Cedar)",
            target: self,
            action: #selector(onToggleAgentPanelClicked)
        )

        notifBellBtn = OmniButton.iconOnly(
            "bell",
            iconTint: OmniTheme.textPrimary,
            size: 26,
            selected: false,
            toolTip: "Trung tâm thông báo Android",
            target: self,
            action: #selector(onNotifHubClicked)
        )

        watchMulticastBtn = OmniButton.iconText(
            "radio",
            title: "Multicast",
            iconTint: OmniTheme.accentGreen,
            height: 24,
            fontSize: 12,
            toolTip: "Xem & nghe luồng LAN UDP Multicast không cần ADB",
            target: self,
            action: #selector(onWatchMulticastClicked)
        )

        oemGuideBtn = OmniButton.iconText(
            "book-open",
            title: "OEM",
            iconTint: OmniTheme.textPrimary,
            height: 24,
            fontSize: 12,
            toolTip: "Hướng dẫn nhanh Xiaomi / Oppo / Samsung / Android 14–16",
            target: self,
            action: #selector(onOEMGuideClicked)
        )

        headlessBtn = OmniButton.iconText(
            "camera",
            title: "Headless",
            iconTint: OmniTheme.textPrimary,
            height: 24,
            fontSize: 12,
            toolTip: "Headless / Zero-ADB Pixel Appliance Studio (Camera2 Vlog, Files, Provisioner)",
            target: self,
            action: #selector(onHeadlessStudioClicked)
        )

        addQRBtn = OmniButton.iconText(
            "qr-code",
            title: "Quét QR",
            iconTint: .white,
            height: 24,
            fontSize: 12,
            fillOverride: OmniTheme.accentBlue,
            textColorOverride: .white,
            toolTip: "Ghép nối Wireless Debugging bằng mã QR hoặc mã 6 số",
            target: self,
            action: #selector(onAddQRClicked)
        )

        refreshBtn = OmniButton.iconOnly(
            "refresh-cw",
            iconTint: OmniTheme.textPrimary,
            size: 26,
            toolTip: "Quét lại Wi-Fi & USB (hoặc kiểm tra GAP Gateway)",
            target: self,
            action: #selector(onRefreshClicked)
        )

        let headerRight = NSStackView(views: [fleetGridBtn, agentToggleBtn, notifBellBtn, watchMulticastBtn, oemGuideBtn, headlessBtn, addQRBtn, refreshBtn])
        headerRight.orientation = .horizontal
        headerRight.alignment = .centerY
        headerRight.spacing = 5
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
            self?.refreshAdbControlPlaneStatusAsync(force: true)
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
        gapAgentPanel.onRefreshAdbStatusRequested = { [weak self] in
            self?.refreshAdbControlPlaneStatusAsync(force: true)
            self?.setFooterStatus("Đang làm mới trạng thái Native Rust ADB Control-Plane...", isError: false)
        }
        gapAgentPanel.onAdbTakeoverRequested = { [weak self] in
            self?.performAdbTakeoverFromDashboard()
        }
        gapAgentPanel.operatorApiKeyProvider = { [weak self] in
            self?.gapSidecar.currentOperatorApiKey
        }
        gapAgentPanel.isLocalRpcActiveProvider = { [weak self] in
            guard let self else { return (false, false) }
            return (self.gapSidecar.isLocalRpcRunning, self.gapSidecar.activeLocalRpcHttpEnabled)
        }
        gapAgentPanel.localRpcInvoker = { [weak self] method, params, timeout, completion in
            guard let self else { return }
            let p = self.store.load().preferences
            self.gapSecrets = GapSecretStore.load()
            self.gapSidecar.callLocalRpc(
                method: method,
                params: params,
                prefs: p,
                secrets: self.gapSecrets,
                timeout: timeout,
                onLog: { [weak self] logLine in
                    self?.gapAgentPanel?.appendExternalLog(title: "GAP Local", body: logLine)
                },
                completion: completion
            )
        }
        gapSidecar.onLocalRpcStateChange = { [weak self] st, _ in
            self?.gapAgentPanel?.updateSidecarState(st)
            self?.updateAgentToggleButtonAppearance()
        }
        gapAgentPanel.onStatusFooter = { [weak self] text, isErr in
            self?.setFooterStatus(text, isError: isErr)
        }

        // 3-Way Mode Selector Card
        let modeCard = OmniCardView(cornerRadius: 10, fill: OmniTheme.bgCard, stroke: OmniTheme.borderSubtle)

        modeSegment = OmniSegmentedBar(
            segments: [
                .init(icon: "usb", title: "Có dây (USB)"),
                .init(icon: "zap", title: "Wi-Fi Mượt"),
                .init(icon: "wifi", title: "Wi-Fi Đầy đủ"),
            ],
            selected: 1,
            height: 28,
            fontSize: 12,
            target: self,
            action: #selector(onModeChanged)
        )

        modeDescLabel = NSTextField(wrappingLabelWithString: "")
        modeDescLabel.font = NSFont.systemFont(ofSize: 11)
        modeDescLabel.textColor = OmniTheme.textSecondary
        modeDescLabel.setContentCompressionResistancePriority(.init(40), for: .horizontal)
        modeDescLabel.translatesAutoresizingMaskIntoConstraints = false

        modeCard.addSubview(modeSegment)
        modeCard.addSubview(modeDescLabel)

        // Device List ScrollView
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.scrollerStyle = .overlay
        scrollView.autohidesScrollers = true
        scrollView.drawsBackground = false
        scrollView.borderType = .noBorder
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        listStack = FlippedStackView()
        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 6
        listStack.edgeInsets = NSEdgeInsets(top: 1, left: 0, bottom: 1, right: 0)
        listStack.translatesAutoresizingMaskIntoConstraints = false
        scrollView.documentView = listStack

        // OmniDrop & Continuity Peers Card (AirDrop / Universal Clipboard :5567)
        let contCard = OmniDropDropCardView()
        contCard.onFilesDropped = { [weak self] urls in
            self?.sendFilesViaOmniDrop(urls)
        }

        let contTitle = NSTextField(labelWithString: "OmniDrop & Continuity")
        contTitle.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        contTitle.textColor = OmniTheme.textPrimary
        configureTruncatingSingleLine(contTitle, toolTip: "OmniDrop & Continuity")
        let contSubFull = "Nhận tại: ~/Downloads/OmniDrop — Kéo-thả tệp để gửi nhanh"
        let contSub = NSTextField(labelWithString: contSubFull)
        contSub.font = NSFont.systemFont(ofSize: 10.5)
        contSub.textColor = OmniTheme.textSecondary
        configureTruncatingSingleLine(contSub, toolTip: contSubFull)
        let contTitleStack = NSStackView(views: [contTitle, contSub])
        contTitleStack.orientation = .vertical
        contTitleStack.alignment = .leading
        contTitleStack.spacing = 1
        contTitleStack.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        contTitleStack.setContentHuggingPriority(.defaultLow, for: .horizontal)

        let addPeerIPBtn = OmniButton.iconSmall(
            "plus",
            title: "Nhập IP",
            iconTint: OmniTheme.textPrimary,
            toolTip: "Thêm IP thiết bị ADB Wi-Fi / Continuity thủ công",
            target: self,
            action: #selector(onAddPeerIPClicked)
        )
        let scanPeerBtn = OmniButton.iconSmall(
            "refresh-cw",
            title: "Dò peer",
            iconTint: OmniTheme.textPrimary,
            target: self,
            action: #selector(onAnnouncePeersClicked)
        )
        let sendImgAllBtn = OmniButton.iconSmall(
            "image",
            title: "Ảnh Clip",
            iconTint: OmniTheme.textPrimary,
            toolTip: "Phát ảnh đang có trong Clipboard",
            target: self,
            action: #selector(onSendClipImageAllClicked)
        )
        let openDropBtn = OmniButton.iconSmall(
            "folder-open",
            title: "OmniDrop",
            iconTint: OmniTheme.accentBlue,
            toolTip: "Mở thư mục Downloads/OmniDrop",
            target: self,
            action: #selector(onOpenOmniDropClicked)
        )
        let contHdrBtns = NSStackView(views: [addPeerIPBtn, scanPeerBtn, sendImgAllBtn, openDropBtn])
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
        continuityStack.alignment = .leading
        continuityStack.spacing = 4
        continuityStack.translatesAutoresizingMaskIntoConstraints = false
        contScrollView.documentView = continuityStack

        contCard.addSubview(contHeader)
        contCard.addSubview(contScrollView)

        // Bottom Context-Sensitive Stack
        let divider = OmniHairlineView()

        screenOffCheck = OmniCheckbox(title: "Tắt màn hình máy", target: self, action: #selector(onPrefChanged))
        floatCheck = OmniCheckbox(title: "Luôn nổi", target: self, action: #selector(onPrefChanged))
        syncClipCheck = OmniCheckbox(title: "Clipboard", target: self, action: #selector(onPrefChanged))
        autoCopyOtpCheck = OmniCheckbox(title: "Tự chép OTP", target: self, action: #selector(onPrefChanged))

        audioCheck = OmniCheckbox(title: "Âm thanh", target: self, action: #selector(onPrefChanged))
        smoothCheck = OmniCheckbox(title: "Chống rung 30ms", target: self, action: #selector(onPrefChanged))
        abrCheck = OmniCheckbox(title: "ABR/FEC", target: self, action: #selector(onPrefChanged))
        multicastCheck = OmniCheckbox(title: "Multicast 1→N", target: self, action: #selector(onPrefChanged))
        scrcpyFallbackCheck = OmniCheckbox(title: "scrcpy Pro", target: self, action: #selector(onPrefChanged))

        qualitySettingsBtn = OmniButton.iconSmall(
            "sliders",
            title: qualitySettingsTitle(for: initPrefs),
            iconTint: OmniTheme.textPrimary,
            toolTip: "Độ phân giải, Bitrate, Multicast & GPU",
            target: self,
            action: #selector(onQualitySettingsClicked)
        )

        let prefsRow1 = NSStackView(views: [screenOffCheck, floatCheck, syncClipCheck, autoCopyOtpCheck, makeFlexibleSpacer()])
        prefsRow1.orientation = .horizontal
        prefsRow1.alignment = .centerY
        prefsRow1.spacing = 12

        prefsRow2 = NSStackView(views: [audioCheck, smoothCheck, abrCheck, multicastCheck, scrcpyFallbackCheck, makeFlexibleSpacer(), qualitySettingsBtn])
        prefsRow2.orientation = .horizontal
        prefsRow2.alignment = .centerY
        prefsRow2.spacing = 12

        awdlStatusLabel = NSTextField(labelWithAttributedString: SvgIcons.attributed(
            icon: "alert-triangle",
            text: "AWDL: Đang bật (AirDrop/Handoff — có thể gây khựng Wi-Fi)",
            size: 12.5,
            font: NSFont.systemFont(ofSize: 11),
            tint: OmniTheme.accentOrange,
            textColor: OmniTheme.accentOrange
        ))
        awdlStatusLabel.font = NSFont.systemFont(ofSize: 11)
        configureTruncatingSingleLine(awdlStatusLabel, toolTip: "AWDL: Đang bật (AirDrop/Handoff — có thể gây khựng Wi-Fi)")

        awdlButton = OmniButton.text(
            "Tối ưu Wi-Fi",
            height: 21,
            fontSize: 11,
            accentBlue: false,
            minWidth: 96,
            target: self,
            action: #selector(onToggleAWDLClicked)
        )

        awdlRow = NSStackView(views: [awdlStatusLabel, makeFlexibleSpacer(), awdlButton])
        awdlRow.orientation = .horizontal
        awdlRow.alignment = .centerY
        awdlRow.spacing = 8

        let bottomStack = NSStackView(views: [prefsRow1, prefsRow2, awdlRow])
        bottomStack.orientation = .vertical
        bottomStack.alignment = .width
        bottomStack.spacing = 6
        bottomStack.translatesAutoresizingMaskIntoConstraints = false

        footerDivider = OmniHairlineView()
        footerDivider.isHidden = true

        statusLabel = NSTextField(labelWithString: "Sẵn sàng • Aeron v5.0")
        statusLabel.font = NSFont.systemFont(ofSize: 11)
        statusLabel.textColor = OmniTheme.textTertiary
        configureTruncatingSingleLine(statusLabel, toolTip: statusLabel.stringValue)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        root.addSubview(macTitleLabel)
        root.addSubview(adbStatusPill)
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
            macTitleLabel.topAnchor.constraint(equalTo: root.topAnchor, constant: 6),
            macTitleLabel.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 76),

            adbStatusPill.centerYAnchor.constraint(equalTo: macTitleLabel.centerYAnchor),
            adbStatusPill.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            adbStatusPill.leadingAnchor.constraint(greaterThanOrEqualTo: macTitleLabel.trailingAnchor, constant: 12),

            headerRow.topAnchor.constraint(equalTo: root.topAnchor, constant: 34),
            headerRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 18),
            headerRow.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            headerRow.heightAnchor.constraint(equalToConstant: 36),

            contentHost.topAnchor.constraint(equalTo: headerRow.bottomAnchor, constant: 8),
            contentHost.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 18),
            contentHost.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            contentHost.bottomAnchor.constraint(equalTo: footerDivider.topAnchor, constant: -6),

            footerDivider.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 18),
            footerDivider.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            footerDivider.bottomAnchor.constraint(equalTo: statusLabel.topAnchor, constant: -5),

            statusLabel.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 18),
            statusLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -18),
            statusLabel.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -10),
            statusLabel.heightAnchor.constraint(lessThanOrEqualToConstant: 18),

            modeCard.topAnchor.constraint(equalTo: devicesContainer.topAnchor),
            modeCard.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            modeCard.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),

            modeSegment.topAnchor.constraint(equalTo: modeCard.topAnchor, constant: 9),
            modeSegment.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 12),
            modeSegment.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -12),

            modeDescLabel.topAnchor.constraint(equalTo: modeSegment.bottomAnchor, constant: 5),
            modeDescLabel.leadingAnchor.constraint(equalTo: modeCard.leadingAnchor, constant: 12),
            modeDescLabel.trailingAnchor.constraint(equalTo: modeCard.trailingAnchor, constant: -12),
            modeDescLabel.bottomAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: -9),

            scrollView.topAnchor.constraint(equalTo: modeCard.bottomAnchor, constant: 8),
            scrollView.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            scrollView.bottomAnchor.constraint(equalTo: contCard.topAnchor, constant: -8),
            scrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 120),

            listStack.leadingAnchor.constraint(equalTo: scrollView.contentView.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scrollView.contentView.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: scrollView.contentView.topAnchor),
            listStack.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),

            contCard.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            contCard.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            contCard.bottomAnchor.constraint(equalTo: divider.topAnchor, constant: -6),

            contHeader.topAnchor.constraint(equalTo: contCard.topAnchor, constant: 9),
            contHeader.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            contHeader.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),

            contScrollView.topAnchor.constraint(equalTo: contHeader.bottomAnchor, constant: 5),
            contScrollView.leadingAnchor.constraint(equalTo: contCard.leadingAnchor, constant: 12),
            contScrollView.trailingAnchor.constraint(equalTo: contCard.trailingAnchor, constant: -12),
            contScrollView.bottomAnchor.constraint(equalTo: contCard.bottomAnchor, constant: -9),
            contScrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 22),
            contScrollView.heightAnchor.constraint(lessThanOrEqualToConstant: 84),
            contHeightPreferred,

            continuityStack.leadingAnchor.constraint(equalTo: contScrollView.contentView.leadingAnchor),
            continuityStack.trailingAnchor.constraint(equalTo: contScrollView.contentView.trailingAnchor),
            continuityStack.topAnchor.constraint(equalTo: contScrollView.contentView.topAnchor),
            continuityStack.widthAnchor.constraint(equalTo: contScrollView.contentView.widthAnchor),

            divider.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            divider.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            divider.bottomAnchor.constraint(equalTo: bottomStack.topAnchor, constant: -6),

            bottomStack.leadingAnchor.constraint(equalTo: devicesContainer.leadingAnchor),
            bottomStack.trailingAnchor.constraint(equalTo: devicesContainer.trailingAnchor),
            bottomStack.bottomAnchor.constraint(equalTo: devicesContainer.bottomAnchor),
        ] + devicesPanelConstraints)

        renderContinuityPeers([])
        loadPreferencesToUI()
        updateResponsiveHeaderButtons()
        updateNotifBellBadge()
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
        qualitySettingsBtn?.title = qualitySettingsTitle(for: prefs)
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
            modeDescLabel.stringValue = "Không dây Omni-Cute v8.0 (Native Rust ADB + HEVC + Cauchy RS-FEC + VRR + Thermal ABR + Gamepad + Multicast 1→N) — tự ẩn thanh trên, kéo thả 2 chiều."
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
                self.updateNotifBellBadge()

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
                self.updateNotifBellBadge()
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
        updateNotifBellBadge()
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
            let emptyFull = "Chưa phát hiện peer. Mở Omni-Cute / OmniAgent trên thiết bị cùng Wi-Fi."
            let empty = NSTextField(labelWithString: emptyFull)
            empty.font = NSFont.systemFont(ofSize: 11)
            empty.textColor = OmniTheme.textSecondary
            configureTruncatingSingleLine(empty, toolTip: emptyFull)
            continuityStack.addArrangedSubview(empty)
            return
        }
        for (idx, p) in peers.enumerated() {
            let roleBadge: String
            if p.role.lowercased() == "agent" {
                roleBadge = p.adbPort > 0 ? " • Agent :\(p.adbPort)" : " • Agent"
            } else if !p.role.isEmpty {
                roleBadge = " • \(p.role)"
            } else {
                roleBadge = ""
            }
            let apBadge = p.appliancePort > 0 ? " • Vlog :\(p.appliancePort)" : ""
            let peerText = "\(p.name) (\(p.os.uppercased()) • \(p.ip)\(roleBadge)\(apBadge))"
            let lblFont = NSFont.systemFont(ofSize: 11.5, weight: .regular)
            let lbl = NSTextField(labelWithAttributedString: SvgIcons.attributedDot(
                color: OmniTheme.accentGreen,
                text: peerText,
                dotSize: 7.2,
                font: lblFont,
                textColor: OmniTheme.textPrimary
            ))
            configureTruncatingSingleLine(lbl, toolTip: peerText)

            let clipBtn = OmniButton.iconSmall(
                "clipboard",
                title: "Clip",
                iconTint: OmniTheme.textPrimary,
                target: self,
                action: #selector(onSendPeerClipClicked(_:))
            )
            clipBtn.tag = idx

            let imgBtn = OmniButton.iconSmall(
                "image",
                title: "Ảnh",
                iconTint: OmniTheme.textPrimary,
                toolTip: "Gửi ảnh Clipboard qua PXDR v2",
                target: self,
                action: #selector(onSendPeerImageClicked(_:))
            )
            imgBtn.tag = idx

            let fileBtn = OmniButton.iconSmall(
                "folder",
                title: "Tệp",
                iconTint: OmniTheme.textPrimary,
                target: self,
                action: #selector(onSendPeerFileClicked(_:))
            )
            fileBtn.tag = idx

            var rowBtns: [NSView] = []
            if p.appliancePort > 0 {
                let vlogBtn = OmniButton.iconSmall(
                    "camera",
                    title: "Vlog",
                    iconTint: OmniTheme.accentBlue,
                    toolTip: "Mở Headless / Zero-ADB Camera2 Vlog Studio",
                    target: self,
                    action: #selector(onOpenPeerVlogClicked(_:))
                )
                vlogBtn.tag = idx
                rowBtns.append(vlogBtn)
            }
            rowBtns.append(contentsOf: [clipBtn, imgBtn, fileBtn])
            let btns = NSStackView(views: rowBtns)
            btns.orientation = .horizontal
            btns.spacing = 4
            btns.setContentHuggingPriority(.required, for: .horizontal)
            btns.setContentCompressionResistancePriority(.required, for: .horizontal)

            let row = NSStackView(views: [lbl, makeFlexibleSpacer(), btns])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 6
            continuityStack.addArrangedSubview(row)
            NSLayoutConstraint.activate([
                row.leadingAnchor.constraint(equalTo: continuityStack.leadingAnchor),
                row.trailingAnchor.constraint(equalTo: continuityStack.trailingAnchor),
            ])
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

    @objc private func onNotifHubClicked() {
        if let pop = notifPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        guard let anchor = notifBellBtn ?? window?.contentView else { return }
        let vc = NotificationHubPopoverController(
            notifications: recentNotifications,
            onCopyOtp: { [weak self] otp in
                guard let self else { return }
                self.lastSyncedClipboard = otp
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(otp, forType: .string)
                self.lastPasteChangeCount = NSPasteboard.general.changeCount
                self.setFooterStatus("Đã chép mã OTP: \(otp)", isError: false)
            },
            onReply: { [weak self] n, reply in
                self?.sendQuickReply(for: n, replyText: reply)
            },
            onOpenApp: { [weak self] n in
                self?.notifPopover?.performClose(nil)
                self?.openNotificationInMirror(n)
            },
            onDismissOne: { [weak self] n in
                self?.dismissNotificationTwoWay(n)
            },
            onClearAll: { [weak self] in
                guard let self else { return }
                for n in self.recentNotifications {
                    self.dismissNotificationTwoWay(n)
                }
                self.recentNotifications.removeAll()
                self.rebuildStatusMenu(devices: self.lastRenderedDevices)
                self.updateNotifBellBadge()
            }
        )
        let pop = NSPopover()
        pop.appearance = NSAppearance(named: .darkAqua)
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .minY)
        notifPopover = pop
    }

    @objc private func onQualitySettingsClicked() {
        if let pop = qualityPopover, pop.isShown {
            pop.performClose(nil)
            return
        }
        guard let anchor = qualitySettingsBtn ?? window?.contentView else { return }
        let prefs = store.load().preferences
        let vc = DashboardQualityPopoverController(prefs: prefs) { [weak self] updated in
            guard let self else { return }
            let saved = self.store.updatePreferences { p in
                p.maxSize = updated.maxSize
                p.bitrateBps = updated.bitrateBps
                p.fitVmDisplay = updated.fitVmDisplay
                p.multicastGroup = updated.multicastGroup
                p.multicastVideoPort = updated.multicastVideoPort
                p.multicastAudioPort = updated.multicastAudioPort
                p.relayTarget = updated.relayTarget
            }
            self.qualitySettingsBtn?.title = self.qualitySettingsTitle(for: saved)
            self.setFooterStatus("Đã lưu chất lượng \(self.qualitySettingsTitle(for: saved)).", isError: false)
        }
        let pop = NSPopover()
        pop.appearance = NSAppearance(named: .darkAqua)
        pop.contentViewController = vc
        pop.behavior = .transient
        pop.animates = true
        pop.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .maxY)
        qualityPopover = pop
    }

    @objc private func onSendClipImageAllClicked() {
        guard let cp = continuity else {
            setFooterStatus("Continuity chưa sẵn sàng.", isError: true)
            return
        }
        guard let img = PasteboardImageHelper.extractPNG(from: NSPasteboard.general) else {
            setFooterStatus("Clipboard hiện tại không có ảnh PNG/TIFF.", isError: true)
            return
        }
        setFooterStatus("Đang phát ảnh Clipboard (\(img.width)×\(img.height))...", isError: false)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            cp.broadcastImageClipboard(img.data, width: img.width, height: img.height)
            DispatchQueue.main.async {
                self?.setFooterStatus("Đã phát ảnh Clipboard (\(img.width)×\(img.height)) qua PXDR v2.", isError: false)
            }
        }
    }

    @objc private func onSendPeerImageClicked(_ sender: NSControl) {
        guard sender.tag >= 0, sender.tag < continuityPeers.count, let cp = continuity else { return }
        let peer = continuityPeers[sender.tag]
        guard let img = PasteboardImageHelper.extractPNG(from: NSPasteboard.general) else {
            setFooterStatus("Clipboard hiện tại không có ảnh PNG/TIFF.", isError: true)
            return
        }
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
    }

    @objc private func onOpenPeerVlogClicked(_ sender: NSButton) {
        let idx = sender.tag
        guard idx >= 0 && idx < continuityPeers.count else { return }
        let p = continuityPeers[idx]
        _ = store.updatePreferences { prefs in
            prefs.applianceHost = p.ip
            prefs.appliancePort = Int(p.appliancePort > 0 ? p.appliancePort : UInt16(PixelHardwareProfile.defaultAppliancePort))
        }
        onHeadlessStudioClicked()
    }

    @objc private func onHeadlessStudioClicked() {
        let prefs = store.load().preferences
        let secrets = GapSecretStore.load()
        let serials = store.load().devices.filter { !$0.serial.isEmpty }.map { $0.serial }
        let vc = HeadlessApplianceViewController(
            initialHost: prefs.applianceHost,
            initialPort: prefs.appliancePort,
            initialToken: secrets.applianceToken,
            fallbackSerial: serials.first ?? "",
            onPersist: { [weak self] host, port, token in
                _ = self?.store.updatePreferences { p in
                    p.applianceHost = host
                    p.appliancePort = port
                }
                var sec = GapSecretStore.load()
                sec.applianceToken = token
                GapSecretStore.save(sec)
            }
        )
        if let existing = headlessWindow {
            existing.contentViewController = vc
            existing.makeKeyAndOrderFront(nil)
            return
        }
        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 560),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        win.title = "Headless / Zero-ADB Pixel Appliance Studio"
        win.appearance = NSAppearance(named: .darkAqua)
        win.backgroundColor = OmniTheme.bgCard
        win.isReleasedWhenClosed = false
        win.contentViewController = vc
        win.center()
        win.makeKeyAndOrderFront(nil)
        self.headlessWindow = win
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
        pop.appearance = NSAppearance(named: .darkAqua)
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
                let preferNative = shouldUseNativeAdb
                DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                    if checkTCPOpen(host: host, port: adbPort, timeoutMs: 350) {
                        if preferNative {
                            _ = NativeAdbHelper.connect(
                                addr: target,
                                transport: (adbPort == 5555) ? .tcp : .auto,
                                enableTcpip5555: false,
                                timeoutMs: 8_000
                            )
                        } else {
                            _ = runCommand(adbPath, ["connect", target])
                        }
                        if let props = queryDeviceProps(target: target, preferNative: preferNative) {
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

    @objc private func onSendPeerFileClicked(_ sender: NSControl) {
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

    @objc private func onSendPeerClipClicked(_ sender: NSControl) {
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

    private var shouldUseNativeAdb: Bool {
        store.load().preferences.adbEnginePreferNative && NativeAdbHelper.isAvailable
    }

    @objc private func onAdbStatusPillClicked() {
        setAgentPanelVisible(true, probeGateway: true)
        refreshAdbControlPlaneStatusAsync(force: true)
    }

    private func refreshAdbControlPlaneStatusAsync(force: Bool = false) {
        guard !adbStatusPollInFlight else { return }
        if !force && Date().timeIntervalSince(lastAdbStatusPollTime) < 5.0 {
            return
        }
        adbStatusPollInFlight = true
        lastAdbStatusPollTime = Date()
        let p = store.load().preferences
        let gapRunning = (gapSidecar.state == .runningManaged || gapSidecar.state == .runningExternal)
        NativeAdbHelper.fetchControlPlaneStatus(
            gatewayURL: p.gapGatewayUrl,
            safetyProfile: p.resolvedGapSafetyProfile,
            preferGraphQL: gapRunning
        ) { [weak self] snap in
            guard let self else { return }
            self.adbStatusPollInFlight = false
            self.adbControlPlaneSnapshot = snap
            self.adbStatusPill?.update(snapshot: snap)
            self.gapAgentPanel?.updateAdbControlPlaneSnapshot(snap)
        }
    }

    private func performAdbTakeoverFromDashboard() {
        let p = store.load().preferences
        let gapRunning = (gapSidecar.state == .runningManaged || gapSidecar.state == .runningExternal)
        gapAgentPanel?.setAdbTakeoverInFlight(true)
        setFooterStatus("Đang chuyển quyền cổng ADB :5037 sang Native Rust ADB...", isError: false)
        gapAgentPanel?.appendExternalLog(
            title: "ADB Takeover Requested (Approved)",
            body: "{\"approved\":true,\"via\":\"\(gapRunning ? "graphql" : "cli")\"}"
        )
        NativeAdbHelper.performTakeover(
            gatewayURL: p.gapGatewayUrl,
            safetyProfile: p.resolvedGapSafetyProfile,
            approved: true,
            preferGraphQL: gapRunning
        ) { [weak self] receipt in
            guard let self else { return }
            self.gapAgentPanel?.setAdbTakeoverInFlight(false)
            let payload: [String: Any] = [
                "ok": receipt.ok,
                "previousOwner": receipt.previousOwner,
                "owner": receipt.owner,
                "tcp5037Bound": receipt.tcp5037Bound,
                "auditHash": receipt.auditHash ?? NSNull(),
                "error": receipt.error ?? NSNull(),
            ]
            let prettyBody: String
            if let data = try? JSONSerialization.data(withJSONObject: payload, options: [.prettyPrinted, .sortedKeys]),
               let str = String(data: data, encoding: .utf8) {
                prettyBody = str
            } else {
                prettyBody = "{\"ok\":\(receipt.ok)}"
            }
            self.gapAgentPanel?.appendExternalLog(
                title: receipt.ok ? "ADB Takeover OK (:5037 -> Rust)" : "ADB Takeover Failed",
                body: prettyBody
            )
            if receipt.ok {
                self.setFooterStatus("Đã chuyển cổng :5037 sang Native Rust ADB thành công.", isError: false)
            } else {
                self.setFooterStatus("Chuyển quyền ADB thất bại: \(receipt.error ?? "không rõ nguyên nhân")", isError: true)
            }
            self.refreshAdbControlPlaneStatusAsync(force: true)
            self.refreshDevicesAsync(force: true)
        }
    }

    @objc private func onRefreshClicked() {
        if isAgentPanelShown {
            gapAgentPanel?.probeGateway()
            refreshAdbControlPlaneStatusAsync(force: true)
            setFooterStatus("Đang kiểm tra GAP Gateway & Native Rust ADB...", isError: false)
            return
        }
        scanner.resetProbeCache()
        setFooterStatus("Đang làm mới danh sách...", isError: false)
        refreshDevicesAsync(force: true)
        refreshAdbControlPlaneStatusAsync(force: true)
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
        footerDivider?.isHidden = !visible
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
        updateAgentToggleButtonAppearance()
        if visible {
            refreshAdbControlPlaneStatusAsync(force: true)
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
                    self.updateAgentToggleButtonAppearance()
                    self.gapAgentPanel?.probeGateway()
                    self.refreshAdbControlPlaneStatusAsync(force: true)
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
        updateAgentToggleButtonAppearance()
        refreshAdbControlPlaneStatusAsync(force: true)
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
                    self.updateAgentToggleButtonAppearance()
                    self.gapAgentPanel?.probeGateway()
                    self.refreshAdbControlPlaneStatusAsync(force: true)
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
        fleetGridMode.toggle()
        fleetGridBtn?.isSelected = fleetGridMode
        fleetGridBtn?.iconTint = fleetGridMode ? OmniTheme.accentBlue : OmniTheme.textPrimary
        fleetGridBtn?.toolTip = fleetGridMode
            ? "Fleet Grid (đang bật — bấm để về danh sách)"
            : "Fleet Grid (chế độ lưới đa thiết bị)"
        renderDeviceList(lastRenderedDevices, force: true)
    }

    @objc private func onCascadeFleetGridLegacy() {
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

        let preferNative = shouldUseNativeAdb
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            if !preferNative {
                _ = runCommand(adbPath, ["start-server"])
            }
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
            let msg = "AWDL: Đang bật (AirDrop/Handoff — có thể gây khựng Wi-Fi)"
            awdlStatusLabel.attributedStringValue = SvgIcons.attributed(
                icon: "alert-triangle",
                text: msg,
                size: 12.5,
                font: NSFont.systemFont(ofSize: 11),
                tint: OmniTheme.accentOrange,
                textColor: OmniTheme.accentOrange
            )
            awdlStatusLabel.toolTip = msg
            awdlButton.title = "Tối ưu Wi-Fi"
        } else {
            let msg = "AWDL: Đã tắt — Wi-Fi ổn định tối đa"
            awdlStatusLabel.attributedStringValue = SvgIcons.attributed(
                icon: "check",
                text: msg,
                size: 12.5,
                font: NSFont.systemFont(ofSize: 11),
                tint: OmniTheme.accentGreen,
                textColor: OmniTheme.accentGreen
            )
            awdlStatusLabel.toolTip = msg
            awdlButton.title = "Bật lại AWDL"
        }
    }

    private func renderDeviceList(_ devices: [DisplayDevice], force: Bool = false) {
        guard let listStack else { return }
        let curPrefs = store.load().preferences
        let currentMode = curPrefs.resolvedMode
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
            let emptyCard = OmniCardView(cornerRadius: 10, fill: OmniTheme.bgCard, stroke: OmniTheme.borderSubtle)
            let emptyIco = NSImageView(image: SvgIcons.image("smartphone", size: 28, tint: OmniTheme.textTertiary))
            let emptyLabel = NSTextField(wrappingLabelWithString: "Chưa có thiết bị nào. Bấm \"Quét QR\" hoặc cắm cáp USB để thêm máy mới.")
            emptyLabel.font = NSFont.systemFont(ofSize: 12)
            emptyLabel.textColor = OmniTheme.textSecondary
            emptyLabel.alignment = .center
            let emptyStack = NSStackView(views: [emptyIco, emptyLabel])
            emptyStack.orientation = .vertical
            emptyStack.alignment = .centerX
            emptyStack.spacing = 8
            emptyStack.translatesAutoresizingMaskIntoConstraints = false
            emptyCard.addSubview(emptyStack)
            NSLayoutConstraint.activate([
                emptyStack.topAnchor.constraint(equalTo: emptyCard.topAnchor, constant: 24),
                emptyStack.bottomAnchor.constraint(equalTo: emptyCard.bottomAnchor, constant: -24),
                emptyStack.leadingAnchor.constraint(equalTo: emptyCard.leadingAnchor, constant: 18),
                emptyStack.trailingAnchor.constraint(equalTo: emptyCard.trailingAnchor, constant: -18),
            ])
            listStack.addArrangedSubview(emptyCard)
            NSLayoutConstraint.activate([
                emptyCard.leadingAnchor.constraint(equalTo: listStack.leadingAnchor),
                emptyCard.trailingAnchor.constraint(equalTo: listStack.trailingAnchor),
            ])
            return
        }

        if fleetGridMode {
            let cols = max(1, min(4, curPrefs.fleetGridCols > 0 ? curPrefs.fleetGridCols : 2))
            var idx = 0
            while idx < devices.count {
                let endIdx = min(idx + cols, devices.count)
                var rowTiles: [NSView] = []
                for j in idx..<endIdx {
                    let dev = devices[j]
                    let tile = FleetGridTileView(
                        device: dev,
                        selectedMode: currentMode,
                        onPrimary: { [weak self] clicked in
                            self?.handlePrimaryAction(clicked)
                        },
                        onLaunchSpecificMode: { [weak self] clicked, specificMode in
                            self?.launchControl(for: clicked, modeOverride: specificMode)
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
                    rowTiles.append(tile)
                }
                while rowTiles.count < cols {
                    let spacer = NSView()
                    spacer.translatesAutoresizingMaskIntoConstraints = false
                    rowTiles.append(spacer)
                }
                let rowStack = NSStackView(views: rowTiles)
                rowStack.orientation = .horizontal
                rowStack.distribution = .fillEqually
                rowStack.spacing = 10
                listStack.addArrangedSubview(rowStack)
                NSLayoutConstraint.activate([
                    rowStack.leadingAnchor.constraint(equalTo: listStack.leadingAnchor),
                    rowStack.trailingAnchor.constraint(equalTo: listStack.trailingAnchor),
                ])
                idx = endIdx
            }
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
            NSLayoutConstraint.activate([
                card.leadingAnchor.constraint(equalTo: listStack.leadingAnchor),
                card.trailingAnchor.constraint(equalTo: listStack.trailingAnchor),
            ])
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
        let preferNative = shouldUseNativeAdb
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            func tryConnectCandidate(_ candidate: String, isTlsHint: Bool) -> Bool {
                if preferNative {
                    let res = NativeAdbHelper.connect(
                        addr: candidate,
                        transport: isTlsHint ? .tls : .auto,
                        enableTcpip5555: false,
                        timeoutMs: 8_000
                    )
                    return res.ok
                }
                let res = runCommand(adbPath, ["connect", candidate])
                return res.status == 0 && (res.output.contains("connected") || res.output.contains("already"))
            }

            var connectedTarget = ""
            if let agentMatch = self.continuity?.getPeers().first(where: {
                $0.role.lowercased() == "agent" && !$0.ip.isEmpty && $0.name.caseInsensitiveCompare(device.model) == .orderedSame
            }) {
                let port = agentMatch.adbPort > 0 ? agentMatch.adbPort : 5555
                let candidate = formatAdbTarget(host: agentMatch.ip, port: port)
                if tryConnectCandidate(candidate, isTlsHint: port != 5555) {
                    connectedTarget = candidate
                }
            }
            if connectedTarget.isEmpty && !device.ip.isEmpty {
                let port = device.port > 0 ? device.port : 5555
                let candidate = formatAdbTarget(host: device.ip, port: port)
                if tryConnectCandidate(candidate, isTlsHint: port != 5555) {
                    connectedTarget = candidate
                }
            }
            if connectedTarget.isEmpty {
                for entry in discoverBonjourAdbTls() where entry.serial == device.serial {
                    if tryConnectCandidate(entry.target, isTlsHint: true) {
                        connectedTarget = entry.target
                        break
                    }
                }
            }
            if connectedTarget.isEmpty && !preferNative {
                let mdns = runCommand(adbPath, ["mdns", "services"])
                for line in mdns.output.split(whereSeparator: \.isNewline) {
                    let f = line.split(whereSeparator: \.isWhitespace).map(String.init)
                    if f.count >= 3, f[1].hasPrefix("_adb-tls-connect._tcp"), f[0].contains(device.serial) {
                        if tryConnectCandidate(f[2], isTlsHint: true) {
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
        let preferNative = shouldUseNativeAdb
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let target = device.usbTarget ?? device.wifiTarget ?? device.connectTarget
            let fallbackHost = splitHostPort(target)?.host ?? device.ip
            var tcpipOk = false
            var errorText = ""
            var props: DeviceDetails?
            var connSerialHint: String?
            var connModelHint: String?

            if preferNative && device.usbTarget == nil {
                // If host is missing or IPv6, query IPv4 `wlanIP` BEFORE `tcpip5555` restarts `adbd` on the TLS port.
                if fallbackHost.isEmpty || fallbackHost.contains(":") {
                    let preConn = NativeAdbHelper.connect(
                        addr: target,
                        transport: (device.wifiTransport == .tls) ? .tls : .auto,
                        enableTcpip5555: false,
                        timeoutMs: 10_000
                    )
                    if preConn.ok {
                        props = NativeAdbHelper.queryDeviceProps(serial: target, timeoutMs: 4_000)
                    }
                }
                let connRes = NativeAdbHelper.connect(
                    addr: target,
                    transport: (device.wifiTransport == .tls) ? .tls : .auto,
                    enableTcpip5555: true,
                    timeoutMs: 12_000
                )
                connSerialHint = connRes.serial
                connModelHint = connRes.model
                tcpipOk = connRes.ok && connRes.tcpip5555
                errorText = connRes.error ?? ""
            } else {
                if device.usbTarget == nil && device.wifiNeedsConnect {
                    _ = runCommand(adbPath, ["connect", target])
                }
                props = queryDeviceProps(target: target, preferNative: preferNative)
                let res = runCommand(adbPath, ["-s", target, "tcpip", "5555"])
                tcpipOk = (res.status == 0)
                errorText = res.output
            }

            var resolvedIP = ""
            if tcpipOk {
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
                    if preferNative {
                        let tcpConn = NativeAdbHelper.connect(addr: tcpTarget, transport: .tcp, enableTcpip5555: false, timeoutMs: 8_000)
                        if connSerialHint == nil { connSerialHint = tcpConn.serial }
                        if connModelHint == nil { connModelHint = tcpConn.model }
                        if props == nil && tcpConn.ok {
                            props = NativeAdbHelper.queryDeviceProps(serial: tcpTarget, timeoutMs: 4_000)
                        }
                    } else {
                        _ = runCommand(adbPath, ["connect", tcpTarget])
                    }
                    self.store.upsertDevice(
                        serial: props?.serial ?? connSerialHint ?? device.serial,
                        model: props?.model ?? connModelHint ?? device.model,
                        androidVersion: props?.androidVersion ?? device.androidVersion,
                        hardware: props?.hardware ?? device.hardware,
                        ip: resolvedIP,
                        port: 5555,
                        transport: "Wi-Fi TCP"
                    )
                }
            }
            DispatchQueue.main.async {
                if tcpipOk {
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
                    self.setFooterStatus("Không bật được Wi-Fi ADB: \(errorText)", isError: true)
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
        let preferNative = prefs.adbEnginePreferNative && NativeAdbHelper.isAvailable
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            var effectiveAdbTarget = adbTarget
            var effectiveTransport = device.wifiTransport
            var effectivePort = device.port

            if transportMode != .usbLocalStream,
               effectiveTransport == .tls,
               !device.ip.isEmpty,
               !device.ip.contains(":"),
               checkTCPOpen(host: device.ip, port: 5555, timeoutMs: 450) {
                effectiveAdbTarget = formatAdbTarget(host: device.ip, port: 5555)
                effectiveTransport = .tcpip
                effectivePort = 5555
            }

            if preferNative && transportMode != .usbLocalStream {
                if needsConnect || effectiveTransport == .tls {
                    var nativeConn = NativeAdbHelper.connect(
                        addr: effectiveAdbTarget,
                        transport: (effectiveTransport == .tls) ? .tls : .auto,
                        enableTcpip5555: false,
                        timeoutMs: 10_000
                    )
                    if !nativeConn.ok,
                       !device.ip.isEmpty,
                       !device.ip.contains(":"),
                       effectivePort != 5555,
                       checkTCPOpen(host: device.ip, port: 5555, timeoutMs: 450) {
                        let fallback5555 = formatAdbTarget(host: device.ip, port: 5555)
                        nativeConn = NativeAdbHelper.connect(
                            addr: fallback5555,
                            transport: .tcp,
                            enableTcpip5555: false,
                            timeoutMs: 8_000
                        )
                        if nativeConn.ok {
                            effectiveAdbTarget = fallback5555
                            effectiveTransport = .tcpip
                            effectivePort = 5555
                        }
                    }
                    if !nativeConn.ok {
                        let connErr = nativeConn.error ?? ""
                        DispatchQueue.main.async {
                            if effectiveTransport == .tls {
                                self.setFooterStatus("Chứng chỉ Wireless Debugging của \(device.model) đã hết hạn/bị từ chối — bấm 'Quét QR' để ghép nối lại.", isError: true)
                            } else {
                                self.setFooterStatus("Không kết nối được tới \(device.model): \(connErr)", isError: true)
                            }
                            self.refreshDevicesAsync(force: true)
                        }
                        return
                    }
                }
            } else {
                if needsConnect {
                    let connRes = runCommand(adbPath, ["connect", effectiveAdbTarget])
                    let connOk = (connRes.status == 0 || connRes.output.contains("connected"))
                    if !connOk {
                        DispatchQueue.main.async {
                            if transportMode != .usbLocalStream && effectiveTransport == .tls {
                                self.setFooterStatus("Chứng chỉ Wireless Debugging của \(device.model) đã hết hạn/bị từ chối — bấm 'Quét QR' để ghép nối lại.", isError: true)
                            } else {
                                self.setFooterStatus("Không kết nối được tới \(device.model): \(connRes.output)", isError: true)
                            }
                            self.refreshDevicesAsync(force: true)
                        }
                        return
                    }
                }
                if transportMode != .usbLocalStream {
                    let hostConn = ensureAdbHostConnected(
                        target: effectiveAdbTarget,
                        fallbackIP: device.ip,
                        transport: effectiveTransport
                    )
                    guard hostConn.ok else {
                        let hint = hostConn.error.lowercased().contains("no route to host")
                            ? " (macOS đang chặn Local Network với Google adb :5037 — hãy bật Native Rust ADB hoặc khởi động lại adb)"
                            : ""
                        DispatchQueue.main.async {
                            self.setFooterStatus("Không kết nối được ADB (:5037) tới \(device.model): \(hostConn.error)\(hint)", isError: true)
                            self.refreshDevicesAsync(force: true)
                        }
                        return
                    }
                    effectiveAdbTarget = hostConn.effectiveTarget
                    if let hp = splitHostPort(effectiveAdbTarget) {
                        effectivePort = hp.port
                        if hp.port == 5555 {
                            effectiveTransport = .tcpip
                        }
                    }
                }
            }

            let props = queryDeviceProps(target: effectiveAdbTarget, preferNative: preferNative)
            if transportMode != .usbLocalStream && effectiveTransport == .tls && props == nil {
                DispatchQueue.main.async {
                    self.setFooterStatus("Chứng chỉ Wireless Debugging của \(device.model) đã hết hạn/bị từ chối — bấm 'Quét QR' để ghép nối lại.", isError: true)
                    self.refreshDevicesAsync(force: true)
                }
                return
            }
            var effectiveMode = transportMode
            var effectiveDevice = device
            if let realSerial = props?.serial, !realSerial.isEmpty {
                effectiveDevice.serial = realSerial
            }
            if let realModel = props?.model, !realModel.isEmpty {
                effectiveDevice.model = realModel
            }
            effectiveDevice.port = effectivePort
            effectiveDevice.wifiTransport = effectiveTransport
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
                port: effectivePort,
                transport: effectiveMode == .usbLocalStream ? "USB" : effectiveTransport.label
            )

            DispatchQueue.main.async {
                let ctrl = UDPMirrorWindowController(
                    device: effectiveDevice,
                    adbTarget: effectiveAdbTarget,
                    prefs: prefs,
                    transportMode: effectiveMode,
                    store: self.store,
                    pendingLaunchPackage: pendingLaunchPackage,
                    pendingLaunchNotifKey: pendingLaunchNotifKey
                )
                var lastMirrorError: String? = nil
                ctrl.onClosed = { [weak self] serial in
                    self?.procLock.lock()
                    self?.activeUDP.removeValue(forKey: serial)
                    self?.procLock.unlock()
                    if let err = lastMirrorError, !err.isEmpty {
                        self?.setFooterStatus(err, isError: true)
                    } else {
                        self?.setFooterStatus("Đã đóng \(effectiveDevice.model).", isError: false)
                    }
                    self?.refreshDevicesAsync(force: true)
                }
                ctrl.onError = { [weak self] msg in
                    lastMirrorError = msg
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
        let preferNative = prefs.adbEnginePreferNative && NativeAdbHelper.isAvailable

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            var effectiveAdbTarget = adbTarget
            var effectiveTransport = device.wifiTransport
            var effectivePort = device.port

            if !isUSB,
               effectiveTransport == .tls,
               !device.ip.isEmpty,
               !device.ip.contains(":"),
               checkTCPOpen(host: device.ip, port: 5555, timeoutMs: 250) {
                effectiveAdbTarget = formatAdbTarget(host: device.ip, port: 5555)
                effectiveTransport = .tcpip
                effectivePort = 5555
            }

            if needsConnect {
                let connOk: Bool
                let connErr: String
                if preferNative {
                    let nativeConn = NativeAdbHelper.connect(
                        addr: effectiveAdbTarget,
                        transport: (effectiveTransport == .tls) ? .tls : .auto,
                        enableTcpip5555: false,
                        timeoutMs: 10_000
                    )
                    connOk = nativeConn.ok
                    connErr = nativeConn.error ?? ""
                } else {
                    let connRes = runCommand(adbPath, ["connect", effectiveAdbTarget])
                    connOk = (connRes.status == 0 || connRes.output.contains("connected"))
                    connErr = connRes.output
                }
                if !connOk {
                    DispatchQueue.main.async {
                        if !isUSB && effectiveTransport == .tls {
                            self.setFooterStatus("Chứng chỉ Wireless Debugging của \(device.model) đã hết hạn/bị từ chối — bấm 'Quét QR' để ghép nối lại.", isError: true)
                        } else {
                            self.setFooterStatus("Không kết nối được tới \(device.model): \(connErr)", isError: true)
                        }
                        self.refreshDevicesAsync(force: true)
                    }
                    return
                }
            }

            if !isUSB {
                let hostConn = ensureAdbHostConnected(
                    target: effectiveAdbTarget,
                    fallbackIP: device.ip,
                    transport: effectiveTransport
                )
                guard hostConn.ok else {
                    let hint = hostConn.error.lowercased().contains("no route to host")
                        ? " — macOS Local Network đang chặn Google adb :5037 (hãy dùng 'Wi-Fi Mượt' / 'Wi-Fi Đầy đủ (Native)' hoặc khởi động lại adb)"
                        : ""
                    DispatchQueue.main.async {
                        self.setFooterStatus("Không kết nối được ADB (:5037) tới \(device.model): \(hostConn.error)\(hint)", isError: true)
                        self.refreshDevicesAsync(force: true)
                    }
                    return
                }
                effectiveAdbTarget = hostConn.effectiveTarget
                if let hp = splitHostPort(effectiveAdbTarget) {
                    effectivePort = hp.port
                    if hp.port == 5555 {
                        effectiveTransport = .tcpip
                    }
                }
            }

            let props = queryDeviceProps(target: effectiveAdbTarget, preferNative: preferNative)
            if !isUSB && effectiveTransport == .tls && props == nil {
                DispatchQueue.main.async {
                    self.setFooterStatus("Chứng chỉ Wireless Debugging của \(device.model) đã hết hạn/bị từ chối — bấm 'Quét QR' để ghép nối lại.", isError: true)
                    self.refreshDevicesAsync(force: true)
                }
                return
            }
            let hw = props?.hardware ?? device.hardware
            let effectiveSerial = (props?.serial.isEmpty == false) ? props!.serial : device.serial
            let effectiveModel = (props?.model.isEmpty == false) ? props!.model : device.model
            self.store.upsertDevice(
                serial: effectiveSerial,
                model: effectiveModel,
                androidVersion: props?.androidVersion ?? device.androidVersion,
                hardware: hw,
                ip: device.ip,
                port: effectivePort,
                transport: isUSB ? "USB" : effectiveTransport.label
            )

            if preferNative {
                _ = NativeAdbHelper.execShell(serial: effectiveAdbTarget, command: "input keyevent KEYCODE_WAKEUP", timeoutMs: 3_000)
            } else {
                _ = runCommand(adbPath, ["-s", effectiveAdbTarget, "shell", "input", "keyevent", "KEYCODE_WAKEUP"])
            }

            var args: [String] = [
                "-s", effectiveAdbTarget,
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
        statusLabel?.textColor = isError ? OmniTheme.accentRed : OmniTheme.textSecondary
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
        let preferNative = shouldUseNativeAdb
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            if preferNative {
                _ = NativeAdbHelper.connect(addr: target, transport: .auto, enableTcpip5555: false, timeoutMs: 8_000)
            } else {
                _ = runCommand(adbPath, ["start-server"])
                _ = runCommand(adbPath, ["connect", target])
            }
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
        let preferNative = shouldUseNativeAdb
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            if !preferNative {
                _ = runCommand(adbPath, ["start-server"])
            }
            let devices = self.scanner.scan(activeModes: [:])
            guard let dev = devices.first(where: { $0.wifiTarget != nil }),
                  let wifiTarget = dev.wifiTarget else {
                let msg = "FAIL: discovery — No online Wi-Fi device found\n"
                try? msg.write(toFile: reportPath, atomically: true, encoding: .utf8)
                DispatchQueue.main.async { exit(1) }
                return
            }

            if dev.wifiNeedsConnect {
                if preferNative {
                    _ = NativeAdbHelper.connect(addr: wifiTarget, transport: .auto, enableTcpip5555: false, timeoutMs: 8_000)
                } else {
                    _ = runCommand(adbPath, ["connect", wifiTarget])
                }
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
        if let probeIdx = args.firstIndex(of: "--probe-mdns") {
            let hints = Array(args.dropFirst(probeIdx + 1)).filter { !$0.hasPrefix("--") }
            func runProbe(_ svc: String) {
                let t0 = Date()
                let hits = discoverMdnsUnicastAdbService(svc, expectedInstance: nil, hintIPs: hints, timeoutMs: 650)
                let ms = Int(Date().timeIntervalSince(t0) * 1000.0)
                print("  \(svc) (\(ms)ms): \(hits.count) hit(s)")
                for h in hits {
                    print("    \(h.serial) -> \(h.target)")
                }
            }
            print("RFC 6762 §6.7 Unicast-Reply DNS-SD Probe (hints=\(hints)):")
            runProbe("_adb-tls-pairing._tcp")
            runProbe("_adb-tls-connect._tcp")
            runProbe("_adb._tcp")
            exit(0)
        }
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
            guard MirrorPreferences.default.gapHttpEnabled == false,
                  GapSidecarManager.isLocalDefaultGateway(""),
                  GapSidecarManager.isLocalDefaultGateway("http://127.0.0.1:5577"),
                  !GapSidecarManager.isLocalDefaultGateway("http://127.0.0.1:8080"),
                  !GapSidecarManager.isLocalDefaultGateway("http://192.168.1.189:8080") else {
                fputs("ERROR: Local default gateway detection check failed\n", stderr)
                exit(1)
            }
            let httpOffPrefs = MirrorPreferences.default
            var httpOnPrefs = MirrorPreferences.default
            httpOnPrefs.gapHttpEnabled = true
            let localArgsOff = GapSidecarManager.buildLocalRpcArgs(prefs: httpOffPrefs)
            let localArgsOn = GapSidecarManager.buildLocalRpcArgs(prefs: httpOnPrefs)
            guard localArgsOff.contains("local-rpc"),
                  localArgsOff.contains("--no-http"),
                  !localArgsOff.contains("--http"),
                  localArgsOn.contains("--http"),
                  localArgsOn.contains("127.0.0.1:5577") else {
                fputs("ERROR: buildLocalRpcArgs check failed\n", stderr)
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
            guard PixelHardwareProfile.lookup("bullhead").hasRearFingerprint,
                  PixelHardwareProfile.lookup("crosshatch").marketingName == "Pixel 3 XL",
                  !PixelHardwareProfile.lookup("panther").hasUsbCDpAltMode,
                  PixelHardwareProfile.lookup("shiba").hasUsbCDpAltMode,
                  PixelHardwareProfile.lookup("frankel").hasUsbCDpAltMode,
                  ApplianceClient.isSafeMediaFilename("VID_20261229_010000.mp4"),
                  !ApplianceClient.isSafeMediaFilename("../secret"),
                  DevicePrivilegeTier.detect(hasRootDaemon: true, adbEnabled: true, isDeviceOwner: true) == .headlessRoot,
                  DevicePrivilegeTier.detect(hasRootDaemon: false, adbEnabled: false, isDeviceOwner: true) == .deviceOwnerZeroAdb,
                  DevicePrivilegeTier.detect(hasRootDaemon: false, adbEnabled: false, isDeviceOwner: false) == .standardZeroAdb else {
                fputs("ERROR: PixelHardwareProfile / ApplianceClient / DevicePrivilegeTier self-check failed\n", stderr)
                exit(1)
            }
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
            guard runMdnsUnicastProbeCheck() else {
                fputs("ERROR: RFC 6762 §6.7 unicast mDNS probe check failed\n", stderr)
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

                // Test runningManaged + OpenRouter auth shown + Hybrid ADB Takeover visible + huge raw payload directly assigned
                gapPanel.updateSidecarState(.runningManaged)
                gapPanel.debugSelectLlmPreset(id: "openrouter")
                let hybridSnap = AdbControlPlaneSnapshot(
                    ok: true,
                    owner: .externalGoogleAdb,
                    udsActive: true,
                    udsPath: "~/.omni-cute/adb.sock",
                    tcp5037Bound: false,
                    mode: .hybridAndroidStudio,
                    omniSignedCount: 2,
                    externalAdbCount: 3,
                    realtimeDispatched: 140,
                    bulkDispatched: 52,
                    realtimePreemptions: 7,
                    blockedByPolicy: 1,
                    bloomChecks: 512,
                    bloomHits: 4,
                    bloomRotations: 3,
                    bloomReplayRejects: 1,
                    bloomGeneration: 4,
                    usbDirectCount: 0,
                    tlsDeviceCount: 1,
                    activeDevices: 1,
                    cedarProfile: "Standard",
                    error: nil
                )
                gapPanel.updateAdbControlPlaneSnapshot(hybridSnap)
                guard gapPanel.debugAdbTakeoverVisible else {
                    fputs("ERROR: GapAgentPanelView takeover button should be visible in hybridAndroidStudio mode\n", stderr)
                    exit(1)
                }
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

                // 5. DeviceCardView "Pixel 3 XL" must never collapse to "Pi..."
                let cardHost = NSView(frame: NSRect(x: 0, y: 0, width: 640, height: 96))
                let sampleDev = DisplayDevice(
                    serial: "8B2Y0SWD9",
                    model: "Pixel 3 XL",
                    androidVersion: "12",
                    hardware: "crosshatch",
                    ip: "192.168.1.196",
                    port: 5555,
                    usbTarget: nil,
                    wifiTarget: "192.168.1.196:5555",
                    wifiNeedsConnect: false,
                    wifiTransport: .tcpip,
                    lastSeen: "",
                    pairedVia: "OmniAgent",
                    isSaved: true,
                    activeMode: nil
                )
                let devCard = DeviceCardView(
                    device: sampleDev,
                    selectedMode: .udp,
                    onPrimary: { _ in },
                    onLaunchSpecificMode: { _, _ in },
                    onLaunchScrcpyPro: { _, _ in },
                    onTcpip: { _ in },
                    onDelete: { _ in }
                )
                cardHost.addSubview(devCard)
                NSLayoutConstraint.activate([
                    devCard.topAnchor.constraint(equalTo: cardHost.topAnchor, constant: 6),
                    devCard.leadingAnchor.constraint(equalTo: cardHost.leadingAnchor, constant: 18),
                    devCard.trailingAnchor.constraint(equalTo: cardHost.trailingAnchor, constant: -18),
                ])
                cardHost.layoutSubtreeIfNeeded()
                let titleW = devCard.debugTitleLabelWidth
                guard titleW >= 58 else {
                    fputs("ERROR: DeviceCardView collapsed Pixel 3 XL title (titleW=\(titleW))\n", stderr)
                    exit(1)
                }

                // 6. Floating notification & OmniDrop overlay banner geometry must fill full width with flush-right close button
                let bannerCheck = EcosystemOverlayManager.debugVerifyBannerLayout()
                guard bannerCheck.ok else {
                    fputs("ERROR: EcosystemOverlayManager layout check failed: \(bannerCheck.detail)\n", stderr)
                    exit(1)
                }
                let notifHubCheck = NotificationHubPopoverController.debugVerifyLayout()
                guard notifHubCheck.ok else {
                    fputs("ERROR: NotificationHubPopoverController layout check failed: \(notifHubCheck.detail)\n", stderr)
                    exit(1)
                }

                // 6b. Verify NetService target sorting orders IPv4 before IPv6 and brackets IPv6
                var a6 = sockaddr_in6()
                a6.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
                a6.sin6_family = sa_family_t(AF_INET6)
                _ = "2001:db8::42".withCString { inet_pton(AF_INET6, $0, &a6.sin6_addr) }
                var a4 = sockaddr_in()
                a4.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
                a4.sin_family = sa_family_t(AF_INET)
                _ = "192.0.2.55".withCString { inet_pton(AF_INET, $0, &a4.sin_addr) }
                let d6 = withUnsafeBytes(of: &a6) { Data($0) }
                let d4 = withUnsafeBytes(of: &a4) { Data($0) }
                let sortedTargets = extractSortedNetServiceTargets(addresses: [d6, d4], port: 37679)
                guard sortedTargets == ["192.0.2.55:37679", "[2001:db8::42]:37679"] else {
                    fputs("ERROR: extractSortedNetServiceTargets returned \(sortedTargets)\n", stderr)
                    exit(1)
                }

                // 7. Live Cedar policy switch response parser
                let okPolicyJson = """
                {"jsonrpc":"2.0","id":1,"result":{"task":{"status":{"state":"TASK_STATE_COMPLETED"},"artifacts":[{"name":"omni-cute-policy-switch","parts":[{"text":"ok"},{"data":{"ok":true,"previousProfile":"Strict","safetyProfile":"AllowSecure","auditHash":"abc"}}]}]}}}
                """
                let okPolicySnap = GapResponseSnapshot(
                    endpoint: "/a2a (setSafetyProfile)",
                    httpStatus: 200,
                    safetyProfile: .allowSecure,
                    bodyPrettyJson: okPolicyJson,
                    summary: "ok"
                )
                let wrongArtSnap = GapResponseSnapshot(
                    endpoint: "/a2a (setSafetyProfile)",
                    httpStatus: 200,
                    safetyProfile: .allowSecure,
                    bodyPrettyJson: okPolicyJson.replacingOccurrences(of: "omni-cute-policy-switch", with: "omni-cute-device-result"),
                    summary: "wrong"
                )
                guard GapGatewayClient.parsePolicySwitchOk(from: okPolicySnap, expected: .allowSecure),
                      !GapGatewayClient.parsePolicySwitchOk(from: okPolicySnap, expected: .standard),
                      !GapGatewayClient.parsePolicySwitchOk(from: wrongArtSnap, expected: .allowSecure) else {
                    fputs("ERROR: GapGatewayClient.parsePolicySwitchOk check failed\n", stderr)
                    exit(1)
                }

                // 8. Native Rust ADB Helper (v8.0) contract, secret safety, JSON/GraphQL parsers & Header Pill layout
                let legacyPrefsData = Data("{\"engine\":\"udp\"}".utf8)
                let legacyPrefs = try? JSONDecoder().decode(MirrorPreferences.self, from: legacyPrefsData)
                guard legacyPrefs?.adbEnginePreferNative == true else {
                    fputs("ERROR: MirrorPreferences.adbEnginePreferNative legacy default check failed\n", stderr)
                    exit(1)
                }

                let pairCmd = NativeAdbHelper.buildPairCommand(addr: "192.0.2.55:43129")
                guard pairCmd.args == ["adb", "pair", "--addr", "192.0.2.55:43129", "--code-env", "OMNI_CUTE_PAIR_CODE", "--json"],
                      pairCmd.codeEnvKey == "OMNI_CUTE_PAIR_CODE",
                      !pairCmd.args.contains("296705"),
                      NativeAdbHelper.redactSecret("failed code 296705 on peer", secret: "296705") == "failed code <REDACTED> on peer" else {
                    fputs("ERROR: NativeAdbHelper pair CLI security check failed\n", stderr)
                    exit(1)
                }

                let connArgs = NativeAdbHelper.buildConnectArgs(addr: "192.0.2.55:42027", transport: .tls, enableTcpip5555: true)
                guard connArgs == ["adb", "connect", "--addr", "192.0.2.55:42027", "--tls", "--tcpip5555", "--json"] else {
                    fputs("ERROR: NativeAdbHelper connect CLI args check failed\n", stderr)
                    exit(1)
                }

                let deniedTakeover = NativeAdbHelper.serverTakeoverCLI(approved: false)
                guard !deniedTakeover.ok else {
                    fputs("ERROR: NativeAdbHelper fail-closed takeover guard failed\n", stderr)
                    exit(1)
                }

                let pairJsonData = Data("{\"ok\":true,\"addr\":\"192.0.2.55:43129\",\"deviceGuid\":\"adb-8B2Y0SWD9-vJpVJf\",\"latencyMs\":128,\"error\":null}".utf8)
                guard let pairParsed = NativeAdbHelper.parsePairJson(pairJsonData),
                      pairParsed.ok,
                      pairParsed.deviceGuid == "adb-8B2Y0SWD9-vJpVJf",
                      pairParsed.latencyMs == 128 else {
                    fputs("ERROR: NativeAdbHelper.parsePairJson check failed\n", stderr)
                    exit(1)
                }

                let connJsonData = Data("{\"ok\":true,\"addr\":\"192.0.2.55:42027\",\"transport\":\"tls\",\"model\":\"Pixel 3 XL\",\"serial\":\"8B2Y0SWD9\",\"tcpip5555\":true,\"latencyMs\":42,\"error\":null}".utf8)
                guard let connParsed = NativeAdbHelper.parseConnectJson(connJsonData),
                      connParsed.ok,
                      connParsed.transport == "tls",
                      connParsed.model == "Pixel 3 XL",
                      connParsed.serial == "8B2Y0SWD9",
                      connParsed.tcpip5555 else {
                    fputs("ERROR: NativeAdbHelper.parseConnectJson check failed\n", stderr)
                    exit(1)
                }

                let statusCliRust = Data("{\"ok\":true,\"owner\":\"omni_rust\",\"udsActive\":true,\"udsPath\":\"~/.omni-cute/adb.sock\",\"tcp5037Bound\":true,\"mode\":\"rust_native\",\"omniSignedCount\":2,\"externalAdbCount\":1,\"realtimeDispatched\":88,\"bulkDispatched\":12,\"realtimePreemptions\":4,\"bloomChecks\":256,\"bloomHits\":3,\"bloomRotations\":2,\"cedarProfile\":\"Strict\",\"error\":null}".utf8)
                let statusCliHybrid = Data("{\"ok\":true,\"owner\":\"external_google_adb\",\"udsActive\":true,\"udsPath\":\"~/.omni-cute/adb.sock\",\"tcp5037Bound\":false,\"mode\":\"hybrid_android_studio\",\"omniSignedCount\":1,\"externalAdbCount\":2,\"realtimeDispatched\":10,\"bulkDispatched\":30,\"realtimePreemptions\":1,\"bloomChecks\":64,\"bloomHits\":0,\"bloomRotations\":1,\"cedarProfile\":\"Standard\",\"error\":null}".utf8)
                let statusCliUds = Data("{\"ok\":true,\"owner\":\"omni_rust\",\"udsActive\":true,\"udsPath\":\"~/.omni-cute/adb.sock\",\"tcp5037Bound\":false,\"mode\":\"rust_uds_only\",\"omniSignedCount\":1,\"externalAdbCount\":0,\"realtimeDispatched\":5,\"bulkDispatched\":0,\"realtimePreemptions\":0,\"bloomChecks\":16,\"bloomHits\":0,\"bloomRotations\":0,\"cedarProfile\":\"AllowSecure\",\"error\":null}".utf8)
                guard let snapRust = AdbControlPlaneSnapshot.fromCliJsonData(statusCliRust),
                      snapRust.headerPillTitle == "Rust ADB :5037",
                      !snapRust.canTakeover,
                      snapRust.resolvedCedarProfile == .strict,
                      let snapHybrid = AdbControlPlaneSnapshot.fromCliJsonData(statusCliHybrid),
                      snapHybrid.headerPillTitle == "Hybrid • Android Studio :5037",
                      snapHybrid.canTakeover,
                      let snapUds = AdbControlPlaneSnapshot.fromCliJsonData(statusCliUds),
                      snapUds.headerPillTitle == "Rust UDS",
                      !snapUds.canTakeover,
                      snapUds.resolvedCedarProfile == .allowSecure else {
                    fputs("ERROR: AdbControlPlaneSnapshot CLI JSON parsing check failed\n", stderr)
                    exit(1)
                }

                let gqlStatusData = Data("""
                {"data":{"adbControlPlaneStatus":{"owner":"omni_rust","tcpEndpoint":"127.0.0.1:5037","udsEndpoint":"~/.omni-cute/adb.sock","udsActive":true,"usbDirectCount":1,"tlsDeviceCount":1,"activeDevices":2,"realtimePkts":99,"bulkPkts":15,"blockedByPolicy":2,"safetyProfile":"Standard","bloom":{"checks":300,"prefilterHits":5,"replayRejects":1,"rotations":4,"generation":5}},"adbLanes":[{"laneId":"l1","kind":"OmniSigned","appId":"omni-swift","peerPid":1234,"viaUds":true,"priority":"realtime","packetsHandled":99},{"laneId":"l2","kind":"ExternalAdb","appId":"studio","peerPid":5678,"viaUds":false,"priority":"bulk","packetsHandled":15}]}}
                """.utf8)
                guard let snapGql = AdbControlPlaneSnapshot.fromGraphQLData(gqlStatusData),
                      snapGql.owner == .omniRust,
                      snapGql.tcp5037Bound,
                      snapGql.omniSignedCount == 1,
                      snapGql.externalAdbCount == 1,
                      snapGql.realtimeDispatched == 99,
                      snapGql.bulkDispatched == 15,
                      snapGql.bloomChecks == 300,
                      snapGql.bloomHits == 5,
                      snapGql.bloomRotations == 4 else {
                    fputs("ERROR: AdbControlPlaneSnapshot GraphQL parsing check failed\n", stderr)
                    exit(1)
                }

                let takeoverCliData = Data("{\"ok\":true,\"previousOwner\":\"external_google_adb\",\"owner\":\"omni_rust\",\"tcp5037Bound\":true,\"error\":null}".utf8)
                let takeoverGqlData = Data("{\"data\":{\"adbTakeoverServer\":{\"ok\":true,\"previousOwner\":\"external_google_adb\",\"currentOwner\":\"omni_rust\",\"tcpEndpoint\":\"127.0.0.1:5037\",\"udsEndpoint\":\"~/.omni-cute/adb.sock\",\"message\":\"ok\",\"auditHash\":\"deadbeef\"}}}".utf8)
                let takeoverGqlErrData = Data("{\"errors\":[{\"message\":\"Unknown field adbTakeoverServer\"}],\"data\":null}".utf8)
                guard let tkCli = NativeAdbHelper.parseTakeoverJson(takeoverCliData), tkCli.ok, tkCli.tcp5037Bound,
                      let tkGql = NativeAdbHelper.parseTakeoverJson(takeoverGqlData), tkGql.ok, tkGql.auditHash == "deadbeef",
                      NativeAdbHelper.parseTakeoverJson(takeoverGqlErrData) == nil else {
                    fputs("ERROR: NativeAdbHelper.parseTakeoverJson check failed\n", stderr)
                    exit(1)
                }

                // 8a-ii. GraphQL auto-routing + multi-pendingApprovals extraction check (never .first!)
                guard GapGatewayClient.looksLikeGraphQL("{ devices { serial } }"),
                      GapGatewayClient.looksLikeGraphQL("  # doc\nmutation { tap(deviceId: \"d\", x: 1, y: 2) { ok } }"),
                      !GapGatewayClient.looksLikeGraphQL("Mở telegram nhắn cho Anna"),
                      !GapGatewayClient.looksLikeGraphQL("querying battery status") else {
                    fputs("ERROR: GapGatewayClient.looksLikeGraphQL check failed\n", stderr)
                    exit(1)
                }
                let multiApprovalPayload = Data("""
                {"data":{"a":null,"b":null},"errors":[{"message":"approval required for `omni_cute.adbTakeoverServer` (taskId=t-1, approvalId=ap-1)","extensions":{"code":"GAP_APPROVAL_REQUIRED"}},{"message":"approval required for `omni_cute.adbTakeoverServer` (taskId=t-2, approvalId=ap-2)","extensions":{"code":"GAP_APPROVAL_REQUIRED"}},{"message":"approval required for `omni_cute.adbTakeoverServer` (taskId=t-1, approvalId=ap-1)","extensions":{"code":"GAP_APPROVAL_REQUIRED"}}],"pendingApprovals":[{"taskId":"t-3","approvalId":"ap-3","action":"deleteBatch","summary":"Delete 2 items","sideEffect":"IRREVERSIBLE"}]}
                """.utf8)
                let parsedApprovals = GapGatewayClient.extractAllPendingApprovals(from: multiApprovalPayload)
                guard parsedApprovals.count == 3,
                      parsedApprovals[0].taskId == "t-3",
                      parsedApprovals[1].taskId == "t-1",
                      parsedApprovals[2].taskId == "t-2" else {
                    fputs("ERROR: GapGatewayClient.extractAllPendingApprovals dropped or duplicated items (count=\(parsedApprovals.count))\n", stderr)
                    exit(1)
                }

                let getpropSample = "[ro.serialno]: [8B2Y0SWD9]\n[ro.product.model]: [Pixel 3 XL]\n[ro.build.version.release]: [12]\n[ro.hardware]: [crosshatch]\n"
                let ipSample = "1: lo: <LOOPBACK>\n    inet 127.0.0.1/8 scope host lo\n12: wlan0: <BROADCAST,UP>\n    inet 192.168.1.196/24 brd 192.168.1.255 scope global wlan0\n"
                guard let parsedProps = parseGetpropAndIpOutput(getpropOut: getpropSample, ipOut: ipSample),
                      parsedProps.serial == "8B2Y0SWD9",
                      parsedProps.model == "Pixel 3 XL",
                      parsedProps.androidVersion == "12",
                      parsedProps.hardware == "crosshatch",
                      parsedProps.wlanIP == "192.168.1.196" else {
                    fputs("ERROR: parseGetpropAndIpOutput read-only parser check failed\n", stderr)
                    exit(1)
                }

                // 8b. Hardware serial normalization (reject ip:port, normalize adb-<serial>-<suffix>)
                guard normalizeHardwareSerial("192.168.1.196:5555") == nil,
                      normalizeHardwareSerial("[2001:db8::1]:42027") == nil,
                      normalizeHardwareSerial("adb-8B2Y0SWD9-vJpVJf") == "8B2Y0SWD9",
                      normalizeHardwareSerial("8B2Y0SWD9") == "8B2Y0SWD9" else {
                    fputs("ERROR: normalizeHardwareSerial check failed\n", stderr)
                    exit(1)
                }

                // 8b-ii. Model hint sanitization + TLS auto-bridge anti-loop cooldown checks
                let mdnsHint = sanitizeModelHint("adb-8B2Y0SWD9-vJpVJf")
                let plainHint = sanitizeModelHint("Pixel 3 XL")
                let nowCheck = Date()
                guard mdnsHint.model == "",
                      mdnsHint.mdnsSerial == "8B2Y0SWD9",
                      plainHint.model == "Pixel 3 XL",
                      plainHint.mdnsSerial == nil,
                      !DeviceScanner.shouldAutoBridgeTls(serial: "8B2Y0SWD9", port: 38619, tcp5555Open: true, lastAttempt: nil, now: nowCheck),
                      !DeviceScanner.shouldAutoBridgeTls(serial: "8B2Y0SWD9", port: 5555, tcp5555Open: false, lastAttempt: nil, now: nowCheck),
                      !DeviceScanner.shouldAutoBridgeTls(serial: "8B2Y0SWD9", port: 38619, tcp5555Open: false, lastAttempt: nowCheck.addingTimeInterval(-10), now: nowCheck),
                      DeviceScanner.shouldAutoBridgeTls(serial: "8B2Y0SWD9", port: 38619, tcp5555Open: false, lastAttempt: nowCheck.addingTimeInterval(-121), now: nowCheck),
                      preferIPv4(primary: "2405:4802::1", fallback: "192.168.1.196") == "192.168.1.196",
                      preferIPv4(primary: "192.168.1.196", fallback: "2405:4802::1") == "192.168.1.196" else {
                    fputs("ERROR: sanitizeModelHint / shouldAutoBridgeTls / preferIPv4 check failed\n", stderr)
                    exit(1)
                }

                // 8c. Deterministic single-owner pipe capture (no readabilityHandler truncation/race)
                let bigPayload = String(repeating: "A", count: 24_000)
                let pipeRes = NativeAdbHelper.runProcessBounded(
                    executablePath: "/bin/sh",
                    arguments: ["-c", "printf '%s' \"\(bigPayload)\"; printf 'err_ok' >&2"],
                    timeoutMs: 3_000
                )
                guard !pipeRes.timedOut,
                      pipeRes.status == 0,
                      pipeRes.stdoutString == bigPayload,
                      pipeRes.stderrString == "err_ok" else {
                    fputs("ERROR: NativeAdbHelper.runProcessBounded pipe capture check failed (len=\(pipeRes.stdout.count), err=\(pipeRes.stderrString))\n", stderr)
                    exit(1)
                }

                // 8d. Trusted executable validator (reject /tmp, world-writable, and symlinks when required)
                let fmCheck = FileManager.default
                let tmpBinDir = fmCheck.temporaryDirectory.appendingPathComponent("omni-trust-check-\(ProcessInfo.processInfo.processIdentifier)", isDirectory: true)
                try? fmCheck.createDirectory(at: tmpBinDir, withIntermediateDirectories: true)
                let wwFile = tmpBinDir.appendingPathComponent("world-writable-bin")
                let linkFile = tmpBinDir.appendingPathComponent("symlink-bin")
                try? Data("#!/bin/sh\nexit 0\n".utf8).write(to: wwFile)
                _ = Darwin.chmod(wwFile.path, 0o777)
                try? fmCheck.createSymbolicLink(atPath: linkFile.path, withDestinationPath: "/usr/bin/true")
                let trustOk = GapSidecarManager.isTrustedExecutable(atPath: "/usr/bin/true", rejectSymlink: true)
                    && !GapSidecarManager.isTrustedExecutable(atPath: wwFile.path, rejectSymlink: true)
                    && !GapSidecarManager.isTrustedExecutable(atPath: linkFile.path, rejectSymlink: true)
                    && !GapSidecarManager.isTrustedExecutable(atPath: "/tmp/pixel-mirror", rejectSymlink: false)
                try? fmCheck.removeItem(at: tmpBinDir)
                guard trustOk else {
                    fputs("ERROR: GapSidecarManager.isTrustedExecutable security check failed\n", stderr)
                    exit(1)
                }

                let pill = OmniAdbStatusPill()
                let titlebarHost = NSView(frame: NSRect(x: 0, y: 0, width: 640, height: 32))
                let titleProbe = NSTextField(labelWithString: "Omni-Cute")
                titleProbe.font = NSFont.systemFont(ofSize: 12.5, weight: .semibold)
                titleProbe.translatesAutoresizingMaskIntoConstraints = false
                titlebarHost.addSubview(titleProbe)
                titlebarHost.addSubview(pill)
                NSLayoutConstraint.activate([
                    titleProbe.topAnchor.constraint(equalTo: titlebarHost.topAnchor, constant: 6),
                    titleProbe.leadingAnchor.constraint(equalTo: titlebarHost.leadingAnchor, constant: 76),
                    pill.centerYAnchor.constraint(equalTo: titleProbe.centerYAnchor),
                    pill.trailingAnchor.constraint(equalTo: titlebarHost.trailingAnchor, constant: -18),
                    pill.leadingAnchor.constraint(greaterThanOrEqualTo: titleProbe.trailingAnchor, constant: 12),
                ])
                for s in [snapRust, snapHybrid, snapUds] {
                    pill.update(snapshot: s)
                    titlebarHost.layoutSubtreeIfNeeded()
                    let sz = pill.intrinsicContentSize
                    guard sz.width >= 60 && sz.width <= 260 && sz.height == 20,
                          pill.frame.minX >= titleProbe.frame.maxX + 12,
                          pill.frame.maxX <= 640 else {
                        fputs("ERROR: OmniAdbStatusPill layout check failed for \(s.headerPillTitle): frame=\(pill.frame) title=\(titleProbe.frame)\n", stderr)
                        exit(1)
                    }
                }
            }
            let store = HistoryStore()
            let history = store.load()
            print("OK: omni-cute v8.0 verified (Native Rust ADB CLI/GQL/Pill/Control-Plane OK, QR 280x280, QRPairing Bonjour OK, Cauchy RS-FEC + LMAX 16-slot XOR FEC OK, sequence-gap IDR gate OK, LMAX input conflation OK, video-rect 4-angle mapping OK, IMA-ADPCM/AudioRing OK, Wire v4.0-v6.0 OK, Aeron v5.0/v7.0 HEVC/DSCP/Relay OK, GAP A2A/GQL OK, Continuity PXDR v2 loopback OK, ORLY v1 LAN Relay OK, OverlayBanner layout OK, NotifHubPopover layout OK, SvgIcons \(SvgIcons.allNames.count) OK, \(history.devices.count) saved device(s))")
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
