import AppKit
import Foundation

struct VMRemoteEntry {
    let name: String
    let isDir: Bool
    let sizeText: String
}

private final class FlippedFileListView: NSStackView {
    override var isFlipped: Bool { true }
}

final class VMFileExplorerController: NSWindowController {
    private let device: DisplayDevice
    private let adbTarget: String
    private var currentDir = "/sdcard/Download"
    private var entries: [VMRemoteEntry] = []
    private var loadGeneration: Int = 0

    private var pathLabel: NSTextField!
    private var statusLabel: NSTextField!
    private var listStack: NSStackView!

    init(device: DisplayDevice, adbTarget: String) {
        self.device = device
        self.adbTarget = adbTarget

        let win = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 540, height: 520),
            styleMask: [.titled, .closable, .resizable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        win.title = "Tệp 2 chiều — \(device.model)"
        win.minSize = NSSize(width: 480, height: 380)
        win.isReleasedWhenClosed = false
        win.center()
        super.init(window: win)
        buildUI()
        loadDir(currentDir)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func show(windowLevel: NSWindow.Level = .normal) {
        window?.level = windowLevel
        window?.makeKeyAndOrderFront(nil)
        window?.orderFrontRegardless()
        NSApp.activate(ignoringOtherApps: true)
        loadDir(currentDir)
    }

    private func buildUI() {
        guard let root = window?.contentView else { return }

        pathLabel = NSTextField(labelWithString: currentDir)
        pathLabel.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .semibold)
        pathLabel.usesSingleLineMode = true
        pathLabel.maximumNumberOfLines = 1
        pathLabel.lineBreakMode = .byTruncatingMiddle
        pathLabel.cell?.truncatesLastVisibleLine = true
        pathLabel.toolTip = currentDir
        pathLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        pathLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let upBtn = NSButton(title: "Lên", target: self, action: #selector(onUpClicked))
        upBtn.bezelStyle = .rounded
        upBtn.controlSize = .small
        upBtn.setContentHuggingPriority(.required, for: .horizontal)
        upBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(upBtn, icon: "arrow-up", title: "Lên", size: 12)
        let refBtn = NSButton(title: "", target: self, action: #selector(onRefreshClicked))
        refBtn.bezelStyle = .rounded
        refBtn.controlSize = .small
        refBtn.toolTip = "Làm mới"
        refBtn.setContentHuggingPriority(.required, for: .horizontal)
        refBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(refBtn, icon: "refresh-cw", title: "", size: 12)
        let pushBtn = NSButton(title: "Đẩy tệp", target: self, action: #selector(onPushClicked))
        pushBtn.bezelStyle = .rounded
        pushBtn.controlSize = .small
        pushBtn.bezelColor = .controlAccentColor
        pushBtn.toolTip = "Đẩy tệp hoặc cài APK lên thiết bị"
        pushBtn.setContentHuggingPriority(.required, for: .horizontal)
        pushBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(pushBtn, icon: "upload", title: "Đẩy tệp", size: 12, tint: .white)
        let openDlBtn = NSButton(title: "OmniDrop", target: self, action: #selector(onOpenOmniDropClicked))
        openDlBtn.bezelStyle = .rounded
        openDlBtn.controlSize = .small
        openDlBtn.setContentHuggingPriority(.required, for: .horizontal)
        openDlBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
        SvgIcons.configureButton(openDlBtn, icon: "folder-open", title: "OmniDrop", size: 12)

        let topBar = NSStackView(views: [pathLabel, upBtn, refBtn, pushBtn, openDlBtn])
        topBar.orientation = .horizontal
        topBar.alignment = .centerY
        topBar.spacing = 6
        topBar.translatesAutoresizingMaskIntoConstraints = false

        var quickBtns: [NSView] = []
        for (title, path) in [
            ("Download", "/sdcard/Download"),
            ("Camera", "/sdcard/DCIM/Camera"),
            ("Pictures", "/sdcard/Pictures"),
            ("Documents", "/sdcard/Documents"),
            ("/sdcard", "/sdcard"),
        ] {
            let b = NSButton(title: title, target: self, action: #selector(onQuickDirClicked(_:)))
            b.bezelStyle = .rounded
            b.controlSize = .small
            b.toolTip = path
            b.setContentHuggingPriority(.required, for: .horizontal)
            b.setContentCompressionResistancePriority(.required, for: .horizontal)
            quickBtns.append(b)
        }
        let quickSpacer = NSView()
        quickSpacer.setContentHuggingPriority(.init(1), for: .horizontal)
        quickSpacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        quickBtns.append(quickSpacer)
        let quickRow = NSStackView(views: quickBtns)
        quickRow.orientation = .horizontal
        quickRow.spacing = 6
        quickRow.translatesAutoresizingMaskIntoConstraints = false

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay
        scroll.autohidesScrollers = true
        scroll.drawsBackground = true
        scroll.backgroundColor = NSColor.controlBackgroundColor
        scroll.borderType = .noBorder
        scroll.wantsLayer = true
        scroll.layer?.cornerRadius = 8
        scroll.layer?.borderWidth = 1
        scroll.layer?.borderColor = NSColor.separatorColor.cgColor
        scroll.translatesAutoresizingMaskIntoConstraints = false

        listStack = FlippedFileListView()
        listStack.orientation = .vertical
        listStack.alignment = .width
        listStack.spacing = 4
        listStack.edgeInsets = NSEdgeInsets(top: 6, left: 8, bottom: 6, right: 8)
        listStack.translatesAutoresizingMaskIntoConstraints = false
        scroll.documentView = listStack

        statusLabel = NSTextField(labelWithString: "Chọn tệp để tải về ~/Downloads/OmniDrop/")
        statusLabel.font = NSFont.systemFont(ofSize: 11.5)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.usesSingleLineMode = true
        statusLabel.maximumNumberOfLines = 1
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.cell?.truncatesLastVisibleLine = true
        statusLabel.setContentHuggingPriority(.defaultLow, for: .horizontal)
        statusLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        root.addSubview(topBar)
        root.addSubview(quickRow)
        root.addSubview(scroll)
        root.addSubview(statusLabel)

        NSLayoutConstraint.activate([
            topBar.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            topBar.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            topBar.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),

            quickRow.topAnchor.constraint(equalTo: topBar.bottomAnchor, constant: 8),
            quickRow.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            quickRow.trailingAnchor.constraint(lessThanOrEqualTo: root.trailingAnchor, constant: -14),

            scroll.topAnchor.constraint(equalTo: quickRow.bottomAnchor, constant: 8),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            scroll.bottomAnchor.constraint(equalTo: statusLabel.topAnchor, constant: -8),

            listStack.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: scroll.contentView.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: scroll.contentView.topAnchor),
            listStack.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),

            statusLabel.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            statusLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            statusLabel.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -10),
        ])
    }

    private func loadDir(_ dir: String) {
        currentDir = dir
        pathLabel.stringValue = dir
        pathLabel.toolTip = dir
        statusLabel.stringValue = "Đang tải danh sách \(dir)..."
        statusLabel.toolTip = statusLabel.stringValue
        loadGeneration &+= 1
        let expectedGen = loadGeneration
        let target = adbTarget
        let escaped = dir.replacingOccurrences(of: "'", with: "'\\''")

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let res = runCommand(adbPath, ["-s", target, "shell", "ls -1ap '\(escaped)'"])
            var items: [VMRemoteEntry] = []
            if res.status == 0 {
                for line in res.output.split(whereSeparator: \.isNewline) {
                    let s = String(line).trimmingCharacters(in: .whitespacesAndNewlines)
                    if s.isEmpty || s == "./" || s == "../" || s == "." || s == ".." { continue }
                    if s.hasSuffix("/") {
                        let name = String(s.dropLast())
                        items.append(VMRemoteEntry(name: name, isDir: true, sizeText: "Thư mục"))
                    } else {
                        items.append(VMRemoteEntry(name: s, isDir: false, sizeText: "Tệp"))
                    }
                }
                items.sort {
                    if $0.isDir != $1.isDir { return $0.isDir }
                    return $0.name.lowercased() < $1.name.lowercased()
                }
            }
            DispatchQueue.main.async {
                guard let self, self.loadGeneration == expectedGen else { return }
                self.entries = items
                self.renderEntries()
                let st = res.status == 0
                    ? "\(items.count) mục trong \(dir)"
                    : "Lỗi đọc \(dir): \(res.output.trimmingCharacters(in: .whitespacesAndNewlines))"
                self.statusLabel.stringValue = st
                self.statusLabel.toolTip = st
            }
        }
    }

    private func renderEntries() {
        for sub in listStack.arrangedSubviews {
            listStack.removeArrangedSubview(sub)
            sub.removeFromSuperview()
        }
        if entries.isEmpty {
            let empty = NSTextField(labelWithString: "(Thư mục trống)")
            empty.textColor = .secondaryLabelColor
            listStack.addArrangedSubview(empty)
            return
        }
        for (idx, ent) in entries.enumerated() {
            let lblFont = NSFont.systemFont(ofSize: 12.5)
            let lbl = NSTextField(labelWithAttributedString: SvgIcons.attributed(
                icon: ent.isDir ? "folder" : "file",
                text: ent.name,
                size: 13,
                font: lblFont,
                tint: ent.isDir ? .systemYellow : .secondaryLabelColor,
                textColor: .labelColor
            ))
            lbl.usesSingleLineMode = true
            lbl.maximumNumberOfLines = 1
            lbl.lineBreakMode = .byTruncatingMiddle
            lbl.cell?.truncatesLastVisibleLine = true
            lbl.toolTip = ent.name
            lbl.setContentHuggingPriority(.defaultLow, for: .horizontal)
            lbl.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

            let sizeLbl = NSTextField(labelWithString: ent.sizeText)
            sizeLbl.font = NSFont.systemFont(ofSize: 10.5)
            sizeLbl.textColor = .tertiaryLabelColor
            sizeLbl.usesSingleLineMode = true
            sizeLbl.setContentHuggingPriority(.required, for: .horizontal)
            sizeLbl.setContentCompressionResistancePriority(.required, for: .horizontal)

            let actBtn = NSButton(
                title: ent.isDir ? "Mở" : "Tải về",
                target: self,
                action: ent.isDir ? #selector(onOpenFolderClicked(_:)) : #selector(onPullFileClicked(_:))
            )
            actBtn.bezelStyle = .rounded
            actBtn.controlSize = .small
            actBtn.setContentHuggingPriority(.required, for: .horizontal)
            actBtn.setContentCompressionResistancePriority(.required, for: .horizontal)
            if !ent.isDir {
                SvgIcons.configureButton(actBtn, icon: "download", title: "Tải về", size: 11.5)
            } else {
                SvgIcons.configureButton(actBtn, icon: "folder-open", title: "Mở", size: 11.5)
            }
            actBtn.tag = idx

            let rowSpacer = NSView()
            rowSpacer.setContentHuggingPriority(.init(1), for: .horizontal)
            rowSpacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)

            let row = NSStackView(views: [lbl, rowSpacer, sizeLbl, actBtn])
            row.orientation = .horizontal
            row.alignment = .centerY
            row.spacing = 8
            listStack.addArrangedSubview(row)
        }
    }

    @objc private func onUpClicked() {
        if currentDir == "/" || currentDir == "/sdcard" { return }
        let parent = (currentDir as NSString).deletingLastPathComponent
        loadDir(parent.isEmpty ? "/sdcard" : parent)
    }

    @objc private func onRefreshClicked() {
        loadDir(currentDir)
    }

    @objc private func onQuickDirClicked(_ sender: NSButton) {
        if let dir = sender.toolTip, !dir.isEmpty {
            loadDir(dir)
        }
    }

    @objc private func onOpenOmniDropClicked() {
        let dl = ContinuityPeer.defaultDownloadDir()
        try? FileManager.default.createDirectory(at: dl, withIntermediateDirectories: true)
        NSWorkspace.shared.open(dl)
    }

    @objc private func onOpenFolderClicked(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < entries.count else { return }
        let ent = entries[sender.tag]
        let next = currentDir.hasSuffix("/") ? "\(currentDir)\(ent.name)" : "\(currentDir)/\(ent.name)"
        loadDir(next)
    }

    @objc private func onPullFileClicked(_ sender: NSButton) {
        guard sender.tag >= 0, sender.tag < entries.count else { return }
        let ent = entries[sender.tag]
        let remote = currentDir.hasSuffix("/") ? "\(currentDir)\(ent.name)" : "\(currentDir)/\(ent.name)"
        let dlDir = ContinuityPeer.defaultDownloadDir()
        try? FileManager.default.createDirectory(at: dlDir, withIntermediateDirectories: true)
        let localURL = ContinuityPeer.uniqueTargetURL(dir: dlDir, filename: ContinuityPeer.sanitizeFilename(ent.name))
        let target = adbTarget
        statusLabel.stringValue = "Đang tải \(ent.name)..."

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let res = runCommand(adbPath, ["-s", target, "pull", remote, localURL.path])
            DispatchQueue.main.async {
                if res.status == 0 {
                    self?.statusLabel.stringValue = "Đã lưu: \(localURL.path)"
                    NSWorkspace.shared.activateFileViewerSelecting([localURL])
                } else {
                    self?.statusLabel.stringValue = "Lỗi tải \(ent.name): \(res.output)"
                }
            }
        }
    }

    @objc private func onPushClicked() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.prompt = "Gửi / Cài"
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }

        let target = adbTarget
        let dstDir = currentDir
        let urls = panel.urls
        statusLabel.stringValue = "Đang gửi \(urls.count) tệp..."

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            var ok = 0
            var lastErr = ""
            for url in urls {
                let isApk = url.pathExtension.lowercased() == "apk"
                let args = isApk
                    ? ["-s", target, "install", "-r", url.path]
                    : ["-s", target, "push", url.path, "\(dstDir)/\(ContinuityPeer.sanitizeFilename(url.lastPathComponent))"]
                let r = runCommand(adbPath, args)
                if r.status == 0 {
                    ok += 1
                } else {
                    lastErr = r.output.trimmingCharacters(in: .whitespacesAndNewlines)
                }
            }
            DispatchQueue.main.async {
                guard let self else { return }
                if ok == urls.count {
                    self.statusLabel.stringValue = "Hoàn tất \(ok)/\(urls.count) tệp"
                } else {
                    let tail = lastErr.split(whereSeparator: \.isNewline).last.map(String.init) ?? lastErr
                    self.statusLabel.stringValue = "Hoàn tất \(ok)/\(urls.count) tệp • Lỗi: \(tail)"
                }
                self.loadDir(dstDir)
            }
        }
    }

struct VMTransferError: Error {
    let message: String
}

    static func captureVMScreenshot(adbTarget: String, completion: @escaping (Result<URL, VMTransferError>) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            let remoteTmp = "/data/local/tmp/mac_shot_\(UUID().uuidString).png"
            let dlDir = ContinuityPeer.defaultDownloadDir()
            try? FileManager.default.createDirectory(at: dlDir, withIntermediateDirectories: true)
            let localURL = ContinuityPeer.uniqueTargetURL(dir: dlDir, filename: "omnishot_\(Int(Date().timeIntervalSince1970)).png")

            let cap = runCommand(adbPath, ["-s", adbTarget, "shell", "screencap -p '\(remoteTmp)'"])
            guard cap.status == 0 else {
                DispatchQueue.main.async { completion(.failure(VMTransferError(message: cap.output))) }
                return
            }
            let pull = runCommand(adbPath, ["-s", adbTarget, "pull", remoteTmp, localURL.path])
            _ = runCommand(adbPath, ["-s", adbTarget, "shell", "rm -f '\(remoteTmp)'"])
            DispatchQueue.main.async {
                if pull.status == 0 {
                    completion(.success(localURL))
                } else {
                    completion(.failure(VMTransferError(message: pull.output)))
                }
            }
        }
    }
}
