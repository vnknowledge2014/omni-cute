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
    var gapHttpEnabled: Bool
    var applianceHost: String
    var appliancePort: Int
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

    // v8.0 Native Rust ADB Control-Plane preferences (passive coexistence default; never auto-takeover)
    var adbEnginePreferNative: Bool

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
        gapHttpEnabled: false,
        applianceHost: "",
        appliancePort: 5579,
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
        gapCuaMaxActions: 100,
        adbEnginePreferNative: true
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
        gapHttpEnabled: Bool = false,
        applianceHost: String = "",
        appliancePort: Int = 5579,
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
        gapCuaMaxActions: Int = 100,
        adbEnginePreferNative: Bool = true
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
        self.gapHttpEnabled = gapHttpEnabled
        self.applianceHost = applianceHost.trimmingCharacters(in: .whitespacesAndNewlines)
        self.appliancePort = (appliancePort > 0 && appliancePort <= 65535) ? appliancePort : 5579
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
        self.adbEnginePreferNative = adbEnginePreferNative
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
        self.gapHttpEnabled = try c.decodeIfPresent(Bool.self, forKey: .gapHttpEnabled) ?? false
        self.applianceHost = (try c.decodeIfPresent(String.self, forKey: .applianceHost) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let rawApPort = try c.decodeIfPresent(Int.self, forKey: .appliancePort) ?? 5579
        self.appliancePort = (rawApPort > 0 && rawApPort <= 65535) ? rawApPort : 5579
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
        self.adbEnginePreferNative = try c.decodeIfPresent(Bool.self, forKey: .adbEnginePreferNative) ?? true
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
            if !ip.isEmpty && (!ip.contains(":") || dev.lastIP.isEmpty || dev.lastIP.contains(":")) {
                dev.lastIP = ip
            }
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

func normalizeHardwareSerial(_ raw: String) -> String? {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return nil }
    if trimmed.hasPrefix("adb-") {
        return extractSerialFromMDNSName(trimmed)
    }
    if splitHostPort(trimmed) != nil {
        return nil
    }
    return trimmed
}

func preferIPv4(primary: String, fallback: String) -> String {
    let p = primary.trimmingCharacters(in: .whitespacesAndNewlines)
    let f = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
    if !p.isEmpty && !p.contains(":") { return p }
    if !f.isEmpty && !f.contains(":") { return f }
    return !p.isEmpty ? p : f
}

func sanitizeModelHint(_ raw: String) -> (model: String, mdnsSerial: String?) {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return ("", nil) }
    if trimmed.hasPrefix("adb-") {
        return ("", extractSerialFromMDNSName(trimmed))
    }
    return (trimmed, nil)
}

func ensureAdbHostConnected(
    target: String,
    fallbackIP: String = "",
    transport: TransportKind = .tcpip
) -> (ok: Bool, effectiveTarget: String, error: String) {
    guard splitHostPort(target) != nil else {
        return (true, target, "")
    }
    let cleanIP = fallbackIP.trimmingCharacters(in: .whitespacesAndNewlines)
    let hasIPv4Fallback = !cleanIP.isEmpty && !cleanIP.contains(":")
    let target5555 = hasIPv4Fallback ? formatAdbTarget(host: cleanIP, port: 5555) : ""

    var candidates: [String] = []
    if transport == .tls,
       splitHostPort(target)?.port != 5555,
       hasIPv4Fallback,
       checkTCPOpen(host: cleanIP, port: 5555, timeoutMs: 450) {
        candidates.append(target5555)
    }
    if !candidates.contains(target) {
        candidates.append(target)
    }
    if hasIPv4Fallback,
       !candidates.contains(target5555),
       checkTCPOpen(host: cleanIP, port: 5555, timeoutMs: 450) {
        candidates.append(target5555)
    }

    var lastErr = "Không kết nối được tới ADB host (:5037)."
    for cand in candidates {
        let stateRes = runCommand(adbPath, ["-s", cand, "get-state"])
        if stateRes.status == 0 && stateRes.output.trimmingCharacters(in: .whitespacesAndNewlines) == "device" {
            return (true, cand, "")
        }
        let connRes = runCommand(adbPath, ["connect", cand])
        let outLower = connRes.output.lowercased()
        let connectedMsg = connRes.status == 0
            && outLower.contains("connected")
            && !outLower.contains("cannot")
            && !outLower.contains("failed")
            && !outLower.contains("unable")
            && !outLower.contains("refused")
        if connectedMsg {
            return (true, cand, "")
        }
        let verifyRes = runCommand(adbPath, ["-s", cand, "get-state"])
        if verifyRes.status == 0 && verifyRes.output.trimmingCharacters(in: .whitespacesAndNewlines) == "device" {
            return (true, cand, "")
        }
        let trimmed = connRes.output.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty {
            lastErr = trimmed
        } else if !verifyRes.output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            lastErr = verifyRes.output.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }
    return (false, target, lastErr)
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

private let mdnsPort: UInt16 = 5353
private let dnsTypeA: UInt16 = 1
private let dnsTypePTR: UInt16 = 12
private let dnsTypeAAAA: UInt16 = 28
private let dnsTypeSRV: UInt16 = 33
private let dnsClassIN: UInt16 = 1

private func dnsServiceFqdn(_ serviceType: String) -> String {
    var trimmed = serviceType.trimmingCharacters(in: .whitespacesAndNewlines)
    while trimmed.hasSuffix(".") { trimmed.removeLast() }
    if trimmed.lowercased().hasSuffix(".local") {
        return trimmed
    }
    return "\(trimmed).local"
}

private func appendDnsName(_ name: String, to data: inout Data) {
    let trimmed = name.trimmingCharacters(in: CharacterSet(charactersIn: " ."))
    for label in trimmed.split(separator: ".") {
        let bytes = Array(label.utf8)
        guard !bytes.isEmpty, bytes.count <= 63 else { continue }
        data.append(UInt8(bytes.count))
        data.append(contentsOf: bytes)
    }
    data.append(0)
}

private func appendU16BE(_ v: UInt16, to data: inout Data) {
    data.append(UInt8((v >> 8) & 0xFF))
    data.append(UInt8(v & 0xFF))
}

private func appendU32BE(_ v: UInt32, to data: inout Data) {
    data.append(UInt8((v >> 24) & 0xFF))
    data.append(UInt8((v >> 16) & 0xFF))
    data.append(UInt8((v >> 8) & 0xFF))
    data.append(UInt8(v & 0xFF))
}

private func readU16BE(_ bytes: [UInt8], at off: Int) -> UInt16? {
    guard off >= 0, off + 2 <= bytes.count else { return nil }
    return (UInt16(bytes[off]) << 8) | UInt16(bytes[off + 1])
}

func buildDnsSdQuery(txId: UInt16, qname: String, qtype: UInt16) -> Data {
    var pkt = Data()
    pkt.reserveCapacity(64)
    appendU16BE(txId, to: &pkt)
    appendU16BE(0, to: &pkt) // standard query
    appendU16BE(1, to: &pkt) // QDCOUNT = 1
    appendU16BE(0, to: &pkt) // ANCOUNT = 0
    appendU16BE(0, to: &pkt) // NSCOUNT = 0
    appendU16BE(0, to: &pkt) // ARCOUNT = 0
    appendDnsName(qname, to: &pkt)
    appendU16BE(qtype, to: &pkt)
    appendU16BE(dnsClassIN, to: &pkt)
    return pkt
}

func parseDnsName(_ data: Data, offset startOffset: Int) -> (name: String, nextOffset: Int)? {
    let bytes = [UInt8](data)
    var offset = startOffset
    var nextOffset = startOffset
    var jumped = false
    var jumps = 0
    var labels: [String] = []

    while true {
        guard offset >= 0, offset < bytes.count else { return nil }
        let len = Int(bytes[offset])
        if len == 0 {
            if !jumped { nextOffset = offset + 1 }
            break
        }
        if (len & 0xC0) == 0xC0 {
            guard offset + 1 < bytes.count else { return nil }
            jumps += 1
            guard jumps <= 32 else { return nil }
            let ptr = ((len & 0x3F) << 8) | Int(bytes[offset + 1])
            guard ptr >= 0, ptr < bytes.count else { return nil }
            if !jumped {
                nextOffset = offset + 2
                jumped = true
            }
            offset = ptr
        } else if (len & 0xC0) != 0 {
            return nil
        } else {
            let s = offset + 1
            let e = s + len
            guard e <= bytes.count else { return nil }
            labels.append(String(decoding: bytes[s..<e], as: UTF8.self))
            offset = e
        }
    }
    return (labels.joined(separator: "."), nextOffset)
}

private func stripInstanceFromFqdn(_ fqdn: String, svcFqdn: String) -> String {
    var clean = fqdn.trimmingCharacters(in: .whitespacesAndNewlines)
    while clean.hasSuffix(".") { clean.removeLast() }
    let suffix = "." + svcFqdn.lowercased()
    if clean.lowercased().hasSuffix(suffix), clean.count > suffix.count {
        return String(clean.dropLast(suffix.count))
    }
    return clean
}

func parseDnsSdResponse(
    _ data: Data,
    serviceType: String,
    senderIP: String
) -> (entries: [BonjourAdbTlsEntry], missingSrvInstances: [String]) {
    let bytes = [UInt8](data)
    guard bytes.count >= 12,
          let flags = readU16BE(bytes, at: 2),
          (flags & 0x8000) != 0,
          (flags & 0x000F) == 0,
          let qd = readU16BE(bytes, at: 4),
          let an = readU16BE(bytes, at: 6),
          let ns = readU16BE(bytes, at: 8),
          let ar = readU16BE(bytes, at: 10) else {
        return ([], [])
    }

    let svcFqdn = dnsServiceFqdn(serviceType)
    let svcLower = svcFqdn.lowercased()
    let svcSuffix = ".\(svcLower)"

    var off = 12
    for _ in 0..<Int(qd) {
        guard let qn = parseDnsName(data, offset: off), qn.nextOffset + 4 <= bytes.count else {
            return ([], [])
        }
        off = qn.nextOffset + 4
    }

    var ptrTargets: [String] = []
    var ptrSeen = Set<String>()
    var srvMap: [String: (fqdn: String, host: String, port: Int)] = [:]
    var aMap: [String: [String]] = [:]
    var aaaaMap: [String: [String]] = [:]

    let totalRR = min(Int(an) + Int(ns) + Int(ar), 256)
    for _ in 0..<totalRR {
        guard let rrNameParsed = parseDnsName(data, offset: off),
              rrNameParsed.nextOffset + 10 <= bytes.count,
              let rrType = readU16BE(bytes, at: rrNameParsed.nextOffset),
              let rdlen = readU16BE(bytes, at: rrNameParsed.nextOffset + 8) else {
            break
        }
        let rdataStart = rrNameParsed.nextOffset + 10
        let rdataEnd = rdataStart + Int(rdlen)
        guard rdataEnd <= bytes.count else { break }

        var rrName = rrNameParsed.name
        while rrName.hasSuffix(".") { rrName.removeLast() }
        let rrLower = rrName.lowercased()

        switch rrType {
        case dnsTypePTR:
            if let parsed = parseDnsName(data, offset: rdataStart) {
                var target = parsed.name
                while target.hasSuffix(".") { target.removeLast() }
                let tLower = target.lowercased()
                if (rrLower == svcLower || tLower.hasSuffix(svcSuffix)),
                   tLower.hasSuffix(svcSuffix),
                   ptrSeen.insert(tLower).inserted {
                    ptrTargets.append(target)
                }
            }
        case dnsTypeSRV where rdlen >= 7:
            if let portU16 = readU16BE(bytes, at: rdataStart + 4),
               portU16 > 0,
               let hostParsed = parseDnsName(data, offset: rdataStart + 6) {
                var host = hostParsed.name
                while host.hasSuffix(".") { host.removeLast() }
                if rrLower.hasSuffix(svcSuffix) {
                    srvMap[rrLower] = (fqdn: rrName, host: host, port: Int(portU16))
                    if ptrSeen.insert(rrLower).inserted {
                        ptrTargets.append(rrName)
                    }
                }
            }
        case dnsTypeA where rdlen == 4:
            let ip = "\(bytes[rdataStart]).\(bytes[rdataStart + 1]).\(bytes[rdataStart + 2]).\(bytes[rdataStart + 3])"
            if !ip.hasPrefix("127."), ip != "0.0.0.0", bytes[rdataStart] < 224 {
                aMap[rrLower, default: []].append(ip)
            }
        case dnsTypeAAAA where rdlen == 16:
            var addr6 = in6_addr()
            withUnsafeMutableBytes(of: &addr6) { dst in
                for i in 0..<16 { dst[i] = bytes[rdataStart + i] }
            }
            var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
            if inet_ntop(AF_INET6, &addr6, &buf, socklen_t(INET6_ADDRSTRLEN)) != nil {
                let ip6 = String(cString: buf).lowercased()
                if ip6 != "::1", ip6 != "::", !ip6.hasPrefix("ff") {
                    aaaaMap[rrLower, default: []].append(ip6)
                }
            }
        default:
            break
        }
        off = rdataEnd
    }

    var entries: [BonjourAdbTlsEntry] = []
    var missingSrv: [String] = []
    let cleanSender = senderIP.trimmingCharacters(in: .whitespacesAndNewlines)

    for targetFqdn in ptrTargets {
        let key = targetFqdn.lowercased()
        guard let srv = srvMap[key] else {
            missingSrv.append(targetFqdn)
            continue
        }
        let instanceName = stripInstanceFromFqdn(srv.fqdn, svcFqdn: svcFqdn)
        guard !instanceName.isEmpty else { continue }
        let serial = extractSerialFromMDNSName(instanceName) ?? instanceName
        let hostKey = srv.host.lowercased()

        var v4s: [String] = []
        var v6Globals: [String] = []
        var v6Links: [String] = []
        var seenIPs = Set<String>()

        let aList = aMap[hostKey] ?? []
        if !cleanSender.isEmpty,
           cleanSender.split(separator: ".").count == 4,
           cleanSender != "0.0.0.0",
           (!cleanSender.hasPrefix("127.") || aList.isEmpty),
           seenIPs.insert(cleanSender).inserted {
            v4s.append(cleanSender)
        }
        for ip in aList where seenIPs.insert(ip).inserted {
            v4s.append(ip)
        }
        for ip6 in (aaaaMap[hostKey] ?? []) {
            if ip6.hasPrefix("fe80:") {
                let scoped = ip6.contains("%") ? ip6 : "\(ip6)%en0"
                if seenIPs.insert(scoped).inserted { v6Links.append(scoped) }
            } else if seenIPs.insert(ip6).inserted {
                v6Globals.append(ip6)
            }
        }
        for ip in (v4s + v6Globals + v6Links) {
            entries.append(BonjourAdbTlsEntry(
                serial: serial,
                target: formatAdbTarget(host: ip, port: srv.port),
                host: ip,
                port: srv.port
            ))
        }
    }
    return (entries, missingSrv)
}

private func isPrivateLanIPv4(_ ip: String) -> Bool {
    let parts = ip.split(separator: ".").compactMap { Int($0) }
    guard parts.count == 4, parts.allSatisfy({ $0 >= 0 && $0 <= 255 }) else { return false }
    if parts[0] == 127 || parts[0] == 0 || parts[0] >= 224 || parts[3] == 0 || parts[3] == 255 {
        return false
    }
    if parts[0] == 10 { return true }
    if parts[0] == 172 && parts[1] >= 16 && parts[1] <= 31 { return true }
    if parts[0] == 192 && parts[1] == 168 { return true }
    return false
}

private func localActiveIPv4Interfaces() -> [String] {
    var out: [String] = []
    var seen = Set<String>()
    var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&ifaddrPtr) == 0, let firstAddr = ifaddrPtr else { return [] }
    defer { freeifaddrs(firstAddr) }
    var ptr: UnsafeMutablePointer<ifaddrs>? = firstAddr
    while let current = ptr {
        let flags = Int32(current.pointee.ifa_flags)
        if (flags & IFF_UP) != 0 && (flags & IFF_LOOPBACK) == 0,
           let addr = current.pointee.ifa_addr,
           addr.pointee.sa_family == UInt8(AF_INET) {
            let name = String(cString: current.pointee.ifa_name)
            if !name.hasPrefix("utun") && !name.hasPrefix("tun") && !name.hasPrefix("ppp")
                && !name.hasPrefix("awdl") && !name.hasPrefix("llw") && !name.hasPrefix("bridge") {
                var sin = UnsafeRawPointer(addr).assumingMemoryBound(to: sockaddr_in.self).pointee
                var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                if inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                    let ip = String(cString: buf)
                    if !ip.hasPrefix("127."), !ip.hasPrefix("169.254."), ip != "0.0.0.0", seen.insert(ip).inserted {
                        out.append(ip)
                    }
                }
            }
        }
        ptr = current.pointee.ifa_next
    }
    return out
}

private func collectLanMdnsHintIPs(extraHints: [String]) -> [String] {
    let localSet = Set(localActiveIPv4Interfaces())
    var out: [String] = []
    var seen = Set<String>()

    func tryAdd(_ raw: String) {
        guard out.count < 24 else { return }
        var clean = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if clean.hasPrefix("[") && clean.hasSuffix("]") {
            clean = String(clean.dropFirst().dropLast())
        }
        guard isPrivateLanIPv4(clean), !localSet.contains(clean), seen.insert(clean).inserted else { return }
        out.append(clean)
    }

    for h in extraHints { tryAdd(h) }
    let arpOut = runBoundedCommand("/usr/sbin/arp", ["-an"], timeoutMs: 350)
    for line in arpOut.split(whereSeparator: \.isNewline) {
        if let l = line.firstIndex(of: "("), let r = line.firstIndex(of: ")"), r > l {
            let ip = String(line[line.index(after: l)..<r])
            tryAdd(ip)
        }
    }
    return out
}

private func mdnsInstanceMatches(_ found: String, expected: String) -> Bool {
    var a = found.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    var b = expected.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    while a.hasSuffix(".") { a.removeLast() }
    while b.hasSuffix(".") { b.removeLast() }
    return !a.isEmpty && !b.isEmpty && (a == b || a.hasPrefix(b + "."))
}

private func sendUdpPacket(fd: Int32, data: Data, host: String, port: UInt16) {
    var addr = sockaddr_in()
    addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    addr.sin_family = sa_family_t(AF_INET)
    addr.sin_port = port.bigEndian
    guard host.withCString({ inet_pton(AF_INET, $0, &addr.sin_addr) }) == 1 else { return }
    data.withUnsafeBytes { raw in
        guard let base = raw.baseAddress else { return }
        withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                _ = sendto(fd, base, raw.count, 0, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
    }
}

private func discoverMdnsUnicastAdbServiceOnPort(
    _ serviceType: String,
    expectedInstance: String?,
    hintIPs: [String],
    port: UInt16,
    sendMulticast: Bool,
    timeoutMs: Int
) -> [BonjourAdbTlsEntry] {
    let isPairing = (serviceType == "_adb-tls-pairing._tcp")
    let svcFqdn = dnsServiceFqdn(serviceType)
    var queries = [buildDnsSdQuery(txId: 0x5151, qname: svcFqdn, qtype: dnsTypePTR)]
    if let exp = expectedInstance?.trimmingCharacters(in: .whitespacesAndNewlines), !exp.isEmpty {
        var clean = exp
        while clean.hasSuffix(".") { clean.removeLast() }
        let instFqdn = clean.lowercased().hasSuffix(".local") ? clean : "\(clean).\(svcFqdn)"
        queries.append(buildDnsSdQuery(txId: 0x5152, qname: instFqdn, qtype: dnsTypeSRV))
    }

    let ifaces = sendMulticast ? localActiveIPv4Interfaces() : []
    var fds: [Int32] = []
    defer {
        for fd in fds { close(fd) }
    }

    func openEphemeralSocket(bindIP: String) -> Int32? {
        let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
        guard fd >= 0 else { return nil }
        var sin = sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = 0
        if bindIP.withCString({ inet_pton(AF_INET, $0, &sin.sin_addr) }) != 1 {
            close(fd)
            return nil
        }
        let bound = withUnsafePointer(to: &sin) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                bind(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        guard bound == 0 else {
            close(fd)
            return nil
        }
        var ttl: UInt8 = 255
        _ = setsockopt(fd, IPPROTO_IP, IP_MULTICAST_TTL, &ttl, socklen_t(MemoryLayout<UInt8>.size))
        if sendMulticast, bindIP != "0.0.0.0" {
            var mif = sin.sin_addr
            _ = setsockopt(fd, IPPROTO_IP, IP_MULTICAST_IF, &mif, socklen_t(MemoryLayout<in_addr>.size))
        }
        return fd
    }

    for ip in ifaces {
        if let fd = openEphemeralSocket(bindIP: ip) { fds.append(fd) }
    }
    if fds.isEmpty, let fd = openEphemeralSocket(bindIP: "0.0.0.0") {
        fds.append(fd)
    }
    guard !fds.isEmpty else { return [] }

    let targets = sendMulticast ? collectLanMdnsHintIPs(extraHints: hintIPs) : hintIPs
    for fd in fds {
        for q in queries {
            if sendMulticast {
                sendUdpPacket(fd: fd, data: q, host: "224.0.0.251", port: port)
            }
            for targetIP in targets {
                sendUdpPacket(fd: fd, data: q, host: targetIP, port: port)
            }
        }
    }

    let deadline = Date().addingTimeInterval(Double(max(80, timeoutMs)) / 1000.0)
    var recvBuf = [UInt8](repeating: 0, count: 4096)
    var results: [BonjourAdbTlsEntry] = []
    var seenKeys = Set<String>()
    var queriedSrv = Set<String>()

    while Date() < deadline {
        let remainingMs = max(1, Int32(deadline.timeIntervalSinceNow * 1000.0))
        var pfds = fds.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) }
        let pr = poll(&pfds, nfds_t(pfds.count), min(remainingMs, 100))
        guard pr > 0 else { continue }

        for pfd in pfds where (pfd.revents & Int16(POLLIN)) != 0 {
            var srcAddr = sockaddr_in()
            var srcLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            let n = recvBuf.withUnsafeMutableBytes { raw in
                withUnsafeMutablePointer(to: &srcAddr) { ptr in
                    ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                        recvfrom(pfd.fd, raw.baseAddress, raw.count, 0, sockPtr, &srcLen)
                    }
                }
            }
            guard n > 0 else { continue }
            var ipBuf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            let senderIP: String
            if inet_ntop(AF_INET, &srcAddr.sin_addr, &ipBuf, socklen_t(INET_ADDRSTRLEN)) != nil {
                senderIP = String(cString: ipBuf)
            } else {
                senderIP = ""
            }
            let srcPort = UInt16(bigEndian: srcAddr.sin_port)
            let pktData = Data(recvBuf[0..<n])
            let parsed = parseDnsSdResponse(pktData, serviceType: serviceType, senderIP: senderIP)

            for fqdn in parsed.missingSrvInstances {
                let qk = "\(senderIP)|\(fqdn.lowercased())"
                if queriedSrv.insert(qk).inserted, !senderIP.isEmpty {
                    let srvQ = buildDnsSdQuery(txId: 0x5153, qname: fqdn, qtype: dnsTypeSRV)
                    sendUdpPacket(fd: pfd.fd, data: srvQ, host: senderIP, port: srcPort)
                }
            }

            var matchedExpected = false
            for entry in parsed.entries {
                if serviceType == "_adb-tls-connect._tcp" && !entry.target.isEmpty {
                    // `extractSerialFromMDNSName` stripped `adb-` prefix into `entry.serial`.
                }
                if let exp = expectedInstance, !exp.isEmpty,
                   !mdnsInstanceMatches(entry.serial, expected: exp) {
                    continue
                }
                let key = "\(entry.serial)|\(entry.target)"
                guard seenKeys.insert(key).inserted else { continue }
                if isPairing {
                    // NEVER open/close a raw TCP probe against `_adb-tls-pairing._tcp`:
                    // Android 12's single-shot SPAKE2 PairingServer stalls/aborts on probe sockets.
                    results.append(entry)
                } else {
                    if checkTCPOpen(host: entry.host, port: entry.port, timeoutMs: 220) {
                        results.append(entry)
                    } else {
                        continue
                    }
                }
                if expectedInstance != nil {
                    matchedExpected = true
                }
            }
            if matchedExpected {
                return results
            }
        }
    }
    return results
}

func discoverMdnsUnicastAdbService(
    _ serviceType: String,
    expectedInstance: String? = nil,
    hintIPs: [String] = [],
    timeoutMs: Int = 650
) -> [BonjourAdbTlsEntry] {
    discoverMdnsUnicastAdbServiceOnPort(
        serviceType,
        expectedInstance: expectedInstance,
        hintIPs: hintIPs,
        port: mdnsPort,
        sendMulticast: true,
        timeoutMs: timeoutMs
    )
}

func discoverBonjourAdbTls(hintIPs: [String] = []) -> [BonjourAdbTlsEntry] {
    let unicast = discoverMdnsUnicastAdbService("_adb-tls-connect._tcp", hintIPs: hintIPs, timeoutMs: 450)
    if !unicast.isEmpty { return unicast }
    return discoverBonjourAdbService("_adb-tls-connect._tcp")
}

func discoverBonjourAdbPairing(expectedInstance: String? = nil, hintIPs: [String] = []) -> [BonjourAdbTlsEntry] {
    let unicast = discoverMdnsUnicastAdbService(
        "_adb-tls-pairing._tcp",
        expectedInstance: expectedInstance,
        hintIPs: hintIPs,
        timeoutMs: 650
    )
    if !unicast.isEmpty { return unicast }
    return discoverBonjourAdbService("_adb-tls-pairing._tcp")
}

func runMdnsUnicastProbeCheck() -> Bool {
    // 1. Query packet header sanity
    let q = buildDnsSdQuery(txId: 0x5151, qname: "_adb-tls-pairing._tcp.local.", qtype: dnsTypePTR)
    guard q.count >= 12, q[0] == 0x51, q[1] == 0x51, q[4] == 0x00, q[5] == 0x01 else { return false }

    // 2. Build Pixel 3 XL-style compressed PTR + SRV + TXT + A + AAAA reply
    func makeReply(svcType: String, instance: String, host: String, port: UInt16, ipv4: [UInt8]) -> Data {
        let svcFqdn = dnsServiceFqdn(svcType)
        var b = Data()
        appendU16BE(0x5151, to: &b)
        appendU16BE(0x8400, to: &b)
        appendU16BE(1, to: &b) // QD
        appendU16BE(1, to: &b) // AN (PTR)
        appendU16BE(0, to: &b) // NS
        appendU16BE(3, to: &b) // AR (SRV + A + AAAA)
        let svcOff = UInt16(b.count)
        appendDnsName(svcFqdn, to: &b)
        appendU16BE(dnsTypePTR, to: &b)
        appendU16BE(dnsClassIN, to: &b)
        // AN PTR
        appendU16BE(0xC000 | svcOff, to: &b)
        appendU16BE(dnsTypePTR, to: &b)
        appendU16BE(dnsClassIN, to: &b)
        appendU32BE(120, to: &b)
        let ptrLenPos = b.count
        appendU16BE(0, to: &b)
        let instOff = UInt16(b.count)
        let instBytes = Array(instance.utf8)
        b.append(UInt8(instBytes.count))
        b.append(contentsOf: instBytes)
        appendU16BE(0xC000 | svcOff, to: &b)
        let ptrLen = UInt16(b.count - (ptrLenPos + 2))
        b[ptrLenPos] = UInt8((ptrLen >> 8) & 0xFF)
        b[ptrLenPos + 1] = UInt8(ptrLen & 0xFF)
        // AR SRV
        appendU16BE(0xC000 | instOff, to: &b)
        appendU16BE(dnsTypeSRV, to: &b)
        appendU16BE(dnsClassIN, to: &b)
        appendU32BE(120, to: &b)
        let srvLenPos = b.count
        appendU16BE(0, to: &b)
        appendU16BE(0, to: &b)
        appendU16BE(0, to: &b)
        appendU16BE(port, to: &b)
        let hostOff = UInt16(b.count)
        appendDnsName(host, to: &b)
        let srvLen = UInt16(b.count - (srvLenPos + 2))
        b[srvLenPos] = UInt8((srvLen >> 8) & 0xFF)
        b[srvLenPos + 1] = UInt8(srvLen & 0xFF)
        // AR A
        appendU16BE(0xC000 | hostOff, to: &b)
        appendU16BE(dnsTypeA, to: &b)
        appendU16BE(dnsClassIN, to: &b)
        appendU32BE(120, to: &b)
        appendU16BE(4, to: &b)
        b.append(contentsOf: ipv4)
        // AR AAAA
        appendU16BE(0xC000 | hostOff, to: &b)
        appendU16BE(dnsTypeAAAA, to: &b)
        appendU16BE(dnsClassIN, to: &b)
        appendU32BE(120, to: &b)
        appendU16BE(16, to: &b)
        b.append(contentsOf: [0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42])
        return b
    }

    let reply = makeReply(svcType: "_adb-tls-connect._tcp", instance: "adb-8B2Y0SWD9-vJpVJf", host: "Android.local.", port: 42131, ipv4: [192, 0, 2, 199])
    let parsed = parseDnsSdResponse(reply, serviceType: "_adb-tls-connect._tcp", senderIP: "192.168.1.196")
    guard parsed.missingSrvInstances.isEmpty,
          let first = parsed.entries.first,
          first.serial == "8B2Y0SWD9",
          first.host == "192.168.1.196",
          first.port == 42131 else {
        return false
    }

    // 3. Cyclic compression pointer guard
    var cyclic = [UInt8](repeating: 0, count: 20)
    cyclic[2] = 0x84
    cyclic[7] = 1
    cyclic[12] = 0xC0
    cyclic[13] = 12
    guard parseDnsSdResponse(Data(cyclic), serviceType: "_adb-tls-pairing._tcp", senderIP: "").entries.isEmpty else {
        return false
    }

    // 4. Live loopback UDP mock responder round-trip
    let srvFd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
    guard srvFd >= 0 else { return false }
    var sin = sockaddr_in()
    sin.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    sin.sin_family = sa_family_t(AF_INET)
    sin.sin_port = 0
    sin.sin_addr.s_addr = inet_addr("127.0.0.1")
    let bound = withUnsafePointer(to: &sin) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            bind(srvFd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
    }
    guard bound == 0 else { close(srvFd); return false }
    var len = socklen_t(MemoryLayout<sockaddr_in>.size)
    _ = withUnsafeMutablePointer(to: &sin) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            getsockname(srvFd, $0, &len)
        }
    }
    let srvPort = UInt16(bigEndian: sin.sin_port)
    let pairReply = makeReply(svcType: "_adb-tls-pairing._tcp", instance: "studio-check99", host: "Android.local.", port: 39871, ipv4: [127, 0, 0, 1])
    let doneSem = DispatchSemaphore(value: 0)
    DispatchQueue.global(qos: .utility).async {
        var buf = [UInt8](repeating: 0, count: 1024)
        var peer = sockaddr_in()
        var peerLen = socklen_t(MemoryLayout<sockaddr_in>.size)
        var pfd = pollfd(fd: srvFd, events: Int16(POLLIN), revents: 0)
        if poll(&pfd, 1, 800) > 0 {
            let n = buf.withUnsafeMutableBytes { raw in
                withUnsafeMutablePointer(to: &peer) { ptr in
                    ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                        recvfrom(srvFd, raw.baseAddress, raw.count, 0, $0, &peerLen)
                    }
                }
            }
            if n > 0 {
                pairReply.withUnsafeBytes { raw in
                    _ = withUnsafePointer(to: &peer) { ptr in
                        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                            sendto(srvFd, raw.baseAddress, raw.count, 0, $0, peerLen)
                        }
                    }
                }
            }
        }
        close(srvFd)
        doneSem.signal()
    }
    let hits = discoverMdnsUnicastAdbServiceOnPort(
        "_adb-tls-pairing._tcp",
        expectedInstance: "studio-check99",
        hintIPs: ["127.0.0.1"],
        port: srvPort,
        sendMulticast: false,
        timeoutMs: 700
    )
    _ = doneSem.wait(timeout: .now() + .seconds(1))
    return hits.contains(where: { $0.serial == "studio-check99" && $0.host == "127.0.0.1" && $0.port == 39871 })
}

private func discoverBonjourAdbService(_ serviceType: String) -> [BonjourAdbTlsEntry] {
    let isPairing = (serviceType == "_adb-tls-pairing._tcp")
    let browseTimeout = isPairing ? 850 : 650
    let lookupTimeout = isPairing ? 650 : 450
    let queryTimeout = isPairing ? 450 : 350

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

func parseGetpropAndIpOutput(getpropOut: String, ipOut: String) -> DeviceDetails? {
    var props: [String: String] = [:]
    for rawLine in getpropOut.split(whereSeparator: \.isNewline) {
        let line = String(rawLine).trimmingCharacters(in: .whitespacesAndNewlines)
        guard line.hasPrefix("["),
              let sepRange = line.range(of: "]: ["),
              line.hasSuffix("]") else { continue }
        let key = String(line[line.index(after: line.startIndex)..<sepRange.lowerBound])
        let val = String(line[sepRange.upperBound..<line.index(before: line.endIndex)])
        if !key.isEmpty {
            props[key] = val.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }

    var wlanIP = ""
    var inWlanSection = false
    for rawLine in ipOut.split(whereSeparator: \.isNewline) {
        let line = String(rawLine)
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        if !line.hasPrefix(" ") && !line.hasPrefix("\t") {
            let lower = trimmed.lowercased()
            inWlanSection = lower.contains("wlan0:") || lower.contains("wlan0@") || lower.hasPrefix("wlan0 ")
        }
        if inWlanSection && trimmed.hasPrefix("inet ") {
            let parts = trimmed.split(whereSeparator: \.isWhitespace).map(String.init)
            if parts.count >= 2 {
                let candidate = parts[1].split(separator: "/").first.map(String.init) ?? ""
                if candidate.split(separator: ".").count == 4 && !candidate.hasPrefix("127.") {
                    wlanIP = candidate
                    break
                }
            }
        }
    }
    if wlanIP.isEmpty {
        for key in ["dhcp.wlan0.ipaddress", "vendor.wlan.ip", "net.wlan0.ip"] {
            if let v = props[key], v.split(separator: ".").count == 4, !v.hasPrefix("127.") {
                wlanIP = v
                break
            }
        }
    }

    let serial = props["ro.serialno"] ?? props["ro.boot.serialno"] ?? ""
    guard !serial.isEmpty else { return nil }
    return DeviceDetails(
        serial: serial,
        model: props["ro.product.model"] ?? "",
        androidVersion: props["ro.build.version.release"] ?? "",
        hardware: props["ro.hardware"] ?? "",
        wlanIP: wlanIP
    )
}

func queryDeviceProps(target: String, preferNative: Bool = true) -> DeviceDetails? {
    if preferNative && NativeAdbHelper.isAvailable {
        return NativeAdbHelper.queryDeviceProps(serial: target)
    }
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
    private var autoBridgeLastAttemptBySerial: [String: Date] = [:]
    private var agentPeers: [ContinuityPeerInfo] = []

    static func shouldAutoBridgeTls(
        serial: String,
        port: Int,
        tcp5555Open: Bool,
        lastAttempt: Date?,
        now: Date = Date(),
        cooldownSeconds: TimeInterval = 120
    ) -> Bool {
        if serial.isEmpty || port == 5555 || tcp5555Open {
            return false
        }
        if let last = lastAttempt, now.timeIntervalSince(last) < cooldownSeconds {
            return false
        }
        return true
    }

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
        let preferNative = history.preferences.adbEnginePreferNative && NativeAdbHelper.isAvailable
        let nativeDevices: [NativeAdbDeviceInfo]? = preferNative ? NativeAdbHelper.listDevices() : nil
        let devicesRes: CommandResult = preferNative ? CommandResult(status: 1, output: "") : runCommand(adbPath, ["devices", "-l"])
        let mdnsRes: CommandResult = preferNative ? CommandResult(status: 1, output: "") : runCommand(adbPath, ["mdns", "services"])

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
            let cleanModel = sanitizeModelHint(modelHint).model
            if b.model.isEmpty && !cleanModel.isEmpty { b.model = cleanModel }
            if b.ip.isEmpty && !cand.ip.isEmpty { b.ip = cand.ip }
            if b.port == 0 && cand.port > 0 { b.port = cand.port }

            if let existing = b.wifi {
                let betterTransport = cand.transport.rawValue < existing.transport.rawValue
                let sameTransport = cand.transport == existing.transport
                let candIsIPv4 = !cand.ip.contains(":")
                let existingIsIPv4 = !existing.ip.contains(":")
                let betterFamily = sameTransport && candIsIPv4 && !existingIsIPv4
                let sameFamily = sameTransport && (candIsIPv4 == existingIsIPv4)
                let betterConnected = sameFamily && !cand.needsConnect && existing.needsConnect
                if betterTransport || betterFamily || betterConnected {
                    b.wifi = cand
                    if !cand.ip.isEmpty { b.ip = cand.ip }
                    if cand.port > 0 { b.port = cand.port }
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

        // 1. Parse native Rust ADB devices (when preferred & available) or fallback `adb devices -l`
        if let nativeList = nativeDevices {
            for item in nativeList where item.isOnline {
                let id = !item.addr.isEmpty ? item.addr : item.serial
                guard !id.isEmpty else { continue }
                let (cleanModelHint, mdnsSerialFromModel) = sanitizeModelHint(item.model)
                var modelHint = cleanModelHint
                var transport: TransportKind = .usb
                var ip = item.ip
                var port = item.port
                var serialFromID: String? = normalizeHardwareSerial(item.serial)

                let tLower = item.transport.lowercased()
                let isMdnsTlsOnly = (tLower == "tls")
                if tLower == "tls" || id.hasPrefix("adb-") {
                    transport = .tls
                    if serialFromID == nil { serialFromID = normalizeHardwareSerial(id) ?? mdnsSerialFromModel }
                    if let hp = splitHostPort(id) {
                        if ip.isEmpty { ip = hp.host }
                        if port == 0 { port = hp.port }
                    }
                } else if tLower == "tcp" || tLower == "tcpip" || tLower == "wifi" {
                    if let hp = splitHostPort(id) {
                        if ip.isEmpty { ip = hp.host }
                        if port == 0 { port = hp.port }
                    }
                    transport = (port == 5555) ? .tcpip : .tls
                } else if let hp = splitHostPort(id) {
                    if ip.isEmpty { ip = hp.host }
                    if port == 0 { port = hp.port }
                    transport = (port == 5555) ? .tcpip : .tls
                } else {
                    transport = .usb
                    if serialFromID == nil { serialFromID = normalizeHardwareSerial(id) ?? mdnsSerialFromModel }
                }

                if ip.contains(":"),
                   let s = serialFromID,
                   let existing = buckets[s]?.wifi,
                   !existing.ip.isEmpty,
                   !existing.ip.contains(":") {
                    continue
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
                    if let props = queryDeviceProps(target: id, preferNative: true) {
                        lock.lock()
                        targetSerialCache[id] = props.serial
                        lock.unlock()
                        probedWlanIP = props.wlanIP
                        let resolvedIP = preferIPv4(primary: ip, fallback: props.wlanIP)
                        var upsertPort = port
                        var upsertTransport = transport.label
                        if transport == .tls && port != 5555 {
                            let hasSaved5555 = history.devices.first(where: { $0.serial == props.serial })?.lastPort == 5555
                            let tcp5555Open = !resolvedIP.isEmpty && !resolvedIP.contains(":") && checkTCPOpen(host: resolvedIP, port: 5555, timeoutMs: 450)
                            if tcp5555Open || hasSaved5555 {
                                upsertPort = 5555
                                upsertTransport = "Wi-Fi TCP"
                            }
                        }
                        store.upsertDevice(
                            serial: props.serial,
                            model: props.model,
                            androidVersion: props.androidVersion,
                            hardware: props.hardware,
                            ip: resolvedIP,
                            port: upsertPort,
                            transport: upsertTransport
                        )
                        history = store.load()
                        serialFromID = props.serial
                        if !props.model.isEmpty { modelHint = props.model }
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
                            cand: WifiCandidate(target: id, ip: ip, port: port, transport: transport, needsConnect: isMdnsTlsOnly)
                        )
                    }
                } else {
                    unknownConnectedTargets.append((id, modelHint, ip, port, transport))
                }
            }
        } else if devicesRes.status == 0 {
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
                    if let props = queryDeviceProps(target: id, preferNative: false) {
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

        // 3. Fast TCP check (:5555 or saved tcpip port) for saved devices not yet on :5555 TCP
        for saved in history.devices {
            let existingWifi = buckets[saved.serial]?.wifi
            if existingWifi?.transport == .tcpip || saved.lastIP.isEmpty {
                continue
            }
            var portsToCheck = [5555]
            if saved.lastPort > 0 && saved.lastPort != 5555 {
                portsToCheck.append(saved.lastPort)
            }
            for port in portsToCheck {
                if checkTCPOpen(host: saved.lastIP, port: port, timeoutMs: 450) {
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

        // 3b. Zero-touch auto-bridge saved TLS devices (random reboot port -> :5555) with per-serial cooldown
        for saved in history.devices {
            guard activeModes[saved.serial] == nil,
                  let wifi = buckets[saved.serial]?.wifi,
                  wifi.transport == .tls,
                  wifi.port != 5555 else { continue }

            let tcp5555Open = !wifi.ip.isEmpty && !wifi.ip.contains(":") && checkTCPOpen(host: wifi.ip, port: 5555, timeoutMs: 450)
            if tcp5555Open {
                mergeWifi(
                    saved.serial,
                    modelHint: saved.model,
                    cand: WifiCandidate(
                        target: formatAdbTarget(host: wifi.ip, port: 5555),
                        ip: wifi.ip,
                        port: 5555,
                        transport: .tcpip,
                        needsConnect: true
                    )
                )
                continue
            }

            lock.lock()
            let now = Date()
            let cooldownOk = DeviceScanner.shouldAutoBridgeTls(
                serial: saved.serial,
                port: wifi.port,
                tcp5555Open: false,
                lastAttempt: autoBridgeLastAttemptBySerial[saved.serial],
                now: now
            )
            let shouldBridge = cooldownOk && autoBridgedTlsTargets.insert(wifi.target).inserted
            if shouldBridge {
                autoBridgeLastAttemptBySerial[saved.serial] = now
            }
            lock.unlock()
            if !shouldBridge { continue }

            let tlsTarget = wifi.target
            let fallbackHost = wifi.ip
            let storeRef = store
            let useNativeBridge = preferNative
            DispatchQueue.global(qos: .utility).async {
                if useNativeBridge {
                    var preProps: DeviceDetails?
                    if fallbackHost.isEmpty || fallbackHost.contains(":") {
                        let preConn = NativeAdbHelper.connect(
                            addr: tlsTarget,
                            transport: .tls,
                            enableTcpip5555: false,
                            timeoutMs: 10_000
                        )
                        if preConn.ok {
                            preProps = NativeAdbHelper.queryDeviceProps(serial: tlsTarget, timeoutMs: 4_000)
                        }
                    }
                    let connRes = NativeAdbHelper.connect(
                        addr: tlsTarget,
                        transport: .tls,
                        enableTcpip5555: true,
                        timeoutMs: 12_000
                    )
                    guard connRes.ok && connRes.tcpip5555 else { return }
                    let wlanIP = preProps?.wlanIP ?? ""

                    var chosenHost = ""
                    let deadline = Date().addingTimeInterval(2.0)
                    while Date() < deadline {
                        if !wlanIP.isEmpty && checkTCPOpen(host: wlanIP, port: 5555, timeoutMs: 300) {
                            chosenHost = wlanIP
                            break
                        } else if !fallbackHost.isEmpty && checkTCPOpen(host: fallbackHost, port: 5555, timeoutMs: 300) {
                            chosenHost = fallbackHost
                            break
                        }
                        Thread.sleep(forTimeInterval: 0.25)
                    }
                    if !chosenHost.isEmpty {
                        let target5555 = formatAdbTarget(host: chosenHost, port: 5555)
                        let tcpConn = NativeAdbHelper.connect(addr: target5555, transport: .tcp, enableTcpip5555: false, timeoutMs: 8_000)
                        let postProps = preProps ?? (tcpConn.ok ? NativeAdbHelper.queryDeviceProps(serial: target5555, timeoutMs: 4_000) : nil)
                        storeRef.upsertDevice(
                            serial: postProps?.serial ?? tcpConn.serial ?? connRes.serial ?? saved.serial,
                            model: postProps?.model ?? tcpConn.model ?? connRes.model ?? saved.model,
                            androidVersion: postProps?.androidVersion ?? saved.androidVersion,
                            hardware: postProps?.hardware ?? saved.hardware,
                            ip: chosenHost,
                            port: 5555,
                            transport: "Wi-Fi TCP"
                        )
                    }
                    return
                }
                if wifi.needsConnect {
                    let conn = runCommand(adbPath, ["connect", tlsTarget])
                    guard conn.status == 0 || conn.output.contains("connected") else { return }
                }
                let props = queryDeviceProps(target: tlsTarget, preferNative: false)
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
                        if preferNative {
                            _ = NativeAdbHelper.connect(
                                addr: candidateTarget,
                                transport: (candPort == 5555) ? .tcp : .auto,
                                enableTcpip5555: false,
                                timeoutMs: 6_000
                            )
                        } else {
                            _ = runCommand(adbPath, ["connect", candidateTarget])
                        }
                        if let props = queryDeviceProps(target: candidateTarget, preferNative: preferNative) {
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

// MARK: - Native Rust ADB Control-Plane Models (v8.0 — 1:1 Parity with Rust)

enum AdbServerOwnerKind: String, Codable, Equatable, Sendable {
    case omniRust = "omni_rust"
    case externalGoogleAdb = "external_google_adb"
    case none = "none"
    case unknown = "unknown"

    static func parse(_ raw: String?) -> AdbServerOwnerKind {
        let s = (raw ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch s {
        case "omni_rust", "omnirust", "omnirustdaemon", "omni_rust_daemon":
            return .omniRust
        case "external_google_adb", "externalgoogleadb", "google_adb", "android_studio":
            return .externalGoogleAdb
        case "none", "not_running", "notrunning", "stopped":
            return .none
        default:
            return .unknown
        }
    }
}

enum AdbControlPlaneMode: String, Codable, Equatable, Sendable {
    case rustNative = "rust_native"
    case hybridAndroidStudio = "hybrid_android_studio"
    case rustUdsOnly = "rust_uds_only"
    case unknown = "unknown"

    static func parse(
        _ raw: String?,
        owner: AdbServerOwnerKind,
        udsActive: Bool,
        tcp5037Bound: Bool
    ) -> AdbControlPlaneMode {
        let s = (raw ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch s {
        case "rust_native", "rustnative":
            return .rustNative
        case "hybrid_android_studio", "hybridandroidstudio", "hybrid":
            return .hybridAndroidStudio
        case "rust_uds_only", "rustudsonly", "uds_only":
            return .rustUdsOnly
        default:
            if owner == .omniRust && tcp5037Bound { return .rustNative }
            if owner == .externalGoogleAdb { return .hybridAndroidStudio }
            if udsActive || owner == .omniRust { return .rustUdsOnly }
            return .unknown
        }
    }
}

struct AdbBloomStatsSnapshot: Equatable, Sendable {
    var checks: UInt64 = 0
    var hits: UInt64 = 0
    var rotations: UInt64 = 0
    var replayRejects: UInt64 = 0
    var generation: UInt64 = 0
}

struct AdbLaneInfo: Equatable, Sendable {
    var laneId: String
    var kind: String
    var appId: String
    var peerPid: UInt32?
    var viaUds: Bool
    var priority: String
    var packetsHandled: UInt64
}

struct NativeAdbDeviceInfo: Equatable, Sendable {
    var serial: String
    var addr: String
    var state: String
    var model: String
    var transport: String
    var ip: String
    var port: Int

    var isOnline: Bool {
        let s = state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return s.isEmpty || s == "device" || s == "online" || s == "connected"
    }
}

struct NativeAdbPairResult: Equatable, Sendable, CustomStringConvertible {
    let ok: Bool
    let addr: String
    let deviceGuid: String?
    let latencyMs: UInt64
    let error: String?

    var description: String {
        "NativeAdbPairResult(ok=\(ok), addr=\(addr), deviceGuid=\(deviceGuid ?? "nil"), latencyMs=\(latencyMs), hasError=\(error != nil))"
    }
}

struct NativeAdbConnectResult: Equatable, Sendable {
    let ok: Bool
    let addr: String
    let transport: String
    let model: String?
    let serial: String?
    let tcpip5555: Bool
    let latencyMs: UInt64
    let error: String?
}

struct NativeAdbTakeoverResult: Equatable, Sendable {
    let ok: Bool
    let previousOwner: String
    let owner: String
    let tcp5037Bound: Bool
    let auditHash: String?
    let error: String?
}

struct AdbControlPlaneSnapshot: Equatable, Sendable {
    var ok: Bool
    var owner: AdbServerOwnerKind
    var udsActive: Bool
    var udsPath: String
    var tcp5037Bound: Bool
    var mode: AdbControlPlaneMode
    var omniSignedCount: UInt64
    var externalAdbCount: UInt64
    var realtimeDispatched: UInt64
    var bulkDispatched: UInt64
    var realtimePreemptions: UInt64
    var blockedByPolicy: UInt64
    var bloomChecks: UInt64
    var bloomHits: UInt64
    var bloomRotations: UInt64
    var bloomReplayRejects: UInt64
    var bloomGeneration: UInt64
    var usbDirectCount: UInt64
    var tlsDeviceCount: UInt64
    var activeDevices: UInt64
    var cedarProfile: String
    var error: String?

    static let initialPlaceholder = AdbControlPlaneSnapshot(
        ok: false,
        owner: .unknown,
        udsActive: false,
        udsPath: "~/.omni-cute/adb.sock",
        tcp5037Bound: false,
        mode: .rustUdsOnly,
        omniSignedCount: 0,
        externalAdbCount: 0,
        realtimeDispatched: 0,
        bulkDispatched: 0,
        realtimePreemptions: 0,
        blockedByPolicy: 0,
        bloomChecks: 0,
        bloomHits: 0,
        bloomRotations: 0,
        bloomReplayRejects: 0,
        bloomGeneration: 0,
        usbDirectCount: 0,
        tlsDeviceCount: 0,
        activeDevices: 0,
        cedarProfile: GapSafetyProfile.standard.rawValue,
        error: nil
    )

    var effectiveMode: AdbControlPlaneMode {
        if mode != .unknown { return mode }
        return AdbControlPlaneMode.parse(nil, owner: owner, udsActive: udsActive, tcp5037Bound: tcp5037Bound)
    }

    var headerPillTitle: String {
        switch effectiveMode {
        case .rustNative:
            return "Rust ADB :5037"
        case .hybridAndroidStudio:
            return "Hybrid • Android Studio :5037"
        case .rustUdsOnly, .unknown:
            return "Rust UDS"
        }
    }

    var canTakeover: Bool {
        owner == .externalGoogleAdb || effectiveMode == .hybridAndroidStudio
    }

    var resolvedCedarProfile: GapSafetyProfile {
        let lower = cedarProfile.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch lower {
        case "strict": return .strict
        case "allowsecure", "allow_secure", "allow-secure": return .allowSecure
        default: return .standard
        }
    }

    private static func uint64Value(_ raw: Any?) -> UInt64 {
        if let u = raw as? UInt64 { return u }
        if let i = raw as? Int, i >= 0 { return UInt64(i) }
        if let n = raw as? NSNumber {
            let v = n.int64Value
            return v >= 0 ? UInt64(v) : 0
        }
        if let s = raw as? String, let u = UInt64(s) { return u }
        return 0
    }

    private static func boolValue(_ raw: Any?) -> Bool? {
        if let b = raw as? Bool { return b }
        if let n = raw as? NSNumber { return n.boolValue }
        return nil
    }

    static func fromCliJsonData(_ data: Data) -> AdbControlPlaneSnapshot? {
        guard let obj = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any] else {
            return nil
        }
        return fromDictionary(obj, lanes: nil, bloomOverride: nil)
    }

    static func fromGraphQLData(_ data: Data) -> AdbControlPlaneSnapshot? {
        guard let root = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any],
              let gData = root["data"] as? [String: Any],
              let statusObj = gData["adbControlPlaneStatus"] as? [String: Any] else {
            return nil
        }
        let lanesArr = gData["adbLanes"] as? [[String: Any]]
        let bloomObj = (gData["adbBloomStats"] as? [String: Any]) ?? (statusObj["bloom"] as? [String: Any])
        return fromDictionary(statusObj, lanes: lanesArr, bloomOverride: bloomObj)
    }

    static func parseLanes(fromGraphQLData data: Data) -> [AdbLaneInfo]? {
        guard let root = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any],
              let gData = root["data"] as? [String: Any],
              let arr = gData["adbLanes"] as? [[String: Any]] else {
            return nil
        }
        return arr.map { item in
            let pidVal = item["peerPid"] as? NSNumber
            return AdbLaneInfo(
                laneId: item["laneId"] as? String ?? "",
                kind: item["kind"] as? String ?? "",
                appId: item["appId"] as? String ?? "",
                peerPid: pidVal.flatMap { $0.int64Value >= 0 ? UInt32($0.uint64Value) : nil },
                viaUds: boolValue(item["viaUds"]) ?? false,
                priority: item["priority"] as? String ?? "",
                packetsHandled: uint64Value(item["packetsHandled"])
            )
        }
    }

    static func parseBloomStats(fromGraphQLData data: Data) -> AdbBloomStatsSnapshot? {
        guard let root = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any],
              let gData = root["data"] as? [String: Any] else {
            return nil
        }
        let bloomObj = (gData["adbBloomStats"] as? [String: Any])
            ?? ((gData["adbControlPlaneStatus"] as? [String: Any])?["bloom"] as? [String: Any])
        guard let bloomObj else { return nil }
        return AdbBloomStatsSnapshot(
            checks: uint64Value(bloomObj["checks"] ?? bloomObj["bloomChecks"]),
            hits: uint64Value(bloomObj["prefilterHits"] ?? bloomObj["hits"] ?? bloomObj["bloomHits"]),
            rotations: uint64Value(bloomObj["rotations"] ?? bloomObj["bloomRotations"]),
            replayRejects: uint64Value(bloomObj["replayRejects"]),
            generation: uint64Value(bloomObj["generation"])
        )
    }

    private static func fromDictionary(
        _ obj: [String: Any],
        lanes: [[String: Any]]?,
        bloomOverride: [String: Any]?
    ) -> AdbControlPlaneSnapshot {
        let ok = boolValue(obj["ok"]) ?? true
        let owner = AdbServerOwnerKind.parse(obj["owner"] as? String)
        let udsPath = (obj["udsPath"] as? String) ?? (obj["udsEndpoint"] as? String) ?? "~/.omni-cute/adb.sock"
        let udsActive = boolValue(obj["udsActive"]) ?? !udsPath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let tcpEndpoint = (obj["tcpEndpoint"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let tcp5037Bound = boolValue(obj["tcp5037Bound"]) ?? (!tcpEndpoint.isEmpty && owner == .omniRust)
        let mode = AdbControlPlaneMode.parse(
            obj["mode"] as? String,
            owner: owner,
            udsActive: udsActive,
            tcp5037Bound: tcp5037Bound
        )

        var omniSigned = uint64Value(obj["omniSignedCount"])
        var externalAdb = uint64Value(obj["externalAdbCount"])
        if let lanes, obj["omniSignedCount"] == nil && obj["externalAdbCount"] == nil {
            for lane in lanes {
                let kind = (lane["kind"] as? String ?? "").lowercased()
                if kind.contains("omni") || kind.contains("signed") || kind.contains("realtime") {
                    omniSigned += 1
                } else if !kind.isEmpty {
                    externalAdb += 1
                }
            }
        }

        let bloomObj = bloomOverride ?? (obj["bloom"] as? [String: Any])
        let bloomChecks = uint64Value(obj["bloomChecks"] ?? bloomObj?["checks"])
        let bloomHits = uint64Value(obj["bloomHits"] ?? bloomObj?["prefilterHits"] ?? bloomObj?["hits"])
        let bloomRotations = uint64Value(obj["bloomRotations"] ?? bloomObj?["rotations"])
        let bloomReplayRejects = uint64Value(obj["replayRejects"] ?? bloomObj?["replayRejects"])
        let bloomGeneration = uint64Value(obj["generation"] ?? bloomObj?["generation"])

        let cedarRaw = (obj["cedarProfile"] as? String) ?? (obj["safetyProfile"] as? String) ?? GapSafetyProfile.standard.rawValue
        let errStr = (obj["error"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)

        return AdbControlPlaneSnapshot(
            ok: ok,
            owner: owner,
            udsActive: udsActive,
            udsPath: udsPath.isEmpty ? "~/.omni-cute/adb.sock" : udsPath,
            tcp5037Bound: tcp5037Bound,
            mode: mode,
            omniSignedCount: omniSigned,
            externalAdbCount: externalAdb,
            realtimeDispatched: uint64Value(obj["realtimeDispatched"] ?? obj["realtimePkts"]),
            bulkDispatched: uint64Value(obj["bulkDispatched"] ?? obj["bulkPkts"]),
            realtimePreemptions: uint64Value(obj["realtimePreemptions"]),
            blockedByPolicy: uint64Value(obj["blockedByPolicy"]),
            bloomChecks: bloomChecks,
            bloomHits: bloomHits,
            bloomRotations: bloomRotations,
            bloomReplayRejects: bloomReplayRejects,
            bloomGeneration: bloomGeneration,
            usbDirectCount: uint64Value(obj["usbDirectCount"]),
            tlsDeviceCount: uint64Value(obj["tlsDeviceCount"]),
            activeDevices: uint64Value(obj["activeDevices"]),
            cedarProfile: cedarRaw.isEmpty ? GapSafetyProfile.standard.rawValue : cedarRaw,
            error: (errStr?.isEmpty == false) ? errStr : nil
        )
    }
}

struct GapPendingApproval: Equatable {
    let taskId: String
    let approvalId: String
    let action: String
    let summary: String
    let sideEffect: String
}

enum GapGatewayClient {
    static let defaultBaseURL = "http://127.0.0.1:5577"

    static func looksLikeGraphQL(_ raw: String) -> Bool {
        var rest = Substring(raw)
        while true {
            while let first = rest.first, first.isWhitespace {
                rest = rest.dropFirst()
            }
            if rest.hasPrefix("#") {
                if let nl = rest.firstIndex(of: "\n") {
                    rest = rest[rest.index(after: nl)...]
                    continue
                } else {
                    return false
                }
            }
            break
        }
        if rest.hasPrefix("{") {
            return true
        }
        for kw in ["query", "mutation", "subscription", "fragment"] {
            if rest.hasPrefix(kw) {
                let after = rest.dropFirst(kw.count)
                if let c = after.first, c.isWhitespace || c == "{" || c == "(" {
                    return true
                }
            }
        }
        return false
    }

    private static func parseApprovalRequiredMessage(_ msg: String) -> (taskId: String, approvalId: String, action: String)? {
        guard let tidRange = msg.range(of: "taskId="),
              let aidRange = msg.range(of: "approvalId=") else {
            return nil
        }
        let terminators: Set<Character> = [",", ")", " ", "\n"]
        let tidTail = msg[tidRange.upperBound...]
        let tidEnd = tidTail.firstIndex(where: { terminators.contains($0) }) ?? tidTail.endIndex
        let taskId = tidTail[..<tidEnd].trimmingCharacters(in: .whitespacesAndNewlines)

        let aidTail = msg[aidRange.upperBound...]
        let aidEnd = aidTail.firstIndex(where: { terminators.contains($0) }) ?? aidTail.endIndex
        let approvalId = aidTail[..<aidEnd].trimmingCharacters(in: .whitespacesAndNewlines)
        guard !taskId.isEmpty, !approvalId.isEmpty else { return nil }

        var action = ""
        if let openBt = msg.firstIndex(of: "`") {
            let after = msg[msg.index(after: openBt)...]
            if let closeBt = after.firstIndex(of: "`") {
                action = after[..<closeBt].trimmingCharacters(in: .whitespacesAndNewlines)
            }
        }
        return (taskId, approvalId, action)
    }

    static func extractAllPendingApprovals(from data: Data) -> [GapPendingApproval] {
        guard let root = try? JSONSerialization.jsonObject(with: data, options: []) else {
            return []
        }
        return extractAllPendingApprovals(from: root)
    }

    static func extractAllPendingApprovals(from root: Any) -> [GapPendingApproval] {
        var out: [GapPendingApproval] = []
        var seen: Set<String> = []
        func push(_ item: GapPendingApproval) {
            guard !item.taskId.isEmpty, !item.approvalId.isEmpty else { return }
            let key = "\(item.taskId)\u{0}\(item.approvalId)"
            if seen.insert(key).inserted {
                out.append(item)
            }
        }
        func scanTask(_ task: [String: Any]) {
            let fallbackTid = ((task["id"] as? String) ?? (task["taskId"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if let pa = task["pendingApproval"] as? [String: Any] {
                let tid = (pa["taskId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
                let aid = ((pa["approvalId"] as? String) ?? (pa["id"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                push(GapPendingApproval(
                    taskId: (tid?.isEmpty == false) ? tid! : fallbackTid,
                    approvalId: aid,
                    action: (pa["action"] as? String) ?? "",
                    summary: (pa["summary"] as? String) ?? "",
                    sideEffect: (pa["sideEffect"] as? String) ?? "IRREVERSIBLE"
                ))
            }
            if let arr = task["pendingApprovals"] as? [[String: Any]] {
                for pa in arr {
                    let tid = (pa["taskId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let aid = ((pa["approvalId"] as? String) ?? (pa["id"] as? String) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    push(GapPendingApproval(
                        taskId: (tid?.isEmpty == false) ? tid! : fallbackTid,
                        approvalId: aid,
                        action: (pa["action"] as? String) ?? "",
                        summary: (pa["summary"] as? String) ?? "",
                        sideEffect: (pa["sideEffect"] as? String) ?? "IRREVERSIBLE"
                    ))
                }
            }
        }
        func scanObject(_ anyVal: Any) {
            guard let obj = anyVal as? [String: Any] else { return }
            scanTask(obj)
            if let errs = obj["errors"] as? [[String: Any]] {
                for err in errs {
                    let ext = err["extensions"] as? [String: Any]
                    let code = (ext?["code"] as? String) ?? ""
                    let msg = (err["message"] as? String) ?? ""
                    if (code == "GAP_APPROVAL_REQUIRED" || code == "APPROVAL_REQUIRED" || msg.contains("approval required for")),
                       let parsed = parseApprovalRequiredMessage(msg) {
                        push(GapPendingApproval(
                            taskId: parsed.taskId,
                            approvalId: parsed.approvalId,
                            action: parsed.action,
                            summary: msg,
                            sideEffect: "IRREVERSIBLE"
                        ))
                    }
                }
            }
            if let dataObj = obj["data"] as? [String: Any],
               let gapObj = dataObj["gap"] as? [String: Any] {
                if let tasksObj = gapObj["tasks"] as? [String: Any],
                   let nodes = tasksObj["nodes"] as? [[String: Any]] {
                    for node in nodes { scanTask(node) }
                }
                for key in ["task", "submitTask", "runPipeline", "decideApproval"] {
                    if let sub = gapObj[key] { scanObject(sub) }
                }
            }
            if let resultObj = obj["result"] as? [String: Any],
               let taskObj = resultObj["task"] {
                scanObject(taskObj)
            }
            if let artifacts = obj["artifacts"] as? [[String: Any]] {
                for art in artifacts {
                    if let parts = art["parts"] as? [[String: Any]] {
                        for part in parts {
                            if let partData = part["data"] { scanObject(partData) }
                        }
                    }
                }
            }
        }
        scanObject(root)
        return out
    }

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

    static func fetchSchemaIntrospection(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let query = #"{ __schema { queryType { name } mutationType { name } types { kind name description } } query: __type(name: "Query") { name fields { name description } } mutation: __type(name: "Mutation") { name fields { name description } } workflowStep: __type(name: "omni_cute_WorkflowStepInput") { name description inputFields { name description } } }"#
        executeGraphQL(baseURL: baseURL, query: query, safetyProfile: safetyProfile, completion: completion)
    }

    static func fetchPendingApprovals(
        baseURL: String,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let query = "{ gap { tasks(filter: { state: [INPUT_REQUIRED] }) { nodes { id state pendingApproval { id action summary sideEffect } } } } }"
        executeGraphQL(baseURL: baseURL, query: query, safetyProfile: safetyProfile, completion: completion)
    }

    static func decideApproval(
        baseURL: String,
        taskId: String,
        approvalId: String,
        approve: Bool,
        note: String = "Omni-Cute Swift operator",
        bearerToken: String? = nil,
        safetyProfile: GapSafetyProfile = .standard,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let query = "mutation DecideApproval($taskId: ID!, $approvalId: ID!, $decision: ApprovalDecision!, $note: String) { gap { decideApproval(taskId: $taskId, approvalId: $approvalId, decision: $decision, note: $note) { id state pendingApproval { id action summary sideEffect } error { code message } } } }"
        let vars: [String: Any] = [
            "taskId": taskId,
            "approvalId": approvalId,
            "decision": approve ? "APPROVE" : "DENY",
            "note": note,
        ]
        executeGraphQL(baseURL: baseURL, query: query, variables: vars, bearerToken: bearerToken, safetyProfile: safetyProfile, completion: completion)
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
        variables: [String: Any]? = nil,
        bearerToken: String? = nil,
        safetyProfile: GapSafetyProfile,
        completion: @escaping (Result<GapResponseSnapshot, Error>) -> Void
    ) {
        let base = normalizedBaseURL(baseURL)
        var payload: [String: Any] = ["query": query]
        if let variables {
            payload["variables"] = variables
        }
        guard let url = URL(string: "\(base)/graphql"),
              let body = try? JSONSerialization.data(withJSONObject: payload, options: []) else {
            completion(.failure(NSError(domain: "GapGateway", code: 3, userInfo: [NSLocalizedDescriptionKey: "Invalid GraphQL request"])))
            return
        }
        var req = URLRequest(url: url, timeoutInterval: 15.0)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/graphql-response+json, application/json", forHTTPHeaderField: "Accept")
        if let tok = bearerToken?.trimmingCharacters(in: .whitespacesAndNewlines), !tok.isEmpty {
            req.setValue("Bearer \(tok)", forHTTPHeaderField: "Authorization")
        }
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
