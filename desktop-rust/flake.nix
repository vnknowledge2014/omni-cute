{
  description = "Omni-Cute v7.0 (pixel-mirror) — Zero-Copy Multi-GPU Android Mirror, Pure-Rust ADB, GAP AI Agent & Continuity suite";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        linuxRuntimeLibs = with pkgs; lib.optionals stdenv.isLinux [
          wayland
          libxkbcommon
          libGL
          vulkan-loader
          libva
          gst_all_1.gstreamer
          gst_all_1.gst-plugins-base
          gst_all_1.gst-plugins-good
          gst_all_1.gst-plugins-bad
          gst_all_1.gst-vaapi
          gst_all_1.gst-libav
          xorg.libX11
          xorg.libXcursor
          xorg.libXi
          xorg.libXrandr
          libpulseaudio
          alsa-lib
          dbus
        ];
        gstPluginPath = pkgs.lib.optionalString pkgs.stdenv.isLinux (
          pkgs.lib.makeSearchPath "lib/gstreamer-1.0" (with pkgs; [
            gst_all_1.gstreamer
            gst_all_1.gst-plugins-base
            gst_all_1.gst-plugins-good
            gst_all_1.gst-plugins-bad
            gst_all_1.gst-vaapi
            gst_all_1.gst-libav
          ])
        );
      in
      {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "pixel-mirror";
          version = "0.7.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          buildAndTestSubdir = "crates/pixel-mirror";

          nativeBuildInputs = with pkgs; [
            pkg-config
            makeWrapper
          ] ++ lib.optionals pkgs.stdenv.isx86_64 [ nasm ];

          buildInputs = linuxRuntimeLibs ++ (with pkgs; lib.optionals stdenv.isDarwin [
            apple-sdk_14
          ]);

          postInstall = ''
            mkdir -p $out/share/applications \
              $out/share/icons/hicolor/scalable/apps \
              $out/share/icons/hicolor/256x256/apps \
              $out/share/icons/hicolor/512x512/apps
            cp ${./packaging/linux/pixel-mirror.desktop} $out/share/applications/pixel-mirror.desktop
            cp ${./assets/omni-cute.svg} $out/share/icons/hicolor/scalable/apps/omni-cute.svg
            cp ${./assets/omni-cute-icon-256.png} $out/share/icons/hicolor/256x256/apps/omni-cute.png
            cp ${./assets/omni-cute-icon-512.png} $out/share/icons/hicolor/512x512/apps/omni-cute.png
          '' + pkgs.lib.optionalString pkgs.stdenv.isLinux ''
            wrapProgram $out/bin/pixel-mirror \
              --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath linuxRuntimeLibs}" \
              --prefix GST_PLUGIN_SYSTEM_PATH_1_0 : "${gstPluginPath}"
          '';

          meta = with pkgs.lib; {
            description = "Omni-Cute v7.0: Zero-Copy Multi-GPU Android VM mirroring (HEVC/AV1 + RS-FEC), pure-Rust ADB, System Tray, GAP AI Agent & LAN Continuity suite";
            platforms = platforms.unix;
            mainProgram = "pixel-mirror";
          };
        };

        apps.default = flake-utils.lib.mkApp {
          drv = self.packages.${system}.default;
        };

        devShells.default = pkgs.mkShell {
          inputsFrom = [ self.packages.${system}.default ];
          packages = with pkgs; [ cargo rustc rustfmt clippy ];
          LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.isLinux (pkgs.lib.makeLibraryPath linuxRuntimeLibs);
        };
      });
}
