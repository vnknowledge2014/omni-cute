(() => {
  const I18N = {
    vi: {
      skip: "Chuyển tới nội dung chính",
      nav_menu: "Menu",
      nav_demo: "Phim & Demo",
      nav_workflow: "Quy trình",
      nav_bench: "Cấu hình",
      nav_nixos: "NixOS",
      nav_faq: "Hỏi đáp",
      nav_download: "Tải v8.2.1",
      hero_title: "Tái sinh Pixel\nhỏng màn hình.",
      hero_lead: "Biến máy Nexus và Pixel 1–10 cũ thành camera quay vlog 4K không cần ADB, máy chủ mini và nút AI GraphProtocol v2.2.0.",
      hero_cta: "Tải bản v8.2.1",
      hero_link: "Xem demo tính năng ↓",
      hero_m_dev: "Thiết bị đo",
      hero_m_wallet: "Google Wallet",
      hero_m_safe: "An toàn (BL khóa)",
      hero_m_battery: "Pin & nhiệt độ",
      hero_m_camera: "Camera2 & GAP",
      vid_play: "Phát",
      vid_pause: "Tạm dừng",
      vid_mute: "Tắt tiếng",
      vid_unmute: "Bật tiếng",
      vid_fs: "Toàn màn hình",
      story_heading: "Bên trong khung máy.",
      st_b0_t: "Tháo tấm nền vỡ. Giữ trọn bộ não Pixel.",
      st_b0_s: "Vỏ in 3D thoáng nhiệt, giữ cảm biến vân tay sau lưng cho Pixel 1–5.",
      st_b1_t: "Camera2 4K chạy độc lập không cần ADB.",
      st_b1_s: "Ghi hình H.265 nội bộ và phát Live JPEG qua máy chủ :5579.",
      st_b2_t: "Pin dung lượng lớn. Google Wallet nguyên vẹn.",
      st_b2_s: "Giữ nguyên mạch BMS/NTC gốc cùng tấm ferrite dưới cuộn NFC.",
      demo_heading: "Xem thực tế từng tính năng.",
      demo_lead: "Chuyển nhanh giữa 4 chương demo: cài qua Native Rust ADB, Camera2 không ADB, GraphProtocol ArtifactRef và NixOS Flake.",
      ch_0: "Native Rust ADB",
      ch_1: "Zero-ADB Camera2",
      ch_2: "GAP v2.2.0 ArtifactRef",
      ch_3: "NixOS & macOS Suite",
      hw_heading: "Bốn mảnh\nphần cứng.",
      hw_link: "Tải gói phát hành →",
      hw_note_1: "Gỡ bỏ tấm nền OLED vỡ và đặt bo mạch Pixel vào vỏ in 3D thoáng nhiệt, giữ nguyên cảm biến vân tay sau lưng cho các dòng Pixel 1–5.",
      hw_note_2: "Giữ lại mạch BMS/NTC gốc khi nâng dung lượng cell pin và lót tấm ferrite dưới cuộn NFC để Google Wallet tiếp tục hoạt động.",
      cap_1_name: "Khung Pixel không màn hình",
      cap_1_fact: "Camera2 4K · :5579",
      cap_2_name: "Quang học sau gốc",
      cap_2_fact: "H.265 · JPEG Live",
      cap_3_name: "USB Direct & DP Alt Mode",
      cap_3_fact: "Pixel 8–10 DeX",
      cap_4_name: "Mạch BMS & ferrite NFC",
      cap_4_fact: "Giữ sạc an toàn",
      wf_heading: "Ba bước vận hành.",
      wf_1_lead: "Trước tiên, cài bản APK hợp nhất qua Native Rust ADB mà không phụ thuộc binary Google bên ngoài.",
      wf_2_lead: "Tiếp theo, cấp cấu hình headless một lần để tắt hạn 7 ngày của ADB và bật Desktop Mode.",
      wf_3_lead: "Cuối cùng, truy vấn ảnh chụp và tệp vlog dưới dạng ArtifactRef không nhúng base64 qua GraphProtocol GAP v2.2.0.",
      copy: "Sao chép",
      copied: "Đã chép",
      st_heading: "Con số đo thực tế.",
      st_1: "15 truy vấn đọc và 21 mutation trên Supergraph GAP v2.2.0 (kiểm chứng trực tiếp qua hub.sock).",
      st_2: "Bài kiểm thử workspace Rust xanh hoàn toàn với 0 cảnh báo trình biên dịch trên cả Rust và Swift.",
      st_3: "Ma trận phần cứng phủ từ Nexus 5/5X/6/6P tới Pixel 1–10 với hồ sơ NFC, BMS và DisplayPort riêng.",
      st_4: "Khôi phục mất gói liên tiếp bằng Cauchy GF(2^8) Reed-Solomon FEC cho luồng HEVC/AV1.",
      st_5: "Chế độ local-rpc và stdio serverless chạy nội bộ hoàn toàn, không mở port ra mạng ngoài.",
      tbl_heading: "So sánh bốn chế độ quyền",
      col_tier: "Chế độ",
      col_wallet: "Google Wallet",
      col_cam: "Camera2 & :5579",
      col_mirror: "Full OS Mirror",
      col_adb: "ADB / Root",
      t_std_w: "An toàn (Strong)",
      t_rt_w: "Mở BL (giới hạn)",
      t_yes_4k: "4K / Live JPEG",
      t_std_m: "USB-C DeX (Pixel 8–10)",
      t_do_m: "DeX + Reboot từ xa",
      t_adb_m: "HEVC / AV1 Zero-Copy",
      t_rt_m: "Daemon :5580 trọn đời",
      t_no_none: "Tắt ADB · Không Root",
      t_do_a: "Tắt ADB · MDM nội bộ",
      t_adb_a: "Bật ADB · Không Root",
      t_rt_a: "Magisk / KernelSU",
      fc_heading: "Cấu hình trực tiếp.",
      fc_1_t: "Chọn thế hệ phần cứng Pixel.",
      fc_1_d: "Chuyển nhanh giữa các đời để kiểm tra hỗ trợ USB-C DisplayPort Alt Mode và cảm biến vân tay sau lưng.",
      fc_2_t: "Trạng thái ADB và bootloader.",
      fc_2_d: "Hệ thống tự đổi tầng quyền, ghi chú bảo toàn Google Wallet và lệnh thực thi tương ứng.",
      fc_3_t: "Tác vụ ưu tiên trên máy nguồn.",
      fc_3_d: "Chọn Camera2 Vlog để quay 4K không cần MediaProjection, hoặc truy vấn ArtifactRef qua GAP v2.2.0.",
      fc_4_t: "Hồ sơ A2A và chính sách Cedar.",
      fc_4_d: "Mặc định lite giữ AgentCard tối giản; chế độ enterprise mở Fleet Introspection qua mTLS hoặc Unix IPC.",
      w_prov: "Provision",
      w_vlog: "Quay Vlog 4K",
      w_gap: "GAP ArtifactRef",
      w_nixos: "NixOS Flake",
      nix_heading: "Cài đặt trên NixOS.",
      nix_lead: "Flake đi kèm tự bọc Wayland, Vulkan, GStreamer và PipeWire; dùng URL tarball+https:// vì repo lưu Git SHA-256.",
      nix_tab_flake: "Flake + Module",
      nix_tab_run: "nix run / Clone",
      nix_tab_nixld: "nix-ld (.tar.gz)",
      nix_m1_t: "USB Direct (udev)",
      nix_m1_d: "Cấp udev rule Google Pixel (18d1) và thêm user vào nhóm adbusers cho Native Rust ADB (nusb).",
      nix_m2_t: "Video & Âm thanh",
      nix_m2_d: "Wrap sẵn GStreamer libav/plugins-bad cùng services.pipewire.pulse.enable = true hoặc ALSA.",
      nix_m3_t: "Tường lửa LAN",
      nix_m3_d: "TCP 5567, 5571, 5579 và UDP 5353, 5600–5601. Hai cổng :5037 và :5577 luôn giữ loopback.",
      b_lbl_wallet: "Google Wallet",
      b_lbl_display: "Xuất hình rời",
      b_lbl_fp: "Vân tay lưng",
      b_lbl_a2a: "A2A Profile",
      faq_heading: "Câu hỏi kỹ thuật",
      q0: "Làm sao giữ nguyên Google Wallet khi bỏ màn hình?",
      a0: "Giữ bootloader khóa, không root và bật keepKeyguardForWallet để bảo toàn chứng thực phần cứng Titan M/M2 (MEETS_STRONG_INTEGRITY). Trên Pixel 1–5 có vân tay lưng, bạn mở khóa thanh toán bằng một chạm không cần OLED.",
      q1: "MediaProjection trên Android 14+ xử lý ra sao?",
      a1: "Trên Android 14 trở lên, hệ điều hành bắt buộc xác nhận từng phiên MediaProjection và không thể bỏ qua khi không root. Omni-Cute dùng Camera2 cho quay chụp headless, USB-C DP Alt Mode (Pixel 8–10) cho xuất màn hình kiểu DeX, hoặc module Magisk/KernelSU cho full OS mirror.",
      q2: "Có bắt buộc phải bật ADB debugging liên tục không?",
      a2: "Không. Với STANDARD_ZERO_ADB hoặc DEVICE_OWNER_ZERO_ADB, bạn có thể tắt hẳn ADB debugging sau khi cài xong; Camera2 4K, Live JPEG Viewfinder, micro-server :5579, Bluetooth HID và nút cứng Volume+ vẫn hoạt động độc lập.",
      q3: "Cần lưu ý gì khi độ cell pin dung lượng cao?",
      a3: "Luôn giữ lại mạch bảo vệ BMS và cảm biến nhiệt NTC nguyên bản từ viên pin cũ để tránh sập nguồn hoặc lỗi báo pin 0%. Đặt tấm ferrite giữa cuộn dây NFC và cell pin mới để giữ độ nhạy thanh toán chạm.",
      q4: "AI Agent gọi vào máy như thế nào không mở port?",
      a4: "Chạy pixel-mirror agent local-rpc --no-http hoặc serve-stdio để giao tiếp qua stdin/stdout và Unix Domain Socket (hub.sock quyền 0600). GAP v2.2.0 phục vụ đủ 36 thao tác, ArtifactRef không chứa base64 và kiểm soát quyền bằng Cedar cùng chữ ký BLAKE3.",
      q5: "Vì sao NixOS dùng tarball+https:// thay vì github:?",
      a5: "Kho mã này dùng định dạng Git SHA-256 nên trình tải flake github:/git+https: hiện báo lệch độ dài SHA-1. Dùng tarball+https:// cho cấu hình từ xa hoặc path:. khi đã clone về máy.",
      cta_title: "Sẵn sàng để chạy.",
      cta_text: "Tải bản macOS Universal2, NixOS Flake, gói Linux/Windows, APK hợp nhất hoặc module root Magisk/KernelSU ngay hôm nay.",
      cta_btn: "Tải bản v8.2.1",
      cta_src: "Mã nguồn GitHub →",
      ft_left: "Omni-Cute · Rust & Swift",
      lang_btn: "EN",
      lang_aria: "Switch language to English",
    },
    en: {
      skip: "Skip to main content",
      nav_menu: "Menu",
      nav_demo: "Film & Demo",
      nav_workflow: "Workflow",
      nav_bench: "Bench",
      nav_nixos: "NixOS",
      nav_faq: "FAQ",
      nav_download: "Get v8.2.1",
      hero_title: "Screenless Pixels,\nreborn.",
      hero_lead: "Turn retired Nexus and Pixel 1–10 phones into Zero-ADB 4K vlog cameras, micro-servers, and GraphProtocol GAP v2.2.0 nodes.",
      hero_cta: "Download v8.2.1",
      hero_link: "Watch feature demo ↓",
      hero_m_dev: "Measured unit",
      hero_m_wallet: "Google Wallet",
      hero_m_safe: "Safe (BL locked)",
      hero_m_battery: "Battery & thermal",
      hero_m_camera: "Camera2 & GAP",
      vid_play: "Play",
      vid_pause: "Pause",
      vid_mute: "Mute",
      vid_unmute: "Sound on",
      vid_fs: "Fullscreen",
      story_heading: "Inside the enclosure.",
      st_b0_t: "Drop the cracked OLED. Keep the Pixel brain.",
      st_b0_s: "Vented 3D-printed shell retaining rear fingerprint access on Pixel 1–5.",
      st_b1_t: "Camera2 4K capture with zero ADB required.",
      st_b1_s: "On-device H.265 recording and Live JPEG preview over HTTP :5579.",
      st_b2_t: "High-capacity battery. Google Wallet intact.",
      st_b2_s: "Transplant original BMS/NTC protection and keep the NFC ferrite sheet.",
      demo_heading: "See every feature live.",
      demo_lead: "Jump between four demo chapters: Native Rust ADB install, Zero-ADB Camera2, GraphProtocol ArtifactRef, and NixOS Flake.",
      ch_0: "Native Rust ADB",
      ch_1: "Zero-ADB Camera2",
      ch_2: "GAP v2.2.0 ArtifactRef",
      ch_3: "NixOS & macOS Suite",
      hw_heading: "Four hardware\nframes.",
      hw_link: "Open releases →",
      hw_note_1: "Remove the cracked OLED panel and mount the Pixel board inside a vented 3D-printed shell while keeping the rear fingerprint sensor on Pixel 1–5.",
      hw_note_2: "Retain the original BMS/NTC protection PCB when fitting larger lithium cells and add a ferrite sheet under the NFC coil for Google Wallet.",
      cap_1_name: "Screenless Pixel enclosure",
      cap_1_fact: "Camera2 4K · :5579",
      cap_2_name: "Factory rear optics",
      cap_2_fact: "H.265 · JPEG Live",
      cap_3_name: "USB Direct & DP Alt Mode",
      cap_3_fact: "Pixel 8–10 DeX",
      cap_4_name: "BMS & ferrite NFC",
      cap_4_fact: "Safe charging",
      wf_heading: "Three steps to run.",
      wf_1_lead: "First, install the unified APK over Native Rust ADB with zero external Google adb binary.",
      wf_2_lead: "Then apply one-shot headless provisioning to remove the 7-day ADB timeout and enable Desktop Mode.",
      wf_3_lead: "Finally, query screenshots and vlog clips as validated ArtifactRef envelopes over GraphProtocol GAP v2.2.0.",
      copy: "Copy",
      copied: "Copied",
      st_heading: "Measured figures.",
      st_1: "15 read queries and 21 mutations served over Supergraph GAP v2.2.0 via hub.sock.",
      st_2: "Rust workspace tests green with zero first-party compiler warnings across Rust and Swift.",
      st_3: "Hardware matrix spanning Nexus 5/5X/6/6P through Pixel 1–10 with NFC, BMS, and DisplayPort profiles.",
      st_4: "Recovers burst packet drops using Cauchy GF(2^8) Reed-Solomon FEC on HEVC/AV1 streams.",
      st_5: "local-rpc and stdio serverless modes communicate strictly over local pipes with zero TCP ports.",
      tbl_heading: "Four privilege modes",
      col_tier: "Mode",
      col_wallet: "Google Wallet",
      col_cam: "Camera2 & :5579",
      col_mirror: "Full OS Mirror",
      col_adb: "ADB / Root",
      t_std_w: "Safe (Strong)",
      t_rt_w: "Unlocked BL (limited)",
      t_yes_4k: "4K / Live JPEG",
      t_std_m: "USB-C DeX (Pixel 8–10)",
      t_do_m: "DeX + Remote reboot",
      t_adb_m: "HEVC / AV1 Zero-Copy",
      t_rt_m: "Persistent :5580 daemon",
      t_no_none: "ADB Off · Non-Root",
      t_do_a: "ADB Off · Local MDM",
      t_adb_a: "ADB On · Non-Root",
      t_rt_a: "Magisk / KernelSU",
      fc_heading: "Configure live.",
      fc_1_t: "Pick a Pixel hardware generation.",
      fc_1_d: "Compare native USB-C DisplayPort Alt Mode and rear fingerprint availability across devices.",
      fc_2_t: "Choose ADB and bootloader state.",
      fc_2_d: "Updates the effective privilege tier, Google Wallet verdict, and matching CLI command.",
      fc_3_t: "Select primary appliance workload.",
      fc_3_d: "Switch between one-shot provisioning, Camera2 4K recording, and zero-blob GAP ArtifactRef queries.",
      fc_4_t: "Set A2A profile and Cedar policy.",
      fc_4_d: "lite keeps AgentCard minimal; enterprise gates Fleet Introspection behind mTLS or Unix IPC.",
      w_prov: "Provision",
      w_vlog: "4K Vlog",
      w_gap: "GAP ArtifactRef",
      w_nixos: "NixOS Flake",
      nix_heading: "Run on NixOS.",
      nix_lead: "The bundled flake wraps Wayland, Vulkan, GStreamer, and PipeWire automatically. Use tarball+https:// because the repo uses Git SHA-256.",
      nix_tab_flake: "Flake + Module",
      nix_tab_run: "nix run / Clone",
      nix_tab_nixld: "nix-ld (.tar.gz)",
      nix_m1_t: "USB Direct (udev)",
      nix_m1_d: "Adds a Google Pixel (18d1) udev rule and puts listed users in adbusers for Native Rust ADB (nusb).",
      nix_m2_t: "Video & Audio",
      nix_m2_d: "Wraps GStreamer libav/plugins-bad alongside services.pipewire.pulse.enable = true or ALSA.",
      nix_m3_t: "LAN Firewall",
      nix_m3_d: "TCP 5567, 5571, 5579 and UDP 5353, 5600–5601. Loopback ports :5037 and :5577 stay closed.",
      b_lbl_wallet: "Google Wallet",
      b_lbl_display: "External display",
      b_lbl_fp: "Rear fingerprint",
      b_lbl_a2a: "A2A Profile",
      faq_heading: "Technical answers",
      q0: "How do I keep Google Wallet on a screenless Pixel?",
      a0: "Keep the bootloader locked, stay non-root, and leave keepKeyguardForWallet enabled to preserve Titan M/M2 hardware attestation (MEETS_STRONG_INTEGRITY). Pixel 1–5 rear fingerprint sensors authorize tap-to-pay without OLED.",
      q1: "What happens with MediaProjection on Android 14+?",
      a1: "Android 14+ enforces a single-use OS confirmation dialog for MediaProjection that cannot be skipped without root. Omni-Cute uses Camera2 for headless capture, USB-C DP Alt Mode (Pixel 8–10) for DeX output, or the Magisk/KernelSU module for full OS mirroring.",
      q2: "Must ADB debugging stay turned on permanently?",
      a2: "No. In STANDARD_ZERO_ADB or DEVICE_OWNER_ZERO_ADB you can turn ADB debugging off after setup; Camera2 4K, Live JPEG Viewfinder, the :5579 media server, Bluetooth HID, and long-press Volume+ still work.",
      q3: "What matters when swapping a high-capacity cell?",
      a3: "Always transplant the original BMS protection PCB and NTC thermistor from the factory battery to prevent sudden shutoffs or 0% readings. Place a ferrite sheet between the NFC coil and the new cell.",
      q4: "How can AI agents drive the phone with zero open ports?",
      a4: "Run pixel-mirror agent local-rpc --no-http or serve-stdio over stdin/stdout and 0600 Unix Domain Sockets (hub.sock). GAP v2.2.0 exposes 36 operations, zero-blob ArtifactRefs, Cedar policy enforcement, and BLAKE3 audit chains.",
      q5: "Why does NixOS use tarball+https:// instead of github:?",
      a5: "This repository uses Git SHA-256 object format, so current Nix github: and git+https: fetchers reject the commit hash length. Use tarball+https:// remotely or path:. from a local clone.",
      cta_title: "Ready to run.",
      cta_text: "Download Universal2 macOS apps, the NixOS flake, Linux/Windows builds, the unified APK, or the Magisk/KernelSU module today.",
      cta_btn: "Download v8.2.1",
      cta_src: "GitHub repository →",
      ft_left: "Omni-Cute · Rust & Swift",
      lang_btn: "VI",
      lang_aria: "Chuyển ngôn ngữ sang Tiếng Việt",
    },
  };

  const PROFILES = {
    pixel3xl: {
      name: "Pixel 3 XL (crosshatch)",
      codename: "crosshatch",
      display_vi: "Virtual Display / DisplayLink",
      display_en: "Virtual Display / DisplayLink",
      fp_vi: "Có (mở khóa mù)",
      fp_en: "Yes (blind touch)",
      note_vi: "Giữ mạch BMS/NTC gốc; đặt tấm ferrite giữa cuộn NFC/Qi và cell pin dung lượng cao.",
      note_en: "Retain the original BMS/NTC PCB; keep the ferrite sheet between the Qi/NFC coil and the custom cell.",
    },
    pixel5: {
      name: "Pixel 5 (redfin)",
      codename: "redfin",
      display_vi: "Virtual Display / DisplayLink",
      display_en: "Virtual Display / DisplayLink",
      fp_vi: "Có (mở khóa mù)",
      fp_en: "Yes (blind touch)",
      note_vi: "Thân nhôm mỏng nhẹ, giữ cảm biến vân tay sau để mở Google Wallet một chạm không cần màn hình.",
      note_en: "Compact aluminum body with rear fingerprint sensor for one-touch Google Wallet authorization without OLED.",
    },
    pixel8pro: {
      name: "Pixel 8 Pro (husky)",
      codename: "husky",
      display_vi: "USB-C DP Alt Mode (DeX)",
      display_en: "USB-C DP Alt Mode (DeX)",
      fp_vi: "Không (dùng BT HID / DP)",
      fp_en: "No (use BT HID / DP)",
      note_vi: "Hỗ trợ xuất màn hình rời trực tiếp qua cổng USB-C DisplayPort Alt Mode mà không cần root.",
      note_en: "Supports native external desktop output directly over USB-C DisplayPort Alt Mode without root.",
    },
    pixel10: {
      name: "Pixel 10 (frankel)",
      codename: "frankel",
      display_vi: "USB-C DP Alt Mode (DeX)",
      display_en: "USB-C DP Alt Mode (DeX)",
      fp_vi: "Không (dùng BT HID / DP)",
      fp_en: "No (use BT HID / DP)",
      note_vi: "Android 16+ yêu cầu xác nhận MediaProjection từng phiên; ưu tiên Camera2 4K hoặc xuất USB-C DP.",
      note_en: "Android 16+ enforces single-use MediaProjection; prefer Camera2 4K or USB-C DP Alt Mode.",
    },
  };

  const TIERS = {
    standard: { badge: "STANDARD_ZERO_ADB", wallet_vi: "An toàn (Strong)", wallet_en: "Safe (Strong)" },
    owner: { badge: "DEVICE_OWNER_ZERO_ADB", wallet_vi: "An toàn (Strong)", wallet_en: "Safe (Strong)" },
    adb: { badge: "ADB_SHELL", wallet_vi: "An toàn (BL khóa)", wallet_en: "Safe (BL locked)" },
    root: { badge: "HEADLESS_ROOT", wallet_vi: "Mở BL (giới hạn)", wallet_en: "Unlocked BL (limited)" },
  };

  const NIX_SNIPPETS = {
    flake: `{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    omni-cute.url = "https://github.com/vnknowledge2014/omni-cute/archive/refs/heads/main.tar.gz";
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
            users = [ "your-user" ];
            openFirewall = true;
            avahi.enable = true;
          };
          services.pipewire.enable = true;
          services.pipewire.pulse.enable = true;
        }
      ];
    };
  };
}`,
    run: `# Remote run (tarball+https:// for Git SHA-256 compatibility)
nix run tarball+https://github.com/vnknowledge2014/omni-cute/archive/refs/heads/main.tar.gz

# Or from a local clone
git clone https://github.com/vnknowledge2014/omni-cute.git
cd omni-cute
nix run path:.
nix develop path:.`,
    nixld: `# Prebuilt release archive (configuration.nix)
programs.nix-ld.enable = true;
programs.nix-ld.libraries = with pkgs; [
  wayland libxkbcommon libGL vulkan-loader
  libx11 libxcursor libxrandr libxi
  dbus udev libpulseaudio alsa-lib
  gst_all_1.gstreamer gst_all_1.gst-plugins-base
];
services.udev.extraRules = ''
  SUBSYSTEM=="usb", ATTR{idVendor}=="18d1", MODE="0660", GROUP="adbusers", TAG+="uaccess"
'';
users.groups.adbusers = {};
users.users.your-user.extraGroups = [ "adbusers" ];
services.pipewire.enable = true;
services.pipewire.pulse.enable = true;`,
  };

  let lang = "vi";
  const state = { gen: "pixel3xl", tier: "adb", work: "provision", a2a: "lite", faq: 0, nixTab: "flake" };

  /* Dark mode toggle following Modern Web Guidance */
  const metaScheme = document.querySelector('meta[name="color-scheme"]');
  const themeBtn = document.getElementById("theme-toggle");
  const systemDarkMq = window.matchMedia("(prefers-color-scheme: dark)");

  function getRenderedScheme() {
    if (metaScheme.content === "light" || metaScheme.content === "dark") return metaScheme.content;
    return systemDarkMq.matches ? "dark" : "light";
  }

  function applyStoredScheme(val) {
    metaScheme.content = val === "light" || val === "dark" ? val : "light dark";
  }

  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const target = getRenderedScheme() === "dark" ? "light" : "dark";
      const systemVal = systemDarkMq.matches ? "dark" : "light";
      try {
        if (target === systemVal) {
          localStorage.removeItem("color-scheme");
          applyStoredScheme(null);
        } else {
          localStorage.setItem("color-scheme", target);
          applyStoredScheme(target);
        }
      } catch (_) {
        applyStoredScheme(target === systemVal ? null : target);
      }
    });
  }

  window.addEventListener("storage", (e) => {
    if (e.key === "color-scheme") applyStoredScheme(e.newValue);
  });

  /* Responsive Navbar measurement */
  const header = document.getElementById("site-header");
  const headerInner = header ? header.querySelector(".header-inner") : null;
  const siteMenu = document.getElementById("site-menu");

  function syncNavbarLayout() {
    if (!header || !headerInner || !siteMenu) return;
    const wasOpen = siteMenu.matches(":popover-open");
    header.classList.add("is-wide");
    const fits = headerInner.scrollWidth <= headerInner.clientWidth;
    if (fits) {
      siteMenu.removeAttribute("popover");
    } else {
      header.classList.remove("is-wide");
      siteMenu.setAttribute("popover", "auto");
      if (wasOpen && typeof siteMenu.showPopover === "function") {
        try {
          siteMenu.showPopover();
        } catch (_) {}
      }
    }
  }

  if (header && typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(() => syncNavbarLayout());
    ro.observe(header);
    syncNavbarLayout();
  }

  /* Cinema Video Player helper */
  function fmtTime(sec) {
    const s = Math.max(0, Math.floor(sec || 0));
    const m = Math.floor(s / 60);
    return `${m}:${String(s % 60).padStart(2, "0")}`; // taste-skill-ignore video clock mm:ss
  }

  const videoSyncFns = [];

  function bindCinemaPlayer(prefix, totalFallback, onTimeUpdate) {
    const video = document.getElementById(`${prefix}-video`);
    const playBtn = document.getElementById(`${prefix}-play`);
    const muteBtn = document.getElementById(`${prefix}-mute`);
    const seek = document.getElementById(`${prefix}-seek`);
    const timeEl = document.getElementById(`${prefix}-time`);
    const fsBtn = document.getElementById(`${prefix}-fs`);
    if (!video) return null;

    function syncLabels() {
      const dict = I18N[lang];
      if (playBtn) playBtn.textContent = video.paused ? dict.vid_play : dict.vid_pause;
      if (muteBtn) muteBtn.textContent = video.muted ? dict.vid_unmute : dict.vid_mute;
      if (fsBtn) fsBtn.textContent = dict.vid_fs;
    }

    function updateProgress() {
      const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : totalFallback;
      if (seek) {
        seek.max = String(dur.toFixed(1));
        seek.value = String(video.currentTime.toFixed(1));
      }
      if (timeEl) timeEl.textContent = `${fmtTime(video.currentTime)} / ${fmtTime(dur)}`;
      if (onTimeUpdate) onTimeUpdate(video.currentTime);
    }

    if (playBtn) {
      playBtn.addEventListener("click", () => {
        if (video.paused) video.play().catch(() => {});
        else video.pause();
        syncLabels();
      });
    }
    if (muteBtn) {
      muteBtn.addEventListener("click", () => {
        video.muted = !video.muted;
        if (!video.muted && video.paused) video.play().catch(() => {});
        syncLabels();
      });
    }
    if (seek) {
      seek.addEventListener("input", () => {
        const next = Number(seek.value || "0");
        if (Number.isFinite(next)) video.currentTime = next;
        updateProgress();
      });
    }
    if (fsBtn) {
      fsBtn.addEventListener("click", () => {
        if (video.requestFullscreen) video.requestFullscreen().catch(() => {});
      });
    }

    video.addEventListener("play", syncLabels);
    video.addEventListener("pause", syncLabels);
    video.addEventListener("volumechange", syncLabels);
    video.addEventListener("loadedmetadata", updateProgress);
    video.addEventListener("timeupdate", updateProgress);
    videoSyncFns.push(syncLabels);
    syncLabels();
    updateProgress();
    return video;
  }

  bindCinemaPlayer("launch", 27);

  const chapterBtns = Array.from(document.querySelectorAll(".chapter-btn"));
  function setActiveChapter(idx) {
    chapterBtns.forEach((btn, i) => {
      btn.setAttribute("aria-selected", i === idx ? "true" : "false");
    });
  }

  const demoVideo = bindCinemaPlayer("demo", 28, (t) => {
    const idx = Math.min(3, Math.max(0, Math.floor(t / 7)));
    setActiveChapter(idx);
  });

  chapterBtns.forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = Number(btn.dataset.seek || "0");
      if (demoVideo) {
        demoVideo.currentTime = target;
        demoVideo.play().catch(() => {});
      }
      setActiveChapter(Number(btn.dataset.ch || "0"));
    });
  });

  /* Auto-play demo video when scrolled into view (muted only) */
  const reducedMq = window.matchMedia("(prefers-reduced-motion: reduce)");
  if (demoVideo && !reducedMq.matches && typeof IntersectionObserver !== "undefined") {
    const vidIo = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) demoVideo.play().catch(() => {});
          else demoVideo.pause();
        }
      },
      { threshold: 0.35 }
    );
    vidIo.observe(demoVideo);
  }

  /* Language switcher */
  function applyLang() {
    const dict = I18N[lang];
    document.documentElement.lang = lang;
    for (const el of document.querySelectorAll("[data-i18n]")) {
      const key = el.getAttribute("data-i18n");
      if (!dict[key]) continue;
      if (key === "hero_title" || key === "hw_heading") {
        const parts = dict[key].split("\n");
        el.textContent = "";
        el.append(document.createTextNode(parts[0]));
        if (parts[1]) {
          el.append(document.createElement("br"));
          el.append(document.createTextNode(parts[1]));
        }
      } else {
        el.textContent = dict[key];
      }
    }
    const langBtn = document.getElementById("lang-toggle");
    if (langBtn) {
      langBtn.textContent = dict.lang_btn;
      langBtn.setAttribute("aria-label", dict.lang_aria);
    }
    videoSyncFns.forEach((fn) => fn());
    renderBench();
    renderFaqAnswer();
    syncNavbarLayout();
  }

  const langBtn = document.getElementById("lang-toggle");
  if (langBtn) {
    langBtn.addEventListener("click", () => {
      lang = lang === "vi" ? "en" : "vi";
      applyLang();
    });
  }

  /* Live Hardware & GAP Bench */
  function buildCommand() {
    const p = PROFILES[state.gen];
    const flagA2a = state.a2a === "enterprise" ? " --a2a-profile enterprise --fleet-introspection" : "";
    const cedar = state.a2a === "enterprise" ? "strict" : "standard";
    if (state.work === "nixos") {
      return `nix run tarball+https://github.com/vnknowledge2014/omni-cute/archive/refs/heads/main.tar.gz`;
    }
    if (state.work === "vlog") {
      return `pixel-mirror appliance camera record-start --host 192.168.1.196 --port 5579 --lens back --width 3840 --height 2160 --fps 30`;
    }
    if (state.work === "gap") {
      return `pixel-mirror agent local-rpc --no-http --profile ${cedar}${flagA2a}\n# { screenshot(deviceId: "${p.codename}", inlineBase64: false) { artifact { uri blake3Digest } } }`;
    }
    if (state.tier === "root") {
      return `adb push omni-cute-headless-magisk-ksu.zip /sdcard/Download/\n# Flash in Magisk/KernelSU -> daemon :5580 HMAC-SHA256`;
    }
    if (state.tier === "standard" || state.tier === "owner") {
      return `pixel-mirror appliance status --host 192.168.1.196 --port 5579\n# ADB off -> Camera2 4K + Wallet Strong Integrity intact`;
    }
    return `pixel-mirror appliance provision --serial 192.168.1.196:41539 --project-media --desktop-mode`;
  }

  function renderBench() {
    const p = PROFILES[state.gen];
    const t = TIERS[state.tier];
    const nameEl = document.getElementById("bench-device-name");
    const tierEl = document.getElementById("bench-tier");
    const walletEl = document.getElementById("bench-wallet");
    const dispEl = document.getElementById("bench-display");
    const fpEl = document.getElementById("bench-fp");
    const a2aEl = document.getElementById("bench-a2a");
    const noteEl = document.getElementById("bench-note");
    const cmdEl = document.getElementById("bench-cmd");
    const copyEl = document.getElementById("bench-copy-btn");

    if (nameEl) nameEl.textContent = p.name;
    if (tierEl) tierEl.textContent = t.badge;
    if (walletEl) walletEl.textContent = lang === "vi" ? t.wallet_vi : t.wallet_en;
    if (dispEl) dispEl.textContent = lang === "vi" ? p.display_vi : p.display_en;
    if (fpEl) fpEl.textContent = lang === "vi" ? p.fp_vi : p.fp_en;
    if (a2aEl) a2aEl.textContent = state.a2a === "enterprise" ? "enterprise (mTLS/IPC)" : "lite (default)";
    if (noteEl) noteEl.textContent = lang === "vi" ? p.note_vi : p.note_en;
    const cmd = buildCommand();
    if (cmdEl) cmdEl.textContent = cmd;
    if (copyEl) copyEl.setAttribute("data-copy", cmd);
  }

  for (const btn of document.querySelectorAll(".seg-btn")) {
    btn.addEventListener("click", () => {
      const group = btn.closest(".seg-group");
      if (!group) return;
      for (const sibling of group.querySelectorAll(".seg-btn")) {
        sibling.setAttribute("aria-pressed", sibling === btn ? "true" : "false");
      }
      if (btn.dataset.gen) state.gen = btn.dataset.gen;
      if (btn.dataset.tier) state.tier = btn.dataset.tier;
      if (btn.dataset.work) state.work = btn.dataset.work;
      if (btn.dataset.a2a) state.a2a = btn.dataset.a2a;
      renderBench();
    });
  }

  /* Copy buttons */
  for (const btn of document.querySelectorAll(".copy-btn")) {
    btn.addEventListener("click", async () => {
      const text = btn.getAttribute("data-copy") || "";
      try {
        await navigator.clipboard.writeText(text);
        const prev = btn.textContent;
        btn.textContent = I18N[lang].copied;
        setTimeout(() => {
          btn.textContent = prev || I18N[lang].copy;
        }, 1200);
      } catch (_) {}
    });
  }

  /* Desktop FAQ index */
  const faqAnswer = document.getElementById("faq-answer-text");
  const faqButtons = Array.from(document.querySelectorAll(".faq-q"));

  function renderFaqAnswer() {
    if (!faqAnswer) return;
    const key = `a${state.faq}`;
    faqAnswer.style.opacity = "0";
    setTimeout(() => {
      faqAnswer.textContent = I18N[lang][key] || "";
      faqAnswer.style.opacity = "1";
    }, 90);
  }

  for (const btn of faqButtons) {
    const select = () => {
      const idx = Number(btn.dataset.faq || "0");
      if (idx === state.faq) return;
      state.faq = idx;
      for (const b of faqButtons) b.setAttribute("aria-selected", b === btn ? "true" : "false");
      renderFaqAnswer();
    };
    btn.addEventListener("click", select);
    btn.addEventListener("pointerenter", (e) => {
      if (e.pointerType !== "touch") select();
    });
    btn.addEventListener("focus", select);
  }

  /* Slow crossfade signature move on hardware gallery */
  const xfade = document.getElementById("rig-crossfade");
  let xfadeTimer = null;

  function startXfade() {
    if (!xfade || reducedMq.matches) return;
    stopXfade();
    xfadeTimer = setInterval(() => {
      if (!document.hidden) xfade.classList.toggle("is-alt");
    }, 5500);
  }

  function stopXfade() {
    if (xfadeTimer) {
      clearInterval(xfadeTimer);
      xfadeTimer = null;
    }
  }

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) stopXfade();
    else startXfade();
  });
  reducedMq.addEventListener("change", () => {
    if (reducedMq.matches) {
      stopXfade();
      if (xfade) xfade.classList.remove("is-alt");
    } else {
      startXfade();
    }
  });
  startXfade();

  /* Staggered reveal (transforms & opacity only; never leaves elements hidden) */
  const reveals = Array.from(document.querySelectorAll("[data-reveal]"));
  if (reducedMq.matches || typeof IntersectionObserver === "undefined") {
    for (const el of reveals) el.classList.add("is-in");
  } else {
    const io = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry, idx) => {
          if (!entry.isIntersecting) return;
          const el = entry.target;
          el.style.transitionDelay = `${Math.min(idx * 60, 240)}ms`;
          el.classList.add("is-in");
          io.unobserve(el);
        });
      },
      { threshold: 0.08, rootMargin: "0px 0px -40px 0px" }
    );
    for (const el of reveals) io.observe(el);
    setTimeout(() => {
      for (const el of document.querySelectorAll(".hero [data-reveal]")) {
        el.classList.add("is-in");
      }
    }, 80);
  }

  /* NixOS installation tabs */
  const nixTabs = Array.from(document.querySelectorAll(".nix-tab"));
  const nixCode = document.getElementById("nix-code");
  const nixCopy = document.getElementById("nix-copy-btn");
  const nixPanel = document.getElementById("nix-tabpanel");

  function renderNixSnippet() {
    const code = NIX_SNIPPETS[state.nixTab] || NIX_SNIPPETS.flake;
    if (nixCode) nixCode.textContent = code;
    if (nixCopy) nixCopy.setAttribute("data-copy", code);
  }

  function selectNixTab(tab) {
    const key = tab.dataset.nixTab || "flake";
    state.nixTab = key;
    for (const t of nixTabs) {
      const active = t === tab;
      t.setAttribute("aria-selected", active ? "true" : "false");
      t.setAttribute("tabindex", active ? "0" : "-1");
    }
    if (nixPanel) nixPanel.setAttribute("aria-labelledby", tab.id);
    renderNixSnippet();
  }

  nixTabs.forEach((tab, idx) => {
    tab.addEventListener("click", () => selectNixTab(tab));
    tab.addEventListener("keydown", (e) => {
      if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
      e.preventDefault();
      const next = e.key === "ArrowRight" ? (idx + 1) % nixTabs.length : (idx - 1 + nixTabs.length) % nixTabs.length;
      nixTabs[next].focus();
      selectNixTab(nixTabs[next]);
    });
  });

  renderBench();
  renderNixSnippet();

  /* Initialize Taste Skill GSAP Stage + Lenis smooth scroll safely */
  if (window.Stage && typeof window.Stage.init === "function") {
    try {
      window.Stage.smooth();
      window.Stage.init();
    } catch (_) {}
  }
})();
