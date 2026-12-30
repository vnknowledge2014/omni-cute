{
  description = "Omni-Cute — Zero-ADB 4K Pixel appliance, mirror, Native Rust ADB, and GraphProtocol GAP v2.2.0 suite";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      lib = nixpkgs.lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f system);

      mkPkgs =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };

      mkToolchain =
        pkgs:
        pkgs.rust-bin.stable.latest.default.override {
          extensions = [
            "rust-src"
            "clippy"
            "rustfmt"
          ];
        };

      mkPackage =
        system:
        let
          pkgs = mkPkgs system;
          rustToolchain = mkToolchain pkgs;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };
        in
        pkgs.callPackage ./nix/package.nix {
          inherit rustPlatform;
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkg = mkPackage system;
        in
        {
          default = pkg;
          omni-cute = pkg;
          pixel-mirror = pkg;
        }
      );

      apps = forAllSystems (
        system:
        let
          pkg = self.packages.${system}.default;
        in
        {
          default = {
            type = "app";
            program = lib.getExe pkg;
          };
        }
      );

      devShells = forAllSystems (
        system:
        let
          pkgs = mkPkgs system;
          rustToolchain = mkToolchain pkgs;
          isLinux = pkgs.stdenv.hostPlatform.isLinux;

          linuxRuntimeLibs = lib.optionals isLinux [
            pkgs.wayland
            pkgs.libxkbcommon
            pkgs.libGL
            pkgs.vulkan-loader
            pkgs.libx11
            pkgs.libxcursor
            pkgs.libxrandr
            pkgs.libxi
            pkgs.dbus
            pkgs.udev
            pkgs.libpulseaudio
            pkgs.alsa-lib
            pkgs.gst_all_1.gstreamer
            pkgs.gst_all_1.gst-plugins-base
          ];

          linuxGstPlugins = lib.optionals isLinux [
            pkgs.gst_all_1.gstreamer
            pkgs.gst_all_1.gst-plugins-base
            pkgs.gst_all_1.gst-plugins-good
            pkgs.gst_all_1.gst-plugins-bad
            pkgs.gst_all_1.gst-plugins-ugly
            pkgs.gst_all_1.gst-libav
          ];
        in
        {
          default = pkgs.mkShell {
            packages = [
              rustToolchain
              pkgs.pkg-config
              pkgs.nasm
              pkgs.cmake
            ] ++ linuxRuntimeLibs;

            shellHook = lib.optionalString isLinux ''
              export LD_LIBRARY_PATH="${lib.makeLibraryPath linuxRuntimeLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
              export GST_PLUGIN_SYSTEM_PATH_1_0="${lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" linuxGstPlugins}''${GST_PLUGIN_SYSTEM_PATH_1_0:+:$GST_PLUGIN_SYSTEM_PATH_1_0}"
            '';
          };
        }
      );

      overlays.default = final: _prev: {
        omni-cute = self.packages.${final.stdenv.hostPlatform.system}.default;
      };

      nixosModules = {
        default = import ./nix/nixos-module.nix self;
        omni-cute = import ./nix/nixos-module.nix self;
      };
    };
}
