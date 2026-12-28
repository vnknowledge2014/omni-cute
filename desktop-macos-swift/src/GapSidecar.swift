import Foundation
import Darwin

// MARK: - Dual-Brain Presets (System-1 Decision + System-2 LLM Planner)

struct GapLlmProviderPreset: Equatable, Sendable {
    let id: String
    let label: String
    let protocolName: String
    let defaultEndpoint: String
    let defaultModel: String
    let defaultApiKeyEnv: String
    let requiresApiKey: Bool

    static let allPresets: [GapLlmProviderPreset] = [
        GapLlmProviderPreset(
            id: "disabled",
            label: "Off (Rule-only)",
            protocolName: "openai",
            defaultEndpoint: "",
            defaultModel: "",
            defaultApiKeyEnv: "",
            requiresApiKey: false
        ),
        GapLlmProviderPreset(
            id: "ollama_local",
            label: "Ollama (Local)",
            protocolName: "ollama",
            defaultEndpoint: "http://127.0.0.1:11434",
            defaultModel: "qwen2.5:7b",
            defaultApiKeyEnv: "",
            requiresApiKey: false
        ),
        GapLlmProviderPreset(
            id: "ollama_cloud",
            label: "Ollama (Cloud)",
            protocolName: "ollama",
            defaultEndpoint: "https://ollama.com",
            defaultModel: "kimi-k2.5:cloud",
            defaultApiKeyEnv: "OLLAMA_API_KEY",
            requiresApiKey: true
        ),
        GapLlmProviderPreset(
            id: "litellm",
            label: "LiteLLM Gateway",
            protocolName: "openai",
            defaultEndpoint: "http://127.0.0.1:4000/v1",
            defaultModel: "gpt-4o-mini",
            defaultApiKeyEnv: "LITELLM_API_KEY",
            requiresApiKey: false
        ),
        GapLlmProviderPreset(
            id: "openrouter",
            label: "OpenRouter",
            protocolName: "openai",
            defaultEndpoint: "https://openrouter.ai/api/v1",
            defaultModel: "anthropic/claude-3.5-sonnet",
            defaultApiKeyEnv: "OPENROUTER_API_KEY",
            requiresApiKey: true
        ),
        GapLlmProviderPreset(
            id: "9router",
            label: "9Router Gateway",
            protocolName: "openai",
            defaultEndpoint: "http://127.0.0.1:20128/v1",
            defaultModel: "gpt-4o-mini",
            defaultApiKeyEnv: "NINEROUTER_API_KEY",
            requiresApiKey: false
        ),
        GapLlmProviderPreset(
            id: "openai",
            label: "OpenAI / Compatible",
            protocolName: "openai",
            defaultEndpoint: "https://api.openai.com/v1",
            defaultModel: "gpt-4o-mini",
            defaultApiKeyEnv: "OPENAI_API_KEY",
            requiresApiKey: true
        ),
        GapLlmProviderPreset(
            id: "anthropic",
            label: "Anthropic (Claude)",
            protocolName: "anthropic",
            defaultEndpoint: "https://api.anthropic.com",
            defaultModel: "claude-sonnet-4-20250514",
            defaultApiKeyEnv: "ANTHROPIC_API_KEY",
            requiresApiKey: true
        ),
        GapLlmProviderPreset(
            id: "gemini",
            label: "Google Gemini",
            protocolName: "gemini",
            defaultEndpoint: "https://generativelanguage.googleapis.com",
            defaultModel: "gemini-2.5-flash",
            defaultApiKeyEnv: "GEMINI_API_KEY",
            requiresApiKey: true
        )
    ]

    static func canonicalId(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "", "disabled", "off", "none":
            return "disabled"
        case "ollama_local", "ollama-local", "ollama", "local":
            return "ollama_local"
        case "ollama_cloud", "ollama-cloud":
            return "ollama_cloud"
        case "litellm", "lite-llm", "llmlite", "lite_llm":
            return "litellm"
        case "openrouter", "open-router", "open_router":
            return "openrouter"
        case "9router", "9routers", "nine_router", "nine-router", "9-router":
            return "9router"
        case "openai", "openai_compatible", "openai-compatible", "openai_compat", "vllm", "lmstudio", "lm-studio", "llamacpp", "llama.cpp":
            return "openai"
        case "anthropic", "claude":
            return "anthropic"
        case "gemini", "google", "google_gemini", "google-gemini":
            return "gemini"
        default:
            return "openai"
        }
    }

    static func preset(for raw: String) -> GapLlmProviderPreset {
        let cid = canonicalId(raw)
        return allPresets.first(where: { $0.id == cid }) ?? allPresets[0]
    }
}

struct GapS1ProviderPreset: Equatable, Sendable {
    let id: String
    let label: String
    let defaultEndpoint: String
    let defaultModel: String
    let defaultApiKeyEnv: String
    let needsEndpoint: Bool
    let showsModelField: Bool
    let showsAuthFields: Bool
    let hintText: String

    static let allPresets: [GapS1ProviderPreset] = [
        GapS1ProviderPreset(
            id: "disabled",
            label: "Off (Baseline)",
            defaultEndpoint: "",
            defaultModel: "",
            defaultApiKeyEnv: "",
            needsEndpoint: false,
            showsModelField: false,
            showsAuthFields: false,
            hintText: "Dùng BaselineRouter BM25 + quy tắc (nhẹ nhất, không gọi model S1)."
        ),
        GapS1ProviderPreset(
            id: "laya_candle",
            label: "LayaCandle (Local)",
            defaultEndpoint: "",
            defaultModel: "",
            defaultApiKeyEnv: "",
            needsEndpoint: false,
            showsModelField: true,
            showsAuthFields: false,
            hintText: "Built-in Candle F16 — không cần Endpoint/API Key (để trống Model để dùng built-in hoặc trỏ file .safetensors)."
        ),
        GapS1ProviderPreset(
            id: "ollama_local",
            label: "Ollama Laya (Local)",
            defaultEndpoint: "http://127.0.0.1:11434",
            defaultModel: "laya",
            defaultApiKeyEnv: "",
            needsEndpoint: true,
            showsModelField: true,
            showsAuthFields: false,
            hintText: "Chạy Laya/Decision model qua Ollama /v1/systemone (vd: laya:322m-multilingual-bf16, d3, kev, laya:cloud); tự fallback /api/chat nếu dùng model chat."
        ),
        GapS1ProviderPreset(
            id: "ollama_cloud",
            label: "Ollama Laya (Cloud)",
            defaultEndpoint: "https://ollama.com",
            defaultModel: "laya:cloud",
            defaultApiKeyEnv: "OLLAMA_API_KEY",
            needsEndpoint: true,
            showsModelField: true,
            showsAuthFields: true,
            hintText: "Chạy Laya qua Ollama Cloud (/v1/systemone hoặc /api/chat; cần OLLAMA_API_KEY ở ô Key hoặc biến môi trường)."
        ),
        GapS1ProviderPreset(
            id: "laya_serve",
            label: "Laya 0.6 / Vega (HTTP)",
            defaultEndpoint: "http://127.0.0.1:8080",
            defaultModel: "vega",
            defaultApiKeyEnv: "LAYA_API_KEY",
            needsEndpoint: true,
            showsModelField: true,
            showsAuthFields: true,
            hintText: "Kết nối server laya-serve /v1/systemone (bỏ trống Key nếu chạy LAN không auth)."
        ),
        GapS1ProviderPreset(
            id: "jev_lts",
            label: "Jev LTS (HTTP)",
            defaultEndpoint: "http://127.0.0.1:4000",
            defaultModel: "jev-1.16.0",
            defaultApiKeyEnv: "JEV_API_KEY",
            needsEndpoint: true,
            showsModelField: true,
            showsAuthFields: true,
            hintText: "Kết nối TypeSafe AI Jev 1.16 LTS (/v1/systemone)."
        ),
        GapS1ProviderPreset(
            id: "gemini_decisions",
            label: "Gemini Decisions 2",
            defaultEndpoint: "https://generativelanguage.googleapis.com/v1beta/decisions",
            defaultModel: "gemini-decision-2",
            defaultApiKeyEnv: "GEMINI_API_KEY",
            needsEndpoint: true,
            showsModelField: true,
            showsAuthFields: true,
            hintText: "Google Gemini Decisions v2 (/v1beta/decisions, cần GEMINI_API_KEY)."
        )
    ]

    static func canonicalId(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "", "disabled", "off", "none", "baseline":
            return "disabled"
        case "laya_candle", "laya-candle", "layacandle", "candle", "laya_ort":
            return "laya_candle"
        case "ollama_local", "ollama-local", "ollama", "ollama_laya", "ollama-laya", "laya_ollama":
            return "ollama_local"
        case "ollama_cloud", "ollama-cloud", "ollama_laya_cloud", "ollama-laya-cloud":
            return "ollama_cloud"
        case "laya_serve", "laya-serve", "laya", "laya_v06", "laya-v06", "laya_vega", "vega", "receptron_laya", "http_sidecar":
            return "laya_serve"
        case "jev_lts", "jev-lts", "jev_1_16", "jev_ltsafe", "jev":
            return "jev_lts"
        case "gemini_decisions", "gemini-decisions", "gemini_decision_2", "gemini-decision-2", "gemini2", "gemini", "gemini_decision_1":
            return "gemini_decisions"
        default:
            return "disabled"
        }
    }

    static func preset(for raw: String) -> GapS1ProviderPreset {
        let cid = canonicalId(raw)
        return allPresets.first(where: { $0.id == cid }) ?? allPresets[0]
    }
}

// MARK: - POSIX 0o600 Shared Secret Store (~/.config/omni-cute/gap_secrets.json)

enum GapSecretStore {
    struct Secrets: Codable, Equatable, Sendable, CustomStringConvertible {
        var llmApiKey: String
        var s1ApiKey: String
        var cloudRelayToken: String
        var applianceToken: String

        init(llmApiKey: String = "", s1ApiKey: String = "", cloudRelayToken: String = "", applianceToken: String = "") {
            self.llmApiKey = llmApiKey
            self.s1ApiKey = s1ApiKey
            self.cloudRelayToken = cloudRelayToken
            self.applianceToken = applianceToken
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.llmApiKey = (try c.decodeIfPresent(String.self, forKey: .llmApiKey) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            self.s1ApiKey = (try c.decodeIfPresent(String.self, forKey: .s1ApiKey) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            self.cloudRelayToken = (try c.decodeIfPresent(String.self, forKey: .cloudRelayToken) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            self.applianceToken = (try c.decodeIfPresent(String.self, forKey: .applianceToken) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        }

        var description: String {
            "Secrets(hasLlmKey=\(!llmApiKey.isEmpty), hasS1Key=\(!s1ApiKey.isEmpty), hasRelayToken=\(!cloudRelayToken.isEmpty), hasApplianceToken=\(!applianceToken.isEmpty))"
        }
    }

    static var defaultURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config", isDirectory: true)
            .appendingPathComponent("omni-cute", isDirectory: true)
            .appendingPathComponent("gap_secrets.json", isDirectory: false)
    }

    static func load(from url: URL = defaultURL) -> Secrets {
        guard let data = try? Data(contentsOf: url),
              let decoded = try? JSONDecoder().decode(Secrets.self, from: data) else {
            return Secrets()
        }
        return decoded
    }

    @discardableResult
    static func save(_ secrets: Secrets, to url: URL = defaultURL) -> Bool {
        let dir = url.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            _ = Darwin.chmod(dir.path, 0o700)
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            let data = try encoder.encode(secrets)
            try data.write(to: url, options: .atomic)
            _ = Darwin.chmod(url.path, 0o600)
            return true
        } catch {
            return false
        }
    }
}

// MARK: - Embedded GAP Sidecar Lifecycle Manager

final class GapSidecarManager {
    enum State: Equatable {
        case stopped
        case starting
        case runningManaged
        case runningExternal
    }

    enum SidecarError: LocalizedError {
        case binaryNotFound
        case launchFailed(String)
        case probeFailed(String)
        case startupTimeout(String)

        var errorDescription: String? {
            switch self {
            case .binaryNotFound:
                return "Không tìm thấy binary GAP sidecar (Contents/Helpers/pixel-mirror-gap hoặc Omni-Cute Rust.app)."
            case .launchFailed(let msg):
                return "Không thể khởi chạy GAP sidecar: \(msg)"
            case .probeFailed(let msg):
                return msg
            case .startupTimeout(let msg):
                return "GAP sidecar không phản hồi HTTP trong thời gian chờ: \(msg)"
            }
        }
    }

    private let lock = NSLock()
    private var process: Process?
    private var outPipe: Pipe?
    private var errPipe: Pipe?
    private var localRpcSession: LocalRpcSession?
    private var localRpcHttpEnabled: Bool = false
    private(set) var state: State = .stopped
    private var activeLogTail: [String] = []
    private var operatorApiKey: String?

    var onLocalRpcStateChange: ((State, Bool) -> Void)?

    final class LocalRpcSession {
        private let lock = NSLock()
        private let proc: Process
        private let inPipe: Pipe
        private let outPipe: Pipe
        private let errPipe: Pipe
        private var readBuf = Data()
        private var nextId: Int = 1
        private var pending: [Int: (Result<[String: Any], Error>) -> Void] = [:]
        private var readyWaiter: ((Result<[String: Any], Error>) -> Void)?
        private var isReady = false
        private var closed = false
        let httpEnabled: Bool
        var onLog: ((String) -> Void)?
        var onExit: (() -> Void)?

        init(
            binPath: String,
            args: [String],
            env: [String: String],
            httpEnabled: Bool,
            onLog: ((String) -> Void)?,
            onExit: (() -> Void)?
        ) throws {
            self.httpEnabled = httpEnabled
            self.onLog = onLog
            self.onExit = onExit
            self.proc = Process()
            self.inPipe = Pipe()
            self.outPipe = Pipe()
            self.errPipe = Pipe()
            proc.executableURL = URL(fileURLWithPath: binPath)
            proc.arguments = args
            proc.environment = env
            proc.standardInput = inPipe
            proc.standardOutput = outPipe
            proc.standardError = errPipe
            outPipe.fileHandleForReading.readabilityHandler = { [weak self] fh in
                let data = fh.availableData
                if data.isEmpty {
                    self?.failAll(NSError(domain: "LocalRpc", code: -1, userInfo: [NSLocalizedDescriptionKey: "local-rpc stdout closed"]))
                    return
                }
                self?.consumeStdout(data)
            }
            errPipe.fileHandleForReading.readabilityHandler = { [weak self] fh in
                let data = fh.availableData
                guard !data.isEmpty, let txt = String(data: data, encoding: .utf8) else { return }
                let trimmed = txt.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    DispatchQueue.main.async { self?.onLog?(trimmed) }
                }
            }
            proc.terminationHandler = { [weak self] _ in
                self?.outPipe.fileHandleForReading.readabilityHandler = nil
                self?.errPipe.fileHandleForReading.readabilityHandler = nil
                self?.failAll(NSError(domain: "LocalRpc", code: -2, userInfo: [NSLocalizedDescriptionKey: "local-rpc process exited"]))
                DispatchQueue.main.async { self?.onExit?() }
            }
            try proc.run()
        }

        var isRunning: Bool {
            lock.lock()
            defer { lock.unlock() }
            return !closed && proc.isRunning
        }

        func waitUntilReady(timeout: TimeInterval = 15.0) throws -> [String: Any] {
            let sem = DispatchSemaphore(value: 0)
            var outRes: Result<[String: Any], Error>?
            lock.lock()
            if isReady {
                lock.unlock()
                return ["ready": true]
            }
            if closed || !proc.isRunning {
                lock.unlock()
                throw SidecarError.launchFailed("local-rpc exited before ready")
            }
            readyWaiter = { res in
                outRes = res
                sem.signal()
            }
            lock.unlock()

            if sem.wait(timeout: .now() + timeout) == .timedOut {
                lock.lock()
                readyWaiter = nil
                lock.unlock()
                close()
                throw SidecarError.startupTimeout("local-rpc ready handshake timeout")
            }
            switch outRes {
            case .success(let val): return val
            case .failure(let err): throw err
            case .none: throw SidecarError.startupTimeout("local-rpc ready handshake missing")
            }
        }

        func call(
            method: String,
            params: [String: Any],
            timeout: TimeInterval = 120.0,
            completion: @escaping (Result<[String: Any], Error>) -> Void
        ) {
            lock.lock()
            guard !closed && proc.isRunning else {
                lock.unlock()
                completion(.failure(SidecarError.launchFailed("local-rpc not running")))
                return
            }
            let reqId = nextId
            nextId += 1
            pending[reqId] = completion
            lock.unlock()

            let payload: [String: Any] = ["id": reqId, "method": method, "params": params]
            guard var data = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
                lock.lock()
                pending.removeValue(forKey: reqId)
                lock.unlock()
                completion(.failure(SidecarError.probeFailed("Failed to encode local-rpc frame")))
                return
            }
            data.append(0x0A)
            do {
                try inPipe.fileHandleForWriting.write(contentsOf: data)
            } catch {
                lock.lock()
                let cb = pending.removeValue(forKey: reqId)
                lock.unlock()
                DispatchQueue.main.async { cb?(.failure(error)) }
                return
            }
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + timeout) { [weak self] in
                guard let self else { return }
                self.lock.lock()
                let cb = self.pending.removeValue(forKey: reqId)
                self.lock.unlock()
                if let cb {
                    DispatchQueue.main.async {
                        cb(.failure(SidecarError.startupTimeout("local-rpc timeout for \(method)")))
                    }
                }
            }
        }

        private func consumeStdout(_ chunk: Data) {
            lock.lock()
            readBuf.append(chunk)
            var lines: [Data] = []
            while let nl = readBuf.firstIndex(of: 0x0A) {
                let line = readBuf.subdata(in: readBuf.startIndex..<nl)
                readBuf.removeSubrange(readBuf.startIndex...nl)
                if !line.isEmpty { lines.append(line) }
            }
            lock.unlock()

            for lineData in lines {
                guard let obj = try? JSONSerialization.jsonObject(with: lineData, options: []) as? [String: Any] else {
                    continue
                }
                if (obj["ready"] as? Bool) == true {
                    lock.lock()
                    isReady = true
                    let waiter = readyWaiter
                    readyWaiter = nil
                    lock.unlock()
                    waiter?(.success(obj))
                    continue
                }
                let idVal: Int?
                if let i = obj["id"] as? Int {
                    idVal = i
                } else if let n = obj["id"] as? NSNumber {
                    idVal = n.intValue
                } else {
                    idVal = nil
                }
                guard let id = idVal else { continue }
                lock.lock()
                let cb = pending.removeValue(forKey: id)
                lock.unlock()
                guard let cb else { continue }
                if (obj["ok"] as? Bool) == true {
                    DispatchQueue.main.async { cb(.success(obj)) }
                } else {
                    let msg = (obj["error"] as? String) ?? "local-rpc error"
                    DispatchQueue.main.async { cb(.failure(SidecarError.probeFailed(msg))) }
                }
            }
        }

        private func failAll(_ err: Error) {
            lock.lock()
            let wasClosed = closed
            closed = true
            let waiter = readyWaiter
            readyWaiter = nil
            let cbs = Array(pending.values)
            pending.removeAll()
            lock.unlock()
            if !wasClosed {
                waiter?(.failure(err))
                for cb in cbs {
                    DispatchQueue.main.async { cb(.failure(err)) }
                }
            }
        }

        func close() {
            lock.lock()
            if closed {
                lock.unlock()
                return
            }
            let pid = proc.processIdentifier
            let wasRunning = proc.isRunning
            lock.unlock()

            if wasRunning {
                let quitData = "{\"id\":0,\"method\":\"shutdown\",\"params\":{}}\n".data(using: .utf8)!
                try? inPipe.fileHandleForWriting.write(contentsOf: quitData)
                try? inPipe.fileHandleForWriting.close()
                let deadline = Date().addingTimeInterval(0.6)
                while proc.isRunning && Date() < deadline {
                    Thread.sleep(forTimeInterval: 0.03)
                }
                if proc.isRunning {
                    proc.terminate()
                    let d2 = Date().addingTimeInterval(0.4)
                    while proc.isRunning && Date() < d2 {
                        Thread.sleep(forTimeInterval: 0.03)
                    }
                }
                if proc.isRunning && pid > 0 {
                    _ = Darwin.kill(pid, SIGKILL)
                }
            }
            outPipe.fileHandleForReading.readabilityHandler = nil
            errPipe.fileHandleForReading.readabilityHandler = nil
            failAll(NSError(domain: "LocalRpc", code: 0, userInfo: [NSLocalizedDescriptionKey: "local-rpc stopped"]))
        }
    }

    var currentOperatorApiKey: String? {
        lock.lock()
        defer { lock.unlock() }
        return operatorApiKey
    }

    private static func generateOperatorApiKeyHex() -> String {
        var bytes = [UInt8](repeating: 0, count: 32)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        if status != errSecSuccess {
            let fallback = UUID().uuidString + UUID().uuidString
            return fallback.replacingOccurrences(of: "-", with: "").lowercased()
        }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    var isManagedRunning: Bool {
        lock.lock()
        defer { lock.unlock() }
        return (localRpcSession?.isRunning == true) || (process?.isRunning == true)
    }

    var isLocalRpcRunning: Bool {
        lock.lock()
        defer { lock.unlock() }
        return localRpcSession?.isRunning == true
    }

    var activeLocalRpcHttpEnabled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return localRpcHttpEnabled
    }

    static func isTrustedExecutable(atPath path: String, rejectSymlink: Bool) -> Bool {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.hasPrefix("/") else { return false }

        func isTempPath(_ p: String) -> Bool {
            p == "/tmp" || p.hasPrefix("/tmp/") || p == "/private/tmp" || p.hasPrefix("/private/tmp/")
        }

        let stdPath = URL(fileURLWithPath: trimmed).standardized.path
        guard !isTempPath(stdPath) else { return false }

        var lst = stat()
        guard Darwin.lstat(trimmed, &lst) == 0 else { return false }
        let lType = lst.st_mode & S_IFMT
        if rejectSymlink {
            guard lType == S_IFREG else { return false }
        }

        let resolvedPath = URL(fileURLWithPath: trimmed).resolvingSymlinksInPath().standardized.path
        guard !isTempPath(resolvedPath) else { return false }

        var st = stat()
        guard Darwin.lstat(resolvedPath, &st) == 0 else { return false }
        guard (st.st_mode & S_IFMT) == S_IFREG else { return false }
        guard (st.st_mode & 0o002) == 0 else { return false }
        let euid = Darwin.geteuid()
        guard st.st_uid == euid || st.st_uid == 0 else { return false }
        guard Darwin.access(resolvedPath, X_OK) == 0 else { return false }

        let parentPath = URL(fileURLWithPath: resolvedPath).deletingLastPathComponent().resolvingSymlinksInPath().standardized.path
        var parentSt = stat()
        guard Darwin.lstat(parentPath, &parentSt) == 0,
              (parentSt.st_mode & S_IFMT) == S_IFDIR,
              (parentSt.st_mode & 0o002) == 0 else {
            return false
        }
        return true
    }

    static func resolveBinaryPath() -> String? {
        let fm = FileManager.default
        let home = fm.homeDirectoryForCurrentUser.path
        let bundlePath = Bundle.main.bundlePath
        let isInstalledBundle = bundlePath.hasPrefix("/Applications/")
            || bundlePath.hasPrefix("\(home)/Applications/")

        // 1. Bundled sidecar helpers (strictly non-symlink regular files).
        var strictCandidates: [String] = [
            Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/pixel-mirror-gap").path,
        ]
        if let execArg = CommandLine.arguments.first, !execArg.isEmpty {
            let execDir = URL(fileURLWithPath: execArg).resolvingSymlinksInPath().deletingLastPathComponent()
            strictCandidates.append(execDir.appendingPathComponent("../Helpers/pixel-mirror-gap").standardized.path)
        }

        // 2. Dev repo fallbacks ONLY outside installed /Applications bundles (never follow symlinks or CWD hijack).
        if !isInstalledBundle {
            let bundleParent = Bundle.main.bundleURL.deletingLastPathComponent()
            strictCandidates.append(bundleParent.appendingPathComponent("desktop-rust/target/release/pixel-mirror").path)
            strictCandidates.append(bundleParent.deletingLastPathComponent().appendingPathComponent("desktop-rust/target/release/pixel-mirror").path)
            if let execArg = CommandLine.arguments.first, !execArg.isEmpty {
                let execDir = URL(fileURLWithPath: execArg).resolvingSymlinksInPath().deletingLastPathComponent()
                strictCandidates.append(execDir.appendingPathComponent("../../desktop-rust/target/release/pixel-mirror").standardized.path)
                strictCandidates.append(execDir.appendingPathComponent("../../../desktop-rust/target/release/pixel-mirror").standardized.path)
            }
            let cwd = URL(fileURLWithPath: fm.currentDirectoryPath, isDirectory: true)
            strictCandidates.append(cwd.appendingPathComponent("desktop-rust/target/release/pixel-mirror").path)
            strictCandidates.append(cwd.deletingLastPathComponent().appendingPathComponent("desktop-rust/target/release/pixel-mirror").path)
        }

        for path in strictCandidates where isTrustedExecutable(atPath: path, rejectSymlink: true) {
            return path
        }

        // 3. Installed system/user paths (allow trusted Homebrew symlinks while validating resolved target & parent).
        let installedCandidates: [String] = [
            "/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror",
            fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror").path,
            "/usr/local/bin/pixel-mirror",
            "/opt/homebrew/bin/pixel-mirror",
            fm.homeDirectoryForCurrentUser.appendingPathComponent(".cargo/bin/pixel-mirror").path
        ]
        for path in installedCandidates where isTrustedExecutable(atPath: path, rejectSymlink: false) {
            return path
        }

        let whichProc = Process()
        whichProc.executableURL = URL(fileURLWithPath: "/usr/bin/which")
        whichProc.arguments = ["pixel-mirror"]
        let pipe = Pipe()
        whichProc.standardOutput = pipe
        whichProc.standardError = FileHandle.nullDevice
        if (try? whichProc.run()) != nil {
            whichProc.waitUntilExit()
            let raw = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !raw.isEmpty && isTrustedExecutable(atPath: raw, rejectSymlink: false) {
                return raw
            }
        }
        return nil
    }

    static func parseHostPort(fromGatewayUrl rawUrl: String) -> String {
        let norm = GapGatewayClient.normalizedBaseURL(rawUrl)
        if let u = URL(string: norm), let host = u.host, !host.isEmpty {
            let port = u.port ?? (u.scheme?.lowercased() == "https" ? 443 : 5577)
            return "\(host):\(port)"
        }
        return "127.0.0.1:5577"
    }

    private static func cliProfileFlag(for profile: GapSafetyProfile) -> String {
        switch profile {
        case .strict: return "strict"
        case .standard: return "standard"
        case .allowSecure: return "allow-secure"
        }
    }

    static func probeGatewayHealth(baseURL: String, timeoutSec: TimeInterval = 0.6) -> Bool {
        let base = GapGatewayClient.normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/.well-known/agent-card.json") else { return false }
        var req = URLRequest(url: url, timeoutInterval: timeoutSec)
        req.httpMethod = "GET"
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        let sem = DispatchSemaphore(value: 0)
        var ok = false
        URLSession.shared.dataTask(with: req) { _, resp, err in
            if err == nil, let http = resp as? HTTPURLResponse, (200...299).contains(http.statusCode) {
                ok = true
            }
            sem.signal()
        }.resume()
        _ = sem.wait(timeout: .now() + timeoutSec + 0.15)
        return ok
    }

    static func isLocalDefaultGateway(_ rawUrl: String) -> Bool {
        let trimmed = rawUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return true }
        let hp = parseHostPort(fromGatewayUrl: trimmed).lowercased()
        return hp == "127.0.0.1:5577" || hp == "localhost:5577" || hp == "[::1]:5577"
    }

    static func shouldUseLocalRpc(prefs: MirrorPreferences) -> Bool {
        resolveBinaryPath() != nil && isLocalDefaultGateway(prefs.gapGatewayUrl)
    }

    private static func buildCommonAgentFlags(prefs: MirrorPreferences) -> [String] {
        var args: [String] = [
            "--profile", cliProfileFlag(for: prefs.resolvedGapSafetyProfile)
        ]

        let s1Preset = GapS1ProviderPreset.preset(for: prefs.gapS1Provider)
        if s1Preset.id != "disabled" {
            args += ["--s1-provider", s1Preset.id]
            let ep = prefs.gapS1Endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
            if s1Preset.needsEndpoint {
                let effectiveEp = (!ep.isEmpty && ep != "https://") ? ep : s1Preset.defaultEndpoint
                if !effectiveEp.isEmpty { args += ["--s1-endpoint", effectiveEp] }
            }
            let mdl = prefs.gapS1Model.trimmingCharacters(in: .whitespacesAndNewlines)
            let skipBuiltinMarker = s1Preset.id == "laya_candle" && (mdl.lowercased() == "f16" || mdl.lowercased() == "f32")
            if !mdl.isEmpty && !skipBuiltinMarker {
                args += ["--s1-model", mdl]
            }
            let kenv = prefs.gapS1ApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
            if s1Preset.showsAuthFields && !kenv.isEmpty {
                args += ["--s1-key-env", kenv]
            }
        }

        let llmProv = GapLlmProviderPreset.canonicalId(prefs.gapLlmProvider)
        if llmProv != "disabled" {
            args += ["--llm-provider", llmProv]
            let ep = prefs.gapLlmEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
            if !ep.isEmpty { args += ["--llm-endpoint", ep] }
            let mdl = prefs.gapLlmModel.trimmingCharacters(in: .whitespacesAndNewlines)
            if !mdl.isEmpty { args += ["--llm-model", mdl] }
            let kenv = prefs.gapLlmApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
            if !kenv.isEmpty { args += ["--llm-key-env", kenv] }
        }
        if prefs.gapBrowserCuaEnabled {
            args.append("--browser-cua")
            let cdp = prefs.gapBrowserCdpEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
            if !cdp.isEmpty { args += ["--browser-cdp", cdp] }
            let hosts = prefs.gapBrowserAllowedHosts.trimmingCharacters(in: .whitespacesAndNewlines)
            if !hosts.isEmpty { args += ["--browser-allowed-hosts", hosts] }
            if !prefs.gapBrowserWebmcpEnabled { args.append("--no-webmcp") }
        }
        if prefs.gapComputerCuaEnabled {
            args.append("--computer-cua")
            let iso = prefs.gapComputerIsolation.trimmingCharacters(in: .whitespacesAndNewlines)
            if !iso.isEmpty { args += ["--computer-isolation", iso] }
            let apps = prefs.gapComputerAllowedApps.trimmingCharacters(in: .whitespacesAndNewlines)
            if !apps.isEmpty { args += ["--computer-allowed-apps", apps] }
        }
        if prefs.gapCuaAllowScreenshots { args.append("--cua-screenshots") }
        if prefs.gapCuaSetOfMark { args.append("--cua-som") }
        args += ["--cua-max-actions", "\(max(1, min(10_000, prefs.gapCuaMaxActions)))"]
        return args
    }

    static func buildLocalRpcArgs(prefs: MirrorPreferences) -> [String] {
        let baseUrl = GapGatewayClient.normalizedBaseURL(prefs.gapGatewayUrl)
        let hostPort = parseHostPort(fromGatewayUrl: baseUrl)
        var args: [String] = ["agent", "local-rpc"]
        if prefs.gapHttpEnabled {
            args += ["--http", hostPort]
        } else {
            args.append("--no-http")
        }
        args += buildCommonAgentFlags(prefs: prefs)
        return args
    }

    static func buildServeArgs(prefs: MirrorPreferences) -> [String] {
        let baseUrl = GapGatewayClient.normalizedBaseURL(prefs.gapGatewayUrl)
        let hostPort = parseHostPort(fromGatewayUrl: baseUrl)
        return ["agent", "serve", "--http", hostPort] + buildCommonAgentFlags(prefs: prefs)
    }

    private static func childEnvironment(secrets: GapSecretStore.Secrets, operatorApiKey: String?) -> [String: String] {
        var env = ProcessInfo.processInfo.environment
        let cleanLlmKey = secrets.llmApiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleanLlmKey.isEmpty {
            env["OMNI_CUTE_LLM_API_KEY"] = cleanLlmKey
        } else {
            env.removeValue(forKey: "OMNI_CUTE_LLM_API_KEY")
        }
        let cleanS1Key = secrets.s1ApiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleanS1Key.isEmpty {
            env["OMNI_CUTE_S1_API_KEY"] = cleanS1Key
        } else {
            env.removeValue(forKey: "OMNI_CUTE_S1_API_KEY")
        }
        if let key = operatorApiKey, !key.isEmpty {
            env["OMNI_CUTE_OPERATOR_API_KEY"] = key
        } else {
            env.removeValue(forKey: "OMNI_CUTE_OPERATOR_API_KEY")
        }
        return env
    }

    func callLocalRpc(
        method: String,
        params: [String: Any] = [:],
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        timeout: TimeInterval = 120.0,
        onLog: ((String) -> Void)? = nil,
        completion: @escaping (Result<[String: Any], Error>) -> Void
    ) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let existing = self.localRpcSession
            let existingHttp = self.localRpcHttpEnabled
            self.lock.unlock()

            if let sess = existing, sess.isRunning, existingHttp == prefs.gapHttpEnabled {
                sess.call(method: method, params: params, timeout: timeout, completion: completion)
                return
            }

            if let sess = existing {
                sess.close()
                self.lock.lock()
                if self.localRpcSession === sess {
                    self.localRpcSession = nil
                    self.state = .stopped
                }
                self.lock.unlock()
            }

            guard let binPath = Self.resolveBinaryPath() else {
                DispatchQueue.main.async {
                    completion(.failure(SidecarError.binaryNotFound))
                }
                return
            }

            let ephemOpKey = Self.generateOperatorApiKeyHex()
            let args = Self.buildLocalRpcArgs(prefs: prefs)
            let env = Self.childEnvironment(secrets: secrets, operatorApiKey: ephemOpKey)
            DispatchQueue.main.async {
                self.state = .starting
                self.onLocalRpcStateChange?(.starting, prefs.gapHttpEnabled)
            }
            do {
                let sess = try LocalRpcSession(
                    binPath: binPath,
                    args: args,
                    env: env,
                    httpEnabled: prefs.gapHttpEnabled,
                    onLog: onLog,
                    onExit: { [weak self] in
                        guard let self else { return }
                        self.lock.lock()
                        let match = (self.localRpcSession != nil && self.localRpcSession?.isRunning == false)
                        if match {
                            self.localRpcSession = nil
                            self.state = .stopped
                        }
                        self.lock.unlock()
                        if match {
                            self.onLocalRpcStateChange?(.stopped, false)
                        }
                    }
                )
                _ = try sess.waitUntilReady(timeout: 15.0)
                self.lock.lock()
                self.localRpcSession = sess
                self.localRpcHttpEnabled = prefs.gapHttpEnabled
                self.operatorApiKey = ephemOpKey
                self.state = .runningManaged
                self.lock.unlock()
                DispatchQueue.main.async {
                    self.onLocalRpcStateChange?(.runningManaged, prefs.gapHttpEnabled)
                }
                sess.call(method: method, params: params, timeout: timeout, completion: completion)
            } catch {
                DispatchQueue.main.async {
                    self.state = .stopped
                    self.onLocalRpcStateChange?(.stopped, false)
                    completion(.failure(error))
                }
            }
        }
    }

    func start(
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        onLog: @escaping (String) -> Void,
        completion: @escaping (Result<State, Error>) -> Void
    ) {
        if Self.shouldUseLocalRpc(prefs: prefs) {
            callLocalRpc(
                method: "status",
                params: [:],
                prefs: prefs,
                secrets: secrets,
                timeout: 15.0,
                onLog: onLog
            ) { result in
                switch result {
                case .success:
                    completion(.success(.runningManaged))
                case .failure(let err):
                    completion(.failure(err))
                }
            }
            return
        }
        let baseUrl = GapGatewayClient.normalizedBaseURL(prefs.gapGatewayUrl)

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }

            if self.isManagedRunning {
                DispatchQueue.main.async {
                    self.state = .runningManaged
                    completion(.success(.runningManaged))
                }
                return
            }

            if Self.probeGatewayHealth(baseURL: baseUrl, timeoutSec: 0.55) {
                DispatchQueue.main.async {
                    self.state = .runningExternal
                    completion(.success(.runningExternal))
                }
                return
            }

            guard let binPath = Self.resolveBinaryPath() else {
                DispatchQueue.main.async {
                    self.state = .stopped
                    completion(.failure(SidecarError.binaryNotFound))
                }
                return
            }

            let ephemOpKey = Self.generateOperatorApiKeyHex()
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: binPath)
            proc.arguments = Self.buildServeArgs(prefs: prefs)
            // Pass secrets ONLY via child process environment — never on CLI argv.
            proc.environment = Self.childEnvironment(secrets: secrets, operatorApiKey: ephemOpKey)

            let outP = Pipe()
            let errP = Pipe()
            proc.standardOutput = outP
            proc.standardError = errP
            proc.standardInput = FileHandle.nullDevice

            self.lock.lock()
            self.activeLogTail.removeAll()
            self.operatorApiKey = ephemOpKey
            self.lock.unlock()

            let handleData: (Data) -> Void = { [weak self] data in
                guard !data.isEmpty, let txt = String(data: data, encoding: .utf8) else { return }
                let lines = txt.split(whereSeparator: \.isNewline).map(String.init)
                if let self {
                    self.lock.lock()
                    self.activeLogTail.append(contentsOf: lines)
                    if self.activeLogTail.count > 24 {
                        self.activeLogTail.removeFirst(self.activeLogTail.count - 24)
                    }
                    self.lock.unlock()
                }
                let trimmed = txt.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    DispatchQueue.main.async { onLog(trimmed) }
                }
            }
            outP.fileHandleForReading.readabilityHandler = { fh in handleData(fh.availableData) }
            errP.fileHandleForReading.readabilityHandler = { fh in handleData(fh.availableData) }

            proc.terminationHandler = { [weak self] endedProc in
                outP.fileHandleForReading.readabilityHandler = nil
                errP.fileHandleForReading.readabilityHandler = nil
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.lock.lock()
                    if self.process === endedProc {
                        self.process = nil
                        self.outPipe = nil
                        self.errPipe = nil
                        self.state = .stopped
                    }
                    self.lock.unlock()
                }
            }

            do {
                DispatchQueue.main.async { self.state = .starting }
                try proc.run()
                self.lock.lock()
                self.process = proc
                self.outPipe = outP
                self.errPipe = errP
                self.lock.unlock()
            } catch {
                DispatchQueue.main.async {
                    self.state = .stopped
                    completion(.failure(SidecarError.launchFailed(error.localizedDescription)))
                }
                return
            }

            let deadline = Date().addingTimeInterval(4.5)
            while Date() < deadline {
                if !proc.isRunning {
                    self.lock.lock()
                    let tail = self.activeLogTail.suffix(6).joined(separator: "\n")
                    self.lock.unlock()
                    let msg = tail.isEmpty ? "exit code \(proc.terminationStatus)" : tail
                    DispatchQueue.main.async {
                        self.state = .stopped
                        completion(.failure(SidecarError.launchFailed(msg)))
                    }
                    return
                }
                if Self.probeGatewayHealth(baseURL: baseUrl, timeoutSec: 0.45) {
                    DispatchQueue.main.async {
                        self.state = .runningManaged
                        completion(.success(.runningManaged))
                    }
                    return
                }
                Thread.sleep(forTimeInterval: 0.15)
            }

            self.lock.lock()
            let tail = self.activeLogTail.suffix(4).joined(separator: "\n")
            self.lock.unlock()
            DispatchQueue.main.async {
                self.state = proc.isRunning ? .starting : .stopped
                completion(.failure(SidecarError.startupTimeout(tail.isEmpty ? baseUrl : tail)))
            }
        }
    }

    func stop() {
        lock.lock()
        let rpc = localRpcSession
        let proc = process
        let op = outPipe
        let ep = errPipe
        localRpcSession = nil
        localRpcHttpEnabled = false
        process = nil
        outPipe = nil
        errPipe = nil
        operatorApiKey = nil
        state = .stopped
        lock.unlock()

        rpc?.close()
        op?.fileHandleForReading.readabilityHandler = nil
        ep?.fileHandleForReading.readabilityHandler = nil

        guard let proc else { return }
        if proc.isRunning {
            let pid = proc.processIdentifier
            proc.terminate()
            let deadline = Date().addingTimeInterval(0.8)
            while proc.isRunning && Date() < deadline {
                Thread.sleep(forTimeInterval: 0.04)
            }
            if proc.isRunning && pid > 0 {
                _ = Darwin.kill(pid, SIGKILL)
            }
        }
    }

    func restart(
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        onLog: @escaping (String) -> Void,
        completion: @escaping (Result<State, Error>) -> Void
    ) {
        stop()
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 0.18) { [weak self] in
            self?.start(prefs: prefs, secrets: secrets, onLog: onLog, completion: completion)
        }
    }

    private static func runCliProbe(
        args: [String],
        secrets: GapSecretStore.Secrets,
        completion: @escaping (Result<String, Error>) -> Void
    ) {
        DispatchQueue.global(qos: .userInitiated).async {
            guard let binPath = resolveBinaryPath() else {
                DispatchQueue.main.async {
                    completion(.failure(SidecarError.binaryNotFound))
                }
                return
            }
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: binPath)
            proc.arguments = args
            proc.environment = childEnvironment(secrets: secrets, operatorApiKey: nil)
            let outPipe = Pipe()
            let errPipe = Pipe()
            proc.standardOutput = outPipe
            proc.standardError = errPipe
            proc.standardInput = FileHandle.nullDevice

            do {
                try proc.run()
            } catch {
                DispatchQueue.main.async {
                    completion(.failure(SidecarError.launchFailed(error.localizedDescription)))
                }
                return
            }
            proc.waitUntilExit()
            let outStr = String(data: outPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let errStr = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            DispatchQueue.main.async {
                if proc.terminationStatus == 0 {
                    completion(.success(outStr.isEmpty ? "{\"ok\":true}" : outStr))
                } else {
                    completion(.failure(SidecarError.probeFailed(errStr.isEmpty ? outStr : errStr)))
                }
            }
        }
    }

    static func testLlmDirect(
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        completion: @escaping (Result<String, Error>) -> Void
    ) {
        let llmProv = GapLlmProviderPreset.canonicalId(prefs.gapLlmProvider)
        guard llmProv != "disabled" else {
            DispatchQueue.main.async {
                completion(.failure(SidecarError.probeFailed("Hãy chọn LLM Provider khác Off.")))
            }
            return
        }
        var args = ["agent", "test-llm", "--llm-provider", llmProv]
        let ep = prefs.gapLlmEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        if !ep.isEmpty { args += ["--llm-endpoint", ep] }
        let mdl = prefs.gapLlmModel.trimmingCharacters(in: .whitespacesAndNewlines)
        if !mdl.isEmpty { args += ["--llm-model", mdl] }
        let kenv = prefs.gapLlmApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
        if !kenv.isEmpty { args += ["--llm-key-env", kenv] }
        runCliProbe(args: args, secrets: secrets, completion: completion)
    }

    static func testS1Direct(
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        completion: @escaping (Result<String, Error>) -> Void
    ) {
        let s1Preset = GapS1ProviderPreset.preset(for: prefs.gapS1Provider)
        var args = ["agent", "test-s1", "--s1-provider", s1Preset.id]
        let ep = prefs.gapS1Endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        if s1Preset.needsEndpoint {
            let effEp = (!ep.isEmpty && ep != "https://") ? ep : s1Preset.defaultEndpoint
            if !effEp.isEmpty { args += ["--s1-endpoint", effEp] }
        }
        let mdl = prefs.gapS1Model.trimmingCharacters(in: .whitespacesAndNewlines)
        if !mdl.isEmpty { args += ["--s1-model", mdl] }
        let kenv = prefs.gapS1ApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
        if s1Preset.showsAuthFields && !kenv.isEmpty { args += ["--s1-key-env", kenv] }
        runCliProbe(args: args, secrets: secrets, completion: completion)
    }
}

// MARK: - Native Rust ADB Helper (`pixel-mirror-gap` CLI + GAP GraphQL Control-Plane)

enum NativeAdbHelper {
    enum ConnectTransport: String, Sendable {
        case tls = "tls"
        case tcp = "tcp"
        case auto = "auto"
    }

    static let pairCodeEnvKey = "OMNI_CUTE_PAIR_CODE"
    private static let maxOutputBytes = 2 * 1024 * 1024

    static var binaryPath: String? {
        GapSidecarManager.resolveBinaryPath()
    }

    static var isAvailable: Bool {
        binaryPath != nil
    }

    static func redactSecret(_ text: String, secret: String) -> String {
        let trimmed = secret.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return text }
        return text.replacingOccurrences(of: trimmed, with: "<REDACTED>")
    }

    static func buildPairCommand(addr: String) -> (args: [String], codeEnvKey: String) {
        let cleanAddr = addr.trimmingCharacters(in: .whitespacesAndNewlines)
        // SECURITY: NEVER pass pairing code in argv; ALWAYS pass via OMNI_CUTE_PAIR_CODE env var.
        return (["adb", "pair", "--addr", cleanAddr, "--code-env", pairCodeEnvKey, "--json"], pairCodeEnvKey)
    }

    static func buildConnectArgs(
        addr: String,
        transport: ConnectTransport = .tls,
        enableTcpip5555: Bool = true
    ) -> [String] {
        let cleanAddr = addr.trimmingCharacters(in: .whitespacesAndNewlines)
        var args = ["adb", "connect", "--addr", cleanAddr, "--\(transport.rawValue)"]
        if enableTcpip5555 {
            args.append("--tcpip5555")
        }
        args.append("--json")
        return args
    }

    struct HelperExecResult {
        let status: Int32
        let stdout: Data
        let stderr: Data
        let timedOut: Bool

        var stdoutString: String {
            String(data: stdout, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        }

        var stderrString: String {
            String(data: stderr, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        }
    }

    private final class ReaderStopFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var _stopped = false

        var stopped: Bool {
            lock.lock()
            let v = _stopped
            lock.unlock()
            return v
        }

        func stop() {
            lock.lock()
            _stopped = true
            lock.unlock()
        }
    }

    private final class PipeBufferBox: @unchecked Sendable {
        var data = Data()
    }

    private static func readFdBounded(
        fd: Int32,
        into box: PipeBufferBox,
        stopFlag: ReaderStopFlag,
        hardDeadline: Date,
        maxBytes: Int
    ) {
        guard fd >= 0 else { return }
        var tmp = [UInt8](repeating: 0, count: 8192)
        var pfd = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        while true {
            pfd.revents = 0
            let pr = poll(&pfd, 1, 25)
            if pr > 0 {
                if (pfd.revents & Int16(POLLIN | POLLHUP)) != 0 {
                    let n = Darwin.read(fd, &tmp, tmp.count)
                    if n > 0 {
                        if box.data.count < maxBytes {
                            let take = min(n, maxBytes - box.data.count)
                            box.data.append(contentsOf: tmp[0..<take])
                        }
                        continue
                    } else if n == 0 {
                        break // Clean EOF
                    } else if errno == EINTR || errno == EAGAIN {
                        continue
                    } else {
                        break
                    }
                }
                if (pfd.revents & Int16(POLLERR | POLLNVAL)) != 0 {
                    break
                }
            } else if pr < 0 {
                if errno == EINTR { continue }
                break
            }
            if stopFlag.stopped || Date() >= hardDeadline {
                break
            }
        }
    }

    static func runProcessBounded(
        executablePath: String,
        arguments: [String],
        extraEnv: [String: String] = [:],
        timeoutMs: Int
    ) -> HelperExecResult {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executablePath)
        process.arguments = arguments

        var env = ProcessInfo.processInfo.environment
        let currentPath = env["PATH"] ?? ""
        env["PATH"] = runtimePATHPrefix + currentPath
        env.removeValue(forKey: pairCodeEnvKey)
        for (k, v) in extraEnv {
            env[k] = v
        }
        process.environment = env

        let outPipe = Pipe()
        let errPipe = Pipe()
        process.standardOutput = outPipe
        process.standardError = errPipe
        process.standardInput = FileHandle.nullDevice

        let outReadHandle = outPipe.fileHandleForReading
        let errReadHandle = errPipe.fileHandleForReading
        let outWriteHandle = outPipe.fileHandleForWriting
        let errWriteHandle = errPipe.fileHandleForWriting

        let exitSem = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in
            exitSem.signal()
        }

        do {
            try process.run()
        } catch {
            try? outWriteHandle.close()
            try? errWriteHandle.close()
            try? outReadHandle.close()
            try? errReadHandle.close()
            return HelperExecResult(
                status: 127,
                stdout: Data(),
                stderr: Data(error.localizedDescription.utf8),
                timedOut: false
            )
        }

        // Close parent write ends immediately so EOF reaches our dedicated readers deterministically.
        try? outWriteHandle.close()
        try? errWriteHandle.close()

        let clampedTimeoutMs = max(200, timeoutMs)
        let stopFlag = ReaderStopFlag()
        let outBox = PipeBufferBox()
        let errBox = PipeBufferBox()
        let outFd = outReadHandle.fileDescriptor
        let errFd = errReadHandle.fileDescriptor
        let hardDeadline = Date().addingTimeInterval(Double(clampedTimeoutMs) / 1000.0 + 1.0)
        let ioGroup = DispatchGroup()

        ioGroup.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            readFdBounded(fd: outFd, into: outBox, stopFlag: stopFlag, hardDeadline: hardDeadline, maxBytes: maxOutputBytes)
            ioGroup.leave()
        }
        ioGroup.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            readFdBounded(fd: errFd, into: errBox, stopFlag: stopFlag, hardDeadline: hardDeadline, maxBytes: maxOutputBytes)
            ioGroup.leave()
        }

        let timedOut: Bool
        let deadline = DispatchTime.now() + .milliseconds(clampedTimeoutMs)
        if exitSem.wait(timeout: deadline) == .timedOut {
            timedOut = true
            if process.isRunning {
                process.terminate()
                if exitSem.wait(timeout: .now() + .milliseconds(300)) == .timedOut && process.isRunning {
                    _ = Darwin.kill(process.processIdentifier, SIGKILL)
                    _ = exitSem.wait(timeout: .now() + .milliseconds(300))
                }
            }
            stopFlag.stop()
        } else {
            timedOut = false
            // Allow deterministic EOF drain; if an orphaned grandchild keeps the pipe open, bound wait to 250ms.
            if ioGroup.wait(timeout: .now() + .milliseconds(250)) == .timedOut {
                stopFlag.stop()
            }
        }

        // Single-owner barrier: both reader threads strictly finish before closing FDs or reading buffers.
        ioGroup.wait()
        try? outReadHandle.close()
        try? errReadHandle.close()

        return HelperExecResult(
            status: timedOut ? 124 : process.terminationStatus,
            stdout: outBox.data,
            stderr: errBox.data,
            timedOut: timedOut
        )
    }

    private static func runHelper(
        arguments: [String],
        extraEnv: [String: String] = [:],
        timeoutMs: Int
    ) -> HelperExecResult? {
        guard let binPath = binaryPath else { return nil }
        return runProcessBounded(
            executablePath: binPath,
            arguments: arguments,
            extraEnv: extraEnv,
            timeoutMs: timeoutMs
        )
    }

    static func extractJsonPayloadData(from raw: Data) -> Data? {
        guard !raw.isEmpty else { return nil }
        if (try? JSONSerialization.jsonObject(with: raw, options: [])) != nil {
            return raw
        }
        guard let text = String(data: raw, encoding: .utf8) else { return nil }
        for line in text.split(whereSeparator: \.isNewline).reversed() {
            let trimmed = String(line).trimmingCharacters(in: .whitespacesAndNewlines)
            guard (trimmed.hasPrefix("{") && trimmed.hasSuffix("}"))
                || (trimmed.hasPrefix("[") && trimmed.hasSuffix("]")) else { continue }
            let d = Data(trimmed.utf8)
            if (try? JSONSerialization.jsonObject(with: d, options: [])) != nil {
                return d
            }
        }
        if let first = text.firstIndex(of: "{"), let last = text.lastIndex(of: "}"), first < last {
            let slice = Data(String(text[first...last]).utf8)
            if (try? JSONSerialization.jsonObject(with: slice, options: [])) != nil {
                return slice
            }
        }
        return nil
    }

    private static func uint64Value(_ raw: Any?) -> UInt64 {
        if let u = raw as? UInt64 { return u }
        if let i = raw as? Int, i >= 0 { return UInt64(i) }
        if let n = raw as? NSNumber {
            let v = n.int64Value
            return v >= 0 ? UInt64(v) : 0
        }
        return 0
    }

    private static func nonEmptyString(_ raw: Any?) -> String? {
        guard let s = raw as? String else { return nil }
        let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    // MARK: - Structured JSON Parsers (CLI & GraphQL)

    static func parsePairJson(_ data: Data, fallbackAddr: String = "") -> NativeAdbPairResult? {
        guard let jsonData = extractJsonPayloadData(from: data),
              let obj = try? JSONSerialization.jsonObject(with: jsonData, options: []) as? [String: Any],
              let ok = obj["ok"] as? Bool else {
            return nil
        }
        let addr = nonEmptyString(obj["addr"]) ?? fallbackAddr
        let guid = nonEmptyString(obj["deviceGuid"] ?? obj["peerGuid"])
        let latency = uint64Value(obj["latencyMs"])
        let err = nonEmptyString(obj["error"] ?? obj["message"])
        return NativeAdbPairResult(
            ok: ok,
            addr: addr,
            deviceGuid: guid,
            latencyMs: latency,
            error: ok ? nil : err
        )
    }

    static func parseConnectJson(_ data: Data, fallbackAddr: String = "") -> NativeAdbConnectResult? {
        guard let jsonData = extractJsonPayloadData(from: data),
              let obj = try? JSONSerialization.jsonObject(with: jsonData, options: []) as? [String: Any],
              let ok = obj["ok"] as? Bool else {
            return nil
        }
        let addr = nonEmptyString(obj["addr"]) ?? fallbackAddr
        let transport = nonEmptyString(obj["transport"]) ?? "tls"
        let model = nonEmptyString(obj["model"])
        let serial = nonEmptyString(obj["serial"])
        let tcpip5555 = (obj["tcpip5555"] as? Bool) ?? false
        let latency = uint64Value(obj["latencyMs"])
        let err = nonEmptyString(obj["error"] ?? obj["message"])
        return NativeAdbConnectResult(
            ok: ok,
            addr: addr,
            transport: transport,
            model: model,
            serial: serial,
            tcpip5555: tcpip5555,
            latencyMs: latency,
            error: ok ? nil : err
        )
    }

    static func parseTakeoverJson(_ data: Data) -> NativeAdbTakeoverResult? {
        guard let jsonData = extractJsonPayloadData(from: data),
              let root = try? JSONSerialization.jsonObject(with: jsonData, options: []) as? [String: Any] else {
            return nil
        }
        let obj: [String: Any]
        if root["data"] != nil || root["errors"] != nil {
            guard let gData = root["data"] as? [String: Any],
                  let receipt = gData["adbTakeoverServer"] as? [String: Any] else {
                return nil
            }
            obj = receipt
        } else {
            guard root["ok"] != nil else { return nil }
            obj = root
        }
        guard let ok = obj["ok"] as? Bool else { return nil }
        let prev = nonEmptyString(obj["previousOwner"]) ?? "unknown"
        let owner = nonEmptyString(obj["owner"] ?? obj["currentOwner"]) ?? (ok ? "omni_rust" : "unknown")
        let tcpEndpoint = nonEmptyString(obj["tcpEndpoint"])
        let bound = (obj["tcp5037Bound"] as? Bool) ?? (ok && (tcpEndpoint != nil || owner.lowercased().contains("omni")))
        let auditHash = nonEmptyString(obj["auditHash"])
        let err = ok ? nil : (nonEmptyString(obj["error"] ?? obj["message"]))
        return NativeAdbTakeoverResult(
            ok: ok,
            previousOwner: prev,
            owner: owner,
            tcp5037Bound: bound,
            auditHash: auditHash,
            error: err
        )
    }

    static func parseDevicesOutput(_ data: Data) -> [NativeAdbDeviceInfo]? {
        if let jsonData = extractJsonPayloadData(from: data),
           let parsed = try? JSONSerialization.jsonObject(with: jsonData, options: []) {
            let items: [[String: Any]]?
            if let arr = parsed as? [[String: Any]] {
                items = arr
            } else if let obj = parsed as? [String: Any], let arr = obj["devices"] as? [[String: Any]] {
                items = arr
            } else {
                items = nil
            }
            if let items {
                return items.compactMap { dict in
                    let serial = nonEmptyString(dict["serial"] ?? dict["id"]) ?? ""
                    let addr = nonEmptyString(dict["addr"] ?? dict["target"] ?? dict["endpoint"]) ?? serial
                    guard !serial.isEmpty || !addr.isEmpty else { return nil }
                    let state = nonEmptyString(dict["state"]) ?? ((dict["online"] as? Bool) == false ? "offline" : "device")
                    let model = nonEmptyString(dict["model"]) ?? ""
                    let transport = nonEmptyString(dict["transport"] ?? dict["kind"]) ?? ""
                    var ip = nonEmptyString(dict["ip"]) ?? ""
                    var port = (dict["port"] as? NSNumber)?.intValue ?? 0
                    if let hp = splitHostPort(addr) {
                        if ip.isEmpty { ip = hp.host }
                        if port == 0 { port = hp.port }
                    }
                    return NativeAdbDeviceInfo(
                        serial: serial,
                        addr: addr,
                        state: state,
                        model: model,
                        transport: transport,
                        ip: ip,
                        port: port
                    )
                }
            }
        }

        guard let text = String(data: data, encoding: .utf8) else { return nil }
        var out: [NativeAdbDeviceInfo] = []
        for rawLine in text.split(whereSeparator: \.isNewline) {
            let line = String(rawLine).trimmingCharacters(in: .whitespacesAndNewlines)
            if line.isEmpty || line.hasPrefix("List of devices") || line.hasPrefix("*") { continue }
            let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
            guard fields.count >= 2 else { continue }
            let id = fields[0]
            let state = fields[1]
            var model = ""
            for f in fields.dropFirst(2) where f.hasPrefix("model:") {
                model = String(f.dropFirst(6)).replacingOccurrences(of: "_", with: " ")
            }
            let hp = splitHostPort(id)
            let transport: String
            if id.hasPrefix("adb-") {
                transport = "tls"
            } else if let hp {
                transport = hp.port == 5555 ? "tcp" : "tls"
            } else {
                transport = "usb"
            }
            out.append(NativeAdbDeviceInfo(
                serial: id.hasPrefix("adb-") ? (extractSerialFromMDNSName(id) ?? id) : (hp == nil ? id : ""),
                addr: id,
                state: state,
                model: model,
                transport: transport,
                ip: hp?.host ?? "",
                port: hp?.port ?? 0
            ))
        }
        return out
    }

    // MARK: - Native CLI Operations

    static func pair(addr: String, code: String, timeoutMs: Int = 15_000) -> NativeAdbPairResult {
        let cleanAddr = addr.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanCode = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanAddr.isEmpty, !cleanCode.isEmpty else {
            return NativeAdbPairResult(
                ok: false,
                addr: cleanAddr,
                deviceGuid: nil,
                latencyMs: 0,
                error: "Địa chỉ hoặc mã ghép nối trống."
            )
        }
        let cmd = buildPairCommand(addr: cleanAddr)
        guard let res = runHelper(
            arguments: cmd.args,
            extraEnv: [cmd.codeEnvKey: cleanCode],
            timeoutMs: timeoutMs
        ) else {
            return NativeAdbPairResult(
                ok: false,
                addr: cleanAddr,
                deviceGuid: nil,
                latencyMs: 0,
                error: "Không tìm thấy helper Native Rust ADB (pixel-mirror-gap)."
            )
        }
        if let parsed = parsePairJson(res.stdout, fallbackAddr: cleanAddr) {
            let safeErr = parsed.error.map { redactSecret($0, secret: cleanCode) }
            return NativeAdbPairResult(
                ok: parsed.ok,
                addr: parsed.addr,
                deviceGuid: parsed.deviceGuid,
                latencyMs: parsed.latencyMs,
                error: safeErr
            )
        }
        let rawErr: String
        if res.timedOut {
            rawErr = "Hết thời gian chờ ghép nối Native Rust ADB (\(timeoutMs)ms)."
        } else if !res.stderrString.isEmpty {
            rawErr = res.stderrString
        } else if !res.stdoutString.isEmpty {
            rawErr = res.stdoutString
        } else {
            rawErr = "Native Rust ADB pair trả về mã \(res.status)."
        }
        return NativeAdbPairResult(
            ok: false,
            addr: cleanAddr,
            deviceGuid: nil,
            latencyMs: 0,
            error: redactSecret(rawErr, secret: cleanCode)
        )
    }

    static func connect(
        addr: String,
        transport: ConnectTransport = .tls,
        enableTcpip5555: Bool = true,
        timeoutMs: Int = 12_000
    ) -> NativeAdbConnectResult {
        let cleanAddr = addr.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanAddr.isEmpty else {
            return NativeAdbConnectResult(
                ok: false,
                addr: "",
                transport: transport.rawValue,
                model: nil,
                serial: nil,
                tcpip5555: false,
                latencyMs: 0,
                error: "Địa chỉ kết nối ADB trống."
            )
        }
        let args = buildConnectArgs(addr: cleanAddr, transport: transport, enableTcpip5555: enableTcpip5555)
        guard let res = runHelper(arguments: args, timeoutMs: timeoutMs) else {
            return NativeAdbConnectResult(
                ok: false,
                addr: cleanAddr,
                transport: transport.rawValue,
                model: nil,
                serial: nil,
                tcpip5555: false,
                latencyMs: 0,
                error: "Không tìm thấy helper Native Rust ADB (pixel-mirror-gap)."
            )
        }
        if let parsed = parseConnectJson(res.stdout, fallbackAddr: cleanAddr) {
            return parsed
        }
        let errText = res.timedOut
            ? "Hết thời gian chờ kết nối ADB (\(timeoutMs)ms)."
            : (!res.stderrString.isEmpty ? res.stderrString : (!res.stdoutString.isEmpty ? res.stdoutString : "Native Rust ADB connect trả về mã \(res.status)."))
        return NativeAdbConnectResult(
            ok: false,
            addr: cleanAddr,
            transport: transport.rawValue,
            model: nil,
            serial: nil,
            tcpip5555: false,
            latencyMs: 0,
            error: errText
        )
    }

    static func listDevices(timeoutMs: Int = 5_000) -> [NativeAdbDeviceInfo]? {
        guard let res = runHelper(arguments: ["adb", "devices", "--json"], timeoutMs: timeoutMs),
              res.status == 0 else {
            return nil
        }
        return parseDevicesOutput(res.stdout)
    }

    static func execShell(
        serial: String,
        command: String,
        timeoutMs: Int = 6_000
    ) -> (status: Int32, stdout: String, stderr: String)? {
        let cleanSerial = serial.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanSerial.isEmpty, !command.isEmpty else { return nil }
        guard let res = runHelper(
            arguments: ["adb", "shell", "--serial", cleanSerial, "--", command],
            timeoutMs: timeoutMs
        ) else {
            return nil
        }
        return (res.status, res.stdoutString, res.stderrString)
    }

    static func queryDeviceProps(serial: String, timeoutMs: Int = 5_000) -> DeviceDetails? {
        // Pure read-only commands with zero shell metacharacters — passes Cedar Strict + M20 hygiene.
        guard let propRes = execShell(serial: serial, command: "getprop", timeoutMs: timeoutMs),
              propRes.status == 0, !propRes.stdout.isEmpty else {
            return nil
        }
        let ipRes = execShell(serial: serial, command: "ip addr show", timeoutMs: min(3_000, timeoutMs))
        let ipOut = (ipRes?.status == 0) ? (ipRes?.stdout ?? "") : ""
        return parseGetpropAndIpOutput(getpropOut: propRes.stdout, ipOut: ipOut)
    }

    static func serverStatusCLI(timeoutMs: Int = 4_000) -> AdbControlPlaneSnapshot {
        guard let res = runHelper(arguments: ["adb-server", "status", "--json"], timeoutMs: timeoutMs) else {
            var snap = AdbControlPlaneSnapshot.initialPlaceholder
            snap.error = "Không tìm thấy helper pixel-mirror-gap."
            return snap
        }
        if let jsonData = extractJsonPayloadData(from: res.stdout),
           let parsed = AdbControlPlaneSnapshot.fromCliJsonData(jsonData) {
            return parsed
        }
        var snap = AdbControlPlaneSnapshot.initialPlaceholder
        snap.error = res.timedOut
            ? "Hết thời gian kiểm tra ADB Control-Plane."
            : (!res.stderrString.isEmpty ? res.stderrString : "Không đọc được trạng thái ADB Control-Plane.")
        return snap
    }

    static func serverTakeoverCLI(approved: Bool, timeoutMs: Int = 8_000) -> NativeAdbTakeoverResult {
        // Fail-closed guard: NEVER execute takeover without explicit user approval.
        guard approved else {
            return NativeAdbTakeoverResult(
                ok: false,
                previousOwner: "unknown",
                owner: "unknown",
                tcp5037Bound: false,
                auditHash: nil,
                error: "Takeover bị từ chối: cần xác nhận từ người dùng."
            )
        }
        guard let res = runHelper(
            arguments: ["adb-server", "takeover", "--approve", "--json"],
            timeoutMs: timeoutMs
        ) else {
            return NativeAdbTakeoverResult(
                ok: false,
                previousOwner: "unknown",
                owner: "unknown",
                tcp5037Bound: false,
                auditHash: nil,
                error: "Không tìm thấy helper Native Rust ADB (pixel-mirror-gap)."
            )
        }
        if let parsed = parseTakeoverJson(res.stdout) {
            return parsed
        }
        let errText = res.timedOut
            ? "Hết thời gian chờ chuyển quyền ADB :5037 (\(timeoutMs)ms)."
            : (!res.stderrString.isEmpty ? res.stderrString : (!res.stdoutString.isEmpty ? res.stdoutString : "Takeover trả về mã \(res.status)."))
        return NativeAdbTakeoverResult(
            ok: false,
            previousOwner: "unknown",
            owner: "unknown",
            tcp5037Bound: false,
            auditHash: nil,
            error: errText
        )
    }

    // MARK: - GAP GraphQL Control-Plane Helpers

    static let gqlControlPlaneCombinedQuery = """
    { adbControlPlaneStatus { owner tcpEndpoint udsEndpoint udsActive usbDirectCount tlsDeviceCount activeDevices realtimePkts bulkPkts blockedByPolicy safetyProfile bloom { checks prefilterHits replayRejects rotations generation } } adbLanes { laneId kind appId peerPid viaUds priority packetsHandled } adbBloomStats { checks prefilterHits replayRejects rotations generation } }
    """

    static let gqlAdbLanesQuery = """
    { adbLanes { laneId kind appId peerPid viaUds priority packetsHandled } }
    """

    static let gqlAdbBloomStatsQuery = """
    { adbBloomStats { checks prefilterHits replayRejects rotations generation } }
    """

    static let gqlTakeoverMutation = """
    mutation { adbTakeoverServer(approved: true) { ok previousOwner currentOwner tcpEndpoint udsEndpoint message auditHash } }
    """

    static func queryAdbControlPlaneStatus(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<AdbControlPlaneSnapshot, Error>) -> Void
    ) {
        GapGatewayClient.executeGraphQL(
            baseURL: baseURL,
            query: gqlControlPlaneCombinedQuery,
            safetyProfile: safetyProfile
        ) { result in
            switch result {
            case .success(let snap):
                guard (200...299).contains(snap.httpStatus),
                      let data = snap.bodyPrettyJson.data(using: .utf8),
                      let parsed = AdbControlPlaneSnapshot.fromGraphQLData(data) else {
                    completion(.failure(NSError(
                        domain: "NativeAdbHelper",
                        code: 10,
                        userInfo: [NSLocalizedDescriptionKey: "GAP GraphQL adbControlPlaneStatus HTTP \(snap.httpStatus)"]
                    )))
                    return
                }
                completion(.success(parsed))
            case .failure(let err):
                completion(.failure(err))
            }
        }
    }

    static func queryAdbLanes(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<[AdbLaneInfo], Error>) -> Void
    ) {
        GapGatewayClient.executeGraphQL(
            baseURL: baseURL,
            query: gqlAdbLanesQuery,
            safetyProfile: safetyProfile
        ) { result in
            switch result {
            case .success(let snap):
                guard (200...299).contains(snap.httpStatus),
                      let data = snap.bodyPrettyJson.data(using: .utf8),
                      let lanes = AdbControlPlaneSnapshot.parseLanes(fromGraphQLData: data) else {
                    completion(.failure(NSError(
                        domain: "NativeAdbHelper",
                        code: 11,
                        userInfo: [NSLocalizedDescriptionKey: "GAP GraphQL adbLanes HTTP \(snap.httpStatus)"]
                    )))
                    return
                }
                completion(.success(lanes))
            case .failure(let err):
                completion(.failure(err))
            }
        }
    }

    static func queryAdbBloomStats(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<AdbBloomStatsSnapshot, Error>) -> Void
    ) {
        GapGatewayClient.executeGraphQL(
            baseURL: baseURL,
            query: gqlAdbBloomStatsQuery,
            safetyProfile: safetyProfile
        ) { result in
            switch result {
            case .success(let snap):
                guard (200...299).contains(snap.httpStatus),
                      let data = snap.bodyPrettyJson.data(using: .utf8),
                      let stats = AdbControlPlaneSnapshot.parseBloomStats(fromGraphQLData: data) else {
                    completion(.failure(NSError(
                        domain: "NativeAdbHelper",
                        code: 12,
                        userInfo: [NSLocalizedDescriptionKey: "GAP GraphQL adbBloomStats HTTP \(snap.httpStatus)"]
                    )))
                    return
                }
                completion(.success(stats))
            case .failure(let err):
                completion(.failure(err))
            }
        }
    }

    static func mutateAdbTakeoverServer(
        baseURL: String,
        approved: Bool,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<NativeAdbTakeoverResult, Error>) -> Void
    ) {
        guard approved else {
            DispatchQueue.main.async {
                completion(.failure(NSError(
                    domain: "NativeAdbHelper",
                    code: 13,
                    userInfo: [NSLocalizedDescriptionKey: "Takeover bị từ chối: cần xác nhận từ người dùng."]
                )))
            }
            return
        }
        GapGatewayClient.executeGraphQL(
            baseURL: baseURL,
            query: gqlTakeoverMutation,
            safetyProfile: safetyProfile
        ) { result in
            switch result {
            case .success(let snap):
                guard (200...299).contains(snap.httpStatus),
                      let data = snap.bodyPrettyJson.data(using: .utf8),
                      let parsed = parseTakeoverJson(data) else {
                    let bodyText = snap.bodyPrettyJson
                    let msg = bodyText.contains("GAP_APPROVAL_REQUIRED")
                        ? "GAP ApprovalGate (IRREVERSIBLE) yêu cầu xác nhận — chuyển sang operator CLI fallback"
                        : "GAP GraphQL adbTakeoverServer HTTP \(snap.httpStatus)"
                    completion(.failure(NSError(
                        domain: "NativeAdbHelper",
                        code: bodyText.contains("GAP_APPROVAL_REQUIRED") ? 15 : 14,
                        userInfo: [NSLocalizedDescriptionKey: msg]
                    )))
                    return
                }
                completion(.success(parsed))
            case .failure(let err):
                completion(.failure(err))
            }
        }
    }

    static func fetchControlPlaneStatus(
        gatewayURL: String,
        safetyProfile: GapSafetyProfile,
        preferGraphQL: Bool,
        completion: @escaping (AdbControlPlaneSnapshot) -> Void
    ) {
        if preferGraphQL {
            queryAdbControlPlaneStatus(baseURL: gatewayURL, safetyProfile: safetyProfile) { res in
                switch res {
                case .success(let snap):
                    completion(snap)
                case .failure:
                    DispatchQueue.global(qos: .utility).async {
                        let cliSnap = serverStatusCLI()
                        DispatchQueue.main.async {
                            completion(cliSnap)
                        }
                    }
                }
            }
            return
        }
        DispatchQueue.global(qos: .utility).async {
            let cliSnap = serverStatusCLI()
            DispatchQueue.main.async {
                completion(cliSnap)
            }
        }
    }

    static func performTakeover(
        gatewayURL: String,
        safetyProfile: GapSafetyProfile,
        approved: Bool,
        preferGraphQL: Bool,
        completion: @escaping (NativeAdbTakeoverResult) -> Void
    ) {
        guard approved else {
            DispatchQueue.main.async {
                completion(NativeAdbTakeoverResult(
                    ok: false,
                    previousOwner: "unknown",
                    owner: "unknown",
                    tcp5037Bound: false,
                    auditHash: nil,
                    error: "Takeover bị từ chối: cần xác nhận từ người dùng."
                ))
            }
            return
        }
        if preferGraphQL {
            mutateAdbTakeoverServer(baseURL: gatewayURL, approved: true, safetyProfile: safetyProfile) { res in
                switch res {
                case .success(let receipt):
                    completion(receipt)
                case .failure:
                    DispatchQueue.global(qos: .userInitiated).async {
                        let cliRes = serverTakeoverCLI(approved: true)
                        DispatchQueue.main.async {
                            completion(cliRes)
                        }
                    }
                }
            }
            return
        }
        DispatchQueue.global(qos: .userInitiated).async {
            let cliRes = serverTakeoverCLI(approved: true)
            DispatchQueue.main.async {
                completion(cliRes)
            }
        }
    }
}
