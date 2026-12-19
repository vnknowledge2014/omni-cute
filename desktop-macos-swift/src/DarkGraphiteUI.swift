import AppKit
import Foundation

// MARK: - Unified Sequoia Dark Graphite Design System (1:1 Parity with Rust icons.rs)

enum OmniTheme {
    static let bgCanvas = NSColor(srgbRed: 54.0 / 255.0, green: 55.0 / 255.0, blue: 60.0 / 255.0, alpha: 1.0)
    static let bgCard = NSColor(srgbRed: 41.0 / 255.0, green: 42.0 / 255.0, blue: 46.0 / 255.0, alpha: 1.0)
    static let bgCardHover = NSColor(srgbRed: 50.0 / 255.0, green: 52.0 / 255.0, blue: 58.0 / 255.0, alpha: 1.0)
    static let bgWell = NSColor(srgbRed: 31.0 / 255.0, green: 32.0 / 255.0, blue: 36.0 / 255.0, alpha: 1.0)
    static let bgConsole = NSColor(srgbRed: 14.0 / 255.0, green: 16.0 / 255.0, blue: 20.0 / 255.0, alpha: 1.0)

    static let bgBtn = NSColor(srgbRed: 68.0 / 255.0, green: 70.0 / 255.0, blue: 76.0 / 255.0, alpha: 1.0)
    static let bgBtnHover = NSColor(srgbRed: 82.0 / 255.0, green: 84.0 / 255.0, blue: 92.0 / 255.0, alpha: 1.0)
    static let bgBtnPressed = NSColor(srgbRed: 48.0 / 255.0, green: 50.0 / 255.0, blue: 56.0 / 255.0, alpha: 1.0)
    static let bgBtnDisabled = NSColor(srgbRed: 46.0 / 255.0, green: 48.0 / 255.0, blue: 53.0 / 255.0, alpha: 1.0)

    static let accentBlue = NSColor(srgbRed: 10.0 / 255.0, green: 132.0 / 255.0, blue: 255.0 / 255.0, alpha: 1.0)
    static let accentBlueHover = NSColor(srgbRed: 36.0 / 255.0, green: 148.0 / 255.0, blue: 255.0 / 255.0, alpha: 1.0)
    static let accentGreen = NSColor(srgbRed: 48.0 / 255.0, green: 209.0 / 255.0, blue: 88.0 / 255.0, alpha: 1.0)
    static let accentOrange = NSColor(srgbRed: 255.0 / 255.0, green: 159.0 / 255.0, blue: 10.0 / 255.0, alpha: 1.0)
    static let accentRed = NSColor(srgbRed: 255.0 / 255.0, green: 69.0 / 255.0, blue: 58.0 / 255.0, alpha: 1.0)

    static let borderSubtle = NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.095)
    static let borderBtn = NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.118)
    static let borderOnline = accentGreen.withAlphaComponent(0.42)
    static let borderWarn = accentOrange.withAlphaComponent(0.32)

    static let textPrimary = NSColor(srgbRed: 245.0 / 255.0, green: 245.0 / 255.0, blue: 247.0 / 255.0, alpha: 1.0)
    static let textSecondary = NSColor(srgbRed: 164.0 / 255.0, green: 164.0 / 255.0, blue: 170.0 / 255.0, alpha: 1.0)
    static let textTertiary = NSColor(srgbRed: 120.0 / 255.0, green: 120.0 / 255.0, blue: 126.0 / 255.0, alpha: 1.0)

    static func brightened(_ color: NSColor, delta: CGFloat = 18.0 / 255.0) -> NSColor {
        let c = color.usingColorSpace(.sRGB) ?? color
        return NSColor(
            srgbRed: min(1.0, c.redComponent + delta),
            green: min(1.0, c.greenComponent + delta),
            blue: min(1.0, c.blueComponent + delta),
            alpha: c.alphaComponent
        )
    }

    static func scaled(_ color: NSColor, factor: CGFloat) -> NSColor {
        let c = color.usingColorSpace(.sRGB) ?? color
        return NSColor(
            srgbRed: c.redComponent,
            green: c.greenComponent,
            blue: c.blueComponent,
            alpha: c.alphaComponent * factor
        )
    }
}

final class OmniCanvasView: NSView {
    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = OmniTheme.bgCanvas.cgColor
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        layer?.backgroundColor = OmniTheme.bgCanvas.cgColor
    }
}

class OmniCardView: NSView {
    var fillColor: NSColor = OmniTheme.bgCard {
        didSet { updateLayerAppearance() }
    }
    var strokeColor: NSColor = OmniTheme.borderSubtle {
        didSet { updateLayerAppearance() }
    }

    init(cornerRadius: CGFloat = 10, fill: NSColor = OmniTheme.bgCard, stroke: NSColor = OmniTheme.borderSubtle) {
        self.fillColor = fill
        self.strokeColor = stroke
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = cornerRadius
        layer?.borderWidth = 1
        translatesAutoresizingMaskIntoConstraints = false
        updateLayerAppearance()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func updateLayerAppearance() {
        layer?.backgroundColor = fillColor.cgColor
        layer?.borderColor = strokeColor.cgColor
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        updateLayerAppearance()
    }
}

final class OmniHairlineView: NSView {
    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.08).cgColor
        translatesAutoresizingMaskIntoConstraints = false
        heightAnchor.constraint(equalToConstant: 1).isActive = true
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }
}

final class OmniPillBadge: NSView {
    private let textField = NSTextField(labelWithString: "")

    init(
        icon: String? = nil,
        dotColor: NSColor? = nil,
        text: String,
        textColor: NSColor,
        bgColor: NSColor,
        toolTip: String? = nil
    ) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = bgColor.cgColor
        layer?.cornerRadius = 9
        self.toolTip = toolTip
        translatesAutoresizingMaskIntoConstraints = false

        let font = NSFont.systemFont(ofSize: 10, weight: .semibold)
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
                size: 10.5,
                font: font,
                tint: textColor,
                textColor: textColor
            )
        } else if let dotColor {
            textField.attributedStringValue = SvgIcons.attributedDot(
                color: dotColor,
                text: text,
                dotSize: 6.4,
                font: font,
                textColor: textColor
            )
        } else {
            textField.stringValue = text
        }

        textField.translatesAutoresizingMaskIntoConstraints = false
        addSubview(textField)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 18),
            textField.centerYAnchor.constraint(equalTo: centerYAnchor),
            textField.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 7),
            textField.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -7),
        ])
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }
}

final class OmniButton: NSControl {
    var iconName: String? {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }
    var title: String {
        didSet {
            setAccessibilityLabel(title.isEmpty ? (toolTip ?? iconName ?? "Button") : title)
            invalidateIntrinsicContentSize()
            needsDisplay = true
        }
    }
    var iconTint: NSColor {
        didSet { needsDisplay = true }
    }
    var buttonHeight: CGFloat {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }
    var textFontSize: CGFloat {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }
    var minButtonWidth: CGFloat {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }
    var fillOverride: NSColor? {
        didSet { needsDisplay = true }
    }
    var textColorOverride: NSColor? {
        didSet { needsDisplay = true }
    }
    var isSelected: Bool = false {
        didSet { needsDisplay = true }
    }
    var badgeDotColor: NSColor? {
        didSet { needsDisplay = true }
    }
    var horizontalPadding: CGFloat = 9.5

    override var isEnabled: Bool {
        didSet { needsDisplay = true }
    }

    private var isHovered = false
    private var isPressed = false
    private var storedTag: Int = 0
    private var trackingArea: NSTrackingArea?

    override var tag: Int {
        get { storedTag }
        set { storedTag = newValue }
    }

    init(
        icon: String? = nil,
        title: String = "",
        iconTint: NSColor = OmniTheme.textPrimary,
        height: CGFloat = 24,
        fontSize: CGFloat = 12,
        minWidth: CGFloat = 0,
        fillOverride: NSColor? = nil,
        textColorOverride: NSColor? = nil,
        isSelected: Bool = false,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) {
        self.iconName = icon
        self.title = title
        self.iconTint = iconTint
        self.buttonHeight = height
        self.textFontSize = fontSize
        self.minButtonWidth = minWidth
        self.fillOverride = fillOverride
        self.textColorOverride = textColorOverride
        self.isSelected = isSelected
        super.init(frame: .zero)
        self.target = target
        self.action = action
        self.toolTip = toolTip
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false
        setAccessibilityRole(.button)
        setAccessibilityLabel(title.isEmpty ? (toolTip ?? icon ?? "Button") : title)
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .vertical)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    static func text(
        _ title: String,
        height: CGFloat = 26,
        fontSize: CGFloat = 12,
        accentBlue: Bool = false,
        minWidth: CGFloat = 0,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) -> OmniButton {
        OmniButton(
            icon: nil,
            title: title,
            iconTint: OmniTheme.textPrimary,
            height: height,
            fontSize: fontSize,
            minWidth: minWidth,
            fillOverride: accentBlue ? OmniTheme.accentBlue : nil,
            textColorOverride: accentBlue ? .white : nil,
            toolTip: toolTip,
            target: target,
            action: action
        )
    }

    static func iconText(
        _ icon: String,
        title: String,
        iconTint: NSColor = OmniTheme.textPrimary,
        height: CGFloat = 24,
        fontSize: CGFloat = 12,
        fillOverride: NSColor? = nil,
        textColorOverride: NSColor? = nil,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) -> OmniButton {
        OmniButton(
            icon: icon,
            title: title,
            iconTint: iconTint,
            height: height,
            fontSize: fontSize,
            minWidth: 0,
            fillOverride: fillOverride,
            textColorOverride: textColorOverride,
            toolTip: toolTip,
            target: target,
            action: action
        )
    }

    static func iconSmall(
        _ icon: String,
        title: String,
        iconTint: NSColor = OmniTheme.textPrimary,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) -> OmniButton {
        OmniButton(
            icon: icon,
            title: title,
            iconTint: iconTint,
            height: 22,
            fontSize: 11.5,
            minWidth: 0,
            toolTip: toolTip,
            target: target,
            action: action
        )
    }

    static func iconOnly(
        _ icon: String,
        iconTint: NSColor = OmniTheme.textPrimary,
        size: CGFloat = 26,
        selected: Bool = false,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) -> OmniButton {
        OmniButton(
            icon: icon,
            title: "",
            iconTint: iconTint,
            height: size,
            fontSize: 12,
            minWidth: size,
            isSelected: selected,
            toolTip: toolTip,
            target: target,
            action: action
        )
    }

    private var iconSize: CGFloat {
        if let _ = iconName, title.isEmpty {
            return min(17, max(11, buttonHeight * 0.54))
        }
        return min(17, max(11, textFontSize + 1.0))
    }

    private var textFont: NSFont {
        NSFont.systemFont(ofSize: textFontSize, weight: .semibold)
    }

    override var intrinsicContentSize: NSSize {
        let titleWidth = title.isEmpty
            ? 0
            : ceil((title as NSString).size(withAttributes: [.font: textFont]).width)
        let w: CGFloat
        if let _ = iconName {
            if title.isEmpty {
                w = buttonHeight
            } else {
                w = horizontalPadding * 2.0 + iconSize + 5.0 + titleWidth
            }
        } else {
            w = max(minButtonWidth, titleWidth + 20.0)
        }
        return NSSize(width: ceil(max(buttonHeight, max(minButtonWidth, w))), height: buttonHeight)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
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
        let pt = convert(event.locationInWindow, from: nil)
        let inside = bounds.contains(pt)
        if inside != isPressed {
            isPressed = inside
            needsDisplay = true
        }
    }

    override func mouseUp(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let shouldFire = isEnabled && isPressed && bounds.contains(pt)
        isPressed = false
        needsDisplay = true
        if shouldFire, let action {
            sendAction(action, to: target)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let rect = bounds.insetBy(dx: 0.5, dy: 0.5)
        let path = NSBezierPath(roundedRect: rect, xRadius: 6.5, yRadius: 6.5)

        let fill: NSColor
        let stroke: NSColor?
        let showTopSpecular: Bool

        if isSelected && fillOverride == nil {
            fill = OmniTheme.accentBlue.withAlphaComponent(0.33)
            stroke = OmniTheme.accentBlue
            showTopSpecular = false
        } else if let base = fillOverride {
            if !isEnabled {
                fill = OmniTheme.scaled(base, factor: 0.55)
            } else if isPressed {
                fill = base
            } else if isHovered {
                fill = OmniTheme.brightened(base)
            } else {
                fill = base
            }
            stroke = nil
            showTopSpecular = isEnabled
        } else {
            if !isEnabled {
                fill = OmniTheme.bgBtnDisabled
            } else if isPressed {
                fill = OmniTheme.bgBtnPressed
            } else if isHovered {
                fill = OmniTheme.bgBtnHover
            } else {
                fill = OmniTheme.bgBtn
            }
            stroke = OmniTheme.borderBtn
            showTopSpecular = false
        }

        fill.setFill()
        path.fill()

        if let stroke {
            path.lineWidth = 1
            stroke.setStroke()
            path.stroke()
        }

        if showTopSpecular, let ctx = NSGraphicsContext.current?.cgContext {
            ctx.saveGState()
            ctx.setStrokeColor(NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.14).cgColor)
            ctx.setLineWidth(1)
            let y = isFlipped ? (bounds.minY + 0.8) : (bounds.maxY - 0.8)
            ctx.move(to: CGPoint(x: bounds.minX + 6, y: y))
            ctx.addLine(to: CGPoint(x: bounds.maxX - 6, y: y))
            ctx.strokePath()
            ctx.restoreGState()
        }

        let resolvedTextColor: NSColor
        if let tc = textColorOverride {
            resolvedTextColor = isEnabled ? tc : OmniTheme.scaled(tc, factor: 0.55)
        } else {
            resolvedTextColor = isEnabled ? OmniTheme.textPrimary : OmniTheme.textTertiary
        }
        let resolvedIconTint = isEnabled ? iconTint : OmniTheme.scaled(iconTint, factor: 0.45)

        let titleAttrs: [NSAttributedString.Key: Any] = [
            .font: textFont,
            .foregroundColor: resolvedTextColor,
        ]
        let titleSize = title.isEmpty ? .zero : (title as NSString).size(withAttributes: titleAttrs)

        if let iconName {
            let sz = iconSize
            let img = SvgIcons.image(iconName, size: sz, tint: resolvedIconTint)
            if title.isEmpty {
                let ix = round(bounds.midX - sz * 0.5)
                let iy = round(bounds.midY - sz * 0.5)
                img.draw(in: NSRect(x: ix, y: iy, width: sz, height: sz))
            } else {
                let contentW = sz + 5.0 + titleSize.width
                let startX = max(bounds.minX + 6.0, round(bounds.midX - contentW * 0.5))
                let iy = round(bounds.midY - sz * 0.5)
                img.draw(in: NSRect(x: startX, y: iy, width: sz, height: sz))
                let tx = startX + sz + 5.0
                let ty = round(bounds.midY - titleSize.height * 0.5)
                (title as NSString).draw(at: NSPoint(x: tx, y: ty), withAttributes: titleAttrs)
            }
        } else if !title.isEmpty {
            let tx = round(bounds.midX - titleSize.width * 0.5)
            let ty = round(bounds.midY - titleSize.height * 0.5)
            (title as NSString).draw(at: NSPoint(x: tx, y: ty), withAttributes: titleAttrs)
        }

        if let badgeDotColor {
            let r: CGFloat = 4.0
            let cx = bounds.maxX - 4.0
            let cy = isFlipped ? (bounds.minY + 4.0) : (bounds.maxY - 4.0)
            let dotPath = NSBezierPath(ovalIn: NSRect(x: cx - r, y: cy - r, width: r * 2, height: r * 2))
            badgeDotColor.setFill()
            dotPath.fill()
        }
    }
}

final class OmniSegmentedBar: NSControl {
    struct Segment {
        var icon: String?
        var title: String
    }

    var segments: [Segment] {
        didSet {
            selectedSegment = min(max(0, selectedSegment), max(0, segments.count - 1))
            invalidateIntrinsicContentSize()
            needsDisplay = true
        }
    }

    var selectedSegment: Int = 0 {
        didSet { needsDisplay = true }
    }

    var barHeight: CGFloat = 28 {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }

    var fontSize: CGFloat = 12 {
        didSet { invalidateIntrinsicContentSize(); needsDisplay = true }
    }

    private var hoveredIndex: Int?
    private var storedTag: Int = 0
    private var trackingArea: NSTrackingArea?

    override var tag: Int {
        get { storedTag }
        set { storedTag = newValue }
    }

    init(
        segments: [Segment],
        selected: Int = 0,
        height: CGFloat = 28,
        fontSize: CGFloat = 12,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) {
        self.segments = segments
        self.selectedSegment = selected
        self.barHeight = height
        self.fontSize = fontSize
        super.init(frame: .zero)
        self.target = target
        self.action = action
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false
        setContentHuggingPriority(.defaultLow, for: .horizontal)
        setContentCompressionResistancePriority(.init(240), for: .horizontal)
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .vertical)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override var intrinsicContentSize: NSSize {
        NSSize(width: NSView.noIntrinsicMetric, height: barHeight)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
        }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        trackingArea = area
    }

    private func segmentRect(at index: Int) -> NSRect {
        let n = max(1, segments.count)
        let pad: CGFloat = 2.0
        let gap: CGFloat = 2.0
        let innerW = max(20, bounds.width - pad * 2.0)
        let segW = (innerW - gap * CGFloat(n - 1)) / CGFloat(n)
        let x = bounds.minX + pad + CGFloat(index) * (segW + gap)
        return NSRect(x: x, y: bounds.minY + pad, width: segW, height: max(12, bounds.height - pad * 2.0))
    }

    private func index(at point: NSPoint) -> Int? {
        for i in 0..<segments.count where segmentRect(at: i).contains(point) {
            return i
        }
        return nil
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let hit = index(at: pt)
        if hit != hoveredIndex {
            hoveredIndex = hit
            needsDisplay = true
        }
    }

    override func mouseExited(with event: NSEvent) {
        if hoveredIndex != nil {
            hoveredIndex = nil
            needsDisplay = true
        }
    }

    override func mouseUp(with event: NSEvent) {
        guard isEnabled else { return }
        let pt = convert(event.locationInWindow, from: nil)
        if let hit = index(at: pt), hit != selectedSegment {
            selectedSegment = hit
            if let action {
                sendAction(action, to: target)
            }
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let outer = bounds.insetBy(dx: 0.5, dy: 0.5)
        let outerPath = NSBezierPath(roundedRect: outer, xRadius: 7.5, yRadius: 7.5)
        OmniTheme.bgWell.setFill()
        outerPath.fill()
        outerPath.lineWidth = 1
        OmniTheme.borderSubtle.setStroke()
        outerPath.stroke()

        let font = NSFont.systemFont(ofSize: fontSize, weight: .semibold)
        let iconSz: CGFloat = min(14, max(10.5, fontSize + 0.5))

        for (i, seg) in segments.enumerated() {
            let sr = segmentRect(at: i)
            let isSel = (i == selectedSegment)
            let isHov = (hoveredIndex == i)
            if isSel {
                let p = NSBezierPath(roundedRect: sr, xRadius: 6, yRadius: 6)
                OmniTheme.accentBlue.setFill()
                p.fill()
                if let ctx = NSGraphicsContext.current?.cgContext {
                    ctx.saveGState()
                    ctx.setStrokeColor(NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.14).cgColor)
                    ctx.setLineWidth(1)
                    let y = isFlipped ? (sr.minY + 0.8) : (sr.maxY - 0.8)
                    ctx.move(to: CGPoint(x: sr.minX + 6, y: y))
                    ctx.addLine(to: CGPoint(x: sr.maxX - 6, y: y))
                    ctx.strokePath()
                    ctx.restoreGState()
                }
            } else if isHov {
                let p = NSBezierPath(roundedRect: sr, xRadius: 6, yRadius: 6)
                NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.06).setFill()
                p.fill()
            }

            let fg = isSel ? NSColor.white : (isHov ? OmniTheme.textPrimary : OmniTheme.textSecondary)
            let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: fg]
            let textSize = (seg.title as NSString).size(withAttributes: attrs)
            let iconW = (seg.icon != nil) ? (iconSz + 4.0) : 0.0
            let maxAllowedW = max(12, sr.width - 8.0)

            NSGraphicsContext.saveGraphicsState()
            NSBezierPath(rect: sr.insetBy(dx: 4, dy: 0)).addClip()

            if textSize.width + iconW <= maxAllowedW {
                let totalW = textSize.width + iconW
                let startX = round(sr.midX - totalW * 0.5)
                if let ic = seg.icon {
                    let img = SvgIcons.image(ic, size: iconSz, tint: fg)
                    img.draw(in: NSRect(x: startX, y: round(sr.midY - iconSz * 0.5), width: iconSz, height: iconSz))
                }
                let tx = startX + iconW
                let ty = round(sr.midY - textSize.height * 0.5)
                (seg.title as NSString).draw(at: NSPoint(x: tx, y: ty), withAttributes: attrs)
            } else {
                var x = sr.minX + 4.0
                if let ic = seg.icon {
                    let img = SvgIcons.image(ic, size: iconSz, tint: fg)
                    img.draw(in: NSRect(x: x, y: round(sr.midY - iconSz * 0.5), width: iconSz, height: iconSz))
                    x += iconSz + 4.0
                }
                let ty = round(sr.midY - textSize.height * 0.5)
                let truncRect = NSRect(x: x, y: ty, width: max(8, sr.maxX - 4.0 - x), height: textSize.height + 2)
                (seg.title as NSString).draw(with: truncRect, options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine], attributes: attrs)
            }

            NSGraphicsContext.restoreGraphicsState()
        }
    }
}

final class OmniCheckbox: NSControl {
    var title: String {
        didSet {
            setAccessibilityLabel(title)
            invalidateIntrinsicContentSize()
            needsDisplay = true
        }
    }
    var isChecked: Bool {
        didSet { needsDisplay = true }
    }
    var state: NSControl.StateValue {
        get { isChecked ? .on : .off }
        set { isChecked = (newValue == .on) }
    }
    override var isEnabled: Bool {
        didSet { needsDisplay = true }
    }

    private var isHovered = false
    private var storedTag: Int = 0
    private var trackingArea: NSTrackingArea?

    override var tag: Int {
        get { storedTag }
        set { storedTag = newValue }
    }

    init(
        title: String,
        checked: Bool = false,
        toolTip: String? = nil,
        target: AnyObject? = nil,
        action: Selector? = nil
    ) {
        self.title = title
        self.isChecked = checked
        super.init(frame: .zero)
        self.target = target
        self.action = action
        self.toolTip = toolTip
        wantsLayer = true
        translatesAutoresizingMaskIntoConstraints = false
        setAccessibilityRole(.checkBox)
        setAccessibilityLabel(title)
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        setContentHuggingPriority(.required, for: .vertical)
        setContentCompressionResistancePriority(.required, for: .vertical)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private var labelFont: NSFont { NSFont.systemFont(ofSize: 12, weight: .regular) }

    override var intrinsicContentSize: NSSize {
        let tw = ceil((title as NSString).size(withAttributes: [.font: labelFont]).width)
        return NSSize(width: 15.0 + 6.0 + tw, height: 20.0)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let trackingArea {
            removeTrackingArea(trackingArea)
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
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard isEnabled else { return }
        let pt = convert(event.locationInWindow, from: nil)
        if bounds.contains(pt) {
            isChecked.toggle()
            if let action {
                sendAction(action, to: target)
            }
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let boxSz: CGFloat = 15.0
        let boxRect = NSRect(x: bounds.minX, y: round(bounds.midY - boxSz * 0.5), width: boxSz, height: boxSz)
        let boxPath = NSBezierPath(roundedRect: boxRect, xRadius: 4, yRadius: 4)

        if isChecked {
            let fill: NSColor
            if !isEnabled {
                fill = OmniTheme.scaled(OmniTheme.accentBlue, factor: 0.45)
            } else if isHovered {
                fill = OmniTheme.accentBlueHover
            } else {
                fill = OmniTheme.accentBlue
            }
            fill.setFill()
            boxPath.fill()

            let chkSz = boxSz - 4.4
            let chkTint = isEnabled ? NSColor.white : OmniTheme.textTertiary
            let chkImg = SvgIcons.image("check", size: chkSz, tint: chkTint)
            chkImg.draw(in: NSRect(
                x: boxRect.midX - chkSz * 0.5,
                y: boxRect.midY - chkSz * 0.5,
                width: chkSz,
                height: chkSz
            ))
        } else {
            let fill: NSColor
            if !isEnabled {
                fill = NSColor(srgbRed: 32.0 / 255.0, green: 33.0 / 255.0, blue: 36.0 / 255.0, alpha: 1.0)
            } else if isHovered {
                fill = OmniTheme.bgCardHover
            } else {
                fill = NSColor(srgbRed: 38.0 / 255.0, green: 39.0 / 255.0, blue: 43.0 / 255.0, alpha: 1.0)
            }
            fill.setFill()
            boxPath.fill()
            boxPath.lineWidth = 1
            NSColor(srgbRed: 1, green: 1, blue: 1, alpha: isEnabled ? 0.20 : 0.095).setStroke()
            boxPath.stroke()
        }

        let txtCol = isEnabled ? OmniTheme.textPrimary : OmniTheme.textTertiary
        let attrs: [NSAttributedString.Key: Any] = [.font: labelFont, .foregroundColor: txtCol]
        let tSize = (title as NSString).size(withAttributes: attrs)
        (title as NSString).draw(
            at: NSPoint(x: boxRect.maxX + 6.0, y: round(bounds.midY - tSize.height * 0.5)),
            withAttributes: attrs
        )
    }
}
