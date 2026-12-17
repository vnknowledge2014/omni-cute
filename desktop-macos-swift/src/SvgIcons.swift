import AppKit
import CoreGraphics
import Foundation

enum SvgIcons {
    static let allNames: [String] = [
        "activity", "alert-triangle", "arrow-left", "arrow-up",
        "battery", "battery-charging", "bell", "bell-off",
        "book-open", "camera", "check", "chevron-down",
        "chevron-left", "chevron-right", "circle-dot", "clipboard",
        "compass", "corner-down-left", "cpu", "crosshair",
        "download", "file", "film", "folder",
        "folder-open", "gamepad", "globe", "headphones",
        "home", "image", "info", "key",
        "keyboard", "laptop", "layers", "layout-grid",
        "link", "lock", "log-out", "map-pin",
        "maximize-2", "message-square", "mic", "minimize-2",
        "monitor", "moon", "music", "package",
        "phone", "pin", "play", "plus",
        "power", "qr-code", "radio", "refresh-cw",
        "rocket", "rotate-ccw", "rotate-cw", "send",
        "settings", "shield", "signal", "sliders",
        "smartphone", "square", "sun", "terminal",
        "trash-2", "upload", "usb", "vibrate",
        "video", "volume-1", "volume-2", "volume-x",
        "wifi", "wrench", "x", "zap",
    ]

    private static let lock = NSLock()
    private static var pathCache: [String: CGPath] = [:]
    private static var imageCache: [String: NSImage] = [:]
    private static var dotCache: [String: NSImage] = [:]

    private static func resolveIconsDirectory() -> URL? {
        let fm = FileManager.default
        var candidates: [URL] = []
        if let res = Bundle.main.resourceURL {
            candidates.append(res.appendingPathComponent("icons/ui", isDirectory: true))
        }
        if let execArg = CommandLine.arguments.first, !execArg.isEmpty {
            let execDir = URL(fileURLWithPath: execArg).resolvingSymlinksInPath().deletingLastPathComponent()
            candidates.append(execDir.appendingPathComponent("../Resources/icons/ui", isDirectory: true).standardized)
            candidates.append(execDir.appendingPathComponent("../../assets/icons/ui", isDirectory: true).standardized)
        }
        let cwd = URL(fileURLWithPath: fm.currentDirectoryPath, isDirectory: true)
        candidates.append(cwd.appendingPathComponent("assets/icons/ui", isDirectory: true))
        candidates.append(cwd.appendingPathComponent("desktop-macos-swift/assets/icons/ui", isDirectory: true))

        for dir in candidates {
            if fm.fileExists(atPath: dir.appendingPathComponent("zap.svg").path) {
                return dir
            }
        }
        return nil
    }

    private static func loadSvgText(named name: String) -> String? {
        guard let dir = resolveIconsDirectory() else { return nil }
        let file = dir.appendingPathComponent("\(name).svg")
        return try? String(contentsOf: file, encoding: .utf8)
    }

    private static func cachedPath(for name: String) -> CGPath {
        lock.lock()
        if let hit = pathCache[name] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let built: CGPath
        if let svg = loadSvgText(named: name) {
            built = parseSvgToCGPath(svg)
        } else {
            let fallback = CGMutablePath()
            fallback.addRoundedRect(in: CGRect(x: 4, y: 4, width: 16, height: 16), cornerWidth: 3, cornerHeight: 3)
            built = fallback
        }

        lock.lock()
        pathCache[name] = built
        lock.unlock()
        return built
    }

    static func image(_ name: String, size: CGFloat = 14, tint: NSColor? = nil) -> NSImage {
        let tintKey = tint.map {
            let c = $0.usingColorSpace(.deviceRGB) ?? $0
            return String(format: "%.2f,%.2f,%.2f,%.2f", c.redComponent, c.greenComponent, c.blueComponent, c.alphaComponent)
        } ?? "template"
        let cacheKey = "\(name)|\(Int((size * 2.0).rounded()))|\(tintKey)"

        lock.lock()
        if let hit = imageCache[cacheKey] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let cgPath = cachedPath(for: name)
        let img = NSImage(size: NSSize(width: size, height: size), flipped: true) { _ in
            guard let ctx = NSGraphicsContext.current?.cgContext else { return false }
            let scale = size / 24.0
            ctx.saveGState()
            ctx.scaleBy(x: scale, y: scale)
            ctx.setLineCap(.round)
            ctx.setLineJoin(.round)
            ctx.setLineWidth(1.85)
            let color = tint ?? NSColor.labelColor
            ctx.setStrokeColor(color.cgColor)
            ctx.addPath(cgPath)
            ctx.strokePath()
            ctx.restoreGState()
            return true
        }
        img.isTemplate = (tint == nil)

        lock.lock()
        imageCache[cacheKey] = img
        lock.unlock()
        return img
    }

    static func dotImage(color: NSColor, size: CGFloat = 8) -> NSImage {
        let c = color.usingColorSpace(.deviceRGB) ?? color
        let key = String(format: "%.2f,%.2f,%.2f,%.2f|%d", c.redComponent, c.greenComponent, c.blueComponent, c.alphaComponent, Int((size * 2.0).rounded()))

        lock.lock()
        if let hit = dotCache[key] {
            lock.unlock()
            return hit
        }
        lock.unlock()

        let img = NSImage(size: NSSize(width: size, height: size), flipped: false) { rect in
            guard let ctx = NSGraphicsContext.current?.cgContext else { return false }
            ctx.setFillColor(color.cgColor)
            let inset = max(0.5, size * 0.1)
            ctx.fillEllipse(in: rect.insetBy(dx: inset, dy: inset))
            return true
        }
        img.isTemplate = false

        lock.lock()
        dotCache[key] = img
        lock.unlock()
        return img
    }

    static func attributed(
        icon: String,
        text: String,
        size: CGFloat = 13,
        font: NSFont = NSFont.systemFont(ofSize: 12),
        tint: NSColor? = nil,
        textColor: NSColor? = nil,
        gap: String = " "
    ) -> NSAttributedString {
        let effectiveTint = tint ?? ((textColor != nil && textColor != .labelColor && textColor != .secondaryLabelColor && textColor != .tertiaryLabelColor) ? textColor : nil)
        let img = image(icon, size: size, tint: effectiveTint)
        let attachment = NSTextAttachment()
        attachment.image = img
        let yOffset = (font.capHeight - size) * 0.5
        attachment.bounds = NSRect(x: 0, y: yOffset, width: size, height: size)

        let out = NSMutableAttributedString(attachment: attachment)
        if !text.isEmpty {
            var attrs: [NSAttributedString.Key: Any] = [.font: font]
            if let tc = textColor {
                attrs[.foregroundColor] = tc
            }
            out.append(NSAttributedString(string: gap + text, attributes: attrs))
        }
        return out
    }

    static func attributedDot(
        color: NSColor,
        text: String,
        dotSize: CGFloat = 8,
        font: NSFont = NSFont.systemFont(ofSize: 12),
        textColor: NSColor? = nil
    ) -> NSAttributedString {
        let img = dotImage(color: color, size: dotSize)
        let attachment = NSTextAttachment()
        attachment.image = img
        let yOffset = (font.capHeight - dotSize) * 0.5
        attachment.bounds = NSRect(x: 0, y: yOffset, width: dotSize, height: dotSize)

        let out = NSMutableAttributedString(attachment: attachment)
        if !text.isEmpty {
            var attrs: [NSAttributedString.Key: Any] = [.font: font]
            if let tc = textColor {
                attrs[.foregroundColor] = tc
            }
            out.append(NSAttributedString(string: " " + text, attributes: attrs))
        }
        return out
    }

    static func configureButton(
        _ btn: NSButton,
        icon: String,
        title: String = "",
        size: CGFloat = 13,
        tint: NSColor? = nil
    ) {
        btn.image = image(icon, size: size, tint: tint)
        btn.title = title
        btn.imagePosition = title.isEmpty ? .imageOnly : .imageLeading
    }

    static func setCheckbox(_ btn: NSButton, icon: String, title: String, size: CGFloat = 12.5, font: NSFont? = nil, tint: NSColor? = nil) {
        let f = font ?? btn.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize(for: btn.controlSize))
        btn.image = nil
        btn.attributedTitle = attributed(icon: icon, text: title, size: size, font: f, tint: tint, textColor: .labelColor)
    }

    // MARK: - Minimal Pure-Swift SVG Path & Primitive Parser

    private static func parseSvgToCGPath(_ svg: String) -> CGPath {
        let out = CGMutablePath()
        var i = svg.startIndex
        while i < svg.endIndex {
            guard let lt = svg[i...].firstIndex(of: "<") else { break }
            let afterLt = svg.index(after: lt)
            guard let gt = svg[afterLt...].firstIndex(of: ">") else { break }
            let tag = String(svg[afterLt..<gt]).trimmingCharacters(in: .whitespacesAndNewlines)
            i = svg.index(after: gt)
            if tag.isEmpty || tag.hasPrefix("/") || tag.hasPrefix("!") || tag.hasPrefix("?") {
                continue
            }
            let name = tag.split(whereSeparator: { $0.isWhitespace }).first.map(String.init) ?? ""
            switch name {
            case "path":
                if let d = extractAttr(tag, attr: "d") {
                    appendPathD(d, into: out)
                }
            case "circle":
                let cx = extractFloat(tag, attr: "cx") ?? 0
                let cy = extractFloat(tag, attr: "cy") ?? 0
                let r = extractFloat(tag, attr: "r") ?? 0
                if r > 0 {
                    out.addEllipse(in: CGRect(x: cx - r, y: cy - r, width: r * 2, height: r * 2))
                }
            case "line":
                let x1 = extractFloat(tag, attr: "x1") ?? 0
                let y1 = extractFloat(tag, attr: "y1") ?? 0
                let x2 = extractFloat(tag, attr: "x2") ?? 0
                let y2 = extractFloat(tag, attr: "y2") ?? 0
                out.move(to: CGPoint(x: x1, y: y1))
                out.addLine(to: CGPoint(x: x2, y: y2))
            case "rect":
                let x = extractFloat(tag, attr: "x") ?? 0
                let y = extractFloat(tag, attr: "y") ?? 0
                let w = extractFloat(tag, attr: "width") ?? 0
                let h = extractFloat(tag, attr: "height") ?? 0
                let rxRaw = extractFloat(tag, attr: "rx") ?? extractFloat(tag, attr: "ry") ?? 0
                let rx = min(max(0, rxRaw), min(w * 0.5, h * 0.5))
                if w > 0 && h > 0 {
                    if rx < 0.05 {
                        out.addRect(CGRect(x: x, y: y, width: w, height: h))
                    } else {
                        out.addRoundedRect(in: CGRect(x: x, y: y, width: w, height: h), cornerWidth: rx, cornerHeight: rx)
                    }
                }
            case "polyline":
                if let ptsStr = extractAttr(tag, attr: "points") {
                    let nums = tokenizeNumbers(ptsStr)
                    var idx = 0
                    while idx + 1 < nums.count {
                        let pt = CGPoint(x: nums[idx], y: nums[idx + 1])
                        if idx == 0 {
                            out.move(to: pt)
                        } else {
                            out.addLine(to: pt)
                        }
                        idx += 2
                    }
                }
            default:
                break
            }
        }
        return out
    }

    private static func extractFloat(_ tag: String, attr: String) -> CGFloat? {
        guard let s = extractAttr(tag, attr: attr), let d = Double(s) else { return nil }
        return CGFloat(d)
    }

    private static func extractAttr(_ tag: String, attr: String) -> String? {
        for quote in ["\"", "'"] {
            let needle = "\(attr)=\(quote)"
            if let r = tag.range(of: needle) {
                if let end = tag[r.upperBound...].range(of: quote) {
                    return String(tag[r.upperBound..<end.lowerBound])
                }
            }
        }
        return nil
    }

    private enum Tok {
        case cmd(Character)
        case num(CGFloat)
    }

    private static func tokenizeNumbers(_ s: String) -> [CGFloat] {
        tokenizePath(s).compactMap { tok in
            if case .num(let v) = tok { return v }
            return nil
        }
    }

    private static func tokenizePath(_ d: String) -> [Tok] {
        let chars = Array(d.unicodeScalars)
        var toks: [Tok] = []
        var i = 0
        while i < chars.count {
            let u = chars[i]
            if CharacterSet.whitespacesAndNewlines.contains(u) || u == "," {
                i += 1
                continue
            }
            if (u >= "a" && u <= "z") || (u >= "A" && u <= "Z") {
                toks.append(.cmd(Character(u)))
                i += 1
                continue
            }
            let start = i
            if u == "+" || u == "-" {
                i += 1
            }
            var seenDot = false
            while i < chars.count {
                let c = chars[i]
                if c >= "0" && c <= "9" {
                    i += 1
                } else if c == "." && !seenDot {
                    seenDot = true
                    i += 1
                } else {
                    break
                }
            }
            if i > start {
                let slice = String(String.UnicodeScalarView(chars[start..<i]))
                if let val = Double(slice) {
                    toks.append(.num(CGFloat(val)))
                }
            } else {
                i += 1
            }
        }
        return toks
    }

    private static func appendPathD(_ d: String, into path: CGMutablePath) {
        let toks = tokenizePath(d)
        var idx = 0
        var cmd: Character = "\0"
        var prevCmd: Character = "\0"
        var lastC2: CGPoint? = nil
        var cur = CGPoint.zero
        var subStart = CGPoint.zero

        func nextNum() -> CGFloat? {
            guard idx < toks.count, case .num(let v) = toks[idx] else { return nil }
            idx += 1
            return v
        }

        while idx < toks.count {
            if case .cmd(let c) = toks[idx] {
                cmd = c
                idx += 1
                if cmd == "Z" || cmd == "z" {
                    path.closeSubpath()
                    cur = subStart
                    lastC2 = nil
                    prevCmd = cmd
                    continue
                }
            } else if cmd == "\0" {
                idx += 1
                continue
            }

            switch cmd {
            case "M", "m":
                guard let x = nextNum(), let y = nextNum() else { return }
                cur = (cmd == "m") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                subStart = cur
                path.move(to: cur)
                cmd = (cmd == "m") ? "l" : "L"
                lastC2 = nil
            case "L", "l":
                guard let x = nextNum(), let y = nextNum() else { idx += 1; continue }
                cur = (cmd == "l") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                path.addLine(to: cur)
                lastC2 = nil
            case "H", "h":
                guard let x = nextNum() else { idx += 1; continue }
                cur.x = (cmd == "h") ? (cur.x + x) : x
                path.addLine(to: cur)
                lastC2 = nil
            case "V", "v":
                guard let y = nextNum() else { idx += 1; continue }
                cur.y = (cmd == "v") ? (cur.y + y) : y
                path.addLine(to: cur)
                lastC2 = nil
            case "Q", "q":
                guard let cx = nextNum(), let cy = nextNum(), let x = nextNum(), let y = nextNum() else { return }
                let cp = (cmd == "q") ? CGPoint(x: cur.x + cx, y: cur.y + cy) : CGPoint(x: cx, y: cy)
                let end = (cmd == "q") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                path.addQuadCurve(to: end, control: cp)
                cur = end
                lastC2 = nil
            case "C", "c":
                guard let x1 = nextNum(), let y1 = nextNum(),
                      let x2 = nextNum(), let y2 = nextNum(),
                      let x = nextNum(), let y = nextNum() else { return }
                let c1 = (cmd == "c") ? CGPoint(x: cur.x + x1, y: cur.y + y1) : CGPoint(x: x1, y: y1)
                let c2 = (cmd == "c") ? CGPoint(x: cur.x + x2, y: cur.y + y2) : CGPoint(x: x2, y: y2)
                let end = (cmd == "c") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                path.addCurve(to: end, control1: c1, control2: c2)
                cur = end
                lastC2 = c2
            case "S", "s":
                guard let x2 = nextNum(), let y2 = nextNum(), let x = nextNum(), let y = nextNum() else { return }
                let c1: CGPoint
                if (prevCmd == "C" || prevCmd == "c" || prevCmd == "S" || prevCmd == "s"), let lc2 = lastC2 {
                    c1 = CGPoint(x: 2.0 * cur.x - lc2.x, y: 2.0 * cur.y - lc2.y)
                } else {
                    c1 = cur
                }
                let c2 = (cmd == "s") ? CGPoint(x: cur.x + x2, y: cur.y + y2) : CGPoint(x: x2, y: y2)
                let end = (cmd == "s") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                path.addCurve(to: end, control1: c1, control2: c2)
                cur = end
                lastC2 = c2
            case "A", "a":
                guard let rx = nextNum(), let ry = nextNum(), let rot = nextNum(),
                      let large = nextNum(), let sweep = nextNum(),
                      let x = nextNum(), let y = nextNum() else { return }
                let end = (cmd == "a") ? CGPoint(x: cur.x + x, y: cur.y + y) : CGPoint(x: x, y: y)
                appendSvgArc(
                    path: path,
                    from: cur,
                    rxIn: rx,
                    ryIn: ry,
                    phiDeg: rot,
                    largeArc: large != 0,
                    sweep: sweep != 0,
                    to: end
                )
                cur = end
                lastC2 = nil
            default:
                lastC2 = nil
                idx += 1
            }
            prevCmd = cmd
        }
    }

    private static func appendSvgArc(
        path: CGMutablePath,
        from p1: CGPoint,
        rxIn: CGFloat,
        ryIn: CGFloat,
        phiDeg: CGFloat,
        largeArc: Bool,
        sweep: Bool,
        to p2: CGPoint
    ) {
        if abs(p1.x - p2.x) < 1e-4 && abs(p1.y - p2.y) < 1e-4 { return }
        var rx = abs(rxIn)
        var ry = abs(ryIn)
        if rx < 1e-4 || ry < 1e-4 {
            path.addLine(to: p2)
            return
        }

        let phi = phiDeg * .pi / 180.0
        let cosP = cos(phi)
        let sinP = sin(phi)
        let dx2 = (p1.x - p2.x) * 0.5
        let dy2 = (p1.y - p2.y) * 0.5
        let x1p = cosP * dx2 + sinP * dy2
        let y1p = -sinP * dx2 + cosP * dy2

        let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if lambda > 1.0 {
            let s = sqrt(lambda)
            rx *= s
            ry *= s
        }

        let rx2 = rx * rx
        let ry2 = ry * ry
        let x1p2 = x1p * x1p
        let y1p2 = y1p * y1p
        let denom = max(1e-9, rx2 * y1p2 + ry2 * x1p2)
        let num = max(0.0, rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2)
        let factor = sqrt(num / denom) * ((largeArc == sweep) ? -1.0 : 1.0)
        let cxp = factor * (rx * y1p / ry)
        let cyp = factor * (-ry * x1p / rx)

        let cx = cosP * cxp - sinP * cyp + (p1.x + p2.x) * 0.5
        let cy = sinP * cxp + cosP * cyp + (p1.y + p2.y) * 0.5

        func vecAngle(_ ux: CGFloat, _ uy: CGFloat, _ vx: CGFloat, _ vy: CGFloat) -> CGFloat {
            let dot = ux * vx + uy * vy
            let len = max(1e-9, sqrt(ux * ux + uy * uy) * sqrt(vx * vx + vy * vy))
            let cosA = min(1.0, max(-1.0, dot / len))
            let sign: CGFloat = (ux * vy - uy * vx < 0.0) ? -1.0 : 1.0
            return sign * acos(cosA)
        }

        let ux = (x1p - cxp) / rx
        let uy = (y1p - cyp) / ry
        let vx = (-x1p - cxp) / rx
        let vy = (-y1p - cyp) / ry

        let theta1 = vecAngle(1.0, 0.0, ux, uy)
        var dtheta = vecAngle(ux, uy, vx, vy)
        if !sweep && dtheta > 0.0 {
            dtheta -= 2.0 * .pi
        } else if sweep && dtheta < 0.0 {
            dtheta += 2.0 * .pi
        }

        let steps = min(24, max(6, Int(ceil(abs(dtheta) / (.pi / 12.0)))))
        for s in 1...steps {
            let t = theta1 + dtheta * (CGFloat(s) / CGFloat(steps))
            let px = cosP * (rx * cos(t)) - sinP * (ry * sin(t)) + cx
            let py = sinP * (rx * cos(t)) + cosP * (ry * sin(t)) + cy
            path.addLine(to: CGPoint(x: px, y: py))
        }
    }

    static func verifyAllIcons() -> Bool {
        for name in allNames {
            guard let svg = loadSvgText(named: name) else {
                fputs("SvgIcons missing .svg file for \(name)\n", stderr)
                return false
            }
            let cgPath = parseSvgToCGPath(svg)
            if cgPath.isEmpty {
                fputs("SvgIcons empty path for \(name)\n", stderr)
                return false
            }
            let bbox = cgPath.boundingBoxOfPath
            if bbox.minX < -1.0 || bbox.maxX > 25.0 || bbox.minY < -1.0 || bbox.maxY > 25.0 {
                fputs("SvgIcons out-of-bounds bbox \(bbox) for \(name)\n", stderr)
                return false
            }
            let img = image(name, size: 16)
            if img.size.width != 16 || img.size.height != 16 || img.representations.isEmpty {
                fputs("SvgIcons failed to render \(name)\n", stderr)
                return false
            }
        }
        return true
    }
}

func runSvgIconsCheck() -> Bool {
    guard !SvgIcons.allNames.isEmpty else { return false }
    guard SvgIcons.verifyAllIcons() else { return false }
    return true
}
