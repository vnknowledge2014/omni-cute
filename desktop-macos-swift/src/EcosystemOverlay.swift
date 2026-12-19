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

    init(width: CGFloat = EcosystemOverlayManager.defaultBannerWidth) {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 110),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        appearance = NSAppearance(named: .darkAqua)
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
        layer?.cornerRadius = 14
        layer?.masksToBounds = true
        layer?.borderWidth = 1.0
        updateBorderColor()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateBorderColor()
    }

    private func updateBorderColor() {
        layer?.borderColor = OmniTheme.borderBtn.cgColor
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
                if v is NSButton || v is OmniButton || ((v as? NSTextField)?.isEditable == true) {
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
    let width: CGFloat

    private var dismissTimer: Timer?
    private var defaultTimeout: TimeInterval
    private var isHovered = false
    private var isEditingReply = false
    private var isDismissing = false

    // Optional interactive subviews
    var otpButton: OmniButton?
    var otpValue: String = ""
    var replyRow: NSStackView?
    var replyField: NSTextField?
    var onSubmitReply: ((String) -> Void)?
    var onCloseRequested: (() -> Void)?
    var onDismissComplete: ((ActiveBannerItem) -> Void)?
    var onLayoutNeeded: (() -> Void)?

    // Layout inspection refs for --check assertions
    weak var debugTextColumn: NSView?
    weak var debugCloseButton: NSView?
    weak var debugHeaderLabel: NSTextField?
    weak var debugBodyLabel: NSTextField?
    weak var debugSendButton: NSView?
    weak var debugActionRow: NSView?

    init(id: String, notifKey: String?, timeout: TimeInterval, width: CGFloat = EcosystemOverlayManager.defaultBannerWidth) {
        self.id = id
        self.notifKey = notifKey
        self.defaultTimeout = timeout
        self.width = width
        self.panel = OverlayBannerPanel(width: width)
        self.container = FrostedBannerContainer(frame: NSRect(x: 0, y: 0, width: width, height: 100))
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
    static let defaultBannerWidth: CGFloat = 388

    private var activeBanners: [ActiveBannerItem] = []
    private let maxVisibleBanners = 4
    private let bannerWidth: CGFloat = EcosystemOverlayManager.defaultBannerWidth
    private let rightMargin: CGFloat = 16
    private let topMargin: CGFloat = 12
    private let stackSpacing: CGFloat = 10

    private static let previewImageExtensions: Set<String> = [
        "png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "tiff", "tif", "bmp"
    ]

    private static func makeBannerHeaderRow(text: String, closeBtn: NSView) -> (row: NSView, label: NSTextField) {
        let headerText = NSTextField(labelWithString: text)
        headerText.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        headerText.textColor = OmniTheme.textSecondary
        headerText.usesSingleLineMode = true
        headerText.maximumNumberOfLines = 1
        headerText.lineBreakMode = .byTruncatingTail
        headerText.cell?.truncatesLastVisibleLine = true
        headerText.setContentHuggingPriority(.init(40), for: .horizontal)
        headerText.setContentCompressionResistancePriority(.init(40), for: .horizontal)
        headerText.toolTip = text
        headerText.translatesAutoresizingMaskIntoConstraints = false

        let row = NSView()
        row.translatesAutoresizingMaskIntoConstraints = false
        row.addSubview(headerText)
        row.addSubview(closeBtn)
        NSLayoutConstraint.activate([
            row.heightAnchor.constraint(greaterThanOrEqualToConstant: 20),
            headerText.leadingAnchor.constraint(equalTo: row.leadingAnchor),
            headerText.centerYAnchor.constraint(equalTo: row.centerYAnchor),
            headerText.trailingAnchor.constraint(lessThanOrEqualTo: closeBtn.leadingAnchor, constant: -8),
            closeBtn.trailingAnchor.constraint(equalTo: row.trailingAnchor),
            closeBtn.centerYAnchor.constraint(equalTo: row.centerYAnchor),
        ])
        return (row, headerText)
    }

    private static func makeWrappingLabel(
        _ text: String,
        font: NSFont,
        color: NSColor,
        maxLines: Int,
        maxWidth: CGFloat
    ) -> NSTextField {
        let lbl = NSTextField(wrappingLabelWithString: text)
        lbl.font = font
        lbl.textColor = color
        lbl.maximumNumberOfLines = maxLines
        lbl.lineBreakMode = .byWordWrapping
        lbl.cell?.truncatesLastVisibleLine = true
        lbl.preferredMaxLayoutWidth = maxWidth
        lbl.setContentHuggingPriority(.init(40), for: .horizontal)
        lbl.setContentCompressionResistancePriority(.init(40), for: .horizontal)
        return lbl
    }

    private func textColumnWidth(forIconSize iconSize: CGFloat) -> CGFloat {
        bannerWidth - 24 - iconSize - 10
    }

    @discardableResult
    private func attachBannerContent(
        to container: FrostedBannerContainer,
        iconView: NSView,
        iconSize: CGFloat,
        textColumn: NSStackView,
        fullWidthChildren: [NSView]
    ) -> CGFloat {
        let textColWidth = textColumnWidth(forIconSize: iconSize)
        textColumn.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(iconView)
        container.addSubview(textColumn)

        let tightBottom = container.bottomAnchor.constraint(equalTo: textColumn.bottomAnchor, constant: 12)
        tightBottom.priority = .defaultHigh

        var constraints: [NSLayoutConstraint] = [
            container.widthAnchor.constraint(equalToConstant: bannerWidth),
            iconView.leadingAnchor.constraint(equalTo: container.leadingAnchor, constant: 12),
            iconView.topAnchor.constraint(equalTo: container.topAnchor, constant: 12),
            container.bottomAnchor.constraint(greaterThanOrEqualTo: iconView.bottomAnchor, constant: 12),
            textColumn.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 10),
            textColumn.trailingAnchor.constraint(equalTo: container.trailingAnchor, constant: -12),
            textColumn.widthAnchor.constraint(equalToConstant: textColWidth),
            textColumn.topAnchor.constraint(equalTo: container.topAnchor, constant: 12),
            container.bottomAnchor.constraint(greaterThanOrEqualTo: textColumn.bottomAnchor, constant: 12),
            tightBottom,
        ]
        for child in fullWidthChildren {
            constraints.append(child.widthAnchor.constraint(equalTo: textColumn.widthAnchor))
        }
        NSLayoutConstraint.activate(constraints)
        return textColWidth
    }

    private static func configureSingleLineTruncating(_ label: NSTextField, lineBreak: NSLineBreakMode = .byTruncatingTail, toolTip: String? = nil) {
        label.usesSingleLineMode = true
        label.maximumNumberOfLines = 1
        label.lineBreakMode = lineBreak
        label.cell?.truncatesLastVisibleLine = true
        label.setContentHuggingPriority(.init(40), for: .horizontal)
        label.setContentCompressionResistancePriority(.init(40), for: .horizontal)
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

    private func buildMirroredNotificationItem(
        _ notif: MirroredNotification,
        autoCopyOtp: Bool,
        onCopyOtp: @escaping (String) -> Void,
        onReply: @escaping (MirroredNotification, String) -> Void,
        onOpenApp: @escaping (MirroredNotification) -> Void,
        onDismiss: @escaping (MirroredNotification) -> Void
    ) -> ActiveBannerItem {
        let timeout: TimeInterval = (!notif.otp.isEmpty || notif.canReply) ? 12.0 : 8.5
        let item = ActiveBannerItem(id: "notif-\(UUID().uuidString)", notifKey: notif.notifKey, timeout: timeout, width: bannerWidth)
        let iconSize: CGFloat = 38
        let textColWidth = textColumnWidth(forIconSize: iconSize)

        let iconView = makeIconImageView(pngData: notif.iconPng, svgIcon: "bell", tint: OmniTheme.accentBlue, size: iconSize, cornerRadius: 9)

        let devLabel = notif.fromName.isEmpty ? "Android" : notif.fromName
        let appDisplay = notif.appName.isEmpty ? notif.pkg : notif.appName
        let hdrStr = "[\(devLabel)] \(appDisplay)"
        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let (topHeader, headerText) = Self.makeBannerHeaderRow(text: hdrStr, closeBtn: closeBtn)

        let titleStr = notif.title.isEmpty ? appDisplay : notif.title
        let titleLbl = Self.makeWrappingLabel(
            titleStr,
            font: NSFont.systemFont(ofSize: 13, weight: .semibold),
            color: OmniTheme.textPrimary,
            maxLines: 2,
            maxWidth: textColWidth
        )

        var bodyText = notif.text
        if !notif.subText.isEmpty && !bodyText.contains(notif.subText) {
            bodyText = bodyText.isEmpty ? notif.subText : "\(bodyText) • \(notif.subText)"
        }
        let bodyLbl = Self.makeWrappingLabel(
            bodyText,
            font: NSFont.systemFont(ofSize: 12),
            color: OmniTheme.textSecondary,
            maxLines: 3,
            maxWidth: textColWidth
        )
        bodyLbl.isHidden = bodyText.isEmpty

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
                    btn.iconName = "check"
                    btn.iconTint = .white
                    btn.title = "Đã chép: \(notif.otp)"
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

        let replyField = NSTextField()
        replyField.placeholderString = "Nhập trả lời nhanh..."
        replyField.font = NSFont.systemFont(ofSize: 12)
        replyField.bezelStyle = .roundedBezel
        replyField.controlSize = .small
        replyField.usesSingleLineMode = true
        replyField.cell?.isScrollable = true
        replyField.setContentHuggingPriority(.init(1), for: .horizontal)
        replyField.setContentCompressionResistancePriority(.init(40), for: .horizontal)
        replyField.delegate = item

        let sendBtn = OmniButton.text(
            "Gửi",
            height: 22,
            fontSize: 11,
            accentBlue: true,
            minWidth: 46,
            target: item,
            action: #selector(ActiveBannerItem.onSendReplyClicked)
        )

        let replyRow = NSStackView(views: [replyField, sendBtn])
        replyRow.orientation = .horizontal
        replyRow.alignment = .centerY
        replyRow.distribution = .fill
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

        attachBannerContent(
            to: item.container,
            iconView: iconView,
            iconSize: iconSize,
            textColumn: textColumn,
            fullWidthChildren: [topHeader, titleLbl, bodyLbl, replyRow]
        )

        item.debugTextColumn = textColumn
        item.debugCloseButton = closeBtn
        item.debugHeaderLabel = headerText
        item.debugBodyLabel = bodyLbl
        item.debugSendButton = sendBtn
        item.debugActionRow = actionRow

        item.container.onCardClicked = { [weak item] in
            onOpenApp(notif)
            item?.dismiss(animated: true)
        }
        item.onCloseRequested = {
            onDismiss(notif)
        }
        return item
    }

    func showMirroredNotification(
        _ notif: MirroredNotification,
        autoCopyOtp: Bool,
        onCopyOtp: @escaping (String) -> Void,
        onReply: @escaping (MirroredNotification, String) -> Void,
        onOpenApp: @escaping (MirroredNotification) -> Void,
        onDismiss: @escaping (MirroredNotification) -> Void
    ) {
        if !notif.notifKey.isEmpty {
            activeBanners.filter { $0.notifKey == notif.notifKey }.forEach { $0.dismiss(animated: false) }
        }
        if notif.vibrate {
            pulseTrackpadHaptic()
        }
        if autoCopyOtp && !notif.otp.isEmpty {
            onCopyOtp(notif.otp)
        }
        let item = buildMirroredNotificationItem(
            notif,
            autoCopyOtp: autoCopyOtp,
            onCopyOtp: onCopyOtp,
            onReply: onReply,
            onOpenApp: onOpenApp,
            onDismiss: onDismiss
        )
        presentBanner(item)
    }

    // MARK: - 2. OmniDrop File / Image Received Card

    private func buildFileReceivedItem(
        fromName: String,
        fileURL: URL,
        size: UInt64,
        onCopyFile: @escaping (URL) -> Void
    ) -> ActiveBannerItem {
        let item = ActiveBannerItem(id: "file-\(UUID().uuidString)", notifKey: nil, timeout: 10.0, width: bannerWidth)
        let iconSize: CGFloat = 50
        let ext = fileURL.pathExtension.lowercased()
        let previewImg = Self.previewImageExtensions.contains(ext) ? NSImage(contentsOf: fileURL) : nil
        let iconView = makePreviewImageView(
            image: previewImg,
            svgIcon: "download",
            tint: OmniTheme.accentGreen,
            size: iconSize,
            cornerRadius: 10
        )

        let fileHdrStr = "OmniDrop từ \(fromName)"
        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let (topHeader, headerText) = Self.makeBannerHeaderRow(text: fileHdrStr, closeBtn: closeBtn)

        let titleLbl = NSTextField(labelWithString: fileURL.lastPathComponent)
        titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        titleLbl.textColor = OmniTheme.textPrimary
        Self.configureSingleLineTruncating(titleLbl, lineBreak: .byTruncatingMiddle, toolTip: fileURL.lastPathComponent)

        let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file)
        let fileSubStr = "\(sizeStr) • Đã lưu vào OmniDrop"
        let subLbl = NSTextField(labelWithString: fileSubStr)
        subLbl.font = NSFont.systemFont(ofSize: 11.5)
        subLbl.textColor = OmniTheme.textSecondary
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
                btn.iconName = "check"
                btn.title = "Đã chép"
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [openNowBtn, finderBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.alignment = .centerY
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, titleLbl, subLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        attachBannerContent(
            to: item.container,
            iconView: iconView,
            iconSize: iconSize,
            textColumn: textColumn,
            fullWidthChildren: [topHeader, titleLbl, subLbl]
        )

        item.debugTextColumn = textColumn
        item.debugCloseButton = closeBtn
        item.debugHeaderLabel = headerText
        item.debugActionRow = actionRow

        item.container.onCardClicked = { [weak item] in
            NSWorkspace.shared.open(fileURL)
            item?.dismiss(animated: true)
        }
        return item
    }

    func showFileReceived(
        fromName: String,
        fileURL: URL,
        size: UInt64,
        onCopyFile: @escaping (URL) -> Void
    ) {
        pulseTrackpadHaptic()
        presentBanner(buildFileReceivedItem(fromName: fromName, fileURL: fileURL, size: size, onCopyFile: onCopyFile))
    }

    // MARK: - 3. Universal Image Clipboard Card

    private func buildClipboardImageReceivedItem(
        fromName: String,
        pngData: Data,
        width: Int,
        height: Int,
        onSaveToOmniDrop: @escaping (Data) -> URL?,
        onCopyAgain: @escaping (Data) -> Void
    ) -> ActiveBannerItem {
        let item = ActiveBannerItem(id: "clipimg-\(UUID().uuidString)", notifKey: nil, timeout: 7.0, width: bannerWidth)
        let iconSize: CGFloat = 46
        let img = NSImage(data: pngData)
        let iconView = makePreviewImageView(
            image: img,
            svgIcon: "image",
            tint: OmniTheme.accentBlue,
            size: iconSize,
            cornerRadius: 10
        )

        let imgHdrStr = "Clipboard Ảnh từ \(fromName)"
        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let (topHeader, headerText) = Self.makeBannerHeaderRow(text: imgHdrStr, closeBtn: closeBtn)

        let dimStr = (width > 0 && height > 0) ? "\(width)×\(height)" : "PNG"
        let sizeStr = ByteCountFormatter.string(fromByteCount: Int64(pngData.count), countStyle: .file)
        let imgSubStr = "\(dimStr) • \(sizeStr) • Đã chép sẵn vào Mac (⌘V)"
        let subLbl = NSTextField(labelWithString: imgSubStr)
        subLbl.font = NSFont.systemFont(ofSize: 12)
        subLbl.textColor = OmniTheme.textPrimary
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
                btn.iconName = "check"
                btn.title = "Đã chép"
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [saveBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.alignment = .centerY
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, subLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        attachBannerContent(
            to: item.container,
            iconView: iconView,
            iconSize: iconSize,
            textColumn: textColumn,
            fullWidthChildren: [topHeader, subLbl]
        )

        item.debugTextColumn = textColumn
        item.debugCloseButton = closeBtn
        item.debugHeaderLabel = headerText
        item.debugActionRow = actionRow
        return item
    }

    func showClipboardImageReceived(
        fromName: String,
        pngData: Data,
        width: Int,
        height: Int,
        onSaveToOmniDrop: @escaping (Data) -> URL?,
        onCopyAgain: @escaping (Data) -> Void
    ) {
        presentBanner(buildClipboardImageReceivedItem(
            fromName: fromName,
            pngData: pngData,
            width: width,
            height: height,
            onSaveToOmniDrop: onSaveToOmniDrop,
            onCopyAgain: onCopyAgain
        ))
    }

    // MARK: - 4. URL Handoff Card

    private func buildUrlHandoffItem(
        _ event: UrlHandoffEvent,
        onOpenUrl: @escaping (URL) -> Void,
        onCopyUrl: @escaping (String) -> Void
    ) -> ActiveBannerItem {
        let item = ActiveBannerItem(id: "url-\(UUID().uuidString)", notifKey: nil, timeout: 10.0, width: bannerWidth)
        let iconSize: CGFloat = 40
        let textColWidth = textColumnWidth(forIconSize: iconSize)
        let iconView = makePreviewImageView(
            image: nil,
            svgIcon: "compass",
            tint: OmniTheme.accentBlue,
            size: iconSize,
            cornerRadius: 10
        )

        let urlHdrStr = "Handoff từ \(event.fromName)"
        let closeBtn = makeCloseButton(target: item, action: #selector(ActiveBannerItem.onCloseBtnClicked))
        let (topHeader, headerText) = Self.makeBannerHeaderRow(text: urlHdrStr, closeBtn: closeBtn)

        let titleLbl = Self.makeWrappingLabel(
            event.title.isEmpty ? "Mở liên kết từ điện thoại" : event.title,
            font: NSFont.systemFont(ofSize: 13, weight: .semibold),
            color: OmniTheme.textPrimary,
            maxLines: 2,
            maxWidth: textColWidth
        )

        let urlLbl = NSTextField(labelWithString: event.url)
        urlLbl.font = NSFont.systemFont(ofSize: 11.5)
        urlLbl.textColor = OmniTheme.textSecondary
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
                btn.iconName = "check"
                btn.title = "Đã chép"
            }
        }, to: copyBtn)

        let actionRow = NSStackView(views: [openBtn, copyBtn])
        actionRow.orientation = .horizontal
        actionRow.alignment = .centerY
        actionRow.spacing = 6

        let textColumn = NSStackView(views: [topHeader, titleLbl, urlLbl, actionRow])
        textColumn.orientation = .vertical
        textColumn.alignment = .leading
        textColumn.spacing = 5

        attachBannerContent(
            to: item.container,
            iconView: iconView,
            iconSize: iconSize,
            textColumn: textColumn,
            fullWidthChildren: [topHeader, titleLbl, urlLbl]
        )

        item.debugTextColumn = textColumn
        item.debugCloseButton = closeBtn
        item.debugHeaderLabel = headerText
        item.debugActionRow = actionRow

        item.container.onCardClicked = { [weak item] in
            if let u = safeURL {
                onOpenUrl(u)
            }
            item?.dismiss(animated: true)
        }
        return item
    }

    func showUrlHandoff(
        _ event: UrlHandoffEvent,
        onOpenUrl: @escaping (URL) -> Void,
        onCopyUrl: @escaping (String) -> Void
    ) {
        pulseTrackpadHaptic()
        presentBanner(buildUrlHandoffItem(event, onOpenUrl: onOpenUrl, onCopyUrl: onCopyUrl))
    }

    // MARK: - Automated Offscreen Layout Verification (--check)

    static func debugVerifyBannerLayout() -> (ok: Bool, detail: String) {
        let mgr = EcosystemOverlayManager()
        let bannerW = defaultBannerWidth
        let expectedCloseMaxX = bannerW - 12

        func settle(_ item: ActiveBannerItem) {
            item.container.layoutSubtreeIfNeeded()
            let h = item.computeHeight()
            item.panel.setFrame(NSRect(x: 0, y: 0, width: bannerW, height: h), display: false)
            item.panel.layoutIfNeeded()
            item.container.layoutSubtreeIfNeeded()
        }

        func verifyCommon(_ item: ActiveBannerItem, label: String, expectedTextColW: CGFloat) -> String? {
            guard let textCol = item.debugTextColumn,
                  let closeBtn = item.debugCloseButton,
                  let hdr = item.debugHeaderLabel else {
                return "\(label): missing debug layout refs"
            }
            let closeRect = closeBtn.convert(closeBtn.bounds, to: item.container)
            let hdrRect = hdr.convert(hdr.bounds, to: item.container)
            if abs(item.container.frame.width - bannerW) > 1 {
                return "\(label): containerW=\(item.container.frame.width) expected=\(bannerW)"
            }
            if abs(textCol.frame.width - expectedTextColW) > 1 {
                return "\(label): textColW=\(textCol.frame.width) expected=\(expectedTextColW)"
            }
            if abs(closeRect.maxX - expectedCloseMaxX) > 1 {
                return "\(label): closeMaxX=\(closeRect.maxX) expected=\(expectedCloseMaxX)"
            }
            if hdrRect.maxX > closeRect.minX - 6 {
                return "\(label): hdrMaxX=\(hdrRect.maxX) overlaps closeMinX=\(closeRect.minX)"
            }
            return nil
        }

        // 1. Telegram screenshot case
        let tgNotif = MirroredNotification(
            id: "chk-1",
            fromName: "Pixel 3 XL",
            fromIP: "192.168.1.196",
            fromPort: 5567,
            notifKey: "tg-1",
            pkg: "org.telegram.messenger",
            appName: "org.telegram.messenger",
            title: "Anna",
            text: "má • 530 new messages from 10 chats",
            subText: "",
            postTime: 0,
            canReply: true,
            otp: "",
            vibrate: false,
            category: "msg",
            adbHost: "192.168.1.196",
            adbPort: 5555,
            iconPng: nil
        )
        let tgItem = mgr.buildMirroredNotificationItem(tgNotif, autoCopyOtp: false, onCopyOtp: { _ in }, onReply: { _, _ in }, onOpenApp: { _ in }, onDismiss: { _ in })
        defer { tgItem.panel.close() }
        settle(tgItem)
        if let err = verifyCommon(tgItem, label: "telegram", expectedTextColW: 316) {
            return (false, err)
        }
        let tgHdrW = tgItem.debugHeaderLabel?.frame.width ?? 0
        if tgHdrW < 195 {
            return (false, "telegram: hdrW=\(tgHdrW) too narrow (< 195)")
        }

        // 2. Long multi-line + OTP + expanded quick reply
        let longNotif = MirroredNotification(
            id: "chk-2",
            fromName: "Pixel 3 XL",
            fromIP: "192.168.1.196",
            fromPort: 5567,
            notifKey: "long-2",
            pkg: "com.super.long.package.name.that.truncates.near.close",
            appName: "com.super.long.package.name.that.truncates.near.close",
            title: "Long notification title that wraps cleanly across full width",
            text: "This is a much longer multi-line notification body to verify preferredMaxLayoutWidth wraps cleanly at 316px and computes the exact fitting height.",
            subText: "",
            postTime: 0,
            canReply: true,
            otp: "123456",
            vibrate: false,
            category: "msg",
            adbHost: "192.168.1.196",
            adbPort: 5555,
            iconPng: nil
        )
        let longItem = mgr.buildMirroredNotificationItem(longNotif, autoCopyOtp: false, onCopyOtp: { _ in }, onReply: { _, _ in }, onOpenApp: { _ in }, onDismiss: { _ in })
        defer { longItem.panel.close() }
        longItem.replyRow?.isHidden = false
        settle(longItem)
        if let err = verifyCommon(longItem, label: "long+reply", expectedTextColW: 316) {
            return (false, err)
        }
        let bodyH = longItem.debugBodyLabel?.frame.height ?? 0
        if bodyH < 28 {
            return (false, "long+reply: bodyH=\(bodyH) did not wrap (< 28)")
        }
        if let sendBtn = longItem.debugSendButton {
            let sendRect = sendBtn.convert(sendBtn.bounds, to: longItem.container)
            if abs(sendRect.maxX - expectedCloseMaxX) > 1 {
                return (false, "long+reply: sendMaxX=\(sendRect.maxX) expected=\(expectedCloseMaxX)")
            }
        } else {
            return (false, "long+reply: missing sendBtn ref")
        }
        let replyFieldW = longItem.replyField?.frame.width ?? 0
        if replyFieldW < 200 {
            return (false, "long+reply: replyFieldW=\(replyFieldW) too narrow (< 200)")
        }

        // 3. File received card (iconSize=50, textColWidth=304)
        let fileItem = mgr.buildFileReceivedItem(
            fromName: "Pixel 3 XL",
            fileURL: URL(fileURLWithPath: "/tmp/OmniDrop-Sample-Screenshot-2026.png"),
            size: 2_450_000,
            onCopyFile: { _ in }
        )
        defer { fileItem.panel.close() }
        settle(fileItem)
        if let err = verifyCommon(fileItem, label: "file", expectedTextColW: 304) {
            return (false, err)
        }
        if let actionRow = fileItem.debugActionRow {
            let actionW = actionRow.fittingSize.width
            if actionW > 304 {
                return (false, "file: actionRow width=\(actionW) exceeds textColW=304")
            }
        }

        // 4. Clipboard image card (iconSize=46, textColWidth=308)
        let clipItem = mgr.buildClipboardImageReceivedItem(
            fromName: "Pixel 3 XL",
            pngData: Data(),
            width: 1440,
            height: 2960,
            onSaveToOmniDrop: { _ in nil },
            onCopyAgain: { _ in }
        )
        defer { clipItem.panel.close() }
        settle(clipItem)
        if let err = verifyCommon(clipItem, label: "clipimg", expectedTextColW: 308) {
            return (false, err)
        }

        // 5. URL handoff card (iconSize=40, textColWidth=314)
        let urlEvent = UrlHandoffEvent(
            fromName: "Pixel 3 XL",
            fromIP: "192.168.1.196",
            url: "https://github.com/vnknowledge2014/omni-cute/releases/tag/v7.3.0",
            title: "Omni-Cute v7.3.0 Release Notes",
            autoOpen: false
        )
        let urlItem = mgr.buildUrlHandoffItem(urlEvent, onOpenUrl: { _ in }, onCopyUrl: { _ in })
        defer { urlItem.panel.close() }
        settle(urlItem)
        if let err = verifyCommon(urlItem, label: "url", expectedTextColW: 314) {
            return (false, err)
        }

        return (true, "5/5 banners OK (w=388, closeMaxX=376, tgHdrW=\(Int(tgHdrW)), longBodyH=\(Int(bodyH)), replyW=\(Int(replyFieldW)))")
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

    private func makeCloseButton(target: AnyObject, action: Selector) -> OmniButton {
        OmniButton.iconOnly(
            "x",
            iconTint: OmniTheme.textSecondary,
            size: 20,
            toolTip: "Đóng",
            target: target,
            action: action
        )
    }

    private func makeActionPill(title: String, icon: String? = nil, accent: Bool) -> OmniButton {
        if let icon {
            return OmniButton.iconText(
                icon,
                title: title,
                iconTint: accent ? .white : OmniTheme.textPrimary,
                height: 22,
                fontSize: 11,
                fillOverride: accent ? OmniTheme.accentBlue : nil,
                textColorOverride: accent ? .white : nil
            )
        }
        return OmniButton.text(
            title,
            height: 22,
            fontSize: 11,
            accentBlue: accent,
            minWidth: 42
        )
    }

    private func attachTarget(_ handler: ClosureButtonTarget, to control: NSControl) {
        objc_setAssociatedObject(control, &ClosureButtonTarget.assocKey, handler, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        control.target = handler
        control.action = #selector(ClosureButtonTarget.invoke)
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
