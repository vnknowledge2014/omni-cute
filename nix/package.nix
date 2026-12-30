{
  lib,
  pkgs,
  rustPlatform,
}:
let
  isLinux = pkgs.stdenv.hostPlatform.isLinux;

  runtimeLibs = lib.optionals isLinux [
    pkgs.wayland
    pkgs.libxkbcommon
    pkgs.libGL
    pkgs.vulkan-loader
    pkgs.libx11
    pkgs.libxcursor
    pkgs.libxrandr
    pkgs.libxi
    pkgs.dbus
    pkgs.libpulseaudio
    pkgs.alsa-lib
    pkgs.gst_all_1.gstreamer
    pkgs.gst_all_1.gst-plugins-base
  ];

  gstPlugins = lib.optionals isLinux [
    pkgs.gst_all_1.gstreamer
    pkgs.gst_all_1.gst-plugins-base
    pkgs.gst_all_1.gst-plugins-good
    pkgs.gst_all_1.gst-plugins-bad
    pkgs.gst_all_1.gst-plugins-ugly
    pkgs.gst_all_1.gst-libav
  ];
in
rustPlatform.buildRustPackage {
  pname = "omni-cute";
  version = "8.2.1";

  src = lib.fileset.toSource {
    root = ../desktop-rust;
    fileset = lib.fileset.unions [
      ../desktop-rust/Cargo.toml
      ../desktop-rust/Cargo.lock
      ../desktop-rust/crates
      ../desktop-rust/assets
      ../desktop-rust/packaging/linux/pixel-mirror.desktop
    ];
  };

  cargoLock = {
    lockFile = ../desktop-rust/Cargo.lock;
    outputHashes = {
      "gap-core-2.2.0" = "sha256-8MzSlupzTZfpr1UOxnnoG6RZIOBLmE5jNZJFFgc5MNg=";
    };
  };

  cargoBuildFlags = [
    "-p"
    "pixel-mirror"
  ];

  # Unit and integration tests run in CI (network/mDNS sockets are restricted in Nix sandboxes).
  doCheck = false;

  nativeBuildInputs = [
    pkgs.pkg-config
    pkgs.nasm
    pkgs.cmake
    pkgs.makeWrapper
  ];

  buildInputs =
    lib.optionals isLinux (
      runtimeLibs
      ++ [
        pkgs.udev
      ]
    );

  postInstall =
    ''
      ln -s "$out/bin/pixel-mirror" "$out/bin/omni-cute"
    ''
    + lib.optionalString isLinux ''
      install -Dm644 packaging/linux/pixel-mirror.desktop \
        "$out/share/applications/pixel-mirror.desktop"
      install -Dm644 assets/omni-cute.svg \
        "$out/share/icons/hicolor/scalable/apps/omni-cute.svg"
      install -Dm644 assets/omni-cute-icon-256.png \
        "$out/share/icons/hicolor/256x256/apps/omni-cute.png"
      install -Dm644 assets/omni-cute-icon-512.png \
        "$out/share/icons/hicolor/512x512/apps/omni-cute.png"

      wrapProgram "$out/bin/pixel-mirror" \
        --prefix LD_LIBRARY_PATH : "${lib.makeLibraryPath runtimeLibs}" \
        --prefix GST_PLUGIN_SYSTEM_PATH_1_0 : "${lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" gstPlugins}"
    '';

  meta = {
    description = "Zero-ADB 4K Pixel camera, low-latency mirror, Native Rust ADB, and GraphProtocol GAP v2.2.0 desktop suite";
    homepage = "https://vnknowledge2014.github.io/omni-cute/";
    license = lib.licenses.asl20;
    mainProgram = "pixel-mirror";
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
