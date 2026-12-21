//! Phase 2: Pure-Rust Native USB Direct ADB Transport (`nusb`) with Delayed-ACK v2,
//! Multi-URB Async Bulk Pipelining, LMAX-Style Bounded Ring Buffer, and ZLP Handling.
//!
//! Zero C `libusb` dependency: uses `nusb` (IOKit on macOS, usbfs on Linux, WinUSB on Windows).

use crate::adb::{
    A_AUTH, A_CLSE, A_CNXN, A_OKAY, A_OPEN, A_WRTE, AUTH_RSAPUBLICKEY, AUTH_SIGNATURE, AUTH_TOKEN,
};
use crate::adb_crypto::AdbCrypto;
use nusb::descriptors::InterfaceAltSetting;
use nusb::transfer::{Direction, EndpointType, Queue, RequestBuffer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use std::time::{Duration, Instant};

/// Standard Android ADB USB interface class (Vendor-specific).
pub const ADB_USB_CLASS: u8 = 0xFF;
/// Standard Android ADB USB interface subclass.
pub const ADB_USB_SUBCLASS: u8 = 0x42;
/// Standard Android ADB USB interface protocol.
pub const ADB_USB_PROTOCOL: u8 = 0x01;

/// Modern ADB protocol version supporting Delayed-ACK v2 and 1 MiB payloads.
pub const ADB_USB_CONNECT_VERSION: u32 = 0x0100_0001;
/// Hard upper bound on USB ADB packet payload bytes (1 MiB, prevents OOM DoS).
pub const ADB_USB_MAX_PAYLOAD: usize = 1024 * 1024;
/// Default Delayed-ACK v2 initial stream receive window (4 MiB).
pub const DEFAULT_DELAYED_ACK_WINDOW: u32 = 4 * 1024 * 1024;
/// Default number of concurrent USB bulk IN URBs kept in flight in the OS kernel.
pub const DEFAULT_URB_PIPELINE_DEPTH: usize = 4;
/// Default bulk IN transfer buffer size (16 KiB, a multiple of 64, 512, and 1024).
pub const DEFAULT_USB_IN_TRANSFER_BYTES: usize = 16 * 1024;
/// Default LMAX ring capacity (in packets per stream, power-of-two).
pub const DEFAULT_STREAM_RING_SLOTS: usize = 256;

/// Host feature advertisement banner enabling Delayed-ACK v2 and modern ADB services.
pub const HOST_ADB_USB_BANNER: &str =
    "host::features=shell_v2,cmd,stat_v2,ls_v2,fixed_push_mkdir,apex,abb,fixed_push_symlink_timestamp,abb_exec,remount_shell,track_app,sendrecv_v2,delayed_ack\0";

// ---------------------------------------------------------------------------
// Zero-dependency interruptible Future driver for nusb async queues
// ---------------------------------------------------------------------------

struct ThreadParker {
    notified: Mutex<bool>,
    cv: Condvar,
}

impl ThreadParker {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            notified: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn wake(&self) {
        let mut guard = self
            .notified
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = true;
        self.cv.notify_all();
    }

    fn park_timeout(&self, dur: Duration) {
        let mut guard = self
            .notified
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !*guard {
            let (g, _) = self
                .cv
                .wait_timeout(guard, dur)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = g;
        }
        *guard = false;
    }

    fn into_waker(self: &Arc<Self>) -> Waker {
        unsafe fn clone_raw(ptr: *const ()) -> RawWaker {
            let arc = Arc::from_raw(ptr.cast::<ThreadParker>());
            let cloned = Arc::clone(&arc);
            let _ = Arc::into_raw(arc);
            RawWaker::new(Arc::into_raw(cloned).cast::<()>(), &VTABLE)
        }
        unsafe fn wake_raw(ptr: *const ()) {
            let arc = Arc::from_raw(ptr.cast::<ThreadParker>());
            arc.wake();
        }
        unsafe fn wake_by_ref_raw(ptr: *const ()) {
            let arc = Arc::from_raw(ptr.cast::<ThreadParker>());
            arc.wake();
            let _ = Arc::into_raw(arc);
        }
        unsafe fn drop_raw(ptr: *const ()) {
            drop(Arc::from_raw(ptr.cast::<ThreadParker>()));
        }
        static VTABLE: RawWakerVTable =
            RawWakerVTable::new(clone_raw, wake_raw, wake_by_ref_raw, drop_raw);

        let cloned = Arc::clone(self);
        let raw = RawWaker::new(Arc::into_raw(cloned).cast::<()>(), &VTABLE);
        unsafe { Waker::from_raw(raw) }
    }
}

fn poll_future_until<F: Future>(
    fut: F,
    parker: &Arc<ThreadParker>,
    closed: &AtomicBool,
    deadline: Option<Instant>,
) -> io::Result<F::Output> {
    let waker = parker.into_waker();
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        if closed.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "USB ADB transport closed",
            ));
        }
        if let Poll::Ready(val) = Pin::as_mut(&mut fut).poll(&mut cx) {
            return Ok(val);
        }
        let wait = match deadline {
            Some(dl) => {
                let rem = dl.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "USB ADB transfer timed out",
                    ));
                }
                rem.min(Duration::from_millis(50))
            }
            None => Duration::from_millis(50),
        };
        parker.park_timeout(wait);
    }
}

// ---------------------------------------------------------------------------
// USB ADB Device Enumeration
// ---------------------------------------------------------------------------

/// Metadata for a locally attached USB ADB interface discovered via pure-Rust `nusb`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDirectDeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub bus_number: u8,
    pub device_address: u8,
    pub serial: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub interface_number: u8,
    pub bulk_in_ep: u8,
    pub bulk_out_ep: u8,
    pub max_packet_size: usize,
    pub speed: String,
    pub usb_path: String,
}

impl UsbDirectDeviceInfo {
    /// Human-readable device label preferring product string, falling back to serial.
    #[must_use]
    pub fn display_name(&self) -> String {
        if let Some(p) = &self.product {
            if !p.trim().is_empty() {
                return p.clone();
            }
        }
        self.serial.clone()
    }
}

/// Checks whether a USB interface descriptor matches Android ADB (`0xFF / 0x42 / 0x01`).
#[must_use]
pub const fn is_adb_usb_interface(class: u8, subclass: u8, protocol: u8) -> bool {
    class == ADB_USB_CLASS && subclass == ADB_USB_SUBCLASS && protocol == ADB_USB_PROTOCOL
}

fn speed_label(speed: Option<nusb::Speed>) -> (&'static str, usize) {
    match speed {
        Some(nusb::Speed::SuperPlus) => ("super+", 1024),
        Some(nusb::Speed::Super) => ("super", 1024),
        Some(nusb::Speed::High) => ("high", 512),
        Some(nusb::Speed::Full) => ("full", 64),
        Some(nusb::Speed::Low) => ("low", 64),
        _ => ("unknown", 512),
    }
}

fn extract_bulk_endpoints(alt: &InterfaceAltSetting<'_>) -> Option<(u8, u8, usize)> {
    let mut bulk_in: Option<(u8, usize)> = None;
    let mut bulk_out: Option<(u8, usize)> = None;
    for ep in alt.endpoints() {
        if ep.transfer_type() != EndpointType::Bulk {
            continue;
        }
        let mps = ep.max_packet_size().max(64);
        match ep.direction() {
            Direction::In => {
                if bulk_in.is_none() {
                    bulk_in = Some((ep.address(), mps));
                }
            }
            Direction::Out => {
                if bulk_out.is_none() {
                    bulk_out = Some((ep.address(), mps));
                }
            }
        }
    }
    match (bulk_in, bulk_out) {
        (Some((in_ep, in_mps)), Some((out_ep, out_mps))) => {
            Some((in_ep, out_ep, in_mps.min(out_mps)))
        }
        _ => None,
    }
}

/// Enumerates attached USB ADB devices (`class=0xFF, subclass=0x42, protocol=0x01`)
/// using pure-Rust `nusb` (IOKit on macOS, usbfs on Linux, WinUSB on Windows).
///
/// Safe to call with zero USB ADB devices attached (returns `Ok(vec![])`, never panics).
pub fn scan_usb_adb_devices() -> io::Result<Vec<UsbDirectDeviceInfo>> {
    let mut out = Vec::new();
    let devices = nusb::list_devices()?;
    for dev in devices {
        let (speed_str, default_mps) = speed_label(dev.speed());
        let usb_path = format!("{}-{}", dev.bus_number(), dev.device_address());

        // Fast match from OS-cached interface descriptors without claiming the device.
        let matched_iface = dev
            .interfaces()
            .find(|i| is_adb_usb_interface(i.class(), i.subclass(), i.protocol()))
            .map(|i| i.interface_number());

        let mut iface_num = matched_iface;
        let mut bulk_in_ep = 0u8;
        let mut bulk_out_ep = 0u8;
        let mut max_packet_size = default_mps;

        // Inspect active configuration descriptors if available to resolve exact endpoint addresses
        // and max packet size (also handles non-composite WinUSB devices where `interfaces()` may be empty).
        if matched_iface.is_some() || dev.interfaces().next().is_none() {
            if let Ok(opened) = dev.open() {
                if let Ok(cfg) = opened.active_configuration() {
                    for alt in cfg.interface_alt_settings() {
                        if is_adb_usb_interface(alt.class(), alt.subclass(), alt.protocol()) {
                            if let Some((in_ep, out_ep, mps)) = extract_bulk_endpoints(&alt) {
                                iface_num = Some(alt.interface_number());
                                bulk_in_ep = in_ep;
                                bulk_out_ep = out_ep;
                                max_packet_size = mps;
                                break;
                            }
                        }
                    }
                }
            }
        }

        let Some(interface_number) = iface_num else {
            continue;
        };

        let serial = dev
            .serial_number()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "usb:{:04x}:{:04x}:{}",
                    dev.vendor_id(),
                    dev.product_id(),
                    usb_path
                )
            });

        out.push(UsbDirectDeviceInfo {
            vendor_id: dev.vendor_id(),
            product_id: dev.product_id(),
            bus_number: dev.bus_number(),
            device_address: dev.device_address(),
            serial,
            manufacturer: dev.manufacturer_string().map(ToOwned::to_owned),
            product: dev.product_string().map(ToOwned::to_owned),
            interface_number,
            bulk_in_ep,
            bulk_out_ep,
            max_packet_size,
            speed: speed_str.to_owned(),
            usb_path,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Native ADB USB Packet Framing, ZLP Boundaries & Delayed-ACK v2 Flow Control
// ---------------------------------------------------------------------------

/// Decoded 24-byte ADB transport header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbAdbHeader {
    pub cmd: u32,
    pub arg0: u32,
    pub arg1: u32,
    pub data_length: usize,
    pub data_crc32: u32,
    pub magic: u32,
}

/// Native ADB transport packet carried over USB bulk endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbAdbPacket {
    pub cmd: u32,
    pub arg0: u32,
    pub arg1: u32,
    pub data: Vec<u8>,
}

impl UsbAdbPacket {
    /// Computes the standard ADB byte-sum checksum.
    #[must_use]
    pub fn compute_checksum(data: &[u8]) -> u32 {
        data.iter().fold(0u32, |acc, &b| acc.wrapping_add(b as u32))
    }

    /// Encodes the 24-byte little-endian ADB header.
    #[must_use]
    pub fn encode_header(&self) -> [u8; 24] {
        let mut hdr = [0u8; 24];
        let crc = Self::compute_checksum(&self.data);
        hdr[0..4].copy_from_slice(&self.cmd.to_le_bytes());
        hdr[4..8].copy_from_slice(&self.arg0.to_le_bytes());
        hdr[8..12].copy_from_slice(&self.arg1.to_le_bytes());
        hdr[12..16].copy_from_slice(&(self.data.len() as u32).to_le_bytes());
        hdr[16..20].copy_from_slice(&crc.to_le_bytes());
        hdr[20..24].copy_from_slice(&(!self.cmd).to_le_bytes());
        hdr
    }

    /// Validates and decodes a 24-byte ADB USB packet header with strict payload bounds.
    pub fn decode_header(hdr: &[u8; 24], max_payload: usize) -> io::Result<UsbAdbHeader> {
        let cmd = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let arg0 = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        let arg1 = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
        let data_length = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
        let data_crc32 = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
        let magic = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);

        if magic != !cmd {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid ADB USB header magic 0x{magic:08x} for cmd 0x{cmd:08x}"),
            ));
        }
        let cap = max_payload.min(ADB_USB_MAX_PAYLOAD);
        if data_length > cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ADB USB packet payload {data_length} exceeds limit {cap}"),
            ));
        }
        Ok(UsbAdbHeader {
            cmd,
            arg0,
            arg1,
            data_length,
            data_crc32,
            magic,
        })
    }
}

/// Returns `true` when a USB bulk OUT transfer of `transfer_len` bytes requires a
/// trailing Zero-Length Packet (ZLP) because it is a positive exact multiple of
/// the endpoint's `max_packet_size`.
#[must_use]
pub const fn needs_usb_zlp(transfer_len: usize, max_packet_size: usize) -> bool {
    transfer_len > 0 && max_packet_size > 0 && (transfer_len % max_packet_size) == 0
}

/// Plans the exact sequence of USB bulk OUT transfers for a single [`UsbAdbPacket`]:
/// 1. 24-byte ADB header transfer (plus ZLP if `max_packet_size` ever divides 24).
/// 2. Optional payload transfer when `!pkt.data.is_empty()`.
/// 3. Trailing empty ZLP transfer (`Vec::new()`) whenever `needs_usb_zlp(pkt.data.len(), max_packet_size)`.
#[must_use]
pub fn plan_usb_out_transfers(pkt: &UsbAdbPacket, max_packet_size: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::with_capacity(3);
    let hdr = pkt.encode_header().to_vec();
    let hdr_zlp = needs_usb_zlp(hdr.len(), max_packet_size);
    out.push(hdr);
    if hdr_zlp {
        out.push(Vec::new());
    }
    if !pkt.data.is_empty() {
        let need_zlp = needs_usb_zlp(pkt.data.len(), max_packet_size);
        out.push(pkt.data.clone());
        if need_zlp {
            out.push(Vec::new());
        }
    }
    out
}

/// Parses an ADB `CNXN` banner (e.g. `device::ro.product.model=...;features=shell_v2,delayed_ack`)
/// and returns `true` if `feature` is advertised.
#[must_use]
pub fn banner_has_feature(banner: &str, feature: &str) -> bool {
    let trimmed = banner.trim_end_matches('\0');
    let Some((_, props)) = trimmed.split_once("::") else {
        return false;
    };
    for kv in props.split(';') {
        if let Some(list) = kv.strip_prefix("features=") {
            if list.split(',').any(|f| f.trim() == feature) {
                return true;
            }
        }
    }
    false
}

/// Action returned by [`DelayedAckWindow::on_data_received`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayedAckAction {
    /// Wait for more bytes before coalescing an ACK.
    None,
    /// Legacy non-delayed mode: send empty `A_OKAY`.
    SendLegacyOkay,
    /// Delayed-ACK v2 mode: send `A_OKAY` with 4-byte LE `ack_bytes` payload.
    SendDelayedOkay(u32),
}

/// Per-stream ADB Delayed-ACK v2 flow-control state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelayedAckWindow {
    enabled: bool,
    recv_window: u32,
    ack_threshold: usize,
    send_available: usize,
    legacy_can_send: bool,
    unacked_recv: usize,
    total_sent_bytes: u64,
    total_received_bytes: u64,
    total_acked_bytes: u64,
}

impl DelayedAckWindow {
    /// Negotiates Delayed-ACK v2 support from host and device `CNXN` banners.
    #[must_use]
    pub fn negotiate_from_banners(
        host_banner: &str,
        device_banner: &str,
        recv_window: u32,
    ) -> Self {
        let enabled = banner_has_feature(host_banner, "delayed_ack")
            && banner_has_feature(device_banner, "delayed_ack");
        Self::new(enabled, recv_window)
    }

    /// Creates a flow-control window directly with explicit Delayed-ACK mode.
    #[must_use]
    pub fn new(enabled: bool, recv_window: u32) -> Self {
        let clamped_win = recv_window.clamp(64 * 1024, 64 * 1024 * 1024);
        let threshold = ((clamped_win as usize) / 2).max(16 * 1024);
        Self {
            enabled,
            recv_window: clamped_win,
            ack_threshold: threshold,
            send_available: 0,
            legacy_can_send: false,
            unacked_recv: 0,
            total_sent_bytes: 0,
            total_received_bytes: 0,
            total_acked_bytes: 0,
        }
    }

    /// Overrides the coalescing ACK threshold (useful for unit tests or low-latency tuning).
    pub fn set_ack_threshold(&mut self, bytes: usize) {
        self.ack_threshold = bytes.max(1);
    }

    /// Returns `true` when Delayed-ACK v2 was negotiated.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Value to place in `A_OPEN.arg1` (`recv_window` for Delayed-ACK v2, `0` for legacy).
    #[must_use]
    pub const fn open_arg1(&self) -> u32 {
        if self.enabled {
            self.recv_window
        } else {
            0
        }
    }

    /// Current byte credit available for pipelined outbound `A_WRTE` packets.
    #[must_use]
    pub const fn send_available(&self) -> usize {
        self.send_available
    }

    /// Processes an incoming `A_OKAY` payload from the peer.
    ///
    /// In Delayed-ACK v2 mode, expects a 4-byte little-endian `u32` byte credit (or accepts
    /// an empty payload defensively if a peer falls back to legacy behavior).
    pub fn on_okay_received(&mut self, okay_payload: &[u8]) -> io::Result<usize> {
        if !self.enabled {
            self.legacy_can_send = true;
            return Ok(0);
        }
        match okay_payload.len() {
            4 => {
                let grant = u32::from_le_bytes([
                    okay_payload[0],
                    okay_payload[1],
                    okay_payload[2],
                    okay_payload[3],
                ]) as usize;
                self.send_available = self.send_available.saturating_add(grant);
                Ok(grant)
            }
            0 => {
                // Defensive compatibility if peer sent legacy empty OKAY.
                self.legacy_can_send = true;
                Ok(0)
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid Delayed-ACK A_OKAY payload length {other} (expected 4)"),
            )),
        }
    }

    /// Returns the maximum chunk size currently permitted for an outbound `A_WRTE`
    /// given `pending_bytes` and `max_payload` (returns `0` if blocked awaiting `A_OKAY`).
    #[must_use]
    pub fn next_send_chunk_len(&self, pending_bytes: usize, max_payload: usize) -> usize {
        if pending_bytes == 0 || max_payload == 0 {
            return 0;
        }
        if !self.enabled {
            return if self.legacy_can_send {
                pending_bytes.min(max_payload)
            } else {
                0
            };
        }
        if self.send_available > 0 {
            pending_bytes.min(max_payload).min(self.send_available)
        } else if self.legacy_can_send {
            pending_bytes.min(max_payload)
        } else {
            0
        }
    }

    /// Records transmission of `sent_bytes` in an outbound `A_WRTE`.
    pub fn consume_send(&mut self, sent_bytes: usize) {
        if self.enabled && self.send_available >= sent_bytes {
            self.send_available -= sent_bytes;
        } else {
            self.legacy_can_send = false;
        }
        self.total_sent_bytes = self.total_sent_bytes.saturating_add(sent_bytes as u64);
    }

    /// Records receipt of `bytes` from an inbound `A_WRTE` and returns whether to emit
    /// an immediate legacy `A_OKAY` or a coalesced Delayed-ACK `A_OKAY(ack_bytes)`.
    pub fn on_data_received(&mut self, bytes: usize) -> DelayedAckAction {
        self.total_received_bytes = self.total_received_bytes.saturating_add(bytes as u64);
        if !self.enabled {
            return DelayedAckAction::SendLegacyOkay;
        }
        self.unacked_recv = self.unacked_recv.saturating_add(bytes);
        if self.unacked_recv >= self.ack_threshold {
            let ack = u32::try_from(self.unacked_recv).unwrap_or(u32::MAX);
            self.unacked_recv = 0;
            self.total_acked_bytes = self.total_acked_bytes.saturating_add(ack as u64);
            DelayedAckAction::SendDelayedOkay(ack)
        } else {
            DelayedAckAction::None
        }
    }

    /// Forces flushing any remaining unacknowledged received bytes (e.g., when reader drains).
    pub fn flush_pending_ack(&mut self) -> Option<u32> {
        if !self.enabled || self.unacked_recv == 0 {
            return None;
        }
        let ack = u32::try_from(self.unacked_recv).unwrap_or(u32::MAX);
        self.unacked_recv = 0;
        self.total_acked_bytes = self.total_acked_bytes.saturating_add(ack as u64);
        Some(ack)
    }

    #[must_use]
    pub const fn total_sent_bytes(&self) -> u64 {
        self.total_sent_bytes
    }

    #[must_use]
    pub const fn total_received_bytes(&self) -> u64 {
        self.total_received_bytes
    }

    #[must_use]
    pub const fn total_acked_bytes(&self) -> u64 {
        self.total_acked_bytes
    }
}

// ---------------------------------------------------------------------------
// LMAX-Style Bounded Power-of-Two Ring Buffer
// ---------------------------------------------------------------------------

struct RingInner<T> {
    slots: Vec<Option<T>>,
    mask: usize,
    head: u64,
    tail: u64,
    closed: bool,
}

/// LMAX-style bounded power-of-two ring buffer with monotonic sequence cursors and
/// blocking backpressure so high-rate USB bulk IN transfers cannot cause OOM growth.
pub struct LmaxBoundedRing<T> {
    inner: Mutex<RingInner<T>>,
    not_empty: Condvar,
    not_full: Condvar,
    capacity: usize,
}

impl<T> LmaxBoundedRing<T> {
    /// Creates a bounded ring buffer rounding `min_capacity` up to the next power of two.
    #[must_use]
    pub fn new(min_capacity: usize) -> Self {
        let cap = min_capacity.max(2).next_power_of_two();
        let mut slots = Vec::with_capacity(cap);
        slots.resize_with(cap, || None);
        Self {
            inner: Mutex::new(RingInner {
                slots,
                mask: cap - 1,
                head: 0,
                tail: 0,
                closed: false,
            }),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            capacity: cap,
        }
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (g.tail - g.head) as usize
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Non-blocking push; returns `Err(item)` if full or closed.
    pub fn try_push(&self, item: T) -> Result<(), T> {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.closed || (g.tail - g.head) as usize >= self.capacity {
            return Err(item);
        }
        let idx = (g.tail as usize) & g.mask;
        g.slots[idx] = Some(item);
        g.tail += 1;
        self.not_empty.notify_one();
        Ok(())
    }

    /// Blocking push with backpressure until a slot frees up or ring closes.
    pub fn push_blocking(&self, item: T, timeout: Duration) -> Result<(), T> {
        let deadline = Instant::now() + timeout;
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !g.closed && (g.tail - g.head) as usize >= self.capacity {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(item);
            }
            let (next_g, _) = self
                .not_full
                .wait_timeout(g, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g = next_g;
        }
        if g.closed {
            return Err(item);
        }
        let idx = (g.tail as usize) & g.mask;
        g.slots[idx] = Some(item);
        g.tail += 1;
        self.not_empty.notify_one();
        Ok(())
    }

    /// Non-blocking pop.
    pub fn try_pop(&self) -> Option<T> {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.head == g.tail {
            return None;
        }
        let idx = (g.head as usize) & g.mask;
        let item = g.slots[idx].take();
        g.head += 1;
        self.not_full.notify_one();
        item
    }

    /// Blocking pop waiting up to `deadline` (returns `Ok(None)` on EOF/closed, `Err(TimedOut)` on timeout).
    pub fn pop_timeout(&self, deadline: Option<Instant>) -> io::Result<Option<T>> {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            if g.head < g.tail {
                let idx = (g.head as usize) & g.mask;
                let item = g.slots[idx].take();
                g.head += 1;
                self.not_full.notify_one();
                return Ok(item);
            }
            if g.closed {
                return Ok(None);
            }
            let wait = match deadline {
                Some(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "USB stream ring read timeout",
                        ));
                    }
                    rem.min(Duration::from_millis(200))
                }
                None => Duration::from_millis(250),
            };
            let (next_g, _) = self
                .not_empty
                .wait_timeout(g, wait)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g = next_g;
        }
    }

    /// Closes the ring and wakes all waiting producers and consumers.
    pub fn close(&self) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        g.closed = true;
        self.not_empty.notify_all();
        self.not_full.notify_all();
    }
}

// ---------------------------------------------------------------------------
// USB Pipelined Bulk Stream Reader Helper
// ---------------------------------------------------------------------------

/// Stateful multi-URB pipelined USB bulk IN reader keeping `pipeline_depth`
/// `RequestBuffer`s queued concurrently in the OS kernel.
struct PipelinedBulkReader {
    queue: Queue<RequestBuffer>,
    transfer_size: usize,
    pipeline_depth: usize,
    buf: Vec<u8>,
    off: usize,
}

impl PipelinedBulkReader {
    fn new(
        iface: &nusb::Interface,
        bulk_in_ep: u8,
        max_packet_size: usize,
        pipeline_depth: usize,
    ) -> Self {
        let mps = max_packet_size.max(64);
        // Ensure transfer_size is a strict multiple of max_packet_size (nusb requirement).
        let transfer_size = ((DEFAULT_USB_IN_TRANSFER_BYTES + mps - 1) / mps) * mps;
        let depth = pipeline_depth.clamp(1, 16);
        let mut queue = iface.bulk_in_queue(bulk_in_ep);
        for _ in 0..depth {
            queue.submit(RequestBuffer::new(transfer_size));
        }
        Self {
            queue,
            transfer_size,
            pipeline_depth: depth,
            buf: Vec::new(),
            off: 0,
        }
    }

    fn read_exact(
        &mut self,
        dst: &mut [u8],
        parker: &Arc<ThreadParker>,
        closed: &AtomicBool,
        deadline: Option<Instant>,
    ) -> io::Result<()> {
        let mut filled = 0usize;
        while filled < dst.len() {
            if self.off < self.buf.len() {
                let avail = self.buf.len() - self.off;
                let take = avail.min(dst.len() - filled);
                dst[filled..filled + take].copy_from_slice(&self.buf[self.off..self.off + take]);
                self.off += take;
                filled += take;
                continue;
            }
            // Refill pipeline before awaiting next URB completion.
            while self.queue.pending() < self.pipeline_depth {
                self.queue.submit(RequestBuffer::new(self.transfer_size));
            }
            let completion =
                poll_future_until(self.queue.next_complete(), parker, closed, deadline)?;
            let data = completion.into_result().map_err(io::Error::from)?;
            if data.is_empty() {
                // Zero-length packet from device; reuse buffer and continue waiting.
                self.queue
                    .submit(RequestBuffer::reuse(data, self.transfer_size));
                continue;
            }
            // Swap old exhausted buffer back into the kernel URB queue for zero-alloc reuse.
            let old = std::mem::replace(&mut self.buf, data);
            self.off = 0;
            if old.capacity() >= self.transfer_size {
                self.queue
                    .submit(RequestBuffer::reuse(old, self.transfer_size));
            } else {
                self.queue.submit(RequestBuffer::new(self.transfer_size));
            }
        }
        Ok(())
    }

    fn read_packet(
        &mut self,
        max_payload: usize,
        parker: &Arc<ThreadParker>,
        closed: &AtomicBool,
        deadline: Option<Instant>,
    ) -> io::Result<UsbAdbPacket> {
        let mut hdr_bytes = [0u8; 24];
        self.read_exact(&mut hdr_bytes, parker, closed, deadline)?;
        let hdr = UsbAdbPacket::decode_header(&hdr_bytes, max_payload)?;
        let mut data = vec![0u8; hdr.data_length];
        if hdr.data_length > 0 {
            self.read_exact(&mut data, parker, closed, deadline)?;
        }
        Ok(UsbAdbPacket {
            cmd: hdr.cmd,
            arg0: hdr.arg0,
            arg1: hdr.arg1,
            data,
        })
    }

    fn cancel_and_drain(&mut self) {
        self.queue.cancel_all();
    }
}

impl Drop for PipelinedBulkReader {
    fn drop(&mut self) {
        self.queue.cancel_all();
    }
}

/// Guard preventing `nusb` direct USB claims from colliding with Android Studio / external `adb`.
#[must_use]
pub fn should_claim_usb_direct(host_5037_owner: crate::adb_usb::AdbServerOwner) -> bool {
    host_5037_owner != crate::adb_usb::AdbServerOwner::ExternalGoogleAdb
}

/// Pipelined USB bulk OUT writer handling header + payload + ZLP framing over `nusb::Queue`.
struct PipelinedBulkWriter {
    queue: Queue<Vec<u8>>,
    max_packet_size: usize,
    parker: Arc<ThreadParker>,
}

impl PipelinedBulkWriter {
    fn new(
        iface: &nusb::Interface,
        bulk_out_ep: u8,
        max_packet_size: usize,
        parker: Arc<ThreadParker>,
    ) -> Self {
        Self {
            queue: iface.bulk_out_queue(bulk_out_ep),
            max_packet_size: max_packet_size.max(64),
            parker,
        }
    }

    fn write_packet(
        &mut self,
        pkt: &UsbAdbPacket,
        closed: &AtomicBool,
        timeout: Duration,
    ) -> io::Result<()> {
        let transfers = plan_usb_out_transfers(pkt, self.max_packet_size);
        let deadline = Some(Instant::now() + timeout);
        for buf in transfers {
            self.queue.submit(buf);
        }
        while self.queue.pending() > 0 {
            match poll_future_until(self.queue.next_complete(), &self.parker, closed, deadline) {
                Ok(completion) => {
                    if let Err(err) = completion.into_result() {
                        // Cancel & reap any remaining queued URBs so orphaned transfers never
                        // desynchronize subsequent packets.
                        self.cancel_and_reap(closed);
                        return Err(io::Error::from(err));
                    }
                }
                Err(e) => {
                    self.cancel_and_reap(closed);
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn cancel_and_reap(&mut self, closed: &AtomicBool) {
        self.queue.cancel_all();
        let reap_deadline = Some(Instant::now() + Duration::from_millis(50));
        let reap_flag = AtomicBool::new(false);
        while self.queue.pending() > 0 && !closed.load(Ordering::SeqCst) {
            if poll_future_until(
                self.queue.next_complete(),
                &self.parker,
                &reap_flag,
                reap_deadline,
            )
            .is_err()
            {
                break;
            }
        }
    }

    fn cancel_all(&mut self) {
        self.queue.cancel_all();
    }
}

impl Drop for PipelinedBulkWriter {
    fn drop(&mut self) {
        self.queue.cancel_all();
    }
}

// ---------------------------------------------------------------------------
// Multiplexed USB Direct Stream & Client
// ---------------------------------------------------------------------------

struct UsbStreamFlow {
    remote_id: u32,
    open_done: bool,
    closed: bool,
    window: DelayedAckWindow,
}

struct UsbRxCursor {
    cur: Option<Vec<u8>>,
    off: usize,
}

/// Full-duplex multiplexed ADB stream running directly over native `nusb` USB bulk pipes.
pub struct UsbDirectStream {
    local_id: u32,
    max_payload: usize,
    flow: Mutex<UsbStreamFlow>,
    flow_cv: Condvar,
    rx_ring: LmaxBoundedRing<Vec<u8>>,
    rx_cursor: Mutex<UsbRxCursor>,
    client_closed: Arc<AtomicBool>,
    tx_writer: Arc<Mutex<PipelinedBulkWriter>>,
    streams: Arc<Mutex<HashMap<u32, Arc<UsbDirectStream>>>>,
}

impl UsbDirectStream {
    fn on_okay(&self, remote_id: u32, payload: &[u8]) {
        let mut f = self
            .flow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.remote_id = remote_id;
        f.open_done = true;
        if f.window.on_okay_received(payload).is_err() {
            f.closed = true;
            self.rx_ring.close();
        }
        self.flow_cv.notify_all();
    }

    fn on_write_received(&self, payload: Vec<u8>, remote_id: u32) {
        let len = payload.len();
        if len > 0 {
            let closed = self
                .flow
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .closed;
            if closed {
                return;
            }
            if self
                .rx_ring
                .push_blocking(payload, Duration::from_secs(5))
                .is_err()
            {
                // Never silently drop stream bytes; close stream cleanly to preserve framing.
                self.on_remote_closed();
                return;
            }
        }
        let action = {
            let mut f = self
                .flow
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if f.closed {
                return;
            }
            f.window.on_data_received(len)
        };
        self.dispatch_ack(remote_id, action);
    }

    fn dispatch_ack(&self, remote_id: u32, action: DelayedAckAction) {
        if self.client_closed.load(Ordering::SeqCst) || remote_id == 0 {
            return;
        }
        let pkt = match action {
            DelayedAckAction::None => return,
            DelayedAckAction::SendLegacyOkay => UsbAdbPacket {
                cmd: A_OKAY,
                arg0: self.local_id,
                arg1: remote_id,
                data: Vec::new(),
            },
            DelayedAckAction::SendDelayedOkay(ack_bytes) => UsbAdbPacket {
                cmd: A_OKAY,
                arg0: self.local_id,
                arg1: remote_id,
                data: ack_bytes.to_le_bytes().to_vec(),
            },
        };
        if let Ok(mut w) = self.tx_writer.lock() {
            let _ = w.write_packet(&pkt, &self.client_closed, Duration::from_secs(5));
        }
    }

    fn on_remote_closed(&self) {
        {
            let mut f = self
                .flow
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            f.closed = true;
            f.open_done = true;
            self.flow_cv.notify_all();
        }
        self.rx_ring.close();
    }

    fn wait_for_open(&self, timeout: Duration) -> io::Result<bool> {
        let deadline = Instant::now() + timeout;
        let mut f = self
            .flow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !f.open_done && !f.closed && !self.client_closed.load(Ordering::SeqCst) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "USB ADB stream open timeout",
                ));
            }
            let (next_f, _) = self
                .flow_cv
                .wait_timeout(f, rem)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            f = next_f;
        }
        Ok(!f.closed && f.remote_id != 0 && !self.client_closed.load(Ordering::SeqCst))
    }

    pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        let mut pos = 0usize;
        while pos < buf.len() {
            let (rid, take) = {
                let mut f = self
                    .flow
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                loop {
                    if f.closed || self.client_closed.load(Ordering::SeqCst) || f.remote_id == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "USB ADB stream closed during write",
                        ));
                    }
                    let chunk = f
                        .window
                        .next_send_chunk_len(buf.len() - pos, self.max_payload);
                    if chunk > 0 {
                        f.window.consume_send(chunk);
                        break (f.remote_id, chunk);
                    }
                    let (next_f, _) = self
                        .flow_cv
                        .wait_timeout(f, Duration::from_millis(250))
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    f = next_f;
                }
            };
            let pkt = UsbAdbPacket {
                cmd: A_WRTE,
                arg0: self.local_id,
                arg1: rid,
                data: buf[pos..pos + take].to_vec(),
            };
            let mut w = self
                .tx_writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            w.write_packet(&pkt, &self.client_closed, Duration::from_secs(10))?;
            pos += take;
        }
        Ok(())
    }

    pub fn read_bytes(&self, dst: &mut [u8]) -> io::Result<usize> {
        self.read_bytes_inner(dst, None)
    }

    pub fn read_bytes_timeout(&self, dst: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.read_bytes_inner(dst, Some(deadline))
    }

    fn read_bytes_inner(&self, dst: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
        if dst.is_empty() {
            return Ok(0);
        }
        let mut cursor = self
            .rx_cursor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let take = if let Some(buf) = cursor.cur.as_ref() {
                if cursor.off < buf.len() {
                    let avail = buf.len() - cursor.off;
                    let n = avail.min(dst.len());
                    dst[..n].copy_from_slice(&buf[cursor.off..cursor.off + n]);
                    Some((n, buf.len()))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((n, buf_len)) = take {
                cursor.off += n;
                if cursor.off >= buf_len {
                    cursor.cur = None;
                    cursor.off = 0;
                }
                return Ok(n);
            }
            // If ring is empty and Delayed-ACK has pending bytes, flush them so peer doesn't stall.
            if self.rx_ring.is_empty() {
                let pending = {
                    let mut f = self
                        .flow
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !f.closed && f.remote_id != 0 {
                        f.window.flush_pending_ack().map(|ack| (f.remote_id, ack))
                    } else {
                        None
                    }
                };
                if let Some((rid, ack)) = pending {
                    self.dispatch_ack(rid, DelayedAckAction::SendDelayedOkay(ack));
                }
            }
            match self.rx_ring.pop_timeout(deadline)? {
                Some(next) => {
                    cursor.cur = Some(next);
                    cursor.off = 0;
                }
                None => return Ok(0),
            }
        }
    }

    pub fn read_exact(&self, mut dst: &mut [u8]) -> io::Result<()> {
        while !dst.is_empty() {
            let n = self.read_bytes(dst)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "USB ADB stream EOF",
                ));
            }
            dst = &mut dst[n..];
        }
        Ok(())
    }

    pub fn read_be_u32(&self) -> io::Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact(&mut b)?;
        Ok(u32::from_be_bytes(b))
    }

    pub fn close(&self) {
        let (send_close, rid) = {
            let mut f = self
                .flow
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let sc = !f.closed;
            f.closed = true;
            f.open_done = true;
            let r = f.remote_id;
            self.flow_cv.notify_all();
            (sc, r)
        };
        self.rx_ring.close();
        self.streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.local_id);
        if send_close && rid != 0 && !self.client_closed.load(Ordering::SeqCst) {
            let pkt = UsbAdbPacket {
                cmd: A_CLSE,
                arg0: self.local_id,
                arg1: rid,
                data: Vec::new(),
            };
            if let Ok(mut w) = self.tx_writer.lock() {
                let _ = w.write_packet(&pkt, &self.client_closed, Duration::from_secs(2));
            }
        }
    }
}

impl Drop for UsbDirectStream {
    fn drop(&mut self) {
        self.close();
    }
}

/// Pure-Rust direct USB ADB transport over `nusb` (zero C `libusb`, zero external `adb`).
pub struct UsbDirectClient {
    info: UsbDirectDeviceInfo,
    _interface: nusb::Interface,
    tx_writer: Arc<Mutex<PipelinedBulkWriter>>,
    next_local_id: AtomicU32,
    streams: Arc<Mutex<HashMap<u32, Arc<UsbDirectStream>>>>,
    closed: Arc<AtomicBool>,
    rx_parker: Arc<ThreadParker>,
    tx_parker: Arc<ThreadParker>,
    rx_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    max_payload: usize,
    delayed_ack_enabled: bool,
    pub device_banner: String,
    rx_packets: Arc<AtomicU64>,
}

impl UsbDirectClient {
    /// Connects to a USB ADB device ONLY if `host_5037_addr` is NOT owned by external Google `adb`
    /// (preventing interface contention with Android Studio).
    pub fn connect_device_guarded(
        info: &UsbDirectDeviceInfo,
        host_5037_addr: std::net::SocketAddr,
        auth: Option<&crate::adb_filter::AdbSessionAuth>,
        crypto: &AdbCrypto,
        auth_timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let owner = crate::adb_usb::probe_adb_server_owner(host_5037_addr, auth);
        if !should_claim_usb_direct(owner) {
            return Err(format!(
                "USB direct yielded for `{}`: ExternalGoogleAdb owns {}",
                info.serial, host_5037_addr
            ));
        }
        Self::connect_device(info, crypto, auth_timeout, on_waiting_auth)
    }

    /// Connects to a USB ADB device matching `serial` directly via `nusb`.
    pub fn connect_serial(
        serial: &str,
        crypto: &AdbCrypto,
        auth_timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let devices = scan_usb_adb_devices().map_err(|e| format!("USB scan failed: {e}"))?;
        let target = devices
            .into_iter()
            .find(|d| d.serial == serial)
            .ok_or_else(|| format!("USB ADB device `{serial}` not found"))?;
        Self::connect_device(&target, crypto, auth_timeout, on_waiting_auth)
    }

    /// Opens and claims the ADB USB interface of `info`, performs `A_CNXN` + `A_AUTH` RSA
    /// handshake, negotiates Delayed-ACK v2, and spawns the pipelined multi-URB reader thread.
    pub fn connect_device(
        info: &UsbDirectDeviceInfo,
        crypto: &AdbCrypto,
        auth_timeout: Duration,
        on_waiting_auth: Option<&dyn Fn()>,
    ) -> Result<Self, String> {
        let nusb_dev = nusb::list_devices()
            .map_err(|e| format!("nusb list_devices failed: {e}"))?
            .find(|d| {
                d.vendor_id() == info.vendor_id
                    && d.product_id() == info.product_id
                    && d.bus_number() == info.bus_number
                    && d.device_address() == info.device_address
            })
            .ok_or_else(|| format!("USB device `{}` disappeared before open", info.serial))?;

        let device = nusb_dev
            .open()
            .map_err(|e| format!("Failed to open USB device `{}`: {e}", info.serial))?;

        let mut resolved = info.clone();
        if resolved.bulk_in_ep == 0 || resolved.bulk_out_ep == 0 {
            let cfg = device
                .active_configuration()
                .map_err(|e| format!("Read USB active configuration failed: {e}"))?;
            let alt = cfg
                .interface_alt_settings()
                .find(|a| {
                    a.interface_number() == resolved.interface_number
                        && is_adb_usb_interface(a.class(), a.subclass(), a.protocol())
                })
                .ok_or_else(|| "ADB USB interface missing from active configuration".to_owned())?;
            let (in_ep, out_ep, mps) = extract_bulk_endpoints(&alt)
                .ok_or_else(|| "ADB USB interface missing bulk IN/OUT endpoints".to_owned())?;
            resolved.bulk_in_ep = in_ep;
            resolved.bulk_out_ep = out_ep;
            resolved.max_packet_size = mps;
        }

        let interface = device
            .detach_and_claim_interface(resolved.interface_number)
            .map_err(|e| {
                format!(
                    "Failed to claim ADB USB interface {} on `{}` (is external adb holding it?): {e}",
                    resolved.interface_number, resolved.serial
                )
            })?;

        let closed = Arc::new(AtomicBool::new(false));
        let rx_parker = ThreadParker::new();
        let tx_parker = ThreadParker::new();
        let mut reader = PipelinedBulkReader::new(
            &interface,
            resolved.bulk_in_ep,
            resolved.max_packet_size,
            DEFAULT_URB_PIPELINE_DEPTH,
        );
        let mut writer = PipelinedBulkWriter::new(
            &interface,
            resolved.bulk_out_ep,
            resolved.max_packet_size,
            Arc::clone(&tx_parker),
        );

        let cnxn = UsbAdbPacket {
            cmd: A_CNXN,
            arg0: ADB_USB_CONNECT_VERSION,
            arg1: ADB_USB_MAX_PAYLOAD as u32,
            data: HOST_ADB_USB_BANNER.as_bytes().to_vec(),
        };
        writer
            .write_packet(&cnxn, &closed, Duration::from_secs(5))
            .map_err(|e| format!("USB send A_CNXN failed: {e}"))?;

        let deadline = Some(Instant::now() + auth_timeout);
        let mut sent_signature = false;
        let (max_payload, device_banner) = loop {
            let pkt = reader
                .read_packet(ADB_USB_MAX_PAYLOAD, &rx_parker, &closed, deadline)
                .map_err(|e| format!("USB ADB handshake read failed: {e}"))?;
            if pkt.cmd == A_CNXN {
                let max_p = (pkt.arg1 as usize).clamp(4096, ADB_USB_MAX_PAYLOAD);
                let banner = String::from_utf8_lossy(&pkt.data).to_string();
                break (max_p, banner);
            } else if pkt.cmd == A_AUTH && pkt.arg0 == AUTH_TOKEN {
                if !sent_signature {
                    sent_signature = true;
                    let sig = crypto.sign_token(&pkt.data)?;
                    let auth_pkt = UsbAdbPacket {
                        cmd: A_AUTH,
                        arg0: AUTH_SIGNATURE,
                        arg1: 0,
                        data: sig,
                    };
                    writer
                        .write_packet(&auth_pkt, &closed, Duration::from_secs(5))
                        .map_err(|e| format!("USB send AUTH_SIGNATURE failed: {e}"))?;
                } else {
                    if let Some(cb) = on_waiting_auth {
                        cb();
                    }
                    let pub_payload = crypto
                        .encode_adb_public_key_payload("omni-cute-usb")
                        .map_err(|e| format!("Encode ADB pubkey failed: {e}"))?;
                    let pub_pkt = UsbAdbPacket {
                        cmd: A_AUTH,
                        arg0: AUTH_RSAPUBLICKEY,
                        arg1: 0,
                        data: pub_payload,
                    };
                    writer
                        .write_packet(&pub_pkt, &closed, Duration::from_secs(5))
                        .map_err(|e| format!("USB send AUTH_RSAPUBLICKEY failed: {e}"))?;
                }
            } else {
                return Err(format!(
                    "Unexpected ADB USB handshake packet cmd=0x{:08x}",
                    pkt.cmd
                ));
            }
        };

        let delayed_ack_enabled =
            banner_has_feature(HOST_ADB_USB_BANNER, "delayed_ack")
                && banner_has_feature(&device_banner, "delayed_ack");

        let streams: Arc<Mutex<HashMap<u32, Arc<UsbDirectStream>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let tx_writer = Arc::new(Mutex::new(writer));
        let rx_packets = Arc::new(AtomicU64::new(0));

        let t_closed = Arc::clone(&closed);
        let t_parker = Arc::clone(&rx_parker);
        let t_streams = Arc::clone(&streams);
        let t_tx = Arc::clone(&tx_writer);
        let t_rx_count = Arc::clone(&rx_packets);
        let t_max_payload = max_payload;

        let handle = std::thread::Builder::new()
            .name(format!("adb-usb-rx-{}", resolved.serial))
            .spawn(move || {
                while !t_closed.load(Ordering::SeqCst) {
                    let pkt = match reader.read_packet(t_max_payload, &t_parker, &t_closed, None) {
                        Ok(p) => p,
                        Err(_) => break,
                    };
                    t_rx_count.fetch_add(1, Ordering::Relaxed);
                    let lid = pkt.arg1;
                    let stream = t_streams
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get(&lid)
                        .cloned();
                    match pkt.cmd {
                        A_OKAY => {
                            if let Some(s) = stream {
                                s.on_okay(pkt.arg0, &pkt.data);
                            }
                        }
                        A_WRTE => {
                            if let Some(s) = stream {
                                s.on_write_received(pkt.data, pkt.arg0);
                            }
                        }
                        A_CLSE => {
                            if let Some(s) = stream {
                                t_streams
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .remove(&lid);
                                s.on_remote_closed();
                                if pkt.arg0 != 0 && !t_closed.load(Ordering::SeqCst) {
                                    let clse = UsbAdbPacket {
                                        cmd: A_CLSE,
                                        arg0: lid,
                                        arg1: pkt.arg0,
                                        data: Vec::new(),
                                    };
                                    if let Ok(mut w) = t_tx.lock() {
                                        let _ = w.write_packet(
                                            &clse,
                                            &t_closed,
                                            Duration::from_secs(2),
                                        );
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                reader.cancel_and_drain();
                t_closed.store(true, Ordering::SeqCst);
                let all: Vec<Arc<UsbDirectStream>> = t_streams
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .drain()
                    .map(|(_, v)| v)
                    .collect();
                for s in all {
                    s.on_remote_closed();
                }
            })
            .map_err(|e| format!("Failed to spawn USB RX worker: {e}"))?;

        Ok(Self {
            info: resolved,
            _interface: interface,
            tx_writer,
            next_local_id: AtomicU32::new(1),
            streams,
            closed,
            rx_parker,
            tx_parker,
            rx_thread: Mutex::new(Some(handle)),
            max_payload,
            delayed_ack_enabled,
            device_banner,
            rx_packets,
        })
    }

    #[must_use]
    pub const fn device_info(&self) -> &UsbDirectDeviceInfo {
        &self.info
    }

    #[must_use]
    pub const fn delayed_ack_enabled(&self) -> bool {
        self.delayed_ack_enabled
    }

    #[must_use]
    pub fn rx_packet_count(&self) -> u64 {
        self.rx_packets.load(Ordering::Relaxed)
    }

    pub fn open_stream(
        &self,
        destination: &str,
        timeout: Duration,
    ) -> io::Result<Arc<UsbDirectStream>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "USB ADB direct client is closed",
            ));
        }
        let lid = self.next_local_id.fetch_add(1, Ordering::SeqCst);
        let window = DelayedAckWindow::new(self.delayed_ack_enabled, DEFAULT_DELAYED_ACK_WINDOW);
        let open_arg1 = window.open_arg1();

        let stream = Arc::new(UsbDirectStream {
            local_id: lid,
            max_payload: self.max_payload,
            flow: Mutex::new(UsbStreamFlow {
                remote_id: 0,
                open_done: false,
                closed: false,
                window,
            }),
            flow_cv: Condvar::new(),
            rx_ring: LmaxBoundedRing::new(DEFAULT_STREAM_RING_SLOTS),
            rx_cursor: Mutex::new(UsbRxCursor { cur: None, off: 0 }),
            client_closed: Arc::clone(&self.closed),
            tx_writer: Arc::clone(&self.tx_writer),
            streams: Arc::clone(&self.streams),
        });
        self.streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(lid, Arc::clone(&stream));

        let mut dest = destination.as_bytes().to_vec();
        dest.push(0);
        let open_pkt = UsbAdbPacket {
            cmd: A_OPEN,
            arg0: lid,
            arg1: open_arg1,
            data: dest,
        };
        let send_res = {
            let mut w = self
                .tx_writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            w.write_packet(&open_pkt, &self.closed, timeout.min(Duration::from_secs(5)))
        };
        if let Err(e) = send_res {
            self.streams
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&lid);
            stream.close();
            return Err(e);
        }

        match stream.wait_for_open(timeout) {
            Ok(true) => Ok(stream),
            Ok(false) => {
                self.streams
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&lid);
                stream.close();
                Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    format!("USB ADB stream rejected: {destination}"),
                ))
            }
            Err(e) => {
                self.streams
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&lid);
                stream.close();
                Err(e)
            }
        }
    }

    pub fn exec_shell(&self, command: &str, timeout: Duration) -> io::Result<String> {
        let stream = self.open_stream(&format!("shell:{command}"), timeout)?;
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match stream.read_bytes_timeout(&mut buf, deadline) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) => {
                    stream.close();
                    return Err(e);
                }
            }
        }
        stream.close();
        Ok(String::from_utf8_lossy(&out).to_string())
    }

    /// Cancels all pending USB bulk URBs, joins the RX worker, and releases the USB interface.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.rx_parker.wake();
        self.tx_parker.wake();
        if let Ok(mut w) = self.tx_writer.lock() {
            w.cancel_all();
        }
        let all: Vec<Arc<UsbDirectStream>> = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, v)| v)
            .collect();
        for s in all {
            s.on_remote_closed();
        }
        if let Ok(mut handle) = self.rx_thread.lock() {
            if let Some(jh) = handle.take() {
                let _ = jh.join();
            }
        }
    }
}

impl Drop for UsbDirectClient {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_zlp_boundary_and_packet_framing() {
        // Exact multiples of 64, 512, 1024 MUST require a trailing ZLP.
        assert!(!needs_usb_zlp(0, 512));
        assert!(!needs_usb_zlp(24, 512));
        assert!(needs_usb_zlp(64, 64));
        assert!(needs_usb_zlp(512, 512));
        assert!(needs_usb_zlp(1024, 512));
        assert!(needs_usb_zlp(1024, 1024));
        assert!(!needs_usb_zlp(513, 512));
        assert!(!needs_usb_zlp(1023, 1024));

        // 512-byte payload on USB 2.0 High-Speed (mps=512) => [24B hdr, 512B payload, 0B ZLP]
        let pkt_zlp = UsbAdbPacket {
            cmd: A_WRTE,
            arg0: 1,
            arg1: 2,
            data: vec![0xAB; 512],
        };
        let planned = plan_usb_out_transfers(&pkt_zlp, 512);
        assert_eq!(planned.len(), 3);
        assert_eq!(planned[0].len(), 24);
        assert_eq!(planned[1].len(), 512);
        assert!(planned[2].is_empty(), "expected trailing ZLP for 512B on mps=512");

        // Decode header round-trip and bad magic / oversize rejection
        let hdr_arr: [u8; 24] = planned[0].as_slice().try_into().unwrap();
        let decoded = UsbAdbPacket::decode_header(&hdr_arr, ADB_USB_MAX_PAYLOAD).unwrap();
        assert_eq!(decoded.cmd, A_WRTE);
        assert_eq!(decoded.arg0, 1);
        assert_eq!(decoded.arg1, 2);
        assert_eq!(decoded.data_length, 512);
        assert_eq!(decoded.data_crc32, UsbAdbPacket::compute_checksum(&pkt_zlp.data));

        // Corrupt magic rejected without panicking
        let mut bad_magic = hdr_arr;
        bad_magic[20] ^= 0xFF;
        assert!(UsbAdbPacket::decode_header(&bad_magic, ADB_USB_MAX_PAYLOAD).is_err());

        // Oversized payload rejected without allocating
        let mut huge = hdr_arr;
        huge[12..16].copy_from_slice(&(u32::MAX).to_le_bytes());
        assert!(UsbAdbPacket::decode_header(&huge, ADB_USB_MAX_PAYLOAD).is_err());

        // 511-byte payload on mps=512 => NO trailing ZLP
        let pkt_no_zlp = UsbAdbPacket {
            cmd: A_WRTE,
            arg0: 1,
            arg1: 2,
            data: vec![0xCD; 511],
        };
        let planned2 = plan_usb_out_transfers(&pkt_no_zlp, 512);
        assert_eq!(planned2.len(), 2);

        // Empty payload packet (A_OKAY) => header only, no ZLP
        let pkt_empty = UsbAdbPacket {
            cmd: A_OKAY,
            arg0: 1,
            arg1: 2,
            data: Vec::new(),
        };
        assert_eq!(plan_usb_out_transfers(&pkt_empty, 512).len(), 1);
    }

    #[test]
    fn delayed_ack_v2_negotiation_and_flow_control_window() {
        let dev_banner =
            "device::ro.product.model=Pixel_3_XL;features=shell_v2,sendrecv_v2,delayed_ack\0";
        let mut win = DelayedAckWindow::negotiate_from_banners(
            HOST_ADB_USB_BANNER,
            dev_banner,
            1024 * 1024,
        );
        assert!(win.is_enabled());
        assert_eq!(win.open_arg1(), 1024 * 1024);

        // Before A_OKAY grant, cannot send
        assert_eq!(win.next_send_chunk_len(4096, 65536), 0);

        // Peer grants 128 KiB via A_OKAY 4-byte LE payload
        let grant = win.on_okay_received(&(131_072u32).to_le_bytes()).unwrap();
        assert_eq!(grant, 131_072);
        assert_eq!(win.send_available(), 131_072);

        // Pipeline two 64 KiB writes without waiting for per-packet ACK!
        assert_eq!(win.next_send_chunk_len(131_072, 65536), 65536);
        win.consume_send(65536);
        assert_eq!(win.next_send_chunk_len(65536, 65536), 65536);
        win.consume_send(65536);
        assert_eq!(win.next_send_chunk_len(1024, 65536), 0);
        assert_eq!(win.total_sent_bytes(), 131_072);

        // Malformed A_OKAY payload length rejected cleanly
        assert!(win.on_okay_received(&[1, 2, 3]).is_err());

        // Receive-side coalescing ACK
        win.set_ack_threshold(100_000);
        assert_eq!(win.on_data_received(40_000), DelayedAckAction::None);
        assert_eq!(win.on_data_received(40_000), DelayedAckAction::None);
        assert_eq!(
            win.on_data_received(30_000),
            DelayedAckAction::SendDelayedOkay(110_000)
        );
        assert_eq!(win.total_acked_bytes(), 110_000);

        // Legacy fallback when device lacks `delayed_ack`
        let mut legacy = DelayedAckWindow::negotiate_from_banners(
            HOST_ADB_USB_BANNER,
            "device::ro.product.model=Old;features=shell_v2\0",
            1024 * 1024,
        );
        assert!(!legacy.is_enabled());
        assert_eq!(legacy.open_arg1(), 0);
        assert_eq!(legacy.on_data_received(128), DelayedAckAction::SendLegacyOkay);
    }

    #[test]
    fn lmax_bounded_ring_backpressure_and_fifo_order() {
        let ring = LmaxBoundedRing::new(4);
        assert_eq!(ring.capacity(), 4);
        for i in 0..4u32 {
            ring.try_push(i).unwrap();
        }
        assert!(ring.try_push(99).is_err(), "bounded ring must reject overflow");
        for i in 0..4u32 {
            assert_eq!(ring.try_pop(), Some(i));
        }
        assert_eq!(ring.try_pop(), None);
        ring.close();
        assert_eq!(ring.pop_timeout(None).unwrap(), None);
    }

    #[test]
    fn live_nusb_usb_scan_smoke_test_never_panics() {
        assert!(should_claim_usb_direct(crate::adb_usb::AdbServerOwner::NotRunning));
        assert!(should_claim_usb_direct(crate::adb_usb::AdbServerOwner::OmniRustDaemon));
        assert!(!should_claim_usb_direct(crate::adb_usb::AdbServerOwner::ExternalGoogleAdb));

        // Must succeed (or return clean io::Error on restricted sandbox) and NEVER panic
        // even when 0 Android ADB USB devices are attached.
        let res = scan_usb_adb_devices();
        if let Ok(devs) = res {
            for d in devs {
                assert!(!d.serial.is_empty());
                assert!(d.max_packet_size >= 64);
            }
        }
    }
}
