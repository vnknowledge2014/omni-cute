pub mod adb;
pub mod adb_crypto;
pub mod continuity;
pub mod control;
pub mod coord;
pub mod discovery;
pub mod qr;
pub mod video;

pub use adb::{AdbStream, AdbTcpClient, RemoteFile};
pub use adb_crypto::AdbCrypto;
pub use continuity::{ContinuityEvent, ContinuityPeer, PeerInfo, CONTINUITY_DEFAULT_PORT};
pub use control::{ControlClient, ControlEvent, ControlEventRing, ControlListener};
pub use coord::{compute_video_rect, map_touch_to_normalized, NormPoint, VideoRect, DEFAULT_VM_SNAP_TOLERANCE};
pub use discovery::{
    local_ipv4_for_target, probe_tcp_port, scan_local_subnet_5555, start_mdns_discovery,
    DeviceStore, MdnsHandle, SavedDevice, StreamPrefs,
};
pub use qr::{build_adb_qr_payload, generate_qr_matrix};
pub use video::{UdpVideoReceiver, VideoListener, VideoReassemblySlot, VideoTelemetry};
