pub mod adb;
pub mod adb_crypto;
pub mod adb_usb;
pub mod audio_proto;
pub mod continuity;
pub mod control;
pub mod coord;
pub mod discovery;
pub mod qr;
pub mod video;

pub use adb::{AdbStream, AdbTcpClient, RemoteFile};
pub use adb_crypto::AdbCrypto;
pub use adb_usb::{list_usb_devices, AdbByteStream, AdbHostClient, AdbSession, HostAdbStream, UsbAdbDevice};
pub use audio_proto::{
    AudioHeader, AudioJitterRing, AudioListener, ImaAdpcm, StreamAudioReceiver, UdpAudioReceiver,
    CODEC_IMA_ADPCM, CODEC_PCM16, MAGIC_AUDS, MAGIC_AUDU, STREAM_CALL, STREAM_MEDIA,
};
pub use continuity::{ContinuityEvent, ContinuityPeer, PeerInfo, CONTINUITY_DEFAULT_PORT};
pub use control::{
    parse_ipv4_be, AudioStatus, ControlClient, ControlEvent, ControlEventRing, ControlListener,
    TransportStats, CMD_NACK_IDR, CMD_RECEIVER_STATUS, CMD_SET_AUDIO_CONFIG,
    CMD_SET_AUDIO_SYNC_OFFSET, CMD_SET_MULTICAST, CMD_SET_ORIENTATION, FEC_LEVEL_HIGH,
    FEC_LEVEL_LEAN, FEC_LEVEL_NORMAL, REPLY_AUDIO_STATUS, REPLY_TRANSPORT_STATS,
};
pub use coord::{
    compute_video_rect, compute_video_rect_rotated, map_touch_rotated, map_touch_to_normalized,
    rotate_scroll_delta, rotated_aspect, NormPoint, VideoRect, DEFAULT_VM_SNAP_TOLERANCE,
};
pub use discovery::{
    local_ipv4_for_target, probe_tcp_port, scan_local_subnet_5555, start_mdns_discovery,
    DeviceStore, MdnsHandle, SavedDevice, StreamPrefs,
};
pub use qr::{build_adb_qr_payload, generate_qr_matrix};
pub use video::{
    bind_multicast_udp_socket, StreamVideoReceiver, UdpVideoReceiver, VideoListener,
    VideoReassemblySlot, VideoTelemetry, DEFAULT_MULTICAST_AUDIO_PORT, DEFAULT_MULTICAST_GROUP,
    DEFAULT_MULTICAST_VIDEO_PORT, FLAG_CONFIG, FLAG_FEC, FLAG_KEYFRAME, FLAG_RETRANSMIT,
    MAGIC_VIDEO, MAGIC_VIDEO_STREAM,
};
