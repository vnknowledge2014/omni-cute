# omni-cute — Ultra-Low-Latency Android VM Mirroring, Pure-Rust ADB & Continuity Suite

Hệ sinh thái điều khiển & truyền dữ liệu siêu mượt (Wi-Fi / USB) cho thiết bị Android (kể cả máy hỏng màn hình hoặc dùng như Android VM) trên **macOS**, **Linux** (NixOS, Ubuntu/Debian, Arch), **Windows**, và **Android-to-Android** (Pixel Fold / tablet / điện thoại khác).

---

## Kiến trúc & Điểm nổi bật (v5.0 — LMAX + Aeron-Style)

- **LMAX Ring + Aeron-Style Transport Engine** (`android-server/` v5.0):
  - **🚀 Receiver Status (`SM`) + Adaptive Bitrate & FEC (`ABR/AFEC`)**: Máy nhận gửi báo cáo mất gói/FEC/jitter/RTT mỗi `200ms` (`CMD_RECEIVER_STATUS`), `AeronRateController` tự chỉnh bitrate encoder live (`MediaCodec.PARAMETER_KEY_VIDEO_BITRATE`, `2–14 Mbps`, không restart encoder) và chọn 3 mức XOR FEC (`Lean`/`Normal`/`High`).
  - **🎯 Selective IDR NAK (`CMD_NACK_IDR`)**: Riêng Keyframe IDR được lưu trong 2-slot `IdrRetransmitBuffer`; máy nhận phát hiện thiếu mảnh IDR và gửi bitmap 32-bit yêu cầu phát lại đúng mảnh thiếu (`FLAG_RETRANSMIT = 0x08`), hồi phục chuyển cảnh trong ~6–10 ms thay vì đóng băng đợi IDR mới.
  - **⏱ Token-Bucket Pacing + Burst UDP Drain**: Điều tiết gửi gói đều theo bitrate mục tiêu (chống tràn buffer router Wi-Fi) và gom tối đa 32 datagram mỗi lần thức dậy ở máy nhận.
  - **📡 LAN UDP Multicast `1 → N` (`CMD_SET_MULTICAST`, `239.255.42.1:5600/5601`)**: Encode & phát **1 luồng Video + Audio duy nhất** cho nhiều thiết bị (Mac Rust, Mac Swift, Linux, Windows, Pixel Fold Watch-Only) cùng xem & nghe đồng bộ mà không tốn thêm CPU/pin trên máy gốc.
  - **🔌 Có dây (USB) & 🎬 Wi-Fi Đầy đủ Native LMAX**: Truyền H.264 không mất gói qua `localabstract:` (lên tới **28 Mbps full 1440×2960 @ 60 fps** trên USB) với đầy đủ Audio 3 chế độ, Xoay 4 chế độ, Duyệt file VM 2 chiều, kéo thả APK, Universal Clipboard & Continuity. Vẫn giữ **scrcpy Pro** làm lựa chọn phụ.
  - Bộ đệm vòng LMAX hợp nhất sự kiện chạm/cuộn/pinch (256 slot), đồng bộ độ phân giải VM động (`CMD_SET_VM_DISPLAY`), và tự đẩy clipboard mỗi `400ms` chiều VM → Host (`REPLY_CLIPBOARD`) có chống dội vòng (`anti-echo`).
- **Offload & Đồng bộ Âm thanh 3 Chế độ (`AUDS`/`AUDU`, Media & Đàm thoại)**:
  - **3 chế độ độc lập cho cả Media và Đàm thoại**: `(0) Chỉ máy gốc phát` • `(1) Đồng bộ cả hai máy` (có thanh bù trễ `0–150 ms` + mạch chống hú Feedback Safety Guard trên Android 12) • `(2) Chỉ thiết bị remote nghe` (offload/tắt loa máy gốc hoàn toàn).
  - **Độ trễ siêu thấp**: PCM16 lossless qua USB; IMA-ADPCM 4:1 (~507 B/10 ms) qua Wi-Fi UDP.
  - **Chiều nói ngược (`AUDU` Mic Uplink)**: Hỗ trợ sẵn kênh injector nếu máy root/Android 13+, và hỗ trợ cầu **Bluetooth HFP Bridge** cho máy Android 12 stock non-root.
  - Backend native không phụ thuộc thư viện C ngoài: `AudioToolbox` (macOS Rust & Swift), `dlopen` PulseAudio/PipeWire → ALSA fallback (Linux), WASAPI (Windows), và `AudioTrack` `PERFORMANCE_MODE_LOW_LATENCY` (Android Controller).
- **Điều khiển Xoay Độc lập, Theo Máy Gốc & Force Orientation**:
  - Hỗ trợ 4 chế độ (`CMD_SET_ORIENTATION`): **Theo thiết bị gốc** • **Xoay độc lập 0°/90°/180°/270°** (xoay trực tiếp trên GPU shader `wgpu`/`CALayer`/`TextureView` kèm ma trận nghịch đảo tọa độ chạm/cuộn/pinch chuẩn từng pixel) • **Force Dọc** • **Force Ngang** (+ tùy chọn ép app khóa dọc & tự khôi phục xoay ban đầu khi đóng phiên).
- **Tăng tốc phần cứng Multi-GPU & GPU YUV Shader (`desktop-rust/` v0.4.0)**:
  - Render gốc qua **`wgpu`** (**Metal** trên macOS, **Vulkan/GLES** trên Linux, **DX12/Vulkan** trên Windows) kèm shader WGSL **BT.709 NV12/I420 → RGB** + xoay GPU trực tiếp trên card màn hình.
  - Chọn độc lập **Card rời (dGPU)**, **Card onboard (iGPU)**, `Auto`, hoặc `CPU OpenH264` fallback:
    - **macOS**: Native `VideoToolbox` HW + `Metal` (`NV12`).
    - **Linux**: Runtime `dlopen` GStreamer 1.0 (`vah264dec`, `nvh264dec`, `vaapih264dec`, `vulkanh264dec`, `v4l2h264dec` -> `NV12`) + quét `/sys/class/drm/renderD*`.
    - **Windows**: `DXGI` multi-GPU + `D3D11` + Media Foundation `CMSH264DecoderMFT` (`MF_LOW_LATENCY` -> `NV12`).
  - **Pure-Rust ADB TCP & USB (`127.0.0.1:5037`)**: Tự nhận máy cắm USB (`adb_usb.rs`, nút bật `:5555` 1 chạm), mDNS + quét `:5555`, ghép nối QR, trình duyệt tệp 2 chiều và quản lý App VM.
- **Song song 2 bản macOS đồng bộ 100% tính năng**:
  - **Rust (`desktop-rust/`)**: Đa nền tảng macOS / Linux / Windows, đa GPU.
  - **Swift Native (`desktop-macos-swift/` v5.0)**: Siêu nhẹ, `AVSampleBufferDisplayLayer` (VideoToolbox HW + CoreAnimation/Metal zero-copy), Native USB LMAX + Wi-Fi TCP + Wi-Fi Mượt + Aeron ABR/NAK/Multicast + `scrcpy Pro`, `AudioToolbox`, Xoay 4 chế độ, Continuity `:5567` & Duyệt tệp VM 2 chiều.
- **Continuity LAN `"PXDR"` (AirDrop + Universal Clipboard cổng `5567`)**:
  - Hoạt động xuyên suốt giữa **macOS (Swift & Rust) ↔ Android (`android-controller`) ↔ Linux ↔ Windows**.
  - Bản Android dùng `NetworkSocketBinder` ép socket đi qua `TRANSPORT_WIFI + NOT_VPN` (vẫn tìm thấy peer dù máy đang bật VPN) và `Foreground Service` giữ phiên VM bền vững khi ra đa nhiệm / gập-mở màn hình.

---

## Cấu trúc thư mục

| Thư mục | Mô tả |
| :--- | :--- |
| `desktop-rust/` | Ứng dụng Rust cross-platform (`pixel-core` + `pixel-mirror` v0.4.0), Pure-Rust ADB TCP/USB, Aeron ABR/NAK/Multicast, Audio 3 chế độ, GPU Xoay 4 góc, Nix Flake |
| `desktop-macos-swift/` | Ứng dụng macOS Swift native (`Pixel 3 XL.app` v5.0) dùng `VideoToolbox` + `Metal` + `AudioToolbox` + Aeron ABR/NAK/Multicast + USB LMAX + `scrcpy Pro` |
| `android-server/` | Server nhúng chạy trên Android target (`udp-mirror-server.jar` v5.0) dùng `MediaCodec` + `AeronRateController` + `AudioEngine` + `SurfaceControlCompat` + LMAX |
| `android-controller/` | Ứng dụng điều khiển Android-to-Android v5.0 (`Foreground Service`, Aeron ABR/NAK + Watch-Only Multicast, Audio 3 chế độ, Xoay Độc lập/Force, Continuity) |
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
