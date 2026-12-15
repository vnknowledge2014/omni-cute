# omni-cute — Ultra-Low-Latency Android VM Mirroring, Pure-Rust ADB & Continuity Suite

Hệ sinh thái điều khiển & truyền dữ liệu siêu mượt (Wi-Fi / USB) cho thiết bị Android (kể cả máy hỏng màn hình hoặc dùng như Android VM) trên **macOS**, **Linux** (NixOS, Ubuntu/Debian, Arch), **Windows**, và **Android-to-Android** (Pixel Fold / tablet / điện thoại khác).

---

## Kiến trúc & Điểm nổi bật

- **LMAX Ring + 4-Group XOR FEC qua UDP** (`android-server/`):
  - Không nghẽn TCP head-of-line blocking khi Wi-Fi rớt gói; tái tạo gói mất tại chỗ bằng 4 nhóm XOR FEC + ngưỡng IDR sạch (chống rác khung hình).
  - Bộ đệm vòng LMAX hợp nhất sự kiện chạm/cuộn/pinch (256 slot) + đồng bộ độ phân giải VM động (`CMD_SET_VM_DISPLAY`).
  - Tự đẩy clipboard mỗi `400ms` chiều VM → Host (`REPLY_CLIPBOARD`) có chống dội vòng (`anti-echo`).
- **Tăng tốc phần cứng Multi-GPU & GPU YUV Shader (`desktop-rust/`)**:
  - Render gốc qua **`wgpu`** (**Metal** trên macOS, **Vulkan/GLES** trên Linux, **DX12/Vulkan** trên Windows) kèm shader WGSL **BT.709 NV12/I420 → RGB** trực tiếp trên GPU.
  - Chọn độc lập **Card rời (dGPU)**, **Card onboard (iGPU)**, `Auto`, hoặc `CPU OpenH264` fallback:
    - **macOS**: Native `VideoToolbox` HW + `Metal` (`NV12`).
    - **Linux**: Runtime `dlopen` GStreamer 1.0 (`vah264dec`, `nvh264dec`, `vaapih264dec`, `vulkanh264dec`, `v4l2h264dec` -> `NV12`) + quét `/sys/class/drm/renderD*`.
    - **Windows**: `DXGI` multi-GPU + `D3D11` + Media Foundation `CMSH264DecoderMFT` (`MF_LOW_LATENCY` -> `NV12`).
  - **Không cần cài `adb` hay `scrcpy`**: tích hợp sẵn Pure-Rust ADB TCP (RSA auth + sync `SEND`/`RECV`/`LIST`), mDNS + quét `:5555`, ghép nối QR, trình duyệt tệp 2 chiều và quản lý App VM.
- **Song song 2 bản macOS đồng bộ tính năng**:
  - **Rust (`desktop-rust/`)**: Đa nền tảng macOS / Linux / Windows, 1 file nhị phân tự chứa, đa GPU.
  - **Swift Native (`desktop-macos-swift/`)**: Siêu nhẹ (~1.5 MB), giải mã `AVSampleBufferDisplayLayer` (VideoToolbox HW + CoreAnimation/Metal zero-copy), hỗ trợ thêm **USB có dây** & **Wi-Fi Đầy đủ (scrcpy + audio)**, đã tích hợp **Continuity `:5567`** & **Duyệt tệp VM 2 chiều**.
- **Continuity LAN `"PXDR"` (AirDrop + Universal Clipboard cổng `5567`)**:
  - Hoạt động xuyên suốt giữa **macOS (Swift & Rust) ↔ Android (`android-controller`) ↔ Linux ↔ Windows**.
  - Bản Android dùng `NetworkSocketBinder` ép socket đi qua `TRANSPORT_WIFI + NOT_VPN` (vẫn tìm thấy peer dù máy đang bật VPN) và `Foreground Service` giữ phiên VM bền vững khi ra đa nhiệm / gập-mở màn hình.

---

## Cấu trúc thư mục

| Thư mục | Mô tả |
| :--- | :--- |
| `desktop-rust/` | Ứng dụng Rust cross-platform (`pixel-core` + `pixel-mirror` v0.2.0), Nix Flake, packaging macOS / `.deb` / Arch `PKGBUILD` / Windows |
| `desktop-macos-swift/` | Ứng dụng macOS Swift native (`Pixel 3 XL.app` v3.8) dùng `VideoToolbox` + `Metal` + `ContinuityPeer` + `VMFileExplorer` |
| `android-server/` | Server nhúng chạy trên Android target (`udp-mirror-server.jar` v3.9) dùng `MediaCodec` + `SurfaceControlCompat` + LMAX/FEC |
| `android-controller/` | Ứng dụng điều khiển Android-to-Android v3.0 (`Foreground Service`, Continuity Share target, duyệt file VM 2 chiều, QR/mDNS) |
| `android-auto-wireless-adb/` | Boot service tự bật `adb tcpip 5555` khi khởi động trên thiết bị Android rootless/Magisk |

---

## Hướng dẫn build & sử dụng

### 1. Rust Cross-Platform (`desktop-rust/`)

```bash
cd desktop-rust

# Chạy unit test & kiểm tra backend HW GPU
cargo test
cargo run --release -p pixel-mirror -- --check
cargo run --release -p pixel-mirror -- gpu-info

# Chạy GUI (hoặc dùng như CLI thay thế adb)
cargo run --release -p pixel-mirror
./target/release/pixel-mirror scan
./target/release/pixel-mirror ls <device-ip>:5555 /sdcard/Download
./target/release/pixel-mirror drop <peer-ip> file.zip
./target/release/pixel-mirror clip <peer-ip> "Hello Continuity"
```

Đóng gói theo nền tảng:
- **macOS (.app)**: `./packaging/macos/package-app.sh`
- **NixOS / Nix**: `nix run ./desktop-rust` (hoặc `nix build ./desktop-rust`)
- **Ubuntu / Debian (.deb)**: `./packaging/debian/build-deb.sh`
- **Arch Linux**: `cd packaging/arch && makepkg -si`
- **Windows (PowerShell)**: `.\packaging\windows\build-win.ps1`

### 2. macOS Swift Native (`desktop-macos-swift/`)

```bash
cd desktop-macos-swift
./build.sh
open "$HOME/Applications/Pixel 3 XL.app"
```

### 3. Android Server & Apps (`android-*`)

Yêu cầu Android SDK Build-Tools (`aapt2`, `d8`, `zipalign`, `apksigner`, `android-34/android.jar`, mặc định `/usr/local/share/android-commandlinetools` hoặc đặt `ANDROID_SDK_ROOT`):

```bash
./android-server/build.sh
./android-controller/build.sh
./android-auto-wireless-adb/build.sh
```
