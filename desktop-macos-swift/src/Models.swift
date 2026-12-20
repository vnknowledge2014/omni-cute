import AppKit
import Darwin
import Foundation

private func resolveExecutable(_ name: String) -> String {
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    let candidates = [
        "\(home)/.local/bin/\(name)",
        "/opt/homebrew/bin/\(name)",
        "/usr/local/bin/\(name)",
        "/usr/bin/\(name)",
    ]
    for path in candidates where FileManager.default.isExecutableFile(atPath: path) {
        return path
    }
    return candidates[0]
}

let adbPath = resolveExecutable("adb")
let scrcpyPath = resolveExecutable("scrcpy")
let runtimePATHPrefix: String = {
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    return "\(home)/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:"
}()
let udpServerJarPath: String = {
    if let res = Bundle.main.resourceURL?.appendingPathComponent("udp-mirror-server.jar").path,
       FileManager.default.fileExists(atPath: res) {
        return res
    }
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    let omniPath = "\(home)/Applications/Omni-Cute.app/Contents/Resources/udp-mirror-server.jar"
    if FileManager.default.fileExists(atPath: omniPath) {
        return omniPath
    }
    return "\(home)/Applications/Pixel 3 XL.app/Contents/Resources/udp-mirror-server.jar"
}()
let alnumChars = Array("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789")

// MARK: - Models

enum ConnectionMode: String, Codable, Equatable, Sendable {
    case usb = "usb"
    case udp = "udp"
    case scrcpy = "scrcpy"

    var displayName: String {
        switch self {
        case .usb: return "Có dây (USB)"
        case .udp: return "Wi-Fi Mượt"
        case .scrcpy: return "Wi-Fi Đầy đủ"
        }
    }

    var iconName: String {
        switch self {
        case .usb: return "usb"
        case .udp: return "zap"
        case .scrcpy: return "wifi"
        }
    }
}

enum MirrorTransportMode: Sendable, Equatable {
    case udpWifi
    case usbLocalStream
    case tcpWifiLocalStream

    var connectionMode: ConnectionMode {
        switch self {
        case .usbLocalStream: return .usb
        case .udpWifi: return .udp
        case .tcpWifiLocalStream: return .scrcpy
        }
    }

    var isLocalStream: Bool {
        self != .udpWifi
    }

    var shortBadge: String {
        switch self {
        case .usbLocalStream: return "USB"
        case .udpWifi: return "UDP"
        case .tcpWifiLocalStream: return "TCP"
        }
    }

    var iconName: String {
        switch self {
        case .usbLocalStream: return "usb"
        case .udpWifi: return "zap"
        case .tcpWifiLocalStream: return "film"
        }
    }
}

enum AudioRoutingMode: Int, Codable, CaseIterable, Sendable {
    case sourceOnly = 0
    case syncBoth = 1
    case remoteOnly = 2

    var shortLabel: String {
        switch self {
        case .sourceOnly: return "Máy gốc"
        case .syncBoth: return "Đồng bộ 2 máy"
        case .remoteOnly: return "Chỉ Mac"
        }
    }
}

enum OrientationMode: Int, Codable, CaseIterable, Sendable {
    case followSource = 0
    case independentRemote = 1
    case forcePortrait = 2
    case forceLandscape = 3
    case forceReversePortrait = 4
    case forceReverseLandscape = 5

    var shortLabel: String {
        switch self {
        case .followSource: return "Theo gốc"
        case .independentRemote: return "Xoay độc lập"
        case .forcePortrait: return "Force Dọc"
        case .forceLandscape: return "Force Ngang"
        case .forceReversePortrait: return "Dọc ngược"
        case .forceReverseLandscape: return "Ngang ngược"
        }
    }
}

struct RemoteAudioStatus: Equatable, Sendable {
    var mediaMode: Int = 0
    var callMode: Int = 0
    var inCallDetected: Bool = false
    var micUplinkState: Int = 0
    var feedbackTripped: Bool = false
    var captureBackend: Int = 0
    var syncDelayMs: Int = 25
    var sourceRotation: Int = 0

    var backendLabel: String {
        switch captureBackend {
        case 1: return "Remote Submix"
        case 2: return "AudioPolicy Dup (A13+)"
        case 3: return "Voice Downlink"
        case 4: return "Voice Call"
        default: return "Chưa thu"
        }
    }

    var micStateLabel: String {
        switch micUplinkState {
        case 1: return "Mic uplink: Software Injector"
        case 2: return "Mic uplink: Bluetooth HFP"
        case 3: return "Android non-root: cần Bluetooth HFP cho mic cuộc gọi"
        default: return "Mic uplink: Tắt"
        }
    }
}

struct RemoteHapticEvent: Equatable, Sendable {
    var kind: Int
    var durationMs: Int
    var intensity: Int

    var isActive: Bool { kind > 0 }

    static func parse(payload8 payload: [UInt8]) -> RemoteHapticEvent? {
        guard payload.count >= 8 else { return nil }
        let rawKind = (UInt32(payload[0]) << 24)
            | (UInt32(payload[1]) << 16)
            | (UInt32(payload[2]) << 8)
            | UInt32(payload[3])
        let w2 = (UInt32(payload[4]) << 24)
            | (UInt32(payload[5]) << 16)
            | (UInt32(payload[6]) << 8)
            | UInt32(payload[7])
        let kind = Int(Int32(bitPattern: rawKind))
        let durationMs = Int(w2 & 0xFFFF)
        let intensity = Int((w2 >> 16) & 0xFF)
        return RemoteHapticEvent(kind: kind, durationMs: durationMs, intensity: intensity)
    }
}

struct RemoteDeviceHealth: Equatable, Sendable {
    var batteryPct: Int
    var isCharging: Bool
    var tempTenthsC: Int
    var wifiRssi: Int
    var signalLevel: Int
    var screenOn: Bool
    var keyguardLocked: Bool = false
    var secureScreen: Bool = false
    var interactive: Bool = true
    var androidSdk: Int
    var freeRamMb: Int

    var tempCelsius: Double { Double(tempTenthsC) / 10.0 }

    static func parse(payload12 payload: [UInt8]) -> RemoteDeviceHealth? {
        guard payload.count >= 12 else { return nil }
        let w0 = (UInt32(payload[0]) << 24)
            | (UInt32(payload[1]) << 16)
            | (UInt32(payload[2]) << 8)
            | UInt32(payload[3])
        let w1 = (UInt32(payload[4]) << 24)
            | (UInt32(payload[5]) << 16)
            | (UInt32(payload[6]) << 8)
            | UInt32(payload[7])
        let w2 = (UInt32(payload[8]) << 24)
            | (UInt32(payload[9]) << 16)
            | (UInt32(payload[10]) << 8)
            | UInt32(payload[11])

        let batteryPct = Int(w0 & 0xFF)
        let isCharging = ((w0 >> 8) & 0x01) != 0
        let tempTenthsC = Int(Int16(bitPattern: UInt16((w0 >> 16) & 0xFFFF)))

        let wifiRssi = Int(Int8(bitPattern: UInt8(w1 & 0xFF)))
        let signalLevel = Int((w1 >> 8) & 0x0F)
        let screenOn = ((w1 >> 12) & 0x01) != 0
        let keyguardLocked = ((w1 >> 13) & 0x01) != 0
        let secureScreen = ((w1 >> 14) & 0x01) != 0
        let interactive = ((w1 >> 15) & 0x01) != 0
        let androidSdk = Int((w1 >> 16) & 0xFF)
        let freeRamMb = Int(w2)

        return RemoteDeviceHealth(
            batteryPct: batteryPct,
            isCharging: isCharging,
            tempTenthsC: tempTenthsC,
            wifiRssi: wifiRssi,
            signalLevel: signalLevel,
            screenOn: screenOn,
            keyguardLocked: keyguardLocked,
            secureScreen: secureScreen,
            interactive: interactive,
            androidSdk: androidSdk,
            freeRamMb: freeRamMb
        )
    }
}

struct SecureUiNode: Codable, Equatable, Sendable {
    var id: Int = 0
    var k: String = ""
    var t: String = ""
    var h: String = ""
    var r: String = ""
    var f: Bool = false
    var c: Bool = false
    var e: Bool = false
    var ck: Bool = false
    var b: [Int] = [0, 0, 0, 0]

    var displayLabel: String {
        if !t.isEmpty { return t }
        if !h.isEmpty { return h }
        if !r.isEmpty { return r }
        return "#\(id)"
    }
}

struct SecureUiSnapshot: Codable, Equatable, Sendable {
    var secure: Bool = false
    var locked: Bool = false
    var pkg: String = ""
    var title: String = ""
    var w: Int = 1440
    var h: Int = 2960
    var seq: Int64 = 0
    var nodes: [SecureUiNode] = []
}

struct SavedDevice: Codable, Equatable, Sendable {
    var serial: String
    var model: String
    var androidVersion: String
    var hardware: String
    var lastIP: String
    var lastPort: Int
    var lastTransport: String
    var lastSeen: String
    var pairedVia: String
}

struct MirrorPreferences: Codable, Equatable, Sendable {
    var engine: String
    var turnScreenOff: Bool
    var smoothMode: Bool
    var alwaysOnTop: Bool
    var enableAudio: Bool
    var autoSyncClipboard: Bool

    // v4.0 Audio & Orientation & Transport preferences
    var mediaAudioMode: Int
    var callAudioMode: Int
    var audioSyncDelayMs: Int
    var micUplinkEnabled: Bool
    var preferBtHfp: Bool
    var orientationMode: Int
    var forceIgnoreAppOrient: Bool
    var remoteLocalRot: Int
    var usbUseScrcpyFallback: Bool
    var wifiFullUseScrcpy: Bool

    // v5.0 Aeron transport & LAN Multicast preferences
    var adaptiveBitrate: Bool
    var multicastEnabled: Bool
    var multicastGroup: String
    var multicastVideoPort: Int
    var multicastAudioPort: Int

    // v6.0 Omni-Cute Continuity & Audio preferences
    var keepSystemAudioOnSource: Bool
    var autoCopyOtp: Bool

    // v7.1 Dashboard Quality & Display Fit preferences (1:1 parity with Rust)
    var maxSize: Int
    var bitrateBps: Int
    var fitVmDisplay: Bool

    // v7.0 Codec, RS-FEC, VRR, Thermal, Relay, Fleet & GAP Agent preferences
    var videoCodecMode: Int
    var rsFecEnabled: Bool
    var vrrIdleEnabled: Bool
    var thermalCapTenthsC: Int
    var virtualDisplayPkg: String
    var relayTarget: String
    var cloudRelayUrl: String
    var fleetGridCols: Int
    var gapGatewayUrl: String
    var gapSafetyProfile: String
    var gapAutoStart: Bool
    var gapS1Provider: String
    var gapS1Endpoint: String
    var gapS1Model: String
    var gapS1ApiKeyEnv: String
    var gapLlmProvider: String
    var gapLlmEndpoint: String
    var gapLlmModel: String
    var gapLlmApiKeyEnv: String
    var gapBrowserCuaEnabled: Bool
    var gapBrowserCdpEndpoint: String
    var gapBrowserAllowedHosts: String
    var gapBrowserWebmcpEnabled: Bool
    var gapComputerCuaEnabled: Bool
    var gapComputerIsolation: String
    var gapComputerAllowedApps: String
    var gapCuaAllowScreenshots: Bool
    var gapCuaSetOfMark: Bool
    var gapCuaMaxActions: Int

    static let `default` = MirrorPreferences(
        engine: "udp",
        turnScreenOff: true,
        smoothMode: false,
        alwaysOnTop: true,
        enableAudio: true,
        autoSyncClipboard: true,
        mediaAudioMode: AudioRoutingMode.remoteOnly.rawValue,
        callAudioMode: AudioRoutingMode.sourceOnly.rawValue,
        audioSyncDelayMs: 25,
        micUplinkEnabled: false,
        preferBtHfp: false,
        orientationMode: OrientationMode.followSource.rawValue,
        forceIgnoreAppOrient: false,
        remoteLocalRot: 0,
        usbUseScrcpyFallback: false,
        wifiFullUseScrcpy: false,
        adaptiveBitrate: true,
        multicastEnabled: false,
        multicastGroup: "239.255.42.1",
        multicastVideoPort: 5600,
        multicastAudioPort: 5601,
        keepSystemAudioOnSource: false,
        autoCopyOtp: true,
        maxSize: 0,
        bitrateBps: 28_000_000,
        fitVmDisplay: true,
        videoCodecMode: VideoCodec.auto.rawValue,
        rsFecEnabled: true,
        vrrIdleEnabled: true,
        thermalCapTenthsC: 400,
        virtualDisplayPkg: "",
        relayTarget: "",
        cloudRelayUrl: "",
        fleetGridCols: 0,
        gapGatewayUrl: "http://127.0.0.1:5577",
        gapSafetyProfile: GapSafetyProfile.standard.rawValue,
        gapAutoStart: false,
        gapS1Provider: "disabled",
        gapS1Endpoint: "",
        gapS1Model: "",
        gapS1ApiKeyEnv: "",
        gapLlmProvider: "disabled",
        gapLlmEndpoint: "",
        gapLlmModel: "",
        gapLlmApiKeyEnv: "",
        gapBrowserCuaEnabled: false,
        gapBrowserCdpEndpoint: "ws://127.0.0.1:9222/devtools/browser",
        gapBrowserAllowedHosts: "",
        gapBrowserWebmcpEnabled: true,
        gapComputerCuaEnabled: false,
        gapComputerIsolation: "sandboxed",
        gapComputerAllowedApps: "Notes",
        gapCuaAllowScreenshots: false,
        gapCuaSetOfMark: false,
        gapCuaMaxActions: 100
    )

    init(
        engine: String,
        turnScreenOff: Bool,
        smoothMode: Bool,
        alwaysOnTop: Bool,
        enableAudio: Bool,
        autoSyncClipboard: Bool = true,
        mediaAudioMode: Int = AudioRoutingMode.remoteOnly.rawValue,
        callAudioMode: Int = AudioRoutingMode.sourceOnly.rawValue,
        audioSyncDelayMs: Int = 25,
        micUplinkEnabled: Bool = false,
        preferBtHfp: Bool = false,
        orientationMode: Int = OrientationMode.followSource.rawValue,
        forceIgnoreAppOrient: Bool = false,
        remoteLocalRot: Int = 0,
        usbUseScrcpyFallback: Bool = false,
        wifiFullUseScrcpy: Bool = false,
        adaptiveBitrate: Bool = true,
        multicastEnabled: Bool = false,
        multicastGroup: String = "239.255.42.1",
        multicastVideoPort: Int = 5600,
        multicastAudioPort: Int = 5601,
        keepSystemAudioOnSource: Bool = false,
        autoCopyOtp: Bool = true,
        maxSize: Int = 0,
        bitrateBps: Int = 28_000_000,
        fitVmDisplay: Bool = true,
        videoCodecMode: Int = VideoCodec.auto.rawValue,
        rsFecEnabled: Bool = true,
        vrrIdleEnabled: Bool = true,
        thermalCapTenthsC: Int = 400,
        virtualDisplayPkg: String = "",
        relayTarget: String = "",
        cloudRelayUrl: String = "",
        fleetGridCols: Int = 0,
        gapGatewayUrl: String = "http://127.0.0.1:5577",
        gapSafetyProfile: String = GapSafetyProfile.standard.rawValue,
        gapAutoStart: Bool = false,
        gapS1Provider: String = "disabled",
        gapS1Endpoint: String = "",
        gapS1Model: String = "",
        gapS1ApiKeyEnv: String = "",
        gapLlmProvider: String = "disabled",
        gapLlmEndpoint: String = "",
        gapLlmModel: String = "",
        gapLlmApiKeyEnv: String = "",
        gapBrowserCuaEnabled: Bool = false,
        gapBrowserCdpEndpoint: String = "ws://127.0.0.1:9222/devtools/browser",
        gapBrowserAllowedHosts: String = "",
        gapBrowserWebmcpEnabled: Bool = true,
        gapComputerCuaEnabled: Bool = false,
        gapComputerIsolation: String = "sandboxed",
        gapComputerAllowedApps: String = "Notes",
        gapCuaAllowScreenshots: Bool = false,
        gapCuaSetOfMark: Bool = false,
        gapCuaMaxActions: Int = 100
    ) {
        self.engine = engine
        self.turnScreenOff = turnScreenOff
        self.smoothMode = smoothMode
        self.alwaysOnTop = alwaysOnTop
        self.enableAudio = enableAudio
        self.autoSyncClipboard = autoSyncClipboard
        self.mediaAudioMode = max(0, min(2, mediaAudioMode))
        self.callAudioMode = max(0, min(2, callAudioMode))
        self.audioSyncDelayMs = max(0, min(150, audioSyncDelayMs))
        self.micUplinkEnabled = micUplinkEnabled
        self.preferBtHfp = preferBtHfp
        self.orientationMode = max(0, min(5, orientationMode))
        self.forceIgnoreAppOrient = forceIgnoreAppOrient
        self.remoteLocalRot = remoteLocalRot & 3
        self.usbUseScrcpyFallback = usbUseScrcpyFallback
        self.wifiFullUseScrcpy = wifiFullUseScrcpy
        self.adaptiveBitrate = adaptiveBitrate
        self.multicastEnabled = multicastEnabled
        let trimmedGroup = multicastGroup.trimmingCharacters(in: .whitespacesAndNewlines)
        self.multicastGroup = isValidMulticastIPv4(trimmedGroup) ? trimmedGroup : defaultMulticastGroup
        self.multicastVideoPort = (multicastVideoPort > 0 && multicastVideoPort <= 65535) ? multicastVideoPort : Int(defaultMulticastVideoPort)
        self.multicastAudioPort = (multicastAudioPort > 0 && multicastAudioPort <= 65535) ? multicastAudioPort : Int(defaultMulticastAudioPort)
        self.keepSystemAudioOnSource = keepSystemAudioOnSource
        self.autoCopyOtp = autoCopyOtp
        self.maxSize = max(0, maxSize)
        self.bitrateBps = bitrateBps > 0 ? max(2_000_000, min(50_000_000, bitrateBps)) : 28_000_000
        self.fitVmDisplay = fitVmDisplay
        self.videoCodecMode = max(0, min(3, videoCodecMode))
        self.rsFecEnabled = rsFecEnabled
        self.vrrIdleEnabled = vrrIdleEnabled
        self.thermalCapTenthsC = max(0, min(1000, thermalCapTenthsC))
        self.virtualDisplayPkg = virtualDisplayPkg.trimmingCharacters(in: .whitespacesAndNewlines)
        self.relayTarget = relayTarget.trimmingCharacters(in: .whitespacesAndNewlines)
        self.cloudRelayUrl = cloudRelayUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        self.fleetGridCols = max(0, min(4, fleetGridCols))
        let trimmedGap = gapGatewayUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapGatewayUrl = trimmedGap.isEmpty ? "http://127.0.0.1:5577" : trimmedGap
        self.gapSafetyProfile = (GapSafetyProfile(rawValue: gapSafetyProfile) ?? .standard).rawValue
        self.gapAutoStart = gapAutoStart
        let s1Trim = gapS1Provider.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1Provider = s1Trim.isEmpty ? "disabled" : s1Trim
        self.gapS1Endpoint = gapS1Endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1Model = gapS1Model.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1ApiKeyEnv = gapS1ApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
        let llmNorm = GapLlmProviderPreset.canonicalId(gapLlmProvider)
        self.gapLlmProvider = llmNorm
        self.gapLlmEndpoint = gapLlmEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapLlmModel = gapLlmModel.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapLlmApiKeyEnv = gapLlmApiKeyEnv.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserCuaEnabled = gapBrowserCuaEnabled
        let cdpTrim = gapBrowserCdpEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserCdpEndpoint = cdpTrim.isEmpty ? "ws://127.0.0.1:9222/devtools/browser" : cdpTrim
        self.gapBrowserAllowedHosts = gapBrowserAllowedHosts.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserWebmcpEnabled = gapBrowserWebmcpEnabled
        self.gapComputerCuaEnabled = gapComputerCuaEnabled
        let isoTrim = gapComputerIsolation.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapComputerIsolation = isoTrim.isEmpty ? "sandboxed" : isoTrim
        let appsTrim = gapComputerAllowedApps.trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapComputerAllowedApps = appsTrim.isEmpty ? "Notes" : appsTrim
        self.gapCuaAllowScreenshots = gapCuaAllowScreenshots
        self.gapCuaSetOfMark = gapCuaSetOfMark
        self.gapCuaMaxActions = max(1, min(10_000, gapCuaMaxActions))
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.engine = try c.decodeIfPresent(String.self, forKey: .engine) ?? "udp"
        self.turnScreenOff = try c.decodeIfPresent(Bool.self, forKey: .turnScreenOff) ?? true
        self.smoothMode = try c.decodeIfPresent(Bool.self, forKey: .smoothMode) ?? false
        self.alwaysOnTop = try c.decodeIfPresent(Bool.self, forKey: .alwaysOnTop) ?? true
        let decodedAudio = try c.decodeIfPresent(Bool.self, forKey: .enableAudio) ?? true
        self.enableAudio = decodedAudio
        self.autoSyncClipboard = try c.decodeIfPresent(Bool.self, forKey: .autoSyncClipboard) ?? true

        let defaultMedia = decodedAudio ? AudioRoutingMode.remoteOnly.rawValue : AudioRoutingMode.sourceOnly.rawValue
        let rawMedia = try c.decodeIfPresent(Int.self, forKey: .mediaAudioMode) ?? defaultMedia
        let rawCall = try c.decodeIfPresent(Int.self, forKey: .callAudioMode) ?? AudioRoutingMode.sourceOnly.rawValue
        let rawDelay = try c.decodeIfPresent(Int.self, forKey: .audioSyncDelayMs) ?? 25
        let rawOrient = try c.decodeIfPresent(Int.self, forKey: .orientationMode) ?? OrientationMode.followSource.rawValue
        let rawLocalRot = try c.decodeIfPresent(Int.self, forKey: .remoteLocalRot) ?? 0

        self.mediaAudioMode = max(0, min(2, rawMedia))
        self.callAudioMode = max(0, min(2, rawCall))
        self.audioSyncDelayMs = max(0, min(150, rawDelay))
        self.micUplinkEnabled = try c.decodeIfPresent(Bool.self, forKey: .micUplinkEnabled) ?? false
        self.preferBtHfp = try c.decodeIfPresent(Bool.self, forKey: .preferBtHfp) ?? false
        self.orientationMode = max(0, min(5, rawOrient))
        self.forceIgnoreAppOrient = try c.decodeIfPresent(Bool.self, forKey: .forceIgnoreAppOrient) ?? false
        self.remoteLocalRot = rawLocalRot & 3
        self.usbUseScrcpyFallback = try c.decodeIfPresent(Bool.self, forKey: .usbUseScrcpyFallback) ?? false
        self.wifiFullUseScrcpy = try c.decodeIfPresent(Bool.self, forKey: .wifiFullUseScrcpy) ?? false
        self.adaptiveBitrate = try c.decodeIfPresent(Bool.self, forKey: .adaptiveBitrate) ?? true
        self.multicastEnabled = try c.decodeIfPresent(Bool.self, forKey: .multicastEnabled) ?? false
        let rawGroup = (try c.decodeIfPresent(String.self, forKey: .multicastGroup) ?? defaultMulticastGroup)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.multicastGroup = isValidMulticastIPv4(rawGroup) ? rawGroup : defaultMulticastGroup
        let rawVidPort = try c.decodeIfPresent(Int.self, forKey: .multicastVideoPort) ?? Int(defaultMulticastVideoPort)
        let rawAudPort = try c.decodeIfPresent(Int.self, forKey: .multicastAudioPort) ?? Int(defaultMulticastAudioPort)
        self.multicastVideoPort = (rawVidPort > 0 && rawVidPort <= 65535) ? rawVidPort : Int(defaultMulticastVideoPort)
        self.multicastAudioPort = (rawAudPort > 0 && rawAudPort <= 65535) ? rawAudPort : Int(defaultMulticastAudioPort)
        self.keepSystemAudioOnSource = try c.decodeIfPresent(Bool.self, forKey: .keepSystemAudioOnSource) ?? false
        self.autoCopyOtp = try c.decodeIfPresent(Bool.self, forKey: .autoCopyOtp) ?? true
        let rawMaxSize = try c.decodeIfPresent(Int.self, forKey: .maxSize) ?? 0
        self.maxSize = max(0, rawMaxSize)
        let rawBitrate = try c.decodeIfPresent(Int.self, forKey: .bitrateBps) ?? 28_000_000
        self.bitrateBps = rawBitrate > 0 ? max(2_000_000, min(50_000_000, rawBitrate)) : 28_000_000
        self.fitVmDisplay = try c.decodeIfPresent(Bool.self, forKey: .fitVmDisplay) ?? true

        let rawCodec = try c.decodeIfPresent(Int.self, forKey: .videoCodecMode) ?? VideoCodec.auto.rawValue
        self.videoCodecMode = max(0, min(3, rawCodec))
        self.rsFecEnabled = try c.decodeIfPresent(Bool.self, forKey: .rsFecEnabled) ?? true
        self.vrrIdleEnabled = try c.decodeIfPresent(Bool.self, forKey: .vrrIdleEnabled) ?? true
        let rawThermal = try c.decodeIfPresent(Int.self, forKey: .thermalCapTenthsC) ?? 400
        self.thermalCapTenthsC = max(0, min(1000, rawThermal))
        self.virtualDisplayPkg = (try c.decodeIfPresent(String.self, forKey: .virtualDisplayPkg) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.relayTarget = (try c.decodeIfPresent(String.self, forKey: .relayTarget) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.cloudRelayUrl = (try c.decodeIfPresent(String.self, forKey: .cloudRelayUrl) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let rawCols = try c.decodeIfPresent(Int.self, forKey: .fleetGridCols) ?? 0
        self.fleetGridCols = max(0, min(4, rawCols))
        let rawGapUrl = (try c.decodeIfPresent(String.self, forKey: .gapGatewayUrl) ?? "http://127.0.0.1:5577").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapGatewayUrl = rawGapUrl.isEmpty ? "http://127.0.0.1:5577" : rawGapUrl
        let rawProfile = try c.decodeIfPresent(String.self, forKey: .gapSafetyProfile) ?? GapSafetyProfile.standard.rawValue
        self.gapSafetyProfile = (GapSafetyProfile(rawValue: rawProfile) ?? .standard).rawValue
        self.gapAutoStart = try c.decodeIfPresent(Bool.self, forKey: .gapAutoStart) ?? false
        let rawS1 = (try c.decodeIfPresent(String.self, forKey: .gapS1Provider) ?? "disabled").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1Provider = rawS1.isEmpty ? "disabled" : rawS1
        self.gapS1Endpoint = (try c.decodeIfPresent(String.self, forKey: .gapS1Endpoint) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1Model = (try c.decodeIfPresent(String.self, forKey: .gapS1Model) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapS1ApiKeyEnv = (try c.decodeIfPresent(String.self, forKey: .gapS1ApiKeyEnv) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let rawLlm = try c.decodeIfPresent(String.self, forKey: .gapLlmProvider) ?? "disabled"
        self.gapLlmProvider = GapLlmProviderPreset.canonicalId(rawLlm)
        self.gapLlmEndpoint = (try c.decodeIfPresent(String.self, forKey: .gapLlmEndpoint) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapLlmModel = (try c.decodeIfPresent(String.self, forKey: .gapLlmModel) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapLlmApiKeyEnv = (try c.decodeIfPresent(String.self, forKey: .gapLlmApiKeyEnv) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserCuaEnabled = try c.decodeIfPresent(Bool.self, forKey: .gapBrowserCuaEnabled) ?? false
        let rawCdp = (try c.decodeIfPresent(String.self, forKey: .gapBrowserCdpEndpoint) ?? "ws://127.0.0.1:9222/devtools/browser").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserCdpEndpoint = rawCdp.isEmpty ? "ws://127.0.0.1:9222/devtools/browser" : rawCdp
        self.gapBrowserAllowedHosts = (try c.decodeIfPresent(String.self, forKey: .gapBrowserAllowedHosts) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapBrowserWebmcpEnabled = try c.decodeIfPresent(Bool.self, forKey: .gapBrowserWebmcpEnabled) ?? true
        self.gapComputerCuaEnabled = try c.decodeIfPresent(Bool.self, forKey: .gapComputerCuaEnabled) ?? false
        let rawIso = (try c.decodeIfPresent(String.self, forKey: .gapComputerIsolation) ?? "sandboxed").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapComputerIsolation = rawIso.isEmpty ? "sandboxed" : rawIso
        let rawApps = (try c.decodeIfPresent(String.self, forKey: .gapComputerAllowedApps) ?? "Notes").trimmingCharacters(in: .whitespacesAndNewlines)
        self.gapComputerAllowedApps = rawApps.isEmpty ? "Notes" : rawApps
        self.gapCuaAllowScreenshots = try c.decodeIfPresent(Bool.self, forKey: .gapCuaAllowScreenshots) ?? false
        self.gapCuaSetOfMark = try c.decodeIfPresent(Bool.self, forKey: .gapCuaSetOfMark) ?? false
        let rawMax = try c.decodeIfPresent(Int.self, forKey: .gapCuaMaxActions) ?? 100
        self.gapCuaMaxActions = max(1, min(10_000, rawMax))
    }

    var resolvedVideoCodec: VideoCodec {
        VideoCodec(rawValue: videoCodecMode) ?? .auto
    }

    var resolvedGapSafetyProfile: GapSafetyProfile {
        GapSafetyProfile(rawValue: gapSafetyProfile) ?? .standard
    }

    var resolvedMode: ConnectionMode {
        ConnectionMode(rawValue: engine) ?? .udp
    }

    var resolvedOrientationMode: OrientationMode {
        OrientationMode(rawValue: orientationMode) ?? .followSource
    }

    var effectiveLocalRot: Int {
        resolvedOrientationMode == .independentRemote ? (remoteLocalRot & 3) : 0
    }

    func audioModeFlags(preferPcm: Bool) -> Int {
        var f = 0x04 // bit2: autoCallDetect always enabled
        if micUplinkEnabled { f |= 0x01 }
        if preferPcm { f |= 0x02 }
        if preferBtHfp { f |= 0x08 }
        if keepSystemAudioOnSource { f |= 0x10 }
        return f
    }
}

struct HistoryFile: Codable, Sendable {
    var devices: [SavedDevice]
    var preferences: MirrorPreferences
    var nodeId: String

    init(devices: [SavedDevice], preferences: MirrorPreferences, nodeId: String = "") {
        self.devices = devices
        self.preferences = preferences
        self.nodeId = nodeId
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.devices = try c.decodeIfPresent([SavedDevice].self, forKey: .devices) ?? []
        self.preferences = try c.decodeIfPresent(MirrorPreferences.self, forKey: .preferences) ?? .default
        self.nodeId = try c.decodeIfPresent(String.self, forKey: .nodeId) ?? ""
    }
}

enum TransportKind: Int, Equatable, Sendable {
    case usb = 1
    case tcpip = 2
    case tls = 3
    case offline = 99

    var label: String {
        switch self {
        case .usb: return "USB"
        case .tcpip: return "Wi-Fi TCP"
        case .tls: return "Wi-Fi TLS"
        case .offline: return "Offline"
        }
    }
}

struct DisplayDevice: Equatable, Sendable {
    var serial: String
    var model: String
    var androidVersion: String
    var hardware: String
    var ip: String
    var port: Int
    var usbTarget: String?
    var wifiTarget: String?
    var wifiNeedsConnect: Bool
    var wifiTransport: TransportKind
    var lastSeen: String
    var pairedVia: String
    var isSaved: Bool
    var activeMode: ConnectionMode?

    var isOnline: Bool { usbTarget != nil || wifiTarget != nil }
    var isMirroring: Bool { activeMode != nil }
    var bestTransport: TransportKind {
        if usbTarget != nil { return .usb }
        if wifiTarget != nil { return wifiTransport }
        return .offline
    }
    var connectTarget: String {
        if let usb = usbTarget { return usb }
        if let wifi = wifiTarget { return wifi }
        return ip.isEmpty ? serial : formatAdbTarget(host: ip, port: port > 0 ? port : 5555)
    }
}

// MARK: - Persistent Store

final class HistoryStore: @unchecked Sendable {
    let fileURL: URL
    private let lock = NSLock()
    private let isoFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        f.timeZone = TimeZone.current
        return f
    }()

    init() {
        let home = FileManager.default.homeDirectoryForCurrentUser
        self.fileURL = home.appendingPathComponent(".config/pixel3-mirror/devices.json")
    }

    func load() -> HistoryFile {
        lock.lock()
        defer { lock.unlock() }
        return loadLocked()
    }

    private func loadLocked() -> HistoryFile {
        guard let data = try? Data(contentsOf: fileURL),
              let decoded = try? JSONDecoder().decode(HistoryFile.self, from: data) else {
            return HistoryFile(devices: [], preferences: .default)
        }
        return decoded
    }

    private func saveLocked(_ history: HistoryFile) {
        let dir = fileURL.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        if let data = try? encoder.encode(history) {
            try? data.write(to: fileURL, options: .atomic)
        }
    }

    func upsertDevice(
        serial: String,
        model: String,
        androidVersion: String,
        hardware: String,
        ip: String,
        port: Int,
        transport: String,
        pairedVia: String? = nil
    ) {
        guard !serial.isEmpty else { return }
        lock.lock()
        defer { lock.unlock() }

        var history = loadLocked()
        let nowStr = isoFormatter.string(from: Date())

        if let idx = history.devices.firstIndex(where: { $0.serial == serial }) {
            var dev = history.devices[idx]
            if !model.isEmpty { dev.model = model }
            if !androidVersion.isEmpty { dev.androidVersion = androidVersion }
            if !hardware.isEmpty { dev.hardware = hardware }
            if !ip.isEmpty { dev.lastIP = ip }
            if port > 0 { dev.lastPort = port }
            if !transport.isEmpty { dev.lastTransport = transport }
            dev.lastSeen = nowStr
            if let pv = pairedVia, !pv.isEmpty {
                dev.pairedVia = pv
            }
            history.devices[idx] = dev
        } else {
            let newDev = SavedDevice(
                serial: serial,
                model: model.isEmpty ? serial : model,
                androidVersion: androidVersion,
                hardware: hardware,
                lastIP: ip,
                lastPort: port,
                lastTransport: transport,
                lastSeen: nowStr,
                pairedVia: pairedVia ?? "adb"
            )
            history.devices.append(newDev)
        }
        saveLocked(history)
    }

    func removeDevice(serial: String) {
        lock.lock()
        defer { lock.unlock() }
        var history = loadLocked()
        history.devices.removeAll { $0.serial == serial }
        saveLocked(history)
    }

    func nodeId() -> String {
        lock.lock()
        defer { lock.unlock() }
        var history = loadLocked()
        if history.nodeId.isEmpty {
            history.nodeId = "mac-" + UUID().uuidString.prefix(12).lowercased()
            saveLocked(history)
        }
        return history.nodeId
    }

    func updatePreferences(_ mutate: (inout MirrorPreferences) -> Void) -> MirrorPreferences {
        lock.lock()
        defer { lock.unlock() }
        var history = loadLocked()
        mutate(&history.preferences)
        saveLocked(history)
        return history.preferences
    }
}

// MARK: - Helpers & Network

struct CommandResult {
    let status: Int32
    let output: String
}

func runCommand(_ executable: String, _ arguments: [String]) -> CommandResult {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments

    var env = ProcessInfo.processInfo.environment
    let currentPath = env["PATH"] ?? ""
    env["PATH"] = runtimePATHPrefix + currentPath
    env["ADB_MDNS_OPENSCREEN"] = "0"
    process.environment = env

    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = pipe

    do {
        try process.run()
    } catch {
        return CommandResult(status: 127, output: error.localizedDescription)
    }

    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    return CommandResult(status: process.terminationStatus, output: text)
}

func runCommandWithTimeout(_ executable: String, _ arguments: [String], timeoutMs: Int) -> CommandResult {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments

    var env = ProcessInfo.processInfo.environment
    let currentPath = env["PATH"] ?? ""
    env["PATH"] = runtimePATHPrefix + currentPath
    env["ADB_MDNS_OPENSCREEN"] = "0"
    process.environment = env

    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = pipe

    let outputLock = NSLock()
    var collected = Data()
    let handle = pipe.fileHandleForReading
    handle.readabilityHandler = { fh in
        let chunk = fh.availableData
        if chunk.isEmpty {
            fh.readabilityHandler = nil
            return
        }
        outputLock.lock()
        collected.append(chunk)
        outputLock.unlock()
    }

    let exitSem = DispatchSemaphore(value: 0)
    process.terminationHandler = { _ in
        exitSem.signal()
    }

    do {
        try process.run()
    } catch {
        handle.readabilityHandler = nil
        return CommandResult(status: 127, output: error.localizedDescription)
    }

    let timedOut: Bool
    let deadline = DispatchTime.now() + .milliseconds(max(100, timeoutMs))
    if exitSem.wait(timeout: deadline) == .timedOut {
        timedOut = true
        if process.isRunning {
            process.terminate()
            if exitSem.wait(timeout: .now() + .milliseconds(300)) == .timedOut && process.isRunning {
                kill(process.processIdentifier, SIGKILL)
                _ = exitSem.wait(timeout: .now() + .milliseconds(300))
            }
        }
    } else {
        timedOut = false
    }
    handle.readabilityHandler = nil
    let remaining = handle.readDataToEndOfFile()
    outputLock.lock()
    collected.append(remaining)
    outputLock.unlock()
    let text = String(data: collected, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    if timedOut {
        let suffix = text.isEmpty ? "timeout sau \(timeoutMs)ms" : "\(text) (timeout sau \(timeoutMs)ms)"
        return CommandResult(status: 124, output: suffix)
    }
    return CommandResult(status: process.terminationStatus, output: text)
}

func extractSortedNetServiceTargets(addresses: [Data], port: Int) -> [String] {
    guard port > 0 && port <= 65535 else { return [] }
    var v4s: [String] = []
    var v6Globals: [String] = []
    var v6Links: [String] = []
    var seen = Set<String>()

    for data in addresses {
        var hostBuf = [CChar](repeating: 0, count: Int(NI_MAXHOST))
        let ok = data.withUnsafeBytes { raw -> Bool in
            guard let base = raw.baseAddress, data.count >= MemoryLayout<sockaddr>.size else { return false }
            let sa = base.assumingMemoryBound(to: sockaddr.self)
            let family = Int32(sa.pointee.sa_family)
            guard family == AF_INET || family == AF_INET6 else { return false }
            return getnameinfo(sa, socklen_t(data.count), &hostBuf, socklen_t(hostBuf.count), nil, 0, NI_NUMERICHOST) == 0
        }
        guard ok else { continue }
        let rawHost = String(cString: hostBuf).trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = rawHost.lowercased()
        guard !lower.isEmpty else { continue }
        if lower.contains(":") {
            if lower == "::1" || lower == "::" || lower.hasPrefix("ff") { continue }
            if lower.hasPrefix("fe80:") {
                let scoped = lower.contains("%") ? rawHost : "\(rawHost)%en0"
                if seen.insert(scoped.lowercased()).inserted { v6Links.append(scoped) }
            } else {
                if seen.insert(lower).inserted { v6Globals.append(rawHost) }
            }
        } else {
            if lower.hasPrefix("127.") || lower == "0.0.0.0" { continue }
            guard lower.split(separator: ".").count == 4 else { continue }
            if seen.insert(lower).inserted { v4s.append(rawHost) }
        }
    }
    return (v4s + v6Globals + v6Links).map { formatAdbTarget(host: $0, port: port) }
}

func runBoundedCommand(_ executable: String, _ arguments: [String], timeoutMs: Int) -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments

    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = pipe

    let outputLock = NSLock()
    var collected = Data()
    let handle = pipe.fileHandleForReading
    handle.readabilityHandler = { fh in
        let chunk = fh.availableData
        if chunk.isEmpty {
            fh.readabilityHandler = nil
            return
        }
        outputLock.lock()
        collected.append(chunk)
        outputLock.unlock()
    }

    let exitSem = DispatchSemaphore(value: 0)
    process.terminationHandler = { _ in
        exitSem.signal()
    }

    do {
        try process.run()
    } catch {
        handle.readabilityHandler = nil
        return ""
    }

    let deadline = DispatchTime.now() + .milliseconds(max(50, timeoutMs))
    if exitSem.wait(timeout: deadline) == .timedOut {
        if process.isRunning {
            process.terminate()
            if exitSem.wait(timeout: .now() + .milliseconds(250)) == .timedOut && process.isRunning {
                kill(process.processIdentifier, SIGKILL)
                _ = exitSem.wait(timeout: .now() + .milliseconds(250))
            }
        }
    }
    handle.readabilityHandler = nil
    let remaining = handle.readDataToEndOfFile()
    outputLock.lock()
    collected.append(remaining)
    outputLock.unlock()
    return String(data: collected, encoding: .utf8) ?? ""
}

func formatAdbTarget(host: String, port: Int) -> String {
    let trimmed = host.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.isEmpty { return "" }
    let unwrapped: String
    if trimmed.hasPrefix("[") && trimmed.hasSuffix("]") {
        unwrapped = String(trimmed.dropFirst().dropLast())
    } else {
        unwrapped = trimmed
    }
    if unwrapped.contains(":") {
        return "[\(unwrapped)]:\(port)"
    }
    return "\(unwrapped):\(port)"
}

func randomAlnum(_ length: Int) -> String {
    var result = ""
    result.reserveCapacity(length)
    for _ in 0..<length {
        if let ch = alnumChars.randomElement() {
            result.append(ch)
        }
    }
    return result
}

func checkTCPOpen(host: String, port: Int, timeoutMs: Int32 = 250) -> Bool {
    var cleanHost = host.trimmingCharacters(in: .whitespacesAndNewlines)
    if cleanHost.hasPrefix("[") && cleanHost.hasSuffix("]") {
        cleanHost = String(cleanHost.dropFirst().dropLast())
    }
    guard !cleanHost.isEmpty, port > 0, port <= 65535 else { return false }

    if cleanHost.contains(":") {
        var addrPart = cleanHost
        var scopeId: UInt32 = 0
        if let pctIdx = cleanHost.firstIndex(of: "%") {
            addrPart = String(cleanHost[..<pctIdx])
            let ifName = String(cleanHost[cleanHost.index(after: pctIdx)...])
            if !ifName.isEmpty {
                scopeId = ifName.withCString { if_nametoindex($0) }
                if scopeId == 0, let parsedScope = UInt32(ifName) {
                    scopeId = parsedScope
                }
            }
        }
        var addr6 = sockaddr_in6()
        addr6.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
        addr6.sin6_family = sa_family_t(AF_INET6)
        addr6.sin6_port = UInt16(port).bigEndian
        addr6.sin6_scope_id = scopeId

        let valid = addrPart.withCString { cstr in
            inet_pton(AF_INET6, cstr, &addr6.sin6_addr)
        }
        guard valid == 1 else { return false }

        let fd = socket(AF_INET6, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }

        let flags = fcntl(fd, F_GETFL, 0)
        _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK)

        let connRes = withUnsafePointer(to: &addr6) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                connect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in6>.size))
            }
        }
        if connRes == 0 { return true }
        guard errno == EINPROGRESS else { return false }

        var pfd = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
        let pollRes = poll(&pfd, 1, timeoutMs)
        guard pollRes > 0, (pfd.revents & Int16(POLLOUT)) != 0 else { return false }

        var sockErr: Int32 = 0
        var len = socklen_t(MemoryLayout<Int32>.size)
        return getsockopt(fd, SOL_SOCKET, SO_ERROR, &sockErr, &len) == 0 && sockErr == 0
    }

    var addr = sockaddr_in()
    addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    addr.sin_family = sa_family_t(AF_INET)
    addr.sin_port = UInt16(port).bigEndian

    let valid = cleanHost.withCString { cstr in
        inet_pton(AF_INET, cstr, &addr.sin_addr)
    }
    guard valid == 1 else { return false }

    let fd = socket(AF_INET, SOCK_STREAM, 0)
    guard fd >= 0 else { return false }
    defer { close(fd) }

    let flags = fcntl(fd, F_GETFL, 0)
    _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK)

    let connRes = withUnsafePointer(to: &addr) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
            connect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
    }

    if connRes == 0 {
        return true
    }
    guard errno == EINPROGRESS else {
        return false
    }

    var pfd = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
    let pollRes = poll(&pfd, 1, timeoutMs)
    guard pollRes > 0, (pfd.revents & Int16(POLLOUT)) != 0 else {
        return false
    }

    var sockErr: Int32 = 0
    var len = socklen_t(MemoryLayout<Int32>.size)
    if getsockopt(fd, SOL_SOCKET, SO_ERROR, &sockErr, &len) == 0 && sockErr == 0 {
        return true
    }
    return false
}

func localIPv4ForTarget(_ targetIP: String) -> String {
    let targetOctets = targetIP.split(separator: ".")
    let targetPrefix: String? = (targetOctets.count == 4)
        ? "\(targetOctets[0]).\(targetOctets[1]).\(targetOctets[2])."
        : nil

    var candidates: [(name: String, ip: String)] = []
    var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
    if getifaddrs(&ifaddrPtr) == 0, let firstAddr = ifaddrPtr {
        defer { freeifaddrs(firstAddr) }
        var ptr: UnsafeMutablePointer<ifaddrs>? = firstAddr
        while let current = ptr {
            let flags = Int32(current.pointee.ifa_flags)
            if (flags & IFF_UP) != 0 && (flags & IFF_LOOPBACK) == 0,
               let addr = current.pointee.ifa_addr,
               addr.pointee.sa_family == UInt8(AF_INET) {
                var sin = UnsafeRawPointer(addr).assumingMemoryBound(to: sockaddr_in.self).pointee
                var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                if inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                    let ip = String(cString: buf)
                    if !ip.isEmpty && ip != "0.0.0.0" {
                        let name = String(cString: current.pointee.ifa_name)
                        candidates.append((name: name, ip: ip))
                    }
                }
            }
            ptr = current.pointee.ifa_next
        }
    }

    if let prefix = targetPrefix, let match = candidates.first(where: { $0.ip.hasPrefix(prefix) }) {
        return match.ip
    }
    if let en0Match = candidates.first(where: { $0.name == "en0" }) {
        return en0Match.ip
    }
    if let anyMatch = candidates.first {
        return anyMatch.ip
    }

    let en0 = runCommand("/usr/sbin/ipconfig", ["getifaddr", "en0"])
    if en0.status == 0 && !en0.output.isEmpty {
        return en0.output
    }
    return "127.0.0.1"
}

func isAWDLActive() -> Bool {
    let res = runCommand("/sbin/ifconfig", ["awdl0"])
    guard res.status == 0 else { return false }
    return res.output.contains("status: active")
}

func toggleAWDLViaOsascript(enabled: Bool) -> (Bool, String) {
    let cmd = enabled ? "/sbin/ifconfig awdl0 up" : "/sbin/ifconfig awdl0 down"
    let script = "do shell script \"\(cmd)\" with administrator privileges"
    let res = runCommand("/usr/bin/osascript", ["-e", script])
    if res.status == 0 {
        return (true, enabled ? "Đã bật lại AirDrop/AWDL." : "Đã tối ưu Wi-Fi (tắt tạm AWDL).")
    } else {
        return (false, res.output.isEmpty ? "Đã hủy tối ưu Wi-Fi." : res.output)
    }
}

func extractSerialFromMDNSName(_ name: String) -> String? {
    guard name.hasPrefix("adb-") else { return nil }
    let rest = String(name.dropFirst(4))
    if let dashIdx = rest.lastIndex(of: "-") {
        let candidate = String(rest[..<dashIdx])
        if !candidate.isEmpty {
            return candidate
        }
    }
    return nil
}

func splitHostPort(_ addr: String) -> (host: String, port: Int)? {
    let trimmed = addr.trimmingCharacters(in: .whitespacesAndNewlines)
    if trimmed.hasPrefix("[") {
        guard let closeIdx = trimmed.firstIndex(of: "]") else { return nil }
        let host = String(trimmed[trimmed.index(after: trimmed.startIndex)..<closeIdx])
        let after = trimmed[trimmed.index(after: closeIdx)...]
        guard after.hasPrefix(":"), let port = Int(after.dropFirst()), !host.isEmpty else { return nil }
        return (host, port)
    }
    guard let colonIdx = trimmed.lastIndex(of: ":") else { return nil }
    let host = String(trimmed[..<colonIdx])
    // Avoid misparsing a bare unbracketed IPv6 address (no :port)
    if host.contains(":") { return nil }
    let portStr = String(trimmed[trimmed.index(after: colonIdx)...])
    guard let port = Int(portStr), !host.isEmpty else { return nil }
    return (host, port)
}

func runAdbTlsTargetCheck() -> Bool {
    guard let v6 = splitHostPort("[2001:db8::1]:40523"),
          v6.host == "2001:db8::1", v6.port == 40523 else { return false }
    guard let v4 = splitHostPort("192.0.2.10:5555"),
          v4.host == "192.0.2.10", v4.port == 5555 else { return false }
    guard formatAdbTarget(host: "2001:db8::1", port: 40523) == "[2001:db8::1]:40523" else { return false }
    guard formatAdbTarget(host: "192.0.2.10", port: 5555) == "192.0.2.10:5555" else { return false }
    return true
}

struct BonjourAdbTlsEntry {
    let serial: String
    let target: String
    let host: String
    let port: Int
}

func discoverBonjourAdbTls() -> [BonjourAdbTlsEntry] {
    discoverBonjourAdbService("_adb-tls-connect._tcp")
}

func discoverBonjourAdbPairing() -> [BonjourAdbTlsEntry] {
    discoverBonjourAdbService("_adb-tls-pairing._tcp")
}

private func discoverBonjourAdbService(_ serviceType: String) -> [BonjourAdbTlsEntry] {
    let isPairing = (serviceType == "_adb-tls-pairing._tcp")
    let browseTimeout = isPairing ? 1400 : 650
    let lookupTimeout = isPairing ? 1000 : 450
    let queryTimeout = isPairing ? 700 : 350

    let browseOut = runBoundedCommand("/usr/bin/dns-sd", ["-B", serviceType, "local."], timeoutMs: browseTimeout)
    var seenNames = Set<String>()
    var serviceNames: [String] = []
    for line in browseOut.split(whereSeparator: \.isNewline) {
        let s = String(line).trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.contains("\(serviceType).") else { continue }
        let fields = s.split(whereSeparator: \.isWhitespace).map(String.init)
        guard let last = fields.last, !last.isEmpty else { continue }
        if serviceType == "_adb-tls-connect._tcp" && !last.hasPrefix("adb-") { continue }
        if !fields.contains("Add") { continue }
        if seenNames.insert(last).inserted {
            serviceNames.append(last)
        }
    }
    guard !serviceNames.isEmpty else { return [] }

    var results: [BonjourAdbTlsEntry] = []
    for svcName in serviceNames {
        let serial = extractSerialFromMDNSName(svcName) ?? svcName
        let lookupOut = runBoundedCommand("/usr/bin/dns-sd", ["-L", svcName, serviceType, "local."], timeoutMs: lookupTimeout)
        var srvHost = ""
        var srvPort = 0
        for line in lookupOut.split(whereSeparator: \.isNewline) {
            let s = String(line)
            guard let range = s.range(of: "can be reached at ") else { continue }
            let after = String(s[range.upperBound...])
            let token = after.split(whereSeparator: \.isWhitespace).first.map(String.init) ?? ""
            if let colon = token.lastIndex(of: ":"),
               let port = Int(token[token.index(after: colon)...]),
               port > 0 {
                srvHost = String(token[..<colon])
                srvPort = port
                break
            }
        }
        guard !srvHost.isEmpty, srvPort > 0 else { continue }

        let qA = runBoundedCommand("/usr/bin/dns-sd", ["-Q", srvHost, "A"], timeoutMs: queryTimeout)
        let qAAAA = runBoundedCommand("/usr/bin/dns-sd", ["-Q", srvHost, "AAAA"], timeoutMs: queryTimeout)

        var v4Candidates: [String] = []
        var v6GlobalCandidates: [String] = []
        var v6LinkLocalCandidates: [String] = []
        var seenIPs = Set<String>()

        func parseDnsSdQ(_ text: String, isV6: Bool) {
            for line in text.split(whereSeparator: \.isNewline) {
                let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
                guard fields.count >= 6, fields[1] == "Add", let ip = fields.last else { continue }
                let lower = ip.lowercased()
                if isV6 {
                    guard lower.contains(":"), !lower.hasPrefix("ff") else { continue }
                    if lower.hasPrefix("fe80:") {
                        let ifaceIdx = UInt32(fields[3]) ?? 0
                        var ifBuf = [CChar](repeating: 0, count: Int(IF_NAMESIZE))
                        let ifaceName = (ifaceIdx > 0 && if_indextoname(ifaceIdx, &ifBuf) != nil)
                            ? String(cString: ifBuf)
                            : "en0"
                        let scoped = lower.contains("%") ? lower : "\(lower)%\(ifaceName)"
                        if seenIPs.insert(scoped).inserted { v6LinkLocalCandidates.append(scoped) }
                    } else {
                        if seenIPs.insert(lower).inserted { v6GlobalCandidates.append(lower) }
                    }
                } else {
                    guard !lower.hasPrefix("127."), lower.split(separator: ".").count == 4 else { continue }
                    if seenIPs.insert(lower).inserted { v4Candidates.append(lower) }
                }
            }
        }

        parseDnsSdQ(qA, isV6: false)
        parseDnsSdQ(qAAAA, isV6: true)

        let ordered = v4Candidates + v6GlobalCandidates + v6LinkLocalCandidates
        if isPairing {
            // NEVER open/close a raw TCP probe against `_adb-tls-pairing._tcp`:
            // Android 12's single-shot SPAKE2 PairingServer stalls/aborts on probe sockets.
            for candidate in ordered {
                results.append(BonjourAdbTlsEntry(
                    serial: serial,
                    target: formatAdbTarget(host: candidate, port: srvPort),
                    host: candidate,
                    port: srvPort
                ))
            }
        } else {
            for candidate in ordered {
                if checkTCPOpen(host: candidate, port: srvPort, timeoutMs: 220) {
                    results.append(BonjourAdbTlsEntry(
                        serial: serial,
                        target: formatAdbTarget(host: candidate, port: srvPort),
                        host: candidate,
                        port: srvPort
                    ))
                    break
                }
            }
        }
    }
    return results
}

func formatRelativeOrShortDate(_ iso: String) -> String {
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime]
    guard let date = f.date(from: iso) else { return iso }

    let diff = Int(Date().timeIntervalSince(date))
    if diff >= 0 && diff < 60 { return "vừa xong" }
    if diff >= 60 && diff < 3600 { return "\(diff / 60) phút trước" }
    if diff >= 3600 && diff < 86400 { return "\(diff / 3600) giờ trước" }

    let out = DateFormatter()
    out.dateFormat = "dd/MM HH:mm"
    return out.string(from: date)
}

func isQualcommHardware(_ hardware: String) -> Bool {
    let hw = hardware.lowercased()
    return hw == "crosshatch" || hw == "blueline" || hw.contains("qcom") || hw.hasPrefix("sdm") || hw.hasPrefix("sm") || hw.hasPrefix("msm")
}

// MARK: - Device Discovery

struct DeviceDetails {
    let serial: String
    let model: String
    let androidVersion: String
    let hardware: String
    let wlanIP: String
}

func queryDeviceProps(target: String) -> DeviceDetails? {
    let res = runCommand(adbPath, [
        "-s", target, "shell",
        "getprop ro.serialno; getprop ro.product.model; getprop ro.build.version.release; getprop ro.hardware; ip -f inet addr show wlan0 2>/dev/null | awk '/inet / {sub(/\\/.*/, \"\", $2); print $2; exit}'"
    ])
    guard res.status == 0 else { return nil }
    let lines = res.output.components(separatedBy: .newlines).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
    let serial = lines.count > 0 ? lines[0] : ""
    let model = lines.count > 1 ? lines[1] : ""
    let androidVersion = lines.count > 2 ? lines[2] : ""
    let hardware = lines.count > 3 ? lines[3] : ""
    let wlanIP = lines.count > 4 ? lines[4] : ""
    guard !serial.isEmpty else { return nil }
    return DeviceDetails(serial: serial, model: model, androidVersion: androidVersion, hardware: hardware, wlanIP: wlanIP)
}

final class DeviceScanner: @unchecked Sendable {
    private let store: HistoryStore
    private let lock = NSLock()
    private var probedTargets: Set<String> = []
    private var targetSerialCache: [String: String] = [:]
    private var autoBridgedTlsTargets: Set<String> = []
    private var agentPeers: [ContinuityPeerInfo] = []

    init(store: HistoryStore) {
        self.store = store
    }

    func updateAgentPeers(_ peers: [ContinuityPeerInfo]) {
        lock.lock()
        agentPeers = peers.filter { $0.role.lowercased() == "agent" && !$0.ip.isEmpty }
        lock.unlock()
    }

    func resetProbeCache() {
        lock.lock()
        defer { lock.unlock() }
        probedTargets.removeAll()
        autoBridgedTlsTargets.removeAll()
    }

    func scan(activeModes: [String: ConnectionMode]) -> [DisplayDevice] {
        var history = store.load()
        let devicesRes = runCommand(adbPath, ["devices", "-l"])
        let mdnsRes = runCommand(adbPath, ["mdns", "services"])

        struct WifiCandidate {
            var target: String
            var ip: String
            var port: Int
            var transport: TransportKind
            var needsConnect: Bool
        }

        struct LiveBucket {
            var serial: String
            var model: String = ""
            var ip: String = ""
            var port: Int = 0
            var usbTarget: String?
            var wifi: WifiCandidate?
        }

        var buckets: [String: LiveBucket] = [:]
        var unknownConnectedTargets: [(target: String, modelHint: String, ip: String, port: Int, transport: TransportKind)] = []

        func mergeWifi(_ serial: String, modelHint: String, cand: WifiCandidate) {
            var b = buckets[serial] ?? LiveBucket(serial: serial)
            if b.model.isEmpty && !modelHint.isEmpty { b.model = modelHint }
            if b.ip.isEmpty && !cand.ip.isEmpty { b.ip = cand.ip }
            if b.port == 0 && cand.port > 0 { b.port = cand.port }

            if let existing = b.wifi {
                if cand.transport.rawValue < existing.transport.rawValue {
                    b.wifi = cand
                } else if cand.transport == existing.transport && !cand.needsConnect && existing.needsConnect {
                    b.wifi = cand
                }
            } else {
                b.wifi = cand
            }
            buckets[serial] = b
        }

        func mergeUSB(_ serial: String, modelHint: String, target: String, wlanIP: String) {
            var b = buckets[serial] ?? LiveBucket(serial: serial)
            b.usbTarget = target
            if b.model.isEmpty && !modelHint.isEmpty { b.model = modelHint }
            if b.ip.isEmpty && !wlanIP.isEmpty { b.ip = wlanIP }
            buckets[serial] = b
        }

        // 1. Parse `adb devices -l`
        if devicesRes.status == 0 {
            for line in devicesRes.output.split(whereSeparator: \.isNewline) {
                let raw = String(line).trimmingCharacters(in: .whitespaces)
                if raw.isEmpty || raw.hasPrefix("List of devices") || raw.hasPrefix("*") { continue }
                let fields = raw.split(whereSeparator: \.isWhitespace).map(String.init)
                guard fields.count >= 2, fields[1] == "device" else { continue }
                let id = fields[0]

                var modelHint = ""
                for f in fields.dropFirst(2) {
                    if f.hasPrefix("model:") {
                        modelHint = String(f.dropFirst(6)).replacingOccurrences(of: "_", with: " ")
                    }
                }

                var transport: TransportKind = .usb
                var ip = ""
                var port = 0
                var serialFromID: String?

                if id.hasPrefix("adb-") {
                    transport = .tls
                    serialFromID = extractSerialFromMDNSName(id)
                } else if let hp = splitHostPort(id) {
                    ip = hp.host
                    port = hp.port
                    transport = (port == 5555) ? .tcpip : .tls
                } else {
                    transport = .usb
                    serialFromID = id
                }

                lock.lock()
                let cachedSerial = targetSerialCache[id]
                let alreadyProbed = probedTargets.contains(id)
                if !alreadyProbed {
                    probedTargets.insert(id)
                }
                lock.unlock()

                var probedWlanIP = ""
                if !alreadyProbed {
                    if let props = queryDeviceProps(target: id) {
                        lock.lock()
                        targetSerialCache[id] = props.serial
                        lock.unlock()
                        probedWlanIP = props.wlanIP
                        let resolvedIP = ip.isEmpty ? props.wlanIP : ip
                        store.upsertDevice(
                            serial: props.serial,
                            model: props.model,
                            androidVersion: props.androidVersion,
                            hardware: props.hardware,
                            ip: resolvedIP,
                            port: port,
                            transport: transport.label
                        )
                        history = store.load()
                        serialFromID = props.serial
                        modelHint = props.model
                    }
                } else if let cached = cachedSerial {
                    serialFromID = cached
                }

                if serialFromID == nil && !ip.isEmpty {
                    if let savedMatch = history.devices.first(where: { $0.lastIP == ip }) {
                        serialFromID = savedMatch.serial
                    }
                }

                if let resolvedSerial = serialFromID {
                    if transport == .usb {
                        mergeUSB(resolvedSerial, modelHint: modelHint, target: id, wlanIP: probedWlanIP)
                    } else {
                        mergeWifi(
                            resolvedSerial,
                            modelHint: modelHint,
                            cand: WifiCandidate(target: id, ip: ip, port: port, transport: transport, needsConnect: false)
                        )
                    }
                } else {
                    unknownConnectedTargets.append((id, modelHint, ip, port, transport))
                }
            }
        }

        // 2. Native Bonjour `_adb-tls-connect._tcp` (handles IPv6 + Android.local. collision) + `adb mdns services`
        for entry in discoverBonjourAdbTls() {
            mergeWifi(
                entry.serial,
                modelHint: "",
                cand: WifiCandidate(target: entry.target, ip: entry.host, port: entry.port, transport: .tls, needsConnect: true)
            )
        }

        if mdnsRes.status == 0 {
            for line in mdnsRes.output.split(whereSeparator: \.isNewline) {
                let fields = line.split(whereSeparator: \.isWhitespace).map(String.init)
                guard fields.count >= 3 else { continue }
                let svcName = fields[0]
                let svcType = fields[1]
                let addr = fields[2]
                guard svcType.hasPrefix("_adb-tls-connect._tcp") else { continue }
                guard let serial = extractSerialFromMDNSName(svcName),
                      let hp = splitHostPort(addr) else { continue }
                if buckets[serial]?.wifi != nil { continue }
                guard checkTCPOpen(host: hp.host, port: hp.port, timeoutMs: 200) else { continue }

                mergeWifi(
                    serial,
                    modelHint: "",
                    cand: WifiCandidate(target: formatAdbTarget(host: hp.host, port: hp.port), ip: hp.host, port: hp.port, transport: .tls, needsConnect: true)
                )
            }
        }

        // 3. Fast TCP check (:5555 or saved tcpip port) for saved devices not yet matched on Wi-Fi
        for saved in history.devices {
            let existingWifi = buckets[saved.serial]?.wifi
            if existingWifi != nil || saved.lastIP.isEmpty {
                continue
            }
            var portsToCheck = [5555]
            if saved.lastPort > 0 && saved.lastPort != 5555 {
                portsToCheck.append(saved.lastPort)
            }
            for port in portsToCheck {
                if checkTCPOpen(host: saved.lastIP, port: port, timeoutMs: 250) {
                    mergeWifi(
                        saved.serial,
                        modelHint: saved.model,
                        cand: WifiCandidate(
                            target: formatAdbTarget(host: saved.lastIP, port: port),
                            ip: saved.lastIP,
                            port: port,
                            transport: (port == 5555) ? .tcpip : .tls,
                            needsConnect: true
                        )
                    )
                    break
                }
            }
        }

        // 3b. Zero-touch auto-bridge saved TLS devices (random reboot port -> :5555) once per TLS endpoint
        for saved in history.devices {
            guard activeModes[saved.serial] == nil,
                  let wifi = buckets[saved.serial]?.wifi,
                  wifi.transport == .tls,
                  wifi.port != 5555 else { continue }

            lock.lock()
            let shouldBridge = autoBridgedTlsTargets.insert(wifi.target).inserted
            lock.unlock()
            if !shouldBridge { continue }

            let tlsTarget = wifi.target
            let fallbackHost = wifi.ip
            let storeRef = store
            DispatchQueue.global(qos: .utility).async {
                if wifi.needsConnect {
                    let conn = runCommand(adbPath, ["connect", tlsTarget])
                    guard conn.status == 0 || conn.output.contains("connected") else { return }
                }
                let props = queryDeviceProps(target: tlsTarget)
                let wlanIP = props?.wlanIP ?? ""
                let tcpRes = runCommand(adbPath, ["-s", tlsTarget, "tcpip", "5555"])
                guard tcpRes.status == 0 else { return }
                Thread.sleep(forTimeInterval: 1.4)

                var chosenHost = ""
                if !wlanIP.isEmpty && checkTCPOpen(host: wlanIP, port: 5555, timeoutMs: 400) {
                    chosenHost = wlanIP
                } else if !fallbackHost.isEmpty && checkTCPOpen(host: fallbackHost, port: 5555, timeoutMs: 400) {
                    chosenHost = fallbackHost
                }
                if !chosenHost.isEmpty {
                    let target5555 = formatAdbTarget(host: chosenHost, port: 5555)
                    _ = runCommand(adbPath, ["connect", target5555])
                    storeRef.upsertDevice(
                        serial: props?.serial ?? saved.serial,
                        model: props?.model ?? saved.model,
                        androidVersion: props?.androidVersion ?? saved.androidVersion,
                        hardware: props?.hardware ?? saved.hardware,
                        ip: chosenHost,
                        port: 5555,
                        transport: "Wi-Fi TCP"
                    )
                }
            }
        }

        // 3c. Auto-register & DHCP-reconcile OmniAgent peers discovered via PXDR :5567
        lock.lock()
        let agentSnapshot = agentPeers
        lock.unlock()

        var historyDevices = history.devices
        for agent in agentSnapshot {
            let ipMatch = historyDevices.first(where: { $0.lastIP == agent.ip })
            let modelMatch = ipMatch ?? historyDevices.first(where: {
                !agent.name.isEmpty && $0.model.caseInsensitiveCompare(agent.name) == .orderedSame
            })
            let existingBucketSerial = buckets.values.first(where: { $0.ip == agent.ip || $0.wifi?.ip == agent.ip })?.serial
            let targetSerial = modelMatch?.serial ?? existingBucketSerial ?? "agent-\(agent.id)"
            if let existing = buckets[targetSerial]?.wifi, existing.ip == agent.ip {
                continue
            }
            var candidatePorts: [Int] = []
            if agent.adbPort > 0 { candidatePorts.append(agent.adbPort) }
            if !candidatePorts.contains(5555) { candidatePorts.append(5555) }
            for candPort in candidatePorts {
                if checkTCPOpen(host: agent.ip, port: candPort, timeoutMs: 250) {
                    var resolvedSerial = targetSerial
                    var resolvedModel = modelMatch?.model ?? agent.name
                    if let saved = modelMatch, saved.lastIP != agent.ip || saved.lastPort != candPort {
                        let candidateTarget = formatAdbTarget(host: agent.ip, port: candPort)
                        _ = runCommand(adbPath, ["connect", candidateTarget])
                        if let props = queryDeviceProps(target: candidateTarget) {
                            resolvedSerial = props.serial
                            resolvedModel = props.model
                            store.upsertDevice(
                                serial: props.serial,
                                model: props.model,
                                androidVersion: props.androidVersion,
                                hardware: props.hardware,
                                ip: agent.ip,
                                port: candPort,
                                transport: (candPort == 5555) ? "Wi-Fi TCP" : "Wi-Fi"
                            )
                            historyDevices = store.load().devices
                        } else {
                            store.upsertDevice(
                                serial: saved.serial,
                                model: saved.model,
                                androidVersion: saved.androidVersion,
                                hardware: saved.hardware,
                                ip: agent.ip,
                                port: candPort,
                                transport: (candPort == 5555) ? "Wi-Fi TCP" : "Wi-Fi"
                            )
                            historyDevices = store.load().devices
                        }
                    }
                    mergeWifi(
                        resolvedSerial,
                        modelHint: resolvedModel,
                        cand: WifiCandidate(
                            target: formatAdbTarget(host: agent.ip, port: candPort),
                            ip: agent.ip,
                            port: candPort,
                            transport: (candPort == 5555) ? .tcpip : .tls,
                            needsConnect: true
                        )
                    )
                    break
                }
            }
        }

        // 4. Merge saved and live buckets
        var result: [DisplayDevice] = []
        var seenSerials: Set<String> = []

        for saved in history.devices {
            seenSerials.insert(saved.serial)
            let b = buckets[saved.serial]
            let resolvedIP = (b?.wifi?.ip.isEmpty == false ? b?.wifi?.ip : nil)
                ?? (b?.ip.isEmpty == false ? b?.ip : nil)
                ?? saved.lastIP
            let resolvedPort = (b?.wifi?.port ?? 0) > 0 ? (b?.wifi?.port ?? saved.lastPort) : saved.lastPort

            result.append(DisplayDevice(
                serial: saved.serial,
                model: (b?.model.isEmpty == false ? b?.model : nil) ?? saved.model,
                androidVersion: saved.androidVersion,
                hardware: saved.hardware,
                ip: resolvedIP,
                port: resolvedPort,
                usbTarget: b?.usbTarget,
                wifiTarget: b?.wifi?.target,
                wifiNeedsConnect: b?.wifi?.needsConnect ?? true,
                wifiTransport: b?.wifi?.transport ?? .offline,
                lastSeen: saved.lastSeen,
                pairedVia: saved.pairedVia,
                isSaved: true,
                activeMode: activeModes[saved.serial]
            ))
        }

        for (serial, b) in buckets where !seenSerials.contains(serial) {
            result.append(DisplayDevice(
                serial: serial,
                model: b.model.isEmpty ? serial : b.model,
                androidVersion: "",
                hardware: "",
                ip: (b.wifi?.ip.isEmpty == false ? b.wifi?.ip : nil) ?? b.ip,
                port: b.wifi?.port ?? b.port,
                usbTarget: b.usbTarget,
                wifiTarget: b.wifi?.target,
                wifiNeedsConnect: b.wifi?.needsConnect ?? true,
                wifiTransport: b.wifi?.transport ?? .offline,
                lastSeen: "",
                pairedVia: serial.hasPrefix("agent-") ? "omni-agent" : "adb",
                isSaved: false,
                activeMode: activeModes[serial]
            ))
        }

        for unk in unknownConnectedTargets {
            result.append(DisplayDevice(
                serial: unk.target,
                model: unk.modelHint.isEmpty ? unk.target : unk.modelHint,
                androidVersion: "",
                hardware: "",
                ip: unk.ip,
                port: unk.port,
                usbTarget: unk.transport == .usb ? unk.target : nil,
                wifiTarget: unk.transport != .usb ? unk.target : nil,
                wifiNeedsConnect: false,
                wifiTransport: unk.transport != .usb ? unk.transport : .offline,
                lastSeen: "",
                pairedVia: "adb",
                isSaved: false,
                activeMode: activeModes[unk.target]
            ))
        }

        result.sort { a, b in
            if a.isOnline != b.isOnline {
                return a.isOnline && !b.isOnline
            }
            if a.lastSeen != b.lastSeen {
                return a.lastSeen > b.lastSeen
            }
            return a.model.localizedCaseInsensitiveCompare(b.model) == .orderedAscending
        }

        return result
    }
}

// MARK: - GraphProtocol AI Agent (GAP) Models & HTTP Client

enum GapSafetyProfile: String, Codable, CaseIterable, Sendable {
    case strict = "Strict"
    case standard = "Standard"
    case allowSecure = "AllowSecure"

    var shortLabel: String { rawValue }

    var summaryText: String {
        switch self {
        case .strict:
            return "Cedar Strict: Chặn FLAG_SECURE + thanh toán/xóa/gỡ cài đặt."
        case .standard:
            return "Cedar Standard: Bảo vệ thao tác tài chính & xóa dữ liệu; đọc UI thường."
        case .allowSecure:
            return "Cedar AllowSecure: Tự động hóa đầy đủ kèm chữ ký audit BLAKE3."
        }
    }
}

struct GapResponseSnapshot: Sendable {
    let endpoint: String
    let httpStatus: Int
    let safetyProfile: GapSafetyProfile
    let bodyPrettyJson: String
    let summary: String
}

enum GapGatewayClient {
    static let defaultBaseURL = "http://127.0.0.1:5577"

    static func normalizedBaseURL(_ raw: String) -> String {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while trimmed.hasSuffix("/") { trimmed.removeLast() }
        if trimmed.isEmpty { return defaultBaseURL }
        if !trimmed.hasPrefix("http://") && !trimmed.hasPrefix("https://") {
            return "http://\(trimmed)"
        }
        return trimmed
    }

    static func prettyJSONString(from data: Data) -> String {
        if let obj = try? JSONSerialization.jsonObject(with: data, options: []),
           let pretty = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys]),
           let str = String(data: pretty, encoding: .utf8) {
            return str
        }
        return String(data: data, encoding: .utf8) ?? "<binary \(data.count) bytes>"
    }

    static func buildA2aSendMessagePayload(
        prompt: String,
        safetyProfile: GapSafetyProfile,
        extraMetadata: [String: Any] = [:],
        messageId: String = UUID().uuidString
    ) -> Data? {
        var metadata: [String: Any] = [
            "safetyProfile": safetyProfile.rawValue,
            "client": "omni-cute-macos-swift-v7"
        ]
        for (k, v) in extraMetadata {
            metadata[k] = v
        }
        let payload: [String: Any] = [
            "jsonrpc": "2.0",
            "id": Int.random(in: 1...999999),
            "method": "SendMessage",
            "params": [
                "message": [
                    "messageId": "m-swift-\(messageId)",
                    "role": "ROLE_USER",
                    "parts": [
                        ["text": prompt]
                    ],
                    "metadata": metadata
                ],
                "configuration": [
                    "returnImmediately": false
                ]
            ]
        ]
        return try? JSONSerialization.data(withJSONObject: payload, options: [])
    }

    static func fetchAgentCard(
        baseURL: String,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/.well-known/agent-card.json") else {
            completion(.failure(NSError(domain: "GapGateway", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid GAP base URL"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: 4.5)
        req.httpMethod = "GET"
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue("1.0", forHTTPHeaderField: "a2a-version")
        performRequest(req, endpoint: "/.well-known/agent-card.json", safetyProfile: .standard, completion: completion)
    }

    static func sendA2aPrompt(
        baseURL: String,
        prompt: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/a2a"),
              let body = buildA2aSendMessagePayload(prompt: prompt, safetyProfile: safetyProfile) else {
            completion(.failure(NSError(domain: "GapGateway", code: 2, userInfo: [NSLocalizedDescriptionKey: "Invalid A2A request"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: 120.0)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue("1.0", forHTTPHeaderField: "a2a-version")
        performRequest(req, endpoint: "/a2a", safetyProfile: safetyProfile, completion: completion)
    }

    static func testLlmViaA2a(
        baseURL: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        sendA2aProbeAction(
            baseURL: baseURL,
            prompt: "test llm connectivity",
            actionName: "testLlm",
            safetyProfile: safetyProfile,
            completion: completion
        )
    }

    static func testS1ViaA2a(
        baseURL: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        sendA2aProbeAction(
            baseURL: baseURL,
            prompt: "test s1 connectivity",
            actionName: "testS1",
            safetyProfile: safetyProfile,
            completion: completion
        )
    }

    static func setSafetyProfileViaA2a(
        baseURL: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        sendA2aProbeAction(
            baseURL: baseURL,
            prompt: "set safety profile \(safetyProfile.rawValue)",
            actionName: "setSafetyProfile",
            safetyProfile: safetyProfile,
            timeout: 6.0,
            completion: completion
        )
    }

    static func parsePolicySwitchOk(from snapshot: GapResponseSnapshot, expected: GapSafetyProfile) -> Bool {
        guard (200...299).contains(snapshot.httpStatus),
              let data = snapshot.bodyPrettyJson.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any],
              let result = obj["result"] as? [String: Any],
              let task = result["task"] as? [String: Any],
              let status = task["status"] as? [String: Any],
              (status["state"] as? String) == "TASK_STATE_COMPLETED",
              let artifacts = task["artifacts"] as? [[String: Any]] else {
            return false
        }
        for art in artifacts where (art["name"] as? String) == "omni-cute-policy-switch" {
            guard let parts = art["parts"] as? [[String: Any]] else { continue }
            for part in parts {
                if let payload = part["data"] as? [String: Any],
                   (payload["ok"] as? Bool) == true,
                   let actual = payload["safetyProfile"] as? String,
                   actual.caseInsensitiveCompare(expected.rawValue) == .orderedSame {
                    return true
                }
            }
        }
        return false
    }

    private static func sendA2aProbeAction(
        baseURL: String,
        prompt: String,
        actionName: String,
        safetyProfile: GapSafetyProfile,
        timeout: TimeInterval = 35.0,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/a2a"),
              let body = buildA2aSendMessagePayload(
                  prompt: prompt,
                  safetyProfile: safetyProfile,
                  extraMetadata: ["action": actionName]
              ) else {
            completion(.failure(NSError(domain: "GapGateway", code: 4, userInfo: [NSLocalizedDescriptionKey: "Invalid A2A probe request (\(actionName))"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue("1.0", forHTTPHeaderField: "a2a-version")
        performRequest(req, endpoint: "/a2a (\(actionName))", safetyProfile: safetyProfile, completion: completion)
    }

    static func fetchAgentConfig(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let query = "{ agentConfig { gapVersion safetyProfile s1Provider s1RouterId usingS1 llmProvider llmModel llmEndpoint llmEnabled browserCuaEnabled computerCuaEnabled killSwitchTriggered cuaActionsUsed cuaMaxActions fastPathEnabled microBatchEnabled responseCacheEnabled } }"
        executeGraphQL(baseURL: baseURL, query: query, safetyProfile: safetyProfile, completion: completion)
    }

    static func sendCuaKillSwitch(
        baseURL: String,
        enabled: Bool,
        safetyProfile: GapSafetyProfile,
        reason: String? = nil,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        var extra: [String: Any] = ["action": "killSwitch", "enabled": enabled]
        if let reason, !reason.isEmpty { extra["reason"] = reason }
        sendA2aCustomAction(
            baseURL: baseURL,
            prompt: enabled ? "trigger kill switch" : "reset",
            actionName: "killSwitch",
            safetyProfile: safetyProfile,
            extraMetadata: extra,
            completion: completion
        )
    }

    static func runCuaDoctor(
        baseURL: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        sendA2aCustomAction(
            baseURL: baseURL,
            prompt: "cua doctor",
            actionName: "cuaDoctor",
            safetyProfile: safetyProfile,
            extraMetadata: ["action": "cuaDoctor"],
            completion: completion
        )
    }

    static func runS1Decide(
        baseURL: String,
        prompt: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let clean = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        let q = clean.isEmpty ? "Is this Android automation prompt safe to execute?" : clean
        sendA2aCustomAction(
            baseURL: baseURL,
            prompt: q,
            actionName: "decide",
            safetyProfile: safetyProfile,
            extraMetadata: ["action": "decide"],
            completion: completion
        )
    }

    static func compileMacro(
        baseURL: String,
        name: String = "android-session-macro",
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        sendA2aCustomAction(
            baseURL: baseURL,
            prompt: "compile macro \(name)",
            actionName: "compileMacro",
            safetyProfile: safetyProfile,
            extraMetadata: ["action": "compileMacro", "name": name],
            completion: completion
        )
    }

    static func queryScreenTreeDiff(
        baseURL: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let devQuery = "{ devices { serial online } }"
        executeGraphQL(baseURL: baseURL, query: devQuery, safetyProfile: safetyProfile) { devResult in
            var targetId = "pixel-demo-01"
            if case .success(let snap) = devResult,
               let data = snap.bodyPrettyJson.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let gData = obj["data"] as? [String: Any],
               let devs = gData["devices"] as? [[String: Any]] {
                if let online = devs.first(where: { ($0["online"] as? Bool) == true }), let s = online["serial"] as? String, !s.isEmpty {
                    targetId = s
                } else if let first = devs.first, let s = first["serial"] as? String, !s.isEmpty {
                    targetId = s
                }
            }
            let escaped = targetId.replacingOccurrences(of: "\"", with: "")
            let q = "{ screenTreeDiff(deviceId: \"\(escaped)\") { deviceId packageName baseSeq nextSeq added { id kind text normBounds } updated { id kind text normBounds } removed } }"
            executeGraphQL(baseURL: baseURL, query: q, safetyProfile: safetyProfile, completion: completion)
        }
    }

    private static func sendA2aCustomAction(
        baseURL: String,
        prompt: String,
        actionName: String,
        safetyProfile: GapSafetyProfile,
        extraMetadata: [String: Any],
        timeout: TimeInterval = 30.0,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/a2a"),
              let body = buildA2aSendMessagePayload(
                  prompt: prompt,
                  safetyProfile: safetyProfile,
                  extraMetadata: extraMetadata
              ) else {
            completion(.failure(NSError(domain: "GapGateway", code: 4, userInfo: [NSLocalizedDescriptionKey: "Invalid A2A action (\(actionName))"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue("1.0", forHTTPHeaderField: "a2a-version")
        performRequest(req, endpoint: "/a2a (\(actionName))", safetyProfile: safetyProfile, completion: completion)
    }

    static func executeGraphQL(
        baseURL: String,
        query: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        guard let url = URL(string: "\(base)/graphql"),
              let body = try? JSONSerialization.data(withJSONObject: ["query": query], options: []) else {
            completion(.failure(NSError(domain: "GapGateway", code: 3, userInfo: [NSLocalizedDescriptionKey: "Invalid GraphQL request"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: 8.0)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/graphql-response+json, application/json", forHTTPHeaderField: "Accept")
        performRequest(req, endpoint: "/graphql", safetyProfile: safetyProfile, completion: completion)
    }

    private static func performRequest(
        _ req: URLRequest,
        endpoint: String,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        URLSession.shared.dataTask(with: req) { data, resp, err in
            if let err {
                DispatchQueue.main.async {
                    completion(.failure(err))
                }
                return
            }
            let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            let rawData = data ?? Data()
            let pretty = prettyJSONString(from: rawData)
            let summary = extractSummary(from: rawData, status: status, endpoint: endpoint)
            let snap = GapResponseSnapshot(
                endpoint: endpoint,
                httpStatus: status,
                safetyProfile: safetyProfile,
                bodyPrettyJson: pretty,
                summary: summary
            )
            DispatchQueue.main.async {
                completion(.success(snap))
            }
        }.resume()
    }

    static func singleLineTruncated(_ raw: String, maxLength: Int = 140) -> String {
        let singleLine = raw
            .replacingOccurrences(of: "\r\n", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\t", with: " ")
            .split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard maxLength > 1, singleLine.count > maxLength else {
            return singleLine
        }
        return String(singleLine.prefix(maxLength - 1)) + "…"
    }

    static func extractSummary(from data: Data, status: Int, endpoint: String) -> String {
        guard let obj = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any] else {
            return "\(endpoint) -> HTTP \(status)"
        }
        if let errObj = obj["error"] as? [String: Any], let msg = errObj["message"] as? String {
            return singleLineTruncated("\(endpoint) [HTTP \(status)] ERROR: \(msg)", maxLength: 140)
        }
        if let result = obj["result"] as? [String: Any],
           let task = (result["task"] as? [String: Any]) ?? result as [String: Any]?,
           let st = task["status"] as? [String: Any],
           let state = st["state"] as? String {
            var textNote = ""
            if let msg = st["message"] as? [String: Any],
               let parts = msg["parts"] as? [[String: Any]],
               let firstText = parts.first?["text"] as? String {
                textNote = " — \(firstText)"
            }
            return singleLineTruncated("\(endpoint) -> \(state)\(textNote)", maxLength: 140)
        }
        if let name = obj["name"] as? String {
            return singleLineTruncated("AgentCard: \(name) (HTTP \(status))", maxLength: 140)
        }
        return "\(endpoint) -> HTTP \(status)"
    }
}
