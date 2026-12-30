# Omni-Cute

> **English** · [Tiếng Việt](README.vi.md) · [Project Website (GitHub Pages)](https://vnknowledge2014.github.io/omni-cute/) · [Releases](https://github.com/vnknowledge2014/omni-cute/releases/latest)

**Omni-Cute (`v8.2.1`)** turns retired or screenless **Nexus (5/5X/6/6P) & Pixel (1–10)** phones into **Zero-ADB 4K vlog cameras**, **local micro-servers**, **low-latency mirrored Android nodes**, and **GraphProtocol `GAP v2.2.0` AI endpoints** — controlled natively from **macOS Universal2 (Rust + Swift)**, **Windows (x64 + ARM64)**, **Linux (x64 + ARM64)**, and **Android-to-Android**.

---

## Why Omni-Cute?

When a Pixel OLED breaks, the SoC, Camera2 sensor, Titan M/M2 chip, modem, and RAM still have years of life. Instead of throwing hardware away, Omni-Cute pairs a vented 3D-printed frame and high-capacity battery (retaining the original BMS/NTC board and NFC ferrite sheet) with a unified remote control stack across all four privilege states:

| Mode | ADB | Root / BL | Google Wallet | Camera2 & `:5579` | Full OS Mirror |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`STANDARD_ZERO_ADB`** | Off | Locked, non-root | Safe (`MEETS_STRONG_INTEGRITY`) | 4K MP4 + Live JPEG | USB-C DP Alt Mode (Pixel 8–10) |
| **`DEVICE_OWNER_ZERO_ADB`** | Off | Locked, local MDM | Safe (`MEETS_STRONG_INTEGRITY`) | 4K MP4 + Live JPEG | DeX + Remote Reboot |
| **`ADB_SHELL`** | On | Locked, non-root | Safe (BL locked) | 4K MP4 + Live JPEG | Zero-Copy HEVC / AV1 (`MediaCodec`) |
| **`HEADLESS_ROOT`** | Off | Magisk / KernelSU | Limited (BL unlocked) | 4K MP4 + Live JPEG | Persistent `:5580` daemon (HMAC-SHA256) |

> **Honest OS boundary**: Android 14+ enforces a single-use `MediaProjection` confirmation dialog that cannot be bypassed without root. Omni-Cute uses **Camera2** for headless capture, **USB-C DP Alt Mode** (Pixel 8–10) for DeX-style external displays, or the optional **Magisk/KernelSU module** (`omni-cute-headless-magisk-ksu.zip`) for full OS mirroring.

---

## Core Architecture (`v8.2.1` + `GAP v2.2.0`)

- **Video & GPU Engine**: Zero-copy `IOSurface -> Metal` (`NV12` / `VideoToolbox` on macOS Universal2), `MediaCodec` `H.264 / HEVC / AV1` with Intra-Refresh, Idle-Zero VRR (`~1 fps` static), Thermal-Aware ABR (`AeronRateController`), GPU BT.709 YUV shader, 4-angle rotation.
- **Transport & Native Rust ADB**: Pure-Rust ADB (`SPAKE2 + TLS 1.3`, USB Direct, `:5037` passive multiplexer + Rotating Bloom Filter + Cedar hook), Cauchy `GF(2^8)` Reed-Solomon FEC (recovers up to 4 consecutive burst drops), DSCP QoS (`0xB8`), `ORLY` Desktop LAN Relay (`:5571`), Multicast `1->N`.
- **GraphProtocol `GAP v2.2.0` (`pixel-gap`)**: 36 operations (`15` Query + `21` Mutation) over GraphQL, MCP, A2A v1.0, AG-UI, and zero-port `local-rpc` / `serve-stdio` (`0` TCP ports).
  - **`ArtifactRef` (`MED-001`..`003`)**: Zero-blob screenshot mode (`inlineBase64: false`) and validated `artifact://` URIs for recorded vlog files (no bearer tokens leaked in URIs, verified `BLAKE3` digests).
  - **A2A Dual-Tier Profiles (`PROF-001`..`008`)**: Default `lite` hides `/a2a/v1/fleet/runtime` (`404`). Opt-in `enterprise` + `--fleet-introspection` requires mTLS or Unix IPC and serves `T0` gateway + `<gap:untrusted>` spotlighted `T1` Android descriptors via `OmniCuteFleetRuntimeProvider`.
  - **Cedar Safety & Audit**: `Strict`, `Standard`, and `AllowSecure` profiles with BLAKE3 hash-chained receipts.
- **Desktop & Mobile Parity**: Zero-emoji vector SVG UI shared across **macOS Swift (`Omni-Cute.app`)**, **Cross-Platform Rust (`Omni-Cute Rust.app` / `pixel-mirror`)**, and **Android Unified APK (`Omni-Cute.apk`, `versionCode=18`, `8.2.0`)**.

---

## Quick Start

```bash
# 1. Install unified Android APK over Native Rust ADB (TLS or USB)
pixel-mirror install 192.168.1.196:41539 Omni-Cute.apk

# 2. One-shot headless provision (removes 7-day ADB timeout, enables Desktop Mode)
pixel-mirror appliance provision --serial 192.168.1.196:41539 --project-media --desktop-mode

# 3. Check Zero-ADB Camera2 appliance health (:5579)
pixel-mirror appliance status --host 192.168.1.196 --port 5579

# 4. Run zero-port GraphProtocol GAP v2.2.0 local RPC bridge
printf '{"id":"1","method":"agentCard"}\n{"id":"2","method":"shutdown"}\n' \
  | pixel-mirror agent local-rpc --no-http --profile standard
```

### Build & Test

```bash
# Rust workspace (0 warnings, 175 tests)
cd desktop-rust
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --locked
cargo test --workspace --locked

# macOS Universal2 (Rust + Swift)
./scripts/build-macos-universal.sh
cd ../desktop-macos-swift && ARCH_MODE=universal2 ./build.sh

# Android Server, Unified APK & Magisk/KernelSU Module
./android-server/build.sh
./android-controller/build.sh
./headless-module/build-module.sh
```

---

## CI/CD & Release Automation

- **`.github/workflows/ci.yml`**: SHA-256-safe checkout, Rust `-D warnings` check + `cargo test --workspace --locked`, Android JVM self-tests + Magisk/KernelSU module check, and `docs/` static site verification.
- **`.github/workflows/release.yml`**: Multi-arch release matrix (macOS Universal2, Windows x64/ARM64, Linux x64/ARM64 `.deb` + `.tar.gz`, Android APK + `udp-mirror-server.jar` + `omni-cute-headless-magisk-ksu.zip`) with version-parity preflight and deterministic `SHA256SUMS.txt`.
- **`.github/workflows/pages.yml`**: Automated GitHub Pages deployment from `docs/` (follows `DESIGN.md`).
- **`scripts/release.sh`**: Local reproducible Universal2 release uploader (`./scripts/release.sh vX.Y.Z [--bump] [--skip-android] [--dry-run]`).

---

## Repository Layout

| Path | Purpose |
| :--- | :--- |
| `desktop-rust/` | `pixel-core` (Native Rust ADB, Appliance client, RS-FEC), `pixel-gap` (`GAP v2.2.0`, `ArtifactRef`, Fleet provider), `pixel-mirror` (GUI/CLI/Tray) |
| `desktop-macos-swift/` | Native macOS Universal2 Swift companion (`Omni-Cute.app`) with 1:1 UI parity |
| `android-controller/` | Unified Controller + Agent APK (`Omni-Cute.apk`, Camera2 Vlog, `:5579` micro-server, Device Owner, BT HID) |
| `android-server/` | Embedded mirror/input server (`udp-mirror-server.jar`, `:5580` HMAC-SHA256 headless mode) |
| `headless-module/` | Magisk 24+ / KernelSU module (`omni-cute-headless-magisk-ksu.zip`) |
| `docs/` | GitHub Pages website (`DESIGN.md` — Quiet Hardware Instrument, Bottle Ink & Yellow, EN/VI) |
| `scripts/release.sh` | Reproducible local build, tag, checksum, and GitHub Release publisher |

## License

Apache License 2.0 — see [LICENSE](LICENSE).
