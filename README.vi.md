# Omni-Cute

> [English](README.md) · **Tiếng Việt** · [Trang giới thiệu (GitHub Pages)](https://vnknowledge2014.github.io/omni-cute/) · [Bản phát hành](https://github.com/vnknowledge2014/omni-cute/releases/latest)

**Omni-Cute (`v8.2.1`)** giúp tái sinh các thiết bị **Nexus (5/5X/6/6P) và Pixel (1–10)** hỏng màn hình thành **camera quay vlog 4K không cần ADB**, **máy chủ mini nội bộ**, **thiết bị chiếu màn hình độ trễ thấp**, và **nút AI GraphProtocol `GAP v2.2.0`** — điều khiển từ **macOS Universal2 (Rust + Swift)**, **Windows (x64 + ARM64)**, **Linux / NixOS (x64 + ARM64)** và **Android-to-Android**.

---

## Bốn chế độ vận hành (tất cả đời Pixel 1–10)

Khi vỡ tấm nền OLED, bo mạch, cảm biến Camera2, chip Titan M/M2 và RAM vẫn hoạt động tốt. Gắn bo mạch vào vỏ in 3D thoáng nhiệt, giữ lại **mạch BMS/NTC gốc** khi thay cell pin lớn và lót **tấm ferrite dưới cuộn NFC** để chạy ở đúng chế độ bạn cần:

| Chế độ | ADB | Root / Bootloader | Google Wallet | Camera2 & `:5579` | Full OS Mirror |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`STANDARD_ZERO_ADB`** | Tắt | Khóa BL, không Root | An toàn (`MEETS_STRONG_INTEGRITY`) | 4K MP4 + Live JPEG | USB-C DP Alt Mode (Pixel 8–10) |
| **`DEVICE_OWNER_ZERO_ADB`** | Tắt | Khóa BL, MDM nội bộ | An toàn (`MEETS_STRONG_INTEGRITY`) | 4K MP4 + Live JPEG | DeX + Reboot từ xa |
| **`ADB_SHELL`** | Bật | Khóa BL, không Root | An toàn (BL khóa) | 4K MP4 + Live JPEG | Zero-Copy HEVC / AV1 (`MediaCodec`) |
| **`HEADLESS_ROOT`** | Tắt | Magisk / KernelSU | Giới hạn (BL mở) | 4K MP4 + Live JPEG | Daemon `:5580` trọn đời (HMAC-SHA256) |

> **Giới hạn hệ điều hành minh bạch**: Trên Android 14+, `MediaProjection` luôn bắt buộc xác nhận từng phiên và không thể bỏ qua khi không root. Omni-Cute dùng **Camera2** cho quay chụp headless, **USB-C DP Alt Mode** (Pixel 8–10) cho xuất màn hình kiểu DeX, hoặc **module Magisk/KernelSU** (`omni-cute-headless-magisk-ksu.zip`) cho full OS mirror.

---

## Kiến trúc chính (`v8.2.1` + `GAP v2.2.0`)

- **Video & GPU**: Zero-copy `IOSurface -> Metal` (`NV12` / `VideoToolbox` trên macOS Universal2), `MediaCodec` `H.264 / HEVC / AV1`, Idle-Zero VRR (`~1 fps` khi tĩnh), Thermal ABR (`AeronRateController`), xoay GPU 4 góc.
- **Mạng & Native Rust ADB**: `SPAKE2 + TLS 1.3`, USB Direct, multiplexer `:5037` + Rotating Bloom Filter + Cedar hook, Cauchy `GF(2^8)` Reed-Solomon FEC (khôi phục tới 4 gói mất liên tiếp), DSCP QoS (`0xB8`), Desktop LAN Relay `ORLY` (`:5571`), Multicast `1->N`.
- **GraphProtocol `GAP v2.2.0` (`pixel-gap`)**: 36 thao tác (`15` Query + `21` Mutation) qua GraphQL, MCP, A2A v1.0, AG-UI và zero-port `local-rpc` / `serve-stdio` (`0` cổng TCP).
  - **`ArtifactRef` (`MED-001`..`003`)**: hỗ trợ `screenshot(..., inlineBase64: false)` và URI `artifact://` cho tệp vlog (không rò rỉ Bearer token, kiểm toàn vẹn `BLAKE3`).
  - **A2A Dual-Tier Profiles (`PROF-001`..`008`)**: mặc định `lite` ẩn `/a2a/v1/fleet/runtime` (`404`). Chế độ `enterprise` + `--fleet-introspection` bắt buộc mTLS/Unix IPC và trả node gateway `T0` + thiết bị Android `T1` đã qua `<gap:untrusted>` spotlighting.
  - **Cedar Safety & Kiểm toán**: 3 profile `Strict`, `Standard`, `AllowSecure` kèm chuỗi hash `BLAKE3`.
- **Đồng bộ giao diện 1:1**: 100% icon vector SVG (không emoji) trên **macOS Swift (`Omni-Cute.app`)**, **Rust Desktop (`Omni-Cute Rust.app` / `pixel-mirror`)** và **Android Unified APK (`Omni-Cute.apk`, `versionCode=18`, `8.2.0`)**.

---

## Bắt đầu nhanh

```bash
# 1. Cài bản APK hợp nhất qua Native Rust ADB (TLS hoặc USB)
pixel-mirror install 192.168.1.196:41539 Omni-Cute.apk

# 2. Cấp cấu hình headless 1 lần (tắt hạn 7 ngày ADB, bật Desktop Mode)
pixel-mirror appliance provision --serial 192.168.1.196:41539 --project-media --desktop-mode

# 3. Kiểm tra tình trạng Zero-ADB Camera2 (:5579)
pixel-mirror appliance status --host 192.168.1.196 --port 5579

# 4. Chạy cầu nối GAP v2.2.0 zero-port nội bộ
printf '{"id":"1","method":"agentCard"}\n{"id":"2","method":"shutdown"}\n' \
  | pixel-mirror agent local-rpc --no-http --profile standard
```

### Build & Kiểm thử

```bash
# Workspace Rust (0 cảnh báo, 175 test xanh)
cd desktop-rust
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --locked
cargo test --workspace --locked

# macOS Universal2 (Rust + Swift)
./scripts/build-macos-universal.sh
cd ../desktop-macos-swift && ARCH_MODE=universal2 ./build.sh

# Android Server, APK hợp nhất & Module Magisk/KernelSU
./android-server/build.sh
./android-controller/build.sh
./headless-module/build-module.sh
```

### Cài đặt trên NixOS

> **Lưu ý repo Git SHA-256**: Repo này dùng định dạng object Git SHA-256. Trình tải flake hiện tại của Nix từ chối URL `github:` và `git+https:` do lệch độ dài hash SHA-1, vì vậy khi dùng từ xa hãy dùng URL tarball (`tarball+https://...`), còn khi clone về máy hãy dùng `path:.`.

#### 1. Flake + NixOS Module (Khuyến nghị)

`flake.nix` có sẵn dùng `oxalica/rust-overlay` (cung cấp Rust `edition = "2024"` / MSRV `1.98.1` cho `GraphProtocol v2.2.0`), tự bọc đầy đủ thư viện động Wayland/X11/OpenGL/Vulkan/D-Bus/PulseAudio/ALSA/GStreamer, cài file `.desktop`/icon, đồng thời cấp module `programs.omni-cute` cấu hình udev rule cho Google Pixel (`18d1`) và tường lửa LAN:

```nix
# Trong flake.nix của hệ thống NixOS
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    omni-cute.url = "https://github.com/vnknowledge2014/omni-cute/archive/refs/heads/main.tar.gz";
    # Hoặc ghim theo bản phát hành:
    # omni-cute.url = "https://github.com/vnknowledge2014/omni-cute/archive/refs/tags/v8.2.1.tar.gz";
  };

  outputs = { nixpkgs, omni-cute, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        omni-cute.nixosModules.default
        {
          programs.omni-cute = {
            enable = true;
            users = [ "your-user" ]; # Thêm user vào nhóm adbusers cho USB Direct (nusb)
            openFirewall = true;     # TCP 5567/5571/5579, UDP 5353/5600/5601
            avahi.enable = true;     # Bật mDNS (nssmdns4) nếu cần
          };
          # Âm thanh (tương thích PulseAudio qua PipeWire):
          services.pipewire.enable = true;
          services.pipewire.pulse.enable = true;
        }
      ];
    };
  };
}
```

#### 2. Chạy trực tiếp (`nix run`) & DevShell (`nix develop`)

```bash
# Chạy trực tiếp từ tarball GitHub (dùng tarball+https:// cho repo SHA-256)
nix run tarball+https://github.com/vnknowledge2014/omni-cute/archive/refs/heads/main.tar.gz

# Hoặc sau khi clone về máy
git clone https://github.com/vnknowledge2014/omni-cute.git
cd omni-cute
nix run path:.
nix develop path:.
```

#### 3. Chạy bản `.tar.gz` phát hành sẵn qua `programs.nix-ld`

Nếu tải trực tiếp `pixel-mirror-linux-x86_64.tar.gz` hoặc `pixel-mirror-linux-arm64.tar.gz` từ Releases thay vì build từ mã nguồn, hãy bật `programs.nix-ld` kèm các thư viện mà `pixel-mirror` nạp động (`dlopen`):

```nix
# configuration.nix
{ pkgs, ... }: {
  programs.nix-ld.enable = true;
  programs.nix-ld.libraries = with pkgs; [
    wayland
    libxkbcommon
    libGL
    vulkan-loader
    libx11
    libxcursor
    libxrandr
    libxi
    dbus
    udev
    libpulseaudio
    alsa-lib
    gst_all_1.gstreamer
    gst_all_1.gst-plugins-base
  ];

  # Plugin GStreamer cho giải mã video phần cứng/phần mềm
  environment.sessionVariables.GST_PLUGIN_SYSTEM_PATH_1_0 =
    pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" (with pkgs.gst_all_1; [
      gstreamer
      gst-plugins-base
      gst-plugins-good
      gst-plugins-bad
      gst-plugins-ugly
      gst-libav
    ]);

  # Quyền USB Direct không cần root (Native Rust ADB qua nusb; systemd uaccess thay thế android-udev-rules trên Nixpkgs 26.11)
  services.udev.extraRules = ''
    SUBSYSTEM=="usb", ATTR{idVendor}=="18d1", MODE="0660", GROUP="adbusers", TAG+="uaccess"
  '';
  users.groups.adbusers = {};
  users.users.your-user.extraGroups = [ "adbusers" ];

  # PipeWire tương thích PulseAudio cho âm thanh từ xa
  services.pipewire.enable = true;
  services.pipewire.pulse.enable = true;
}
```

#### Các cổng tường lửa LAN

| Cổng | Giao thức | Mục đích |
| :--- | :--- | :--- |
| `5567` | TCP | Continuity / OmniDrop |
| `5571` | TCP | `ORLY` Desktop LAN Relay |
| `5579` | TCP | Máy chủ Camera2 Zero-ADB HTTP |
| `5353` | UDP | Dò tìm thiết bị mDNS |
| `5600`–`5601` | UDP | Multicast `1->N` video & âm thanh |

> Hai cổng loopback nội bộ (`:5037` ADB multiplexer và `:5577` cổng GAP agent cục bộ) luôn đóng đối với mạng ngoài và không bao giờ được mở bởi `programs.omni-cute.openFirewall`.

---

## CI/CD & Phát hành

- **`.github/workflows/ci.yml`**: Checkout tương thích SHA-256, `RUSTFLAGS="-D warnings" cargo check` + `cargo test --workspace --locked`, test Android JVM + đóng gói module Magisk/KernelSU, và kiểm tra website tĩnh `docs/`.
- **`.github/workflows/release.yml`**: Ma trận phát hành đa kiến trúc (macOS Universal2, Windows x64/ARM64, Linux x64/ARM64 `.deb` + `.tar.gz`, Android APK + `udp-mirror-server.jar` + `omni-cute-headless-magisk-ksu.zip`) kèm kiểm tra đồng bộ phiên bản và tự sinh `SHA256SUMS.txt`.
- **`.github/workflows/pages.yml`**: Triển khai tự động GitHub Pages từ `docs/` (theo `DESIGN.md`).
- **`scripts/release.sh`**: Kịch bản phát hành cục bộ tái lập (`./scripts/release.sh vX.Y.Z [--bump] [--skip-android] [--dry-run]`).

## Giấy phép

Apache License 2.0 — xem [LICENSE](LICENSE).
