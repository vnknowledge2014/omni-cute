pub mod adb;
pub mod adb_crypto;
pub mod adb_filter;
pub mod adb_pair;
pub mod adb_server;
pub mod adb_tls;
pub mod adb_usb;
pub mod adb_usb_direct;
pub mod appliance;
pub mod audio_proto;
pub mod continuity;
pub mod control;
pub mod coord;
pub mod discovery;
pub mod lan_relay;
pub mod qr;
pub mod reed_solomon;
pub mod tunnel;
pub mod video;

pub use adb::{
    AdbStream, AdbTcpClient, RemoteFile, ADB_MAX_PAYLOAD, ADB_STREAM_MAX_RX_BYTES,
    CONNECT_VERSION_SKIP_CHECKSUM,
};
pub use adb_crypto::AdbCrypto;
pub use adb_filter::{
    classify_adb_service_mutating, default_omni_cute_dir, default_session_key_path,
    default_uds_socket_path, private_runtime_temp_dir, redact_adb_service_secrets,
    scrub_secret_text, summarize_adb_service, AdbActionRequest, AdbPolicyDecision, AdbPolicyHook,
    AdbSessionAuth, AuthError, BloomStats, ClientLane, PeerCredentials, PermissiveAuditHook,
    RotatingBloomFilter,
};
pub use adb_pair::{
    adb_pair_native, adb_pair_over_stream, decode_device_guid_peer_info,
    encode_rsa_pubkey_peer_info, PairingAes128Gcm, PairingPacketHeader, PairingResult, Spake25519,
    Spake2Role, ADB_EXPORTED_KEY_LABEL, ADB_EXPORTED_KEY_SIZE, ADB_PAIRING_HKDF_INFO,
    ADB_SPAKE2_CLIENT_NAME, ADB_SPAKE2_SERVER_NAME, MAX_PAIRING_PAYLOAD_SIZE, PAIRING_HEADER_SIZE,
    PAIRING_PACKET_TYPE_PEER_INFO, PAIRING_PACKET_TYPE_SPAKE2_MSG, PAIRING_PACKET_VERSION,
    PEER_INFO_SIZE, PEER_INFO_TYPE_ADB_DEVICE_GUID, PEER_INFO_TYPE_ADB_RSA_PUB_KEY,
};
pub use adb_server::{
    graceful_takeover_5037, query_adb_server_metrics, ActiveLaneInfo, AdbBackendStream,
    AdbDeviceBackend, AdbServerConfig, AdbServerHandle, AdbServerMetrics, DualLaneScheduler,
    DualLaneStats, LanePriority, ManagedAdbDevice, TcpAdbDeviceBackend, UpstreamHostDeviceBackend,
    UsbDirectDeviceBackend,
};
pub use adb_tls::{
    build_adb_tls_client_config, AdbServerCertVerifier, AdbTlsClient,
    ADB_INITIAL_DELAYED_ACK_BYTES, ADB_MODERN_BANNER, ADB_TLS_MAX_PAYLOAD, A_STLS, STLS_VERSION,
    STLS_VERSION_MIN,
};
#[cfg(unix)]
pub use adb_usb::probe_adb_uds_owner;
pub use adb_usb::{
    connect_wifi_preferred, detect_usb_direct_iface_ips, list_all_host_devices_hybrid,
    list_all_host_devices_preferred, list_usb_devices, probe_adb_server_owner,
    select_usb_direct_iface_ips_from, AdbByteStream, AdbHostClient, AdbServerOwner, AdbSession,
    AdbTrackDevicesWatcher, HostAdbStream, UsbAdbDevice, ADB_HOST_DEFAULT_PORT, ADB_TCP_BUF_SIZE,
};
pub use adb_usb_direct::{
    needs_usb_zlp, plan_usb_out_transfers, scan_usb_adb_devices, should_claim_usb_direct,
    DelayedAckAction, DelayedAckWindow, LmaxBoundedRing, UsbAdbHeader, UsbAdbPacket,
    UsbDirectClient, UsbDirectDeviceInfo, UsbDirectStream,
};
pub use appliance::{
    is_network_adb_target, is_safe_media_filename, known_pixel_profiles, lookup_pixel_profile,
    provision_device_over_adb, provision_device_over_native_adb, ApplianceActionResult,
    ApplianceClient, ApplianceFileEntry, ApplianceHealth, DevicePrivilegeTier,
    HeadlessProvisionReport, PixelHardwareProfile, DEFAULT_APPLIANCE_PORT, DEFAULT_HEADLESS_PORT,
};
pub use audio_proto::{
    AudioHeader, AudioJitterRing, AudioListener, ImaAdpcm, StreamAudioReceiver, UdpAudioReceiver,
    CODEC_IMA_ADPCM, CODEC_PCM16, MAGIC_AUDS, MAGIC_AUDU, STREAM_CALL, STREAM_MEDIA,
};
pub use continuity::{
    ContinuityEvent, ContinuityHaptic, ContinuityPeer, GpsFix, NotificationPayload, PeerInfo,
    CONTINUITY_DEFAULT_PORT, KIND_CLIP_IMAGE, KIND_CLIP_TEXT, KIND_FILE_PUSH, KIND_GPS_FIX,
    KIND_HAPTIC_EVENT, KIND_NOTIF_ACTION, KIND_NOTIF_POST, KIND_NOTIF_REMOVE, KIND_PING,
    KIND_SECURE_UI, KIND_SECURE_UI_ACTION, KIND_URL_HANDOFF, SecureUiNode, SecureUiSnapshot,
};
pub use control::{
    bind_control_udp_socket, parse_ipv4_be, send_control_events_udp, set_control_udp_dscp_tos,
    AudioStatus, ControlClient, ControlEvent, ControlEventRing, ControlListener, DeviceHealth,
    GamepadEvent, HapticEvent, TransportStats, AUDIO_FLAG_KEEP_SYSTEM_ON_SOURCE,
    CAMERA_STREAM_FRONT, CAMERA_STREAM_REAR, CAMERA_STREAM_SCREEN, CMD_COMMIT_TEXT,
    CMD_DISMISS_NOTIF, CMD_GAMEPAD_EVENT, CMD_INJECT_LOCATION, CMD_LAUNCH_PACKAGE, CMD_NACK_IDR,
    CMD_RECEIVER_STATUS, CMD_SET_AUDIO_CONFIG, CMD_SET_AUDIO_SYNC_OFFSET, CMD_SET_BITRATE,
    CMD_SET_CAMERA_STREAM, CMD_SET_MULTICAST, CMD_SET_ORIENTATION, CMD_SET_RELAY_TARGET,
    CMD_SET_THERMAL_POLICY, CMD_SET_VIDEO_CODEC, CMD_SET_VIRTUAL_DISPLAY, CMD_TYPE_SECRET,
    CMD_WAKE_UNLOCK, CODEC_FEATURE_IDLE_ZERO_VRR, CODEC_FEATURE_INTRA_REFRESH,
    CODEC_FEATURE_LOW_LATENCY, CODEC_FEATURE_RS_FEC, CODEC_FEATURE_THERMAL_ABR, DSCP_CS4_TOS,
    DSCP_EF_TOS, FEC_LEVEL_HIGH, FEC_LEVEL_LEAN, FEC_LEVEL_NORMAL, GAMEPAD_KIND_AXES,
    GAMEPAD_KIND_BTN_DOWN, GAMEPAD_KIND_BTN_UP, GAMEPAD_KIND_TRIGGERS, HAPTIC_CLICK,
    HAPTIC_HEAVY_CLICK, HAPTIC_NOTIF, HAPTIC_OFF, HAPTIC_RING, HAPTIC_TICK, HAPTIC_VIBRATE_ON,
    REPLY_AUDIO_STATUS, REPLY_DEVICE_HEALTH, REPLY_HAPTIC, REPLY_TRANSPORT_STATS, VIDEO_CODEC_AUTO,
    VIDEO_CODEC_AV1, VIDEO_CODEC_H264, VIDEO_CODEC_HEVC,
};
pub use coord::{
    compute_video_rect, compute_video_rect_rotated, map_touch_rotated, map_touch_to_normalized,
    rotate_scroll_delta, rotated_aspect, NormPoint, VideoRect, DEFAULT_VM_SNAP_TOLERANCE,
};
pub use discovery::{
    build_dns_query, discover_adb_pairing_mdns, discover_adb_tcp_mdns, discover_adb_tls_mdns,
    local_ipv4_for_target, parse_dns_name, parse_dns_sd_response, probe_tcp_port,
    scan_local_subnet_5555, start_mdns_discovery, DeviceStore, MdnsHandle, SavedDevice,
    StreamPrefs,
};
pub use lan_relay::{
    dial_relay_agent, list_relay_agents, orly_v2_token_hash, resolve_relay_addr, sha256_bytes,
    LanRelayServer, RelayAgentInfo, CLOUD_RELAY_DEFAULT_PORT, LAN_RELAY_DEFAULT_PORT,
    ORLY_V2_VERSION,
};
pub use qr::{build_adb_qr_payload, generate_qr_matrix};
pub use reed_solomon::{
    cauchy_coeff, decode_missing_shards, decode_missing_shards_in_place, encode_parity_shard_into,
    encode_shards, gf_div, gf_inv, gf_mul, validate_params as validate_rs_params, GF256_GEN,
    GF256_POLY, RS_MAX_DATA_SHARDS, RS_MAX_FEC_SHARDS,
};
pub use tunnel::{
    decode_relay_packet, encode_keepalive_packet, encode_relay_packet, P2pRelaySocket,
    RelayEndpoint, RelayHeader, RelayPacket, RELAY_HEADER_SIZE, RELAY_MAGIC, RELAY_PKT_DATA,
    RELAY_PKT_KEEPALIVE, RELAY_PKT_KEEPALIVE_ACK, RELAY_VERSION,
};
pub use video::{
    bind_multicast_udp_socket, StreamVideoReceiver, UdpVideoReceiver, VideoCodec, VideoListener,
    VideoReassemblySlot, VideoTelemetry, DEFAULT_MULTICAST_AUDIO_PORT, DEFAULT_MULTICAST_GROUP,
    DEFAULT_MULTICAST_VIDEO_PORT, FLAG_CAMERA_STREAM, FLAG_CODEC_AV1, FLAG_CODEC_HEVC, FLAG_CONFIG,
    FLAG_FEC, FLAG_KEYFRAME, FLAG_RETRANSMIT, FLAG_RS_FEC, MAGIC_VIDEO, MAGIC_VIDEO_STREAM,
    MAX_RS_FEC_PAYLOAD,
};

/// Generates 32 cryptographically secure random bytes using the OS CSPRNG
/// (works across macOS, Linux, and Windows without relying on `/dev/urandom`).
pub fn csprng_seed_32() -> [u8; 32] {
    use rand::RngCore;
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    seed
}
