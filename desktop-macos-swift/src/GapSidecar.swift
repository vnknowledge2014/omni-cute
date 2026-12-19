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

        init(llmApiKey: String = "", s1ApiKey: String = "", cloudRelayToken: String = "") {
            self.llmApiKey = llmApiKey
            self.s1ApiKey = s1ApiKey
            self.cloudRelayToken = cloudRelayToken
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.llmApiKey = (try c.decodeIfPresent(String.self, forKey: .llmApiKey) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            self.s1ApiKey = (try c.decodeIfPresent(String.self, forKey: .s1ApiKey) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            self.cloudRelayToken = (try c.decodeIfPresent(String.self, forKey: .cloudRelayToken) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        }

        var description: String {
            "Secrets(hasLlmKey=\(!llmApiKey.isEmpty), hasS1Key=\(!s1ApiKey.isEmpty), hasRelayToken=\(!cloudRelayToken.isEmpty))"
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
    private(set) var state: State = .stopped
    private var activeLogTail: [String] = []

    var isManagedRunning: Bool {
        lock.lock()
        defer { lock.unlock() }
        return process?.isRunning == true
    }

    static func resolveBinaryPath() -> String? {
        let fm = FileManager.default
        let candidates: [String] = [
            Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/pixel-mirror-gap").path,
            "/Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror",
            fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications/Omni-Cute Rust.app/Contents/MacOS/pixel-mirror").path,
            "/usr/local/bin/pixel-mirror",
            "/opt/homebrew/bin/pixel-mirror",
            fm.homeDirectoryForCurrentUser.appendingPathComponent(".cargo/bin/pixel-mirror").path
        ]
        for path in candidates where fm.isExecutableFile(atPath: path) {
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
            if !raw.isEmpty && fm.isExecutableFile(atPath: raw) {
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

    static func buildServeArgs(prefs: MirrorPreferences) -> [String] {
        let baseUrl = GapGatewayClient.normalizedBaseURL(prefs.gapGatewayUrl)
        let hostPort = parseHostPort(fromGatewayUrl: baseUrl)
        var args: [String] = [
            "agent", "serve",
            "--http", hostPort,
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

    private static func childEnvironment(secrets: GapSecretStore.Secrets) -> [String: String] {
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
        return env
    }

    func start(
        prefs: MirrorPreferences,
        secrets: GapSecretStore.Secrets,
        onLog: @escaping (String) -> Void,
        completion: @escaping (Result<State, Error>) -> Void
    ) {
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

            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: binPath)
            proc.arguments = Self.buildServeArgs(prefs: prefs)
            // Pass secrets ONLY via child process environment — never on CLI argv.
            proc.environment = Self.childEnvironment(secrets: secrets)

            let outP = Pipe()
            let errP = Pipe()
            proc.standardOutput = outP
            proc.standardError = errP
            proc.standardInput = FileHandle.nullDevice

            self.lock.lock()
            self.activeLogTail.removeAll()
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
        let proc = process
        let op = outPipe
        let ep = errPipe
        process = nil
        outPipe = nil
        errPipe = nil
        state = .stopped
        lock.unlock()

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
            proc.environment = childEnvironment(secrets: secrets)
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
