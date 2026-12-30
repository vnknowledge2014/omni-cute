self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.omni-cute;
in
{
  options.programs.omni-cute = {
    enable = lib.mkEnableOption "Omni-Cute desktop suite (pixel-mirror, Native Rust ADB, and GAP v2.2.0 agent)";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "inputs.omni-cute.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The Omni-Cute package to install.";
    };

    udev.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Add udev rule for Google Nexus/Pixel (18d1) USB Direct access via pure-Rust nusb (android-udev-rules was superseded by systemd uaccess in Nixpkgs 26.11).";
    };

    users = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "alice" ];
      description = "Users to add to the adbusers group for non-root USB device access.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Open LAN firewall ports for Continuity/OmniDrop (:5567), ORLY relay (:5571), Appliance HTTP (:5579), mDNS (UDP :5353), and Multicast video/audio (UDP :5600-5601). Loopback-only ports (:5037, :5577) stay closed.";
    };

    avahi.enable = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Enable Avahi mDNS daemon with nssmdns4 for LAN device discovery.";
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [ cfg.package ];

    services.udev.extraRules = lib.mkIf cfg.udev.enable ''
      # Google Nexus/Pixel USB Direct access for pure-Rust nusb (systemd uaccess + adbusers)
      SUBSYSTEM=="usb", ATTR{idVendor}=="18d1", MODE="0660", GROUP="adbusers", TAG+="uaccess"
    '';

    users.groups.adbusers = lib.mkIf (cfg.udev.enable || cfg.users != [ ]) { };

    users.users = lib.genAttrs cfg.users (_: {
      extraGroups = [ "adbusers" ];
    });

    networking.firewall = lib.mkIf cfg.openFirewall {
      allowedTCPPorts = [
        5567 # Continuity / OmniDrop
        5571 # ORLY Desktop LAN Relay
        5579 # Zero-ADB Appliance HTTP
      ];
      allowedUDPPorts = [
        5353 # mDNS discovery
        5600 # Multicast 1->N video
        5601 # Multicast 1->N audio
      ];
    };

    services.avahi = lib.mkIf cfg.avahi.enable {
      enable = true;
      nssmdns4 = true;
    };
  };
}
