# omni-cute — Ultra-Low-Latency Android VM Mirroring, Pure-Rust ADB, Continuity & GAP AI Agent (v7.1)

Hệ sinh thái điều khiển, trình chiếu phần cứng độ trễ siêu thấp (Wi-Fi / USB / P2P Relay / **Desktop LAN Relay**) và tự động hóa thiết bị Android trên **macOS (Universal2 Intel + Apple Silicon)**, **Windows (x86_64 + ARM64)**, **Linux (x86_64 + ARM64 — NixOS, Ubuntu/Debian, Arch)** và **Android-to-Android**.

---

## Kiến trúc & Điểm nổi bật (v7.1)

### 1. Video Engine, Zero-Copy GPU & Codec Thế hệ mới
- **Zero-Copy GPU (`IOSurface -> Metal`)**: Trên macOS Rust (`wgpu` Metal backend), khung hình NV12 giải mã từ `VideoToolbox` được ánh xạ trực tiếp từ `CVPixelBufferGetIOSurface` sang `MTLTexture` (`R8Unorm` + `RG8Unorm`) qua `wgpu::hal::api::Metal` — bỏ qua bước copy CPU → GPU trong hot path (giữ fallback `queue.write_texture` cho DX12/Vulkan/GLES và chụp ảnh theo yêu cầu).
- **HEVC (H.265) / AV1 + Intra-Refresh**:
  - `android-server/` v7.0 hỗ trợ chọn codec `Auto / H.264 / HEVC / AV1` (`MediaCodec`, ưu tiên `c2.qti.hevc.encoder` / HW encoder, `KEY_LATENCY = 1`, `KEY_OPERATING_RATE`, `KEY_INTRA_REFRESH_PERIOD`).
  - Client giải mã phần cứng đồng bộ trên **macOS Swift** (`AVSampleBufferDisplayLayer` + `CMVideoFormatDescriptionCreateFromHEVCParameterSets`), **macOS Rust** (`VideoToolbox`), **Linux** (GStreamer `h265parse`/`av1parse` VA-API/NVDEC/Vulkan/dav1d), **Windows** (Media Foundation HEVC MFT), và **Android Controller** (`MediaCodec` HEVC/H.264).
- **Idle-Zero VRR**: Khi màn hình tĩnh quá `1.5s` không có thao tác hay thay đổi khung hình, encoder tự giảm nhịp lặp về ~`1 fps` để tiết kiệm pin và giảm nhiệt tối đa, đánh thức tức thì khi chạm hoặc có chuyển động.
- **Thermal-Aware ABR (`AeronRateController`)**: Tích hợp cảm biến nhiệt từ `DeviceHealthMonitor` (`thermal_cap`, mặc định `40.0°C`) tự động hạ và phục hồi bitrate mượt mà cùng thuật toán AIMD khi máy nóng.
- **GPU YUV Shader & Xoay 4 góc**: Shader WGSL **BT.709 NV12/I420 → RGB** kèm xoay GPU `0°/90°/180°/270°` và ma trận nghịch đảo tọa độ chạm/cuộn/pinch chuẩn từng pixel (`CMD_SET_ORIENTATION`).

### 2. Transport Aeron-Style, Cauchy RS-FEC, USB Direct & P2P Relay
- **Cauchy `GF(2^8)` Reed-Solomon FEC (`ReedSolomonGf256`)**: Đa thức `0x11D`, sinh `2`, ma trận Cauchy `M[p][d] = gfInv(p ^ (4 + d))` với `1..4` gói parity (`FLAG_RS_FEC = 0x40`) khôi phục tới **4 gói mất liên tiếp (burst loss)**; tự động fallback về XOR FEC khi `dataCount > 250`.
- **DSCP Network QoS**: Đánh dấu `IP_TOS = 0xB8` (Expedited Forwarding, fallback `0x80` CS4) cho luồng UDP video, control và multicast.
- **USB Direct (RNDIS/NCM/Apple USB Ethernet) + Pure-Rust ADB (`127.0.0.1:5037`)**: Tự động phát hiện giao diện USB Ethernet trực tiếp (`detect_usb_direct_iface_ips`), tinh chỉnh buffer TCP `2 MB` + `TCP_NODELAY`, truyền không mất gói qua `localabstract:` tới `28 Mbps @ 60 fps`, kèm nút bật `:5555` 1 chạm.
- **P2P Relay (`P2pRelaySocket`, `CMD_SET_RELAY_TARGET`)**: Hỗ trợ kết nối ngoài LAN qua UDP relay có xác thực `RLY1` (`relay://host:port/token` hoặc `host:port`).
- **Automatic Desktop LAN Relay Bridge (`ORLY` v1, cổng TCP `:5571` + UDP bridge tự động — v7.1)**: Mọi Desktop (`Omni-Cute` Swift / Rust) tự động quảng bá `"relayPort"` qua Continuity `"PXDR"` v2 và phục vụ probe mục tiêu (`CMD_PING_TARGET`), đường hầm TCP ADB/Continuity (`CMD_TCP_TUNNEL`), và cầu nối UDP video/audio+mic 2 chiều (`CMD_UDP_BRIDGE`) chỉ trong dải IP LAN nội bộ. Khi 2 máy Android gặp router/Mesh chặn gói trả về giữa các máy trạm (AP/STA isolation), Android Controller tự động chuyển sang Relay qua Mac/PC mà không cần cấu hình tay.
- **Selective IDR NAK (`CMD_NACK_IDR`) & LAN Multicast `1 -> N` (`239.255.42.1:5600/5601`)**: Hồi phục mất mảnh Keyframe IDR trong ~6–10 ms và phát đồng thời 1 luồng cho nhiều thiết bị Watch-Only.

### 3. Virtual Display, Virtual Webcam, Gamepad, Fleet Grid & System Tray
- **Virtual Secondary Display (`CMD_SET_VIRTUAL_DISPLAY`)**: Tạo màn hình ảo độc lập và mở ứng dụng riêng (`am start --display <id>`) với `InputInjector` tự điều hướng chạm/nhập liệu đúng display và khôi phục về màn hình chính `0` khi tắt.
- **Virtual Webcam (`CMD_SET_CAMERA_STREAM`)**: Truyền trực tiếp Camera sau/trước (`Camera2` → encoder surface, `FLAG_CAMERA_STREAM`) làm luồng webcam chất lượng cao.
- **Gamepad Passthrough (`CMD_GAMEPAD_EVENT`)**: Ánh xạ tay cầm (`GameController` `GCController` trên macOS Swift; HID/bàn phím sang nút/analog/trigger/hat trên Rust) vào `SOURCE_GAMEPAD` / `SOURCE_JOYSTICK` Android.
- **Fleet Grid & Dark Graphite Studio UI (100% Vector SVG)**: Quản lý và xếp lưới nhiều thiết bị cùng lúc trên Dashboard; giao diện đồng nhất Dark Graphite với icon SVG chuẩn nét (không emoji runtime).
- **Cross-Platform System Tray**:
  - **macOS**: Native `NSStatusBar` (`AppKit`) Menu Bar item.
  - **Windows**: Native `Shell_NotifyIconW` tray + menu chuột phải.
  - **Linux**: D-Bus `org.kde.StatusNotifierItem` (pure-Rust, không cần `libdbus-1-dev`).
  - Đóng cửa sổ chính sẽ thu gọn xuống khay hệ thống để giữ Continuity, NotifBridge và GAP AI Agent chạy nền liên tục.
- **Offload & Đồng bộ Âm thanh 3 Chế độ (`AUDS`/`AUDU`)**: Độc lập cho Media & Đàm thoại (`Chỉ máy gốc` • `Đồng bộ 2 máy` có bù trễ `0–150 ms` + chống hú • `Chỉ remote`), hỗ trợ `AUDU` Mic Uplink + Bluetooth HFP Bridge, dùng `AudioToolbox` (macOS), PulseAudio/PipeWire/ALSA (Linux), WASAPI (Windows), `AudioTrack` (Android).
- **Continuity LAN `"PXDR"` v2 (cổng `5567`)**: AirDrop tệp 2 chiều (OmniDrop), Universal Clipboard chống dội vòng, thông báo thời gian thực, GPS Mock, Secure UI Tree & Haptic.

---

## GraphProtocol (`GAP v1.5.1`) AI Agent (`pixel-gap`)

Omni-Cute v7.4 tích hợp sẵn **Embedded Graph Agent Protocol (`GAP v1.5.1`)** (upstream `GraphProtocol` commit `8c01842`, Milestone M20 Security Hardening, `crates/pixel-gap/`) biến thiết bị Android thành endpoint AI agent chuẩn hóa với **100% production crates không dùng `unsafe`**, **`gap-approval-v2`**, **Computer Use (`gap-ngc-browser` / `gap-ngc-computer`)**, **System-1 Decision Router v2**, **Cedar Policy Guard**, và nhật ký kiểm toán **BLAKE3 hash-chained**.

- **Bản vá bảo mật M20 (`GAP v1.5.1`)**: Xóa bỏ toàn bộ `unsafe` ở workspace upstream, vá `EgressGuard` IMDS bypass, nâng cấp `ApprovalProof` lên `gap-approval-v2`, vá macOS Seatbelt `dyld`, khóa quyền `0o700`/`0o600` cho SQLite & `receipt-signing.key`, sửa hợp đồng GraphQL/wire cho `computerListWindows` / `computerFindNodes` / `computerCaptureScreen`, và chặn bypass path-segment / multi-suffix trong `allowed_apps`.
- **System-1 Decision Router v2 (`Query.gap.decide` + `[router]`)**: Hỗ trợ `LayaCandle` in-process, `NandhaKishorM/laya` `0.6.0` / `Vega-U` (`laya_serve`, conformal `min_confidence` + `max_len` tới `73,728` token), TypeSafe `Jev 1.16.0 LTSafe` (`jev_lts`), và Google `Gemini Decision 2` (`gemini_decisions`) qua HTTPS PQC `gap-net` gốc, đồng thời kiểm tra nghiêm ngặt tiêu chí 2 khóa `{"false","true"}` cho câu hỏi `NOUL` và tích hợp bản vá chống tràn stack `LockFreeLog` + `Box::pin`.

### Khởi chạy nhanh (CLI & Studio UI)

```bash
# Khởi động GAP v1.5.1 AI Agent gateway (HTTP + tùy chọn UDS IPC / PQC LAN / S1 Router)
pixel-mirror agent serve --http 127.0.0.1:5577 --profile standard
pixel-mirror agent serve --http 127.0.0.1:5577 --profile standard --s1-provider laya_candle
pixel-mirror agent serve --http 127.0.0.1:5577 --profile strict --pqc-lan --s1-provider gemini_decisions --s1-endpoint https://router.example.com/v1beta/decisions --s1-key-env GEMINI_API_KEY

# Gửi prompt tiếng Việt hoặc tiếng Anh trực tiếp qua A2A agent
pixel-mirror agent prompt "kiểm tra pin"
pixel-mirror agent prompt "mở com.android.settings rồi bấm Network"

# Kiểm tra trạng thái gateway & nhật ký kiểm toán BLAKE3
pixel-mirror agent status
pixel-mirror agent audit
```

Hoặc mở panel **AI Agent (GAP)** ngay trong GUI trên cả **macOS Swift** và **Rust Desktop** để bật/tắt gateway, đổi Cedar Safety Profile, nhập prompt tiếng Việt/Anh và theo dõi audit log trực tiếp.

### HTTP / IPC / PQC Endpoints

| Endpoint | Giao thức | Chức năng |
| :--- | :--- | :--- |
| `http://127.0.0.1:5577/graphql` | GAP-QL (GraphQL) | Truy vấn `devices`, `deviceHealth`, `screenTree`, `notifications` (bọc thẻ `<gap:untrusted>` chống prompt injection), `installedApps`, `clipboard`, `screenshot`; Thực thi mutation `tap`, `tapNode`, `swipe`, `typeText`, `pressKey`, `launchApp`, `setOrientation`, `setClipboard`, `dismissNotification`, `runWorkflow`. |
| `http://127.0.0.1:5577/a2a` | A2A JSON-RPC / Text | Agent tự động hóa đa bước bằng tiếng Việt & tiếng Anh (`OmniCuteA2aAgent`). |
| `http://127.0.0.1:5577/.well-known/agent-card.json` | A2A Agent Card | Khám phá năng lực agent, skills và URL dịch vụ chuẩn A2A. |
| `http://127.0.0.1:5577/mcp` | MCP over HTTP | Tích hợp trực tiếp với các MCP client bên ngoài. |
| `unix://<path>` / `lan+pqc://` | IPC / PQC TLS 1.3 | Kết nối cục bộ độ trễ thấp hoặc mạng LAN mã hóa hậu lượng tử (FIPS 203 ML-KEM / FIPS 204 ML-DSA). |

### Cedar Safety Profiles (`GapSafetyProfile`)

| Profile | Hành vi bảo vệ (`Cedar` + `SensitiveActionGuard`) |
| :--- | :--- |
| `Strict` (`strict`) | Chỉ cho phép đọc telemetry & UI không bảo mật; mọi mutation và đọc màn hình `FLAG_SECURE` đều bị chặn nếu chưa phê duyệt rõ ràng (`approved`). |
| `Standard` (`standard`, mặc định) | Cho phép tự động hóa thông thường; chặn đọc `FLAG_SECURE` (`screenTree`, `screenshot`, `clipboard`) và chặn thao tác lên các nhãn tài chính/phá hủy (`Pay`, `Thanh toán`, `Transfer`, `Chuyển tiền`, `Send Money`, `Delete`, `Xóa`, `Uninstall`, `Factory Reset`). |
| `AllowSecure` (`allow-secure`) | Chế độ vận hành viên cho phép đọc `FLAG_SECURE` và thao tác bảo vệ, vẫn ghi đầy đủ chuỗi hash kiểm toán BLAKE3 không thể chối bỏ. |

---

## Ma trận Hỗ trợ Đa nền tảng & Đa kiến trúc (v7.0)

| Nền tảng | Kiến trúc | Định dạng phát hành CI (`release.yml`) | Ghi chú GPU / Audio / Đóng gói |
| :--- | :--- | :--- | :--- |
| **macOS** | **Universal2 (`x86_64` + `arm64`)** | `Omni-Cute-macOS-universal2.zip`, `Omni-Cute-Rust-macOS-universal2.zip`, `mirror-hub-macos-universal2`, `pixel-mirror-macos-universal2` | macOS 13+, VideoToolbox Zero-Copy `IOSurface -> Metal`, `AudioToolbox`, `GameController` |
| **Windows** | **`x86_64`** (`x86_64-pc-windows-msvc`) | `pixel-mirror-windows-x86_64.exe`, `pixel-mirror-windows-x86_64.zip` | DX12/Vulkan, Media Foundation H.264/HEVC MFT, WASAPI, `Shell_NotifyIconW` |
| **Windows** | **`ARM64`** (`aarch64-pc-windows-msvc`) | `pixel-mirror-windows-arm64.exe`, `pixel-mirror-windows-arm64.zip` | Native ARM64 (OpenH264 NEON fallback, không cần NASM x86), DX12, WASAPI |
| **Linux** | **`x86_64`** (`amd64`) | `pixel-mirror_0.7.0_amd64.deb`, `pixel-mirror-linux-x86_64.tar.gz` | Vulkan/GL, GStreamer VA-API/NVDEC/AV1, PulseAudio/PipeWire/ALSA, SNI Tray |
| **Linux** | **`ARM64`** (`aarch64` / `arm64`) | `pixel-mirror_0.7.0_arm64.deb`, `pixel-mirror-linux-arm64.tar.gz` | Native ARM64 (`ubuntu-24.04-arm`), V4L2/Vulkan/GStreamer, SNI Tray |
| **NixOS / Nix** | `x86_64-linux`, `aarch64-linux`, `x86_64-darwin`, `aarch64-darwin` | `desktop-rust/flake.nix` (`v0.7.0`) | `nix run ./desktop-rust`, `dbus`, GStreamer/VA-API, Wayland/X11/Vulkan, Darwin SDK 14+ |
| **Arch Linux** | `x86_64`, `aarch64` | `desktop-rust/packaging/arch/PKGBUILD` | `makepkg -si` (`nasm` chỉ yêu cầu trên `x86_64`) |
| **Android** | Universal DEX / APK (API 26–35) | `udp-mirror-server.jar`, `Omni-Cute.apk` (All-in-One Controller + Agent) | `MediaCodec` H.264/HEVC/AV1 + Cauchy RS-FEC + `ForegroundService` |

---

## Cấu trúc thư mục

| Thư mục | Mô tả |
| :--- | :--- |
| `desktop-rust/` | Workspace Rust v0.7.0 (`pixel-core` + `pixel-gap` + `pixel-mirror`), Zero-Copy `IOSurface -> Metal`, HEVC/AV1, RS-FEC, USB Direct + P2P Relay, System Tray, Gamepad, Fleet Grid, GAP Agent, Nix Flake |
| `desktop-macos-swift/` | Ứng dụng macOS Swift native v7.0 (`Omni-Cute.app` Universal2 `x86_64 + arm64`) dùng `VideoToolbox` + `Metal` + `AudioToolbox` + `GameController` + GAP Agent panel |
| `android-server/` | Server nhúng Android v7.0 (`udp-mirror-server.jar`) với `MediaCodec` HEVC/AV1/H.264, `ReedSolomonGf256`, Idle-Zero VRR, Thermal ABR, VirtualDisplay, `CameraStreamer`, Gamepad `InputInjector` |
| `android-controller/` | Ứng dụng Android All-in-One v7.4 (`Omni-Cute.apk`) gộp cả **Điều khiển** (HEVC/H.264, Cauchy RS-FEC, Virtual Display, LAN Relay) và **Máy nguồn (Agent)** (công tắc bật/tắt, tự bật `adb tcpip`, NotifBridge, Secure UI Bridge, Mock GPS & PXDR v2 daemon) |

---

## Hướng dẫn build & sử dụng

### 1. Rust Cross-Platform (`desktop-rust/`)

```bash
cd desktop-rust

# Kiểm tra & chạy unit test workspace (pixel-core + pixel-gap + pixel-mirror)
cargo test --workspace --locked
cargo run --release -p pixel-mirror -- --check
cargo run --release -p pixel-mirror -- gpu-info

# Chạy GUI (hoặc dùng CLI thay thế adb / Continuity / GAP AI Agent)
cargo run --release -p pixel-mirror
./target/release/pixel-mirror scan
./target/release/pixel-mirror ls <device-ip>:5555 /sdcard/Download
./target/release/pixel-mirror drop <peer-ip> file.zip
./target/release/pixel-mirror clip <peer-ip> "Hello Continuity"
./target/release/pixel-mirror agent serve --http 127.0.0.1:5577 --profile standard
```

Đóng gói theo nền tảng:
- **macOS Universal2 (`.app` x86_64 + arm64)**: `./scripts/build-macos-universal.sh` (tạo `$HOME/Applications/Omni-Cute Rust.app`; hỗ trợ `ARCH_MODE=universal2|x86_64|arm64|native`, `MACOSX_DEPLOYMENT_TARGET=13.0`, `LEGACY_SYNC_DIR`)
- **macOS single-arch package**: `./packaging/macos/package-app.sh`
- **NixOS / Nix**: `nix run ./desktop-rust` (hoặc `nix build ./desktop-rust`)
- **Ubuntu / Debian (`.deb` `amd64` / `arm64`)**: `DEB_ARCH=amd64 ./packaging/debian/build-deb.sh` (hoặc `DEB_ARCH=arm64`)
- **Linux tarball install**: `./packaging/linux/install.sh`
- **Arch Linux**: `cd packaging/arch && makepkg -si`
- **Windows (PowerShell `x86_64` / `ARM64`)**: `.\packaging\windows\build-win.ps1` (hoặc `.\packaging\windows\build-win.ps1 -Target aarch64-pc-windows-msvc`)

### 2. macOS Swift Native Universal2 (`desktop-macos-swift/`)

```bash
cd desktop-macos-swift
ARCH_MODE=universal2 ./build.sh
open "$HOME/Applications/Omni-Cute.app"
```

### 3. Android Server & Apps (`android-*`)

Yêu cầu JDK 17 và Android SDK Build-Tools 35 (`aapt2`, `d8`, `zipalign`, `apksigner`, `platforms/android-34/android.jar`, mặc định `/usr/local/share/android-commandlinetools` hoặc đặt `ANDROID_SDK_ROOT`):

```bash
./android-server/build.sh
./android-controller/build.sh
```
