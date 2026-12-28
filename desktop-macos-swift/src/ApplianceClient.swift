import AppKit
import Foundation

enum DevicePrivilegeTier: String, Codable, Equatable, Sendable {
    case headlessRoot = "HEADLESS_ROOT"
    case adbShell = "ADB_SHELL"
    case deviceOwnerZeroAdb = "DEVICE_OWNER_ZERO_ADB"
    case standardZeroAdb = "STANDARD_ZERO_ADB"

    static func detect(hasRootDaemon: Bool, adbEnabled: Bool, isDeviceOwner: Bool) -> DevicePrivilegeTier {
        if hasRootDaemon { return .headlessRoot }
        if adbEnabled { return .adbShell }
        if isDeviceOwner { return .deviceOwnerZeroAdb }
        return .standardZeroAdb
    }
}

struct PixelHardwareProfile: Codable, Equatable, Sendable {
    let codename: String
    let marketingName: String
    let generation: String
    let hasRearFingerprint: Bool
    let hasUsbCDpAltMode: Bool
    let supportsProjectMediaOnA10To13: Bool
    let externalDisplayMode: String
    let bootloaderNote: String
    let nfcHardwareNote: String
    let bmsBatteryNote: String

    static let defaultAppliancePort = 5579
    static let defaultHeadlessPort = 5580

    static let matrix: [String: PixelHardwareProfile] = {
        let rows: [(String, String, String, Bool, Bool, Bool, String, String, String)] = [
            ("hammerhead", "Nexus 5", "nexus", false, false, false, "Unlockable via fastboot oem unlock (no Titan M).", "Rear coil; place ferrite sheet between NFC coil and custom cell.", "Retain original BMS/NTC board."),
            ("shamu", "Nexus 6", "nexus", false, false, false, "Unlockable via fastboot oem unlock (no Titan M).", "Rear NFC coil attached to midframe.", "Retain original BMS/NTC board."),
            ("bullhead", "Nexus 5X", "nexus", true, false, true, "Unlockable; rear fingerprint survives OLED removal.", "Rear NFC coil near camera.", "Retain original BMS/NTC board."),
            ("angler", "Nexus 6P", "nexus", true, false, true, "Unlockable; rear fingerprint survives OLED removal.", "Top glass visor houses NFC window.", "Retain original BMS/NTC board."),
            ("sailfish", "Pixel", "pixel-1", true, false, true, "Google/unlocked unlockable; Verizon locked.", "Top glass window NFC.", "Retain original BMS/NTC board."),
            ("marlin", "Pixel XL", "pixel-1", true, false, true, "Google/unlocked unlockable; Verizon locked.", "Top glass window NFC.", "Retain original BMS/NTC board."),
            ("walleye", "Pixel 2", "pixel-2", true, false, true, "Google/unlocked unlockable.", "NFC coil on rear window.", "Retain original BMS/NTC board."),
            ("taimen", "Pixel 2 XL", "pixel-2", true, false, true, "Google/unlocked unlockable.", "NFC coil on rear window.", "Retain original BMS/NTC board."),
            ("blueline", "Pixel 3", "pixel-3", true, false, true, "Titan M; lock BL for Google Wallet Strong Integrity.", "Rear NFC coil around Qi pad; place outside battery + ferrite.", "Retain original BMS/NTC board."),
            ("crosshatch", "Pixel 3 XL", "pixel-3", true, false, true, "Titan M; rear FP works without OLED; lock BL for Wallet.", "Rear NFC coil around Qi sheet; ferrite barrier above cell.", "Retain original BMS/NTC board."),
            ("sargo", "Pixel 3a", "pixel-3a", true, false, true, "Titan M; rear FP survives OLED removal.", "NFC coil on rear housing.", "Retain original BMS/NTC board."),
            ("bonito", "Pixel 3a XL", "pixel-3a", true, false, true, "Titan M; rear FP survives OLED removal.", "NFC coil on rear housing.", "Retain original BMS/NTC board."),
            ("flame", "Pixel 4", "pixel-4", false, false, true, "Titan M; Face/Soli only — use BT HID PIN for Wallet.", "Rear NFC/Qi coil under glass.", "Retain original BMS/NTC board."),
            ("coral", "Pixel 4 XL", "pixel-4", false, false, true, "Titan M; Face/Soli only — use BT HID PIN for Wallet.", "Rear NFC/Qi coil under glass.", "Retain original BMS/NTC board."),
            ("sunfish", "Pixel 4a", "pixel-4a", true, false, true, "Titan M; rear FP survives OLED removal.", "Rear NFC coil on midframe.", "Retain original BMS/NTC board."),
            ("bramble", "Pixel 4a (5G)", "pixel-4a5g", true, false, true, "Titan M; rear FP survives OLED removal.", "Rear NFC coil on plastic back.", "Retain original BMS/NTC board."),
            ("redfin", "Pixel 5", "pixel-5", true, false, true, "Titan M; rear FP survives OLED removal.", "Rear NFC/Qi coil on outer 3D case.", "Retain original BMS/NTC board."),
            ("barbet", "Pixel 5a (5G)", "pixel-5a", true, false, true, "Titan M; rear FP survives OLED removal.", "Rear NFC coil on plastic back.", "Retain original BMS/NTC board."),
            ("oriole", "Pixel 6", "pixel-6", false, false, true, "Titan M2; in-display FP lost without OLED.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("raven", "Pixel 6 Pro", "pixel-6", false, false, true, "Titan M2; in-display FP lost without OLED.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("bluejay", "Pixel 6a", "pixel-6a", false, false, true, "Titan M2; in-display FP lost without OLED.", "Rear NFC coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("panther", "Pixel 7", "pixel-7", false, false, true, "Titan M2; A14+ single-use MediaProjection.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("cheetah", "Pixel 7 Pro", "pixel-7", false, false, true, "Titan M2; A14+ single-use MediaProjection.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("lynx", "Pixel 7a", "pixel-7a", false, false, true, "Titan M2; A14+ single-use MediaProjection.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("felix", "Pixel Fold", "pixel-fold", false, false, true, "Titan M2; power-button FP survives OLED removal.", "Rear NFC/Qi coil on non-screen half.", "Retain BOTH original BMS/NTC boards."),
            ("shiba", "Pixel 8", "pixel-8", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC board."),
            ("husky", "Pixel 8 Pro", "pixel-8", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC; KernelSU supported."),
            ("akita", "Pixel 8a", "pixel-8a", false, true, false, "Titan M2; USB-C DP Alt Mode enabled on A14 QPR3+.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC board."),
            ("tokay", "Pixel 9", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC board."),
            ("caiman", "Pixel 9 Pro", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC board."),
            ("komodo", "Pixel 9 Pro XL", "pixel-9", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear NFC/Qi coil + ferrite sheet.", "Retain original BMS/NTC board."),
            ("comet", "Pixel 9 Pro Fold", "pixel-9-fold", false, true, false, "Titan M2; power-button FP + USB-C DP Alt Mode.", "Rear NFC/Qi coil + ferrite sheet.", "Retain dual-cell BMS/NTC boards."),
            ("frankel", "Pixel 10", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear Qi2/NFC coil + ferrite clearance.", "Retain original BMS/NTC board."),
            ("blazer", "Pixel 10 Pro", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear Qi2/NFC coil + ferrite clearance.", "Retain original BMS/NTC board."),
            ("mustang", "Pixel 10 Pro XL", "pixel-10", false, true, false, "Titan M2; native USB-C DP Alt Mode DeX.", "Rear Qi2/NFC coil + ferrite clearance.", "Retain original BMS/NTC board."),
            ("rango", "Pixel 10 Pro Fold", "pixel-10-fold", false, true, false, "Titan M2; power-button FP + USB-C DP Alt Mode.", "Rear Qi2/NFC coil + ferrite clearance.", "Retain dual-cell BMS/NTC boards."),
        ]
        var dict: [String: PixelHardwareProfile] = [:]
        for r in rows {
            dict[r.0] = PixelHardwareProfile(
                codename: r.0,
                marketingName: r.1,
                generation: r.2,
                hasRearFingerprint: r.3,
                hasUsbCDpAltMode: r.4,
                supportsProjectMediaOnA10To13: r.5,
                externalDisplayMode: r.4 ? "usb_c_dp_dex" : "virtual_display_or_displaylink",
                bootloaderNote: r.6,
                nfcHardwareNote: r.7,
                bmsBatteryNote: r.8
            )
        }
        return dict
    }()

    static func lookup(_ rawCodename: String) -> PixelHardwareProfile {
        let key = rawCodename.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let hit = matrix[key] { return hit }
        return PixelHardwareProfile(
            codename: key.isEmpty ? "generic" : key,
            marketingName: key.isEmpty ? "Android Device" : "Android (\(key))",
            generation: "generic",
            hasRearFingerprint: false,
            hasUsbCDpAltMode: false,
            supportsProjectMediaOnA10To13: true,
            externalDisplayMode: "virtual_display_or_displaylink",
            bootloaderNote: "Zero-ADB Appliance works on all Android 8+.",
            nfcHardwareNote: "Keep ferrite sheet between rear NFC coil and custom cell.",
            bmsBatteryNote: "Retain original BMS/NTC protection board."
        )
    }
}

struct ApplianceHealth: Decodable, Sendable {
    let ok: Bool
    let version: String?
    let privilegeTier: String?
    let model: String?
    let batteryPct: Int?
    let tempC: Double?
    let freeStorageMb: Int64?
    let googleWalletSafe: Bool?
    let recording: Bool?
    let activeFile: String?
    let profile: PixelHardwareProfile?
}

struct ApplianceFileEntry: Decodable, Sendable {
    let name: String
    let sizeBytes: Int64
    let modifiedMs: Int64?
    let contentType: String?
}

final class ApplianceClient {
    let host: String
    let port: Int
    let token: String

    init(host: String, port: Int = PixelHardwareProfile.defaultAppliancePort, token: String = "") {
        self.host = host.trimmingCharacters(in: .whitespacesAndNewlines)
        self.port = port > 0 ? port : PixelHardwareProfile.defaultAppliancePort
        self.token = token.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func isSafeMediaFilename(_ name: String) -> Bool {
        if name.isEmpty || name.count > 160 { return false }
        if name.hasPrefix(".") || name.contains("..") || name.contains("/") || name.contains("\\") { return false }
        let forbidden = CharacterSet(charactersIn: ":*?\"<>|")
        if name.rangeOfCharacter(from: forbidden) != nil { return false }
        return !name.unicodeScalars.contains { $0.value < 0x20 || $0.value == 0x7F }
    }

    private func makeRequest(method: String, path: String, body: Data? = nil, auth: Bool = true) throws -> URLRequest {
        guard !host.isEmpty, let url = URL(string: "http://\(host):\(port)\(path)") else {
            throw NSError(domain: "ApplianceClient", code: -1, userInfo: [NSLocalizedDescriptionKey: "Invalid host/port"])
        }
        var req = URLRequest(url: url, timeoutInterval: 12.0)
        req.httpMethod = method
        if auth && !token.isEmpty {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.httpBody = body
            req.setValue("application/json; charset=utf-8", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    func fetchHealth(completion: @escaping (Result<ApplianceHealth, Error>) -> Void) {
        do {
            let req = try makeRequest(method: "GET", path: "/api/v1/health", auth: false)
            URLSession.shared.dataTask(with: req) { data, resp, err in
                if let err { completion(.failure(err)); return }
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                guard code == 200, let data else {
                    let msg = data.flatMap { String(data: $0, encoding: .utf8) } ?? "HTTP \(code)"
                    completion(.failure(NSError(domain: "ApplianceClient", code: code, userInfo: [NSLocalizedDescriptionKey: msg])))
                    return
                }
                do {
                    completion(.success(try JSONDecoder().decode(ApplianceHealth.self, from: data)))
                } catch {
                    completion(.failure(error))
                }
            }.resume()
        } catch {
            completion(.failure(error))
        }
    }

    func fetchPreviewImage(lens: String, completion: @escaping (Result<NSImage, Error>) -> Void) {
        let enc = lens.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? "back"
        do {
            let req = try makeRequest(method: "GET", path: "/api/v1/camera/preview.jpg?lens=\(enc)&w=960")
            URLSession.shared.dataTask(with: req) { data, resp, err in
                if let err { completion(.failure(err)); return }
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                guard code == 200, let data, let img = NSImage(data: data) else {
                    completion(.failure(NSError(domain: "ApplianceClient", code: code, userInfo: [NSLocalizedDescriptionKey: "Preview HTTP \(code)"])))
                    return
                }
                completion(.success(img))
            }.resume()
        } catch {
            completion(.failure(error))
        }
    }

    func postJson(path: String, payload: [String: Any], completion: @escaping (Result<String, Error>) -> Void) {
        do {
            let body = try JSONSerialization.data(withJSONObject: payload, options: [])
            let req = try makeRequest(method: "POST", path: path, body: body)
            URLSession.shared.dataTask(with: req) { data, resp, err in
                if let err { completion(.failure(err)); return }
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                let txt = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                if code == 200 {
                    completion(.success(txt))
                } else {
                    completion(.failure(NSError(domain: "ApplianceClient", code: code, userInfo: [NSLocalizedDescriptionKey: "HTTP \(code): \(txt)"])))
                }
            }.resume()
        } catch {
            completion(.failure(error))
        }
    }

    func listFiles(completion: @escaping (Result<[ApplianceFileEntry], Error>) -> Void) {
        do {
            let req = try makeRequest(method: "GET", path: "/api/v1/files")
            URLSession.shared.dataTask(with: req) { data, resp, err in
                if let err { completion(.failure(err)); return }
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                guard code == 200, let data else {
                    completion(.failure(NSError(domain: "ApplianceClient", code: code, userInfo: [NSLocalizedDescriptionKey: "Files HTTP \(code)"])))
                    return
                }
                struct Wrap: Decodable { let files: [ApplianceFileEntry]? }
                do {
                    let w = try JSONDecoder().decode(Wrap.self, from: data)
                    completion(.success(w.files ?? []))
                } catch {
                    completion(.failure(error))
                }
            }.resume()
        } catch {
            completion(.failure(error))
        }
    }

    func downloadFile(name: String, toDir dir: URL, completion: @escaping (Result<URL, Error>) -> Void) {
        guard Self.isSafeMediaFilename(name) else {
            completion(.failure(NSError(domain: "ApplianceClient", code: 400, userInfo: [NSLocalizedDescriptionKey: "Unsafe filename"])))
            return
        }
        let enc = name.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? name
        do {
            let req = try makeRequest(method: "GET", path: "/api/v1/files/\(enc)")
            URLSession.shared.dataTask(with: req) { data, resp, err in
                if let err { completion(.failure(err)); return }
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                guard code == 200, let data else {
                    completion(.failure(NSError(domain: "ApplianceClient", code: code, userInfo: [NSLocalizedDescriptionKey: "Download HTTP \(code)"])))
                    return
                }
                do {
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    let dst = dir.appendingPathComponent(name)
                    try data.write(to: dst, options: .atomic)
                    completion(.success(dst))
                } catch {
                    completion(.failure(error))
                }
            }.resume()
        } catch {
            completion(.failure(error))
        }
    }
}

enum HeadlessProvisioner {
    static func provisionViaHelper(
        serial: String,
        grantProjectMedia: Bool,
        enableDesktopMode: Bool,
        completion: @escaping (Result<String, Error>) -> Void
    ) {
        guard let helper = Bundle.main.url(forAuxiliaryExecutable: "pixel-mirror-gap")
            ?? Optional(URL(fileURLWithPath: "/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror"))
        else {
            completion(.failure(NSError(domain: "HeadlessProvisioner", code: -1, userInfo: [NSLocalizedDescriptionKey: "Missing pixel-mirror helper"])))
            return
        }
        DispatchQueue.global(qos: .userInitiated).async {
            let proc = Process()
            proc.executableURL = helper
            var args = ["appliance", "provision", "--serial", serial]
            if grantProjectMedia { args.append("--project-media") }
            if enableDesktopMode { args.append("--desktop-mode") }
            proc.arguments = args
            let outPipe = Pipe()
            let errPipe = Pipe()
            proc.standardOutput = outPipe
            proc.standardError = errPipe
            do {
                try proc.run()
                proc.waitUntilExit()
                let out = String(data: outPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
                let err = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
                if proc.terminationStatus == 0 {
                    completion(.success(out.isEmpty ? "Provision OK" : out))
                } else {
                    completion(.failure(NSError(domain: "HeadlessProvisioner", code: Int(proc.terminationStatus), userInfo: [NSLocalizedDescriptionKey: err.isEmpty ? out : err])))
                }
            } catch {
                completion(.failure(error))
            }
        }
    }
}
