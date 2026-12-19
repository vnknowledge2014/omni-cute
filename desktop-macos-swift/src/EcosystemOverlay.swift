import AppKit
import Foundation

struct OmniDropTransferRecord: Equatable, Sendable {
    let id: String
    let fromName: String
    let title: String
    let subtitle: String
    let fileURL: URL?
    let urlString: String?
    let isImage: Bool
    let sizeBytes: UInt64
    let receivedAt: Date
}

// MARK: - Non-Activating Floating Glass Panel

private final class OverlayBannerPanel: NSPanel {
    var allowKeyFocus = false

    override var canBecomeKey: Bool { allowKeyFocus }
    override var canBecomeMain: Bool { false }

    init() {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 364, height: 110),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        hidesOnDeactivate = false
        isMovableByWindowBackground = false
        becomesKeyOnlyIfNeeded = true
    }
}

// MARK: - Frosted-Glass Card Container

private final class FrostedBannerContainer: NSVisualEffectView {
    var onHoverChanged: ((Bool) -> Void)?
    var onCardClicked: (() -> Void)?
    private var trackingArea: NSTrackingArea?
    private var isHovered = false

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        material = .hudWindow
        blendingMode = .behindWindow
        state = .active
        wantsLayer = true
        layer?.cornerRadius = 16
        layer?.masksToBounds = true
        layer?.borderWidth = 1.0
        updateBorderColor()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateBorderColor()
    }

    private func updateBorderColor() {
        let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        layer?.borderColor = (isDark
            ? NSColor.white.withAlphaComponent(0.18)
            : NSColor.black.withAlphaComponent(0.12)).cgColor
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
        onHoverChanged?(true)
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        onHoverChanged?(false)
    }

    override func mouseUp(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if let hit = hitTest(pt) {
            var cur: NSView? = hit
            while let v = cur {
                if v is NSButton || ((v as? NSTextField)?.isEditable == true) {
                    super.mouseUp(with: event)
                    return
                }
                if v === self { break }
                cur = v.superview
            }
        }
        onCardClicked?()
    }
}

// MARK: - Banner Item Lifecycle Wrapper

private final class ActiveBannerItem: NSObject, NSTextFieldDelegate {
    let id: String
    let notifKey: String?
    let panel: OverlayBannerPanel
    let container: FrostedBannerContainer
    let width: CGFloat = 364

    private var dismissTimer: Timer?
    private var defaultTimeout: TimeInterval
    private var isHovered = false
    private var isEditingReply = false
    private var isDismissing = false

    // Optional interactive subviews
    var otpButton: NSButton?
    var otpValue: String = ""
    var replyRow: NSStackView?
    var replyField: NSTextField?
    var onSubmitReply: ((String) -> Void)?
    var onCloseRequested: (() -> Void)?
    var onDismissComplete: ((ActiveBannerItem) -> Void)?
    var onLayoutNeeded: (() -> Void)?

    init(id: String, notifKey: String?, timeout: TimeInterval) {
        self.id = id
        self.notifKey = notifKey
        self.defaultTimeout = timeout
        self.panel = OverlayBannerPanel()
        self.container = FrostedBannerContainer(frame: NSRect(x: 0, y: 0, width: 364, height: 100))
        super.init()

        panel.contentView = container
        container.onHoverChanged = { [weak self] hovered in
            self?.handleHover(hovered)
        }
    }

    func startAutoDismiss() {
        rescheduleTimer()
    }

    func pauseAutoDismiss() {
        dismissTimer?.invalidate()
        dismissTimer = nil
    }

    private func handleHover(_ hovered: Bool) {
        isHovered = hovered
        if hovered || isEditingReply {
            pauseAutoDismiss()
        } else {
            rescheduleTimer()
        }
    }

    private func rescheduleTimer() {
        dismissTimer?.invalidate()
        dismissTimer = nil
        guard !isHovered, !isEditingReply, !isDismissing, defaultTimeout > 0 else { return }
        dismissTimer = Timer.scheduledTimer(withTimeInterval: defaultTimeout, repeats: false) { [weak self] _ in
            self?.dismiss(animated: true)
        }
    }

    func computeHeight() -> CGFloat {
        container.layoutSubtreeIfNeeded()
        let fitting = container.fittingSize
        return max(68, ceil(fitting.height))
    }

    func dismiss(animated: Bool) {
        guard !isDismissing else { return }
        isDismissing = true
        pauseAutoDismiss()

        if !animated {
            panel.orderOut(nil)
            onDismissComplete?(self)
            return
        }

        let endOrigin = NSPoint(x: panel.frame.origin.x + 28, y: panel.frame.origin.y)
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.20
            ctx.timingFunction = CAMediaTimingFunction(name: .easeIn)
            panel.animator().alphaValue = 0.0
            panel.animator().setFrameOrigin(endOrigin)
        }, completionHandler: { [weak self] in
            DispatchQueue.main.async {
                guard let self else { return }
                self.panel.orderOut(nil)
                self.onDismissComplete?(self)
            }
        })
    }

    @objc func onCloseBtnClicked() {
        onCloseRequested?()
        dismiss(animated: true)
    }

    @objc func onToggleReplyClicked() {
        guard let row = replyRow, let field = replyField else { return }
        let opening = row.isHidden
        row.isHidden = !opening
        isEditingReply = opening
        if opening {
            pauseAutoDismiss()
            panel.allowKeyFocus = true
            NSApp.activate(ignoringOtherApps: true)
            panel.makeKeyAndOrderFront(nil)
            panel.makeFirstResponder(field)
        } else {
            panel.allowKeyFocus = false
            rescheduleTimer()
        }
        onLayoutNeeded?()
    }

    @objc func onSendReplyClicked() {
        submitReplyNow()
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            submitReplyNow()
            return true
        }
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            onToggleReplyClicked()
            return true
        }
        return false
    }

    private func submitReplyNow() {
        let text = replyField?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !text.isEmpty else { return }
        onSubmitReply?(text)
        dismiss(animated: true)
    }
}

// MARK: - Ecosystem Overlay Manager

final class EcosystemOverlayManager {
    private var activeBanners: [ActiveBannerItem] = []
    private let maxVisibleBanners = 4
    private let bannerWidth: CGFloat = 388
    private let rightMargin: CGFloat = 16
    private let topMargin: CGFloat = 12
    private let stackSpacing: CGFloat = 10

    private static let previewImageExtensions: Set<String> = [
        "png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "tiff", "tif", "bmp"
    ]

    private static func makeOverlaySpacer() -> NSView {
        let v = NSView()
        v.setContentHuggingPriority(.init(1), for: .horizontal)
        v.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        return v
    }

    private static func configureSingleLineTruncating(_ label: NSTextField, lineBreak: NSLineBreakMode = .byTruncatingTail, toolTip: String? = nil) {
        label.usesSingleLineMode = true
        label.maximumNumberOfLines = 1
        label.lineBreakMode = lineBreak
        label.cell?.truncatesLastVisibleLine = true
        label.setContentHuggingPriority(.defaultLow, for: .horizontal)
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        if let tip = toolTip {
            label.toolTip = tip
        }
    }

    func pulseTrackpadHaptic() {
        DispatchQueue.main.async {
            NSHapticFeedbackManager.defaultPerformer.perform(.generic, performanceTime: .now)
        }
    }

    func dismissNotification(notifKey: String) {
        guard !notifKey.isEmpty else { return }
        let matches = activeBanners.filter { $0.notifKey == notifKey }
        for item in matches {
            item.dismiss(animated: true)
        }
    }

    func dismissAll() {
        for item in activeBanners {
            item.dismiss(animated: false)
        }
        activeBanners.removeAll()
    }

    // MARK: - 1. Mirrored Notification Banner

    func showMirroredNotification(
        _ notif: MirroredNotification,
        autoCopyOtp: Bool,
        onCopyOtp: @escaping (String) -> Void,
        onReply: @escaping (MirroredNotification, String) -> Void,
        onOpenApp: @escaping (MirroredNotification) -> Void,
        onDismiss: @escaping (MirroredNotification) -> Void
    ) {
        // Deduplicate existing banner with same notifKey
        if !notif.notifKey.isEmpty {
            activeBanners.filter { $0.notifKey == notif.notifKey }.forEach { $0.dismiss(animated: false) }
        }

        if notif.vibrate {
            pulseTrackpadHaptic()
        }

        if autoCopyOtp && !notif.otp.isEmpty {
            onCopyOtp(notif.otp)
        }

        let timeout: TimeInterval = (!notif.otp.isEmpty || notif.canReply) ? 12.0 : 8.5
        let item = ActiveBannerItem(id: "notif-\(UUID().uuidString)", notifKey: notif.notifKey, timeout: timeout)

        // App icon (48x48 PNG or vector SVG fallback)
        let iconView = makeIconImageView(pngData: notif.iconPng, svgIcon: "bell", tint: .controlAccentColor, size: 38, cornerRadius: 9)

        // Header: [Device] AppName + Close button
        let devLabel = notif.fromName.isEmpty ? "Android" : notif.fromName
        let appDisplay = notif.appName.isEmpty ? notif.pkg : notif.appName
        let hdrStr = "[\(devLabel)] \(appDisplay)"
        let headerText = NSTextField(labelWithString: hdrStr)
        headerText.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        headerText.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(headerText, toolTip: hdrStr)

        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let topHeader = NSStackView(views: [headerText, Self.makeOverlaySpacer(), closeBtn])
        topHeader.orientation = .horizontal
        topHeader.alignment = .centerY
        topHeader.spacing = 6

        let titleStr = notif.title.isEmpty ? appDisplay : notif.title
        let titleLbl = NSTextField(wrappingLabelWithString: titleStr)
        titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        titleLbl.textColor = .labelColor
        titleLbl.maximumNumberOfLines = 2
        titleLbl.lineBreakMode = .byTruncatingTail
        titleLbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        var bodyText = notif.text
        if !notif.subText.isEmpty && !bodyText.contains(notif.subText) {
            bodyText = bodyText.isEmpty ? notif.subText : "\(bodyText) • \(notif.subText)"
        }
        let bodyLbl = NSTextField(wrappingLabelWithString: bodyText)
        bodyLbl.font = NSFont.systemFont(ofSize: 12)
        bodyLbl.textColor = .secondaryLabelColor
        bodyLbl.maximumNumberOfLines = 3
        bodyLbl.lineBreakMode = .byTruncatingTail
        bodyLbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        bodyLbl.isHidden = bodyText.isEmpty

        // Action pills row
        var actionButtons: [NSView] = []
        if !notif.otp.isEmpty {
            let otpBtn = makeActionPill(
                title: autoCopyOtp ? "Đã chép: \(notif.otp)" : "OTP: \(notif.otp)",
                icon: autoCopyOtp ? "check" : "key",
                accent: true
            )
            item.otpValue = notif.otp
            item.otpButton = otpBtn
            let handler = ClosureButtonTarget { [weak otpBtn] in
                onCopyOtp(notif.otp)
                if let btn = otpBtn {
                    SvgIcons.configureButton(btn, icon: "check", title: "Đã chép: \(notif.otp)", size: 12, tint: .white)
                }
            }
            attachTarget(handler, to: otpBtn)
            actionButtons.append(otpBtn)
        }

        if notif.canReply {
            let replyBtn = makeActionPill(title: "Trả lời", icon: "corner-down-left", accent: false)
            replyBtn.target = item
            replyBtn.action = #selector(ActiveBannerItem.onToggleReplyClicked)
            actionButtons.append(replyBtn)
        }

        let openBtn = makeActionPill(title: "Mở", accent: false)
        let openHandler = ClosureButtonTarget { [weak item] in
            onOpenApp(notif)
            item?.dismiss(animated: true)
        }
        attachTarget(openHandler, to: openBtn)
        actionButtons.append(openBtn)

        let actionRow = NSStackView(views: actionButtons)
        actionRow.orientation = .horizontal
        actionRow.alignment = .centerY
        actionRow.spacing = 6

        // Expandable inline Quick Reply row
        let replyField = NSTextField()
        replyField.placeholderString = "Nhập trả lời nhanh..."
        replyField.font = NSFont.systemFont(ofSize: 12)
        replyField.bezelStyle = .roundedBezel
        replyField.controlSize = .small
        replyField.usesSingleLineMode = true
        replyField.cell?.isScrollable = true
        replyField.setContentHuggingPriority(.defaultLow, for: .horizontal)
        replyField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        replyField.delegate = item

        let sendBtn = NSButton(title: "Gửi", target: item, action: #selector(ActiveBannerItem.onSendReplyClicked))
        sendBtn.bezelStyle = .rounded
        sendBtn.controlSize = .small
        sendBtn.bezelColor = .controlAccentColor
        sendBtn.setContentHuggingPriority(.required, for: .horizontal)
        sendBtn.setContentCompressionResistancePriority(.required, for: .horizontal)

        let replyRow = NSStackView(views: [replyField, sendBtn])
        replyRow.orientation = .horizontal
        replyRow.alignment = .centerY
        replyRow.spacing = 6
        replyRow.isHidden = true
        item.replyRow = replyRow
        item.replyField = replyField
        item.onSubmitReply = { replyText in
            onReply(notif, replyText)
        }

        let textColumn = NSStackView(views: [topHeader, titleLbl, bodyLbl, actionRow, replyRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        let mainRow = NSStackView(views: [iconView, textColumn])
        mainRow.orientation = .horizontal
        mainRow.alignment = .top
        mainRow.spacing = 10
        mainRow.translatesAutoresizingMaskIntoConstraints = false

        item.container.addSubview(mainRow)
        NSLayoutConstraint.activate([
            item.container.widthAnchor.constraint(equalToConstant: bannerWidth),
            mainRow.topAnchor.constraint(equalTo: item.container.topAnchor, constant: 12),
            mainRow.bottomAnchor.constraint(equalTo: item.container.bottomAnchor, constant: -12),
            mainRow.leadingAnchor.constraint(equalTo: item.container.leadingAnchor, constant: 12),
            mainRow.trailingAnchor.constraint(equalTo: item.container.trailingAnchor, constant: -12),
            topHeader.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            titleLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            bodyLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            replyRow.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
        ])

        item.container.onCardClicked = { [weak item] in
            onOpenApp(notif)
            item?.dismiss(animated: true)
        }
        item.onCloseRequested = {
            onDismiss(notif)
        }

        presentBanner(item)
    }

    // MARK: - 2. OmniDrop File / Image Received Card

    func showFileReceived(
        fromName: String,
        fileURL: URL,
        size: UInt64,
        onCopyFile: @escaping (URL) -> Void
    ) {
        pulseTrackpadHaptic()

        let item = ActiveBannerItem(id: "file-\(UUID().uuidString)", notifKey: nil, timeout: 10.0)
        let ext = fileURL.pathExtension.lowercased()
        let previewImg = Self.previewImageExtensions.contains(ext) ? NSImage(contentsOf: fileURL) : nil
        let iconView = makePreviewImageView(
            image: previewImg,
            svgIcon: "download",
            tint: .systemGreen,
            size: 50,
            cornerRadius: 10
        )

        let fileHdrStr = "OmniDrop từ \(fromName)"
        let headerText = NSTextField(labelWithString: fileHdrStr)
        headerText.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        headerText.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(headerText, toolTip: fileHdrStr)

        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let topHeader = NSStackView(views: [headerText, Self.makeOverlaySpacer(), closeBtn])
        topHeader.orientation = .horizontal
        topHeader.alignment = .centerY
        topHeader.spacing = 6

        let titleLbl = NSTextField(labelWithString: fileURL.lastPathComponent)
        titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        titleLbl.textColor = .labelColor
        Self.configureSingleLineTruncating(titleLbl, lineBreak: .byTruncatingMiddle, toolTip: fileURL.lastPathComponent)

        let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file)
        let fileSubStr = "\(sizeStr) • Đã lưu vào OmniDrop"
        let subLbl = NSTextField(labelWithString: fileSubStr)
        subLbl.font = NSFont.systemFont(ofSize: 11.5)
        subLbl.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(subLbl, toolTip: fileSubStr)

        let openNowBtn = makeActionPill(title: "Mở ngay", accent: true)
        attachTarget(ClosureButtonTarget { [weak item] in
            NSWorkspace.shared.open(fileURL)
            item?.dismiss(animated: true)
        }, to: openNowBtn)

        let finderBtn = makeActionPill(title: "Hiện trong Finder", accent: false)
        attachTarget(ClosureButtonTarget { [weak item] in
            NSWorkspace.shared.activateFileViewerSelecting([fileURL])
            item?.dismiss(animated: true)
        }, to: finderBtn)

        let copyBtn = makeActionPill(title: "Sao chép", icon: "clipboard", accent: false)
        attachTarget(ClosureButtonTarget { [weak copyBtn] in
            onCopyFile(fileURL)
            if let btn = copyBtn {
                SvgIcons.configureButton(btn, icon: "check", title: "Đã chép", size: 12)
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [openNowBtn, finderBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, titleLbl, subLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        let mainRow = NSStackView(views: [iconView, textColumn])
        mainRow.orientation = .horizontal
        mainRow.alignment = .top
        mainRow.spacing = 10
        mainRow.translatesAutoresizingMaskIntoConstraints = false

        item.container.addSubview(mainRow)
        NSLayoutConstraint.activate([
            item.container.widthAnchor.constraint(equalToConstant: bannerWidth),
            mainRow.topAnchor.constraint(equalTo: item.container.topAnchor, constant: 12),
            mainRow.bottomAnchor.constraint(equalTo: item.container.bottomAnchor, constant: -12),
            mainRow.leadingAnchor.constraint(equalTo: item.container.leadingAnchor, constant: 12),
            mainRow.trailingAnchor.constraint(equalTo: item.container.trailingAnchor, constant: -12),
            topHeader.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            subLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            titleLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
        ])

        item.container.onCardClicked = { [weak item] in
            NSWorkspace.shared.open(fileURL)
            item?.dismiss(animated: true)
        }

        presentBanner(item)
    }

    // MARK: - 3. Universal Image Clipboard Card

    func showClipboardImageReceived(
        fromName: String,
        pngData: Data,
        width: Int,
        height: Int,
        onSaveToOmniDrop: @escaping (Data) -> URL?,
        onCopyAgain: @escaping (Data) -> Void
    ) {
        let item = ActiveBannerItem(id: "clipimg-\(UUID().uuidString)", notifKey: nil, timeout: 7.0)
        let img = NSImage(data: pngData)
        let iconView = makePreviewImageView(
            image: img,
            svgIcon: "image",
            tint: .systemBlue,
            size: 46,
            cornerRadius: 10
        )

        let imgHdrStr = "Clipboard Ảnh từ \(fromName)"
        let headerText = NSTextField(labelWithString: imgHdrStr)
        headerText.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        headerText.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(headerText, toolTip: imgHdrStr)

        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let topHeader = NSStackView(views: [headerText, Self.makeOverlaySpacer(), closeBtn])
        topHeader.orientation = .horizontal
        topHeader.alignment = .centerY
        topHeader.spacing = 6

        let dimStr = (width > 0 && height > 0) ? "\(width)×\(height)" : "PNG"
        let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(pngData.count), countStyle: .file)
        let imgSubStr = "\(dimStr) • \(sizeStr) • Đã chép sẵn vào Mac (⌘V)"
        let subLbl = NSTextField(labelWithString: imgSubStr)
        subLbl.font = NSFont.systemFont(ofSize: 12)
        subLbl.textColor = .labelColor
        Self.configureSingleLineTruncating(subLbl, toolTip: imgSubStr)

        let saveBtn = makeActionPill(title: "Lưu OmniDrop", icon: "download", accent: true)
        attachTarget(ClosureButtonTarget { [weak item] in
            if let url = onSaveToOmniDrop(pngData) {
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
            item?.dismiss(animated: true)
        }, to: saveBtn)

        let copyBtn = makeActionPill(title: "Sao chép", icon: "clipboard", accent: false)
        attachTarget(ClosureButtonTarget { [weak copyBtn] in
            onCopyAgain(pngData)
            if let btn = copyBtn {
                SvgIcons.configureButton(btn, icon: "check", title: "Đã chép", size: 12)
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [saveBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, subLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        let mainRow = NSStackView(views: [iconView, textColumn])
        mainRow.orientation = .horizontal
        mainRow.alignment = .top
        mainRow.spacing = 10
        mainRow.translatesAutoresizingMaskIntoConstraints = false

        item.container.addSubview(mainRow)
        NSLayoutConstraint.activate([
            item.container.widthAnchor.constraint(equalToConstant: bannerWidth),
            mainRow.topAnchor.constraint(equalTo: item.container.topAnchor, constant: 12),
            mainRow.bottomAnchor.constraint(equalTo: item.container.bottomAnchor, constant: -12),
            mainRow.leadingAnchor.constraint(equalTo: item.container.leadingAnchor, constant: 12),
            mainRow.trailingAnchor.constraint(equalTo: item.container.trailingAnchor, constant: -12),
            topHeader.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            subLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
        ])

        presentBanner(item)
    }

    // MARK: - 4. URL Handoff Card

    func showUrlHandoff(
        _ event: UrlHandoffEvent,
        onOpenUrl: @escaping (URL) -> Void,
        onCopyUrl: @escaping (String) -> Void
    ) {
        pulseTrackpadHaptic()

        let item = ActiveBannerItem(id: "url-\(UUID().uuidString)", notifKey: nil, timeout: 10.0)
        let iconView = makePreviewImageView(
            image: nil,
            svgIcon: "compass",
            tint: .systemBlue,
            size: 40,
            cornerRadius: 10
        )

        let urlHdrStr = "Handoff từ \(event.fromName)"
        let headerText = NSTextField(labelWithString: urlHdrStr)
        headerText.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        headerText.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(headerText, toolTip: urlHdrStr)

        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let topHeader = NSStackView(views: [headerText, Self.makeOverlaySpacer(), closeBtn])
        topHeader.orientation = .horizontal
        topHeader.alignment = .centerY
        topHeader.spacing = 6

        let titleLbl = NSTextField(wrappingLabelWithString: event.title.isEmpty ? "Mở liên kết từ điện thoại" : event.title)
        titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        titleLbl.textColor = .labelColor
        titleLbl.maximumNumberOfLines = 2
        titleLbl.lineBreakMode = .byTruncatingTail
        titleLbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let urlLbl = NSTextField(labelWithString: event.url)
        urlLbl.font = NSFont.systemFont(ofSize: 11.5)
        urlLbl.textColor = .secondaryLabelColor
        Self.configureSingleLineTruncating(urlLbl, lineBreak: .byTruncatingMiddle, toolTip: event.url)

        let safeURL = Self.validatedWebURL(event.url)

        let openBtn = makeActionPill(title: "Mở liên kết", icon: "link", accent: true)
        openBtn.isEnabled = (safeURL != nil)
        attachTarget(ClosureButtonTarget { [weak item] in
            if let u = safeURL {
                onOpenUrl(u)
            }
            item?.dismiss(animated: true)
        }, to: openBtn)

        let copyBtn = makeActionPill(title: "Sao chép", icon: "clipboard", accent: false)
        attachTarget(ClosureButtonTarget { [weak copyBtn] in
            onCopyUrl(event.url)
            if let btn = copyBtn {
                SvgIcons.configureButton(btn, icon: "check", title: "Đã chép", size: 12)
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [openBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, titleLbl, urlLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        let mainRow = NSStackView(views: [iconView, textColumn])
        mainRow.orientation = .horizontal
        mainRow.alignment = .top
        mainRow.spacing = 10
        mainRow.translatesAutoresizingMaskIntoConstraints = false

        item.container.addSubview(mainRow)
        NSLayoutConstraint.activate([
            item.container.widthAnchor.constraint(equalToConstant: bannerWidth),
            mainRow.topAnchor.constraint(equalTo: item.container.topAnchor, constant: 12),
            mainRow.bottomAnchor.constraint(equalTo: item.container.bottomAnchor, constant: -12),
            mainRow.leadingAnchor.constraint(equalTo: item.container.leadingAnchor, constant: 12),
            mainRow.trailingAnchor.constraint(equalTo: item.container.trailingAnchor, constant: -12),
            topHeader.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            titleLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
            urlLbl.widthAnchor.constraint(equalTo: textColumn.widthAnchor),
        ])

        item.container.onCardClicked = { [weak item] in
            if let u = safeURL {
                onOpenUrl(u)
            }
            item?.dismiss(animated: true)
        }

        presentBanner(item)
    }

    static func validatedWebURL(_ raw: String) -> URL? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https" else {
            return nil
        }
        return url
    }

    // MARK: - Layout & Presentation

    private func presentBanner(_ item: ActiveBannerItem) {
        item.onDismissComplete = { [weak self] closed in
            self?.activeBanners.removeAll { $0 === closed }
            self?.layoutActiveBanners(animated: true)
        }
        item.onLayoutNeeded = { [weak self] in
            self?.layoutActiveBanners(animated: true)
        }

        while activeBanners.count >= maxVisibleBanners, let oldest = activeBanners.last {
            oldest.onDismissComplete = nil
            oldest.dismiss(animated: false)
            activeBanners.removeAll { $0 === oldest }
        }

        activeBanners.insert(item, at: 0)

        let vis = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let h = item.computeHeight()
        let finalX = vis.maxX - bannerWidth - rightMargin
        let finalY = vis.maxY - topMargin - h

        item.panel.alphaValue = 0.0
        item.panel.setFrame(NSRect(x: finalX + 26, y: finalY, width: bannerWidth, height: h), display: false)
        item.panel.orderFrontRegardless()

        layoutActiveBanners(animated: true, newlyAdded: item)
        item.startAutoDismiss()
    }

    private func layoutActiveBanners(animated: Bool, newlyAdded: ActiveBannerItem? = nil) {
        let vis = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let targetX = vis.maxX - bannerWidth - rightMargin
        var cursorY = vis.maxY - topMargin

        for item in activeBanners {
            let h = item.computeHeight()
            cursorY = max(vis.minY + 12, cursorY - h)
            let targetFrame = NSRect(x: targetX, y: cursorY, width: bannerWidth, height: h)
            if animated {
                NSAnimationContext.runAnimationGroup { ctx in
                    ctx.duration = (item === newlyAdded) ? 0.24 : 0.18
                    ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
                    item.panel.animator().setFrame(targetFrame, display: true)
                    if item === newlyAdded {
                        item.panel.animator().alphaValue = 1.0
                    }
                }
            } else {
                item.panel.setFrame(targetFrame, display: true)
                item.panel.alphaValue = 1.0
            }
            cursorY -= stackSpacing
        }
    }

    // MARK: - View Helpers

    private func makeIconImageView(pngData: Data?, svgIcon: String, tint: NSColor, size: CGFloat, cornerRadius: CGFloat) -> NSView {
        let img: NSImage? = pngData.flatMap { NSImage(data: $0) }
        return makePreviewImageView(image: img, svgIcon: svgIcon, tint: tint, size: size, cornerRadius: cornerRadius)
    }

    private func makePreviewImageView(image: NSImage?, svgIcon: String, tint: NSColor, size: CGFloat, cornerRadius: CGFloat) -> NSView {
        let box = NSView()
        box.wantsLayer = true
        box.layer?.cornerRadius = cornerRadius
        box.layer?.masksToBounds = true
        box.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            box.widthAnchor.constraint(equalToConstant: size),
            box.heightAnchor.constraint(equalToConstant: size),
        ])

        let iv = NSImageView()
        iv.translatesAutoresizingMaskIntoConstraints = false
        if let image {
            iv.image = image
            iv.imageScaling = .scaleProportionallyUpOrDown
            box.layer?.backgroundColor = NSColor.controlBackgroundColor.withAlphaComponent(0.3).cgColor
        } else {
            iv.image = SvgIcons.image(svgIcon, size: size * 0.52, tint: tint)
            box.layer?.backgroundColor = tint.withAlphaComponent(0.14).cgColor
        }

        box.addSubview(iv)
        NSLayoutConstraint.activate([
            iv.centerXAnchor.constraint(equalTo: box.centerXAnchor),
            iv.centerYAnchor.constraint(equalTo: box.centerYAnchor),
            iv.widthAnchor.constraint(equalTo: box.widthAnchor, multiplier: image == nil ? 0.72 : 1.0),
            iv.heightAnchor.constraint(equalTo: box.heightAnchor, multiplier: image == nil ? 0.72 : 1.0),
        ])
        return box
    }

    private func makeCloseButton(target: AnyObject, action: Selector) -> NSButton {
        let btn = NSButton()
        btn.bezelStyle = .recessed
        btn.isBordered = false
        btn.image = SvgIcons.image("x", size: 13.5, tint: .tertiaryLabelColor)
        btn.target = target
        btn.action = action
        btn.toolTip = "Đóng"
        btn.setContentHuggingPriority(.required, for: .horizontal)
        btn.setContentCompressionResistancePriority(.required, for: .horizontal)
        btn.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            btn.widthAnchor.constraint(equalToConstant: 20),
            btn.heightAnchor.constraint(equalToConstant: 20),
        ])
        return btn
    }

    private func makeActionPill(title: String, icon: String? = nil, accent: Bool) -> NSButton {
        let btn = NSButton(title: title, target: nil, action: nil)
        btn.bezelStyle = .rounded
        btn.controlSize = .small
        btn.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        btn.setContentHuggingPriority(.required, for: .horizontal)
        btn.setContentCompressionResistancePriority(.required, for: .horizontal)
        if let icon {
            SvgIcons.configureButton(btn, icon: icon, title: title, size: 12, tint: accent ? .white : nil)
        }
        if accent {
            btn.bezelColor = .controlAccentColor
        }
        return btn
    }

    private func attachTarget(_ handler: ClosureButtonTarget, to button: NSButton) {
        objc_setAssociatedObject(button, &ClosureButtonTarget.assocKey, handler, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        button.target = handler
        button.action = #selector(ClosureButtonTarget.invoke)
    }
}

private final class ClosureButtonTarget: NSObject {
    static var assocKey: UInt8 = 0
    private let block: () -> Void

    init(_ block: @escaping () -> Void) {
        self.block = block
        super.init()
    }

    @objc func invoke() {
        block()
    }
}
