use crate::adb::AdbStream;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CTRL_MAGIC: u32 = 0x55445043; // "UDPC"
pub const REPLY_CLIPBOARD: u32 = 0x55445052; // "UDPR"
pub const REPLY_PONG: u32 = 0x55445050; // "UDPP"

pub const CMD_DOWN: i32 = 1;
pub const CMD_MOVE: i32 = 2;
pub const CMD_UP: i32 = 3;
pub const CMD_SCROLL: i32 = 4;
pub const CMD_KEY: i32 = 5;
pub const CMD_REQUEST_IDR: i32 = 6;
pub const CMD_SCREEN_POWER: i32 = 7;
pub const CMD_KEEPALIVE: i32 = 8;
pub const CMD_TEXT_PASTE: i32 = 9;
pub const CMD_STOP: i32 = 10;
pub const CMD_PINCH_DOWN: i32 = 11;
pub const CMD_PINCH_MOVE: i32 = 12;
pub const CMD_PINCH_UP: i32 = 13;
pub const CMD_ROTATE: i32 = 14;
pub const CMD_COPY_SYNC: i32 = 15;
pub const CMD_GET_CLIPBOARD: i32 = 16;
pub const CMD_PING: i32 = 17;
pub const CMD_SET_CLIPBOARD: i32 = 18;
pub const CMD_SET_VM_DISPLAY: i32 = 19;

const RING_SIZE: usize = 256;

#[derive(Debug, Clone)]
pub struct ControlEvent {
    pub seq: i32,
    pub cmd: i32,
    pub p1: i32,
    pub p2: i32,
    pub p3: i32,
    pub text: Option<Vec<u8>>,
}

pub struct ControlEventRing {
    ring: Vec<Option<ControlEvent>>,
    head: usize,
    tail: usize,
    count: usize,
}

impl ControlEventRing {
    pub fn new() -> Self {
        Self {
            ring: vec![None; RING_SIZE],
            head: 0,
            tail: 0,
            count: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn push(&mut self, ev: ControlEvent) {
        if self.count == RING_SIZE {
            self.head = (self.head + 1) & (RING_SIZE - 1);
            self.count -= 1;
        }
        self.ring[self.tail] = Some(ev);
        self.tail = (self.tail + 1) & (RING_SIZE - 1);
        self.count += 1;
    }

    pub fn drain_into(&mut self, out: &mut Vec<ControlEvent>) {
        out.clear();
        while self.count > 0 {
            if let Some(ev) = self.ring[self.head].take() {
                out.push(ev);
            }
            self.head = (self.head + 1) & (RING_SIZE - 1);
            self.count -= 1;
        }
    }

    pub fn coalesce(input: &[ControlEvent], out: &mut Vec<ControlEvent>) {
        out.clear();
        for ev in input {
            if ev.cmd == CMD_MOVE || ev.cmd == CMD_PINCH_MOVE {
                if let Some(last) = out.last_mut() {
                    if last.cmd == ev.cmd {
                        *last = ev.clone();
                        continue;
                    }
                }
            } else if ev.cmd == CMD_SCROLL {
                if let Some(last) = out.last_mut() {
                    if last.cmd == CMD_SCROLL {
                        last.seq = ev.seq;
                        last.p1 = ev.p1;
                        last.p2 = last.p2.saturating_add(ev.p2);
                        last.p3 = last.p3.saturating_add(ev.p3);
                        continue;
                    }
                }
            }
            out.push(ev.clone());
        }
    }

    pub fn serialize(events: &[ControlEvent], buf: &mut Vec<u8>) {
        buf.clear();
        for ev in events {
            buf.extend_from_slice(&CTRL_MAGIC.to_be_bytes());
            buf.extend_from_slice(&ev.seq.to_be_bytes());
            buf.extend_from_slice(&ev.cmd.to_be_bytes());
            if ev.cmd == CMD_TEXT_PASTE || ev.cmd == CMD_SET_CLIPBOARD {
                let bytes = ev.text.as_deref().unwrap_or(&[]);
                buf.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
                buf.extend_from_slice(bytes);
            } else {
                buf.extend_from_slice(&ev.p1.to_be_bytes());
                buf.extend_from_slice(&ev.p2.to_be_bytes());
                buf.extend_from_slice(&ev.p3.to_be_bytes());
            }
        }
    }
}

pub trait ControlListener: Send + Sync {
    fn on_clipboard(&self, text: String);
    fn on_pong(&self, seq: i32);
    fn on_disconnected(&self);
}

struct SharedState {
    ring: ControlEventRing,
    wake_pending: bool,
    writer_done: bool,
    closed: bool,
    seq: i32,
}

pub struct ControlClient {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    stream: Arc<AdbStream>,
}

impl ControlClient {
    pub fn start(stream: Arc<AdbStream>, listener: Option<Arc<dyn ControlListener>>) -> Self {
        let shared = Arc::new((
            Mutex::new(SharedState {
                ring: ControlEventRing::new(),
                wake_pending: false,
                writer_done: false,
                closed: false,
                seq: 0,
            }),
            Condvar::new(),
        ));

        // Writer thread
        let w_shared = Arc::clone(&shared);
        let w_stream = Arc::clone(&stream);
        std::thread::Builder::new()
            .name("ctrl-tx".into())
            .spawn(move || {
                let mut drained = Vec::with_capacity(64);
                let mut coalesced = Vec::with_capacity(64);
                let mut tx_buf = Vec::with_capacity(32 * 1024);
                loop {
                    drained.clear();
                    {
                        let (lock, cvar) = &*w_shared;
                        let mut st = lock.lock().unwrap();
                        while st.ring.is_empty() && !st.closed {
                            st.wake_pending = false;
                            st = cvar.wait(st).unwrap();
                        }
                        if !st.ring.is_empty() {
                            st.ring.drain_into(&mut drained);
                        } else if st.closed {
                            break;
                        }
                    }
                    if !drained.is_empty() {
                        ControlEventRing::coalesce(&drained, &mut coalesced);
                        ControlEventRing::serialize(&coalesced, &mut tx_buf);
                        if !tx_buf.is_empty() && w_stream.write_all(&tx_buf).is_err() {
                            break;
                        }
                    }
                }
                let (lock, cvar) = &*w_shared;
                let mut st = lock.lock().unwrap();
                st.writer_done = true;
                cvar.notify_all();
            })
            .ok();

        // Reader thread
        let r_shared = Arc::clone(&shared);
        let r_stream = Arc::clone(&stream);
        std::thread::Builder::new()
            .name("ctrl-rx".into())
            .spawn(move || {
                let mut hdr = [0u8; 4];
                loop {
                    {
                        let (lock, _) = &*r_shared;
                        if lock.lock().unwrap().closed {
                            break;
                        }
                    }
                    if r_stream.read_exact(&mut hdr).is_err() {
                        break;
                    }
                    let magic = u32::from_be_bytes(hdr);
                    if magic == REPLY_CLIPBOARD {
                        if r_stream.read_exact(&mut hdr).is_err() {
                            break;
                        }
                        let len = i32::from_be_bytes(hdr);
                        if len < 0 || len > 65536 {
                            break;
                        }
                        if len == 0 {
                            if let Some(l) = &listener {
                                l.on_clipboard(String::new());
                            }
                        } else {
                            let mut payload = vec![0u8; len as usize];
                            if r_stream.read_exact(&mut payload).is_err() {
                                break;
                            }
                            let text = String::from_utf8_lossy(&payload).to_string();
                            if let Some(l) = &listener {
                                l.on_clipboard(text);
                            }
                        }
                    } else if magic == REPLY_PONG {
                        if r_stream.read_exact(&mut hdr).is_err() {
                            break;
                        }
                        let seq = i32::from_be_bytes(hdr);
                        if let Some(l) = &listener {
                            l.on_pong(seq);
                        }
                    } else {
                        break;
                    }
                }
                let was_open = !r_shared.0.lock().unwrap().closed;
                if was_open {
                    if let Some(l) = &listener {
                        l.on_disconnected();
                    }
                }
            })
            .ok();

        Self { shared, stream }
    }

    fn enqueue(&self, cmd: i32, p1: i32, p2: i32, p3: i32, text: Option<Vec<u8>>) -> i32 {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if st.closed {
            return 0;
        }
        st.seq += 1;
        let cur_seq = st.seq;
        st.ring.push(ControlEvent {
            seq: cur_seq,
            cmd,
            p1,
            p2,
            p3,
            text,
        });
        if !st.wake_pending {
            st.wake_pending = true;
            cvar.notify_all();
        }
        cur_seq
    }

    pub fn send_touch(&self, cmd: i32, norm_x: i32, norm_y: i32) {
        self.enqueue(cmd, norm_x.clamp(0, 65535), norm_y.clamp(0, 65535), 0, None);
    }

    pub fn send_scroll(&self, norm_x: i32, norm_y: i32, v_milli: i32, h_milli: i32) {
        let nx = norm_x.clamp(0, 65535) as u32;
        let ny = norm_y.clamp(0, 65535) as u32;
        let packed = (nx & 0xFFFF) | ((ny & 0xFFFF) << 16);
        self.enqueue(CMD_SCROLL, packed as i32, v_milli, h_milli, None);
    }

    pub fn send_pinch(&self, cmd: i32, nx0: i32, ny0: i32, nx1: i32, ny1: i32) {
        let p1 = ((nx0.clamp(0, 65535) as u32) & 0xFFFF) | (((ny0.clamp(0, 65535) as u32) & 0xFFFF) << 16);
        let p2 = ((nx1.clamp(0, 65535) as u32) & 0xFFFF) | (((ny1.clamp(0, 65535) as u32) & 0xFFFF) << 16);
        self.enqueue(cmd, p1 as i32, p2 as i32, 0, None);
    }

    pub fn send_key_tap(&self, keycode: i32) {
        self.enqueue(CMD_KEY, keycode, 2, 0, None);
    }

    pub fn send_key_action(&self, keycode: i32, action_mode: i32, meta_state: i32) {
        self.enqueue(CMD_KEY, keycode, action_mode, meta_state, None);
    }

    pub fn send_rotate(&self) {
        self.enqueue(CMD_ROTATE, 0, 0, 0, None);
    }

    pub fn send_screen_power(&self, on: bool) {
        self.enqueue(CMD_SCREEN_POWER, if on { 1 } else { 0 }, 0, 0, None);
    }

    pub fn send_request_idr(&self) {
        self.enqueue(CMD_REQUEST_IDR, 0, 0, 0, None);
    }

    pub fn send_keepalive(&self) {
        self.enqueue(CMD_KEEPALIVE, 0, 0, 0, None);
    }

    pub fn send_copy_sync(&self) {
        self.enqueue(CMD_COPY_SYNC, 0, 0, 0, None);
    }

    pub fn send_get_clipboard(&self) {
        self.enqueue(CMD_GET_CLIPBOARD, 0, 0, 0, None);
    }

    pub fn send_ping(&self) -> i32 {
        self.enqueue(CMD_PING, 0, 0, 0, None)
    }

    pub fn send_paste_text(&self, text: &str) {
        self.send_text_cmd(CMD_TEXT_PASTE, text);
    }

    pub fn send_set_clipboard(&self, text: &str) {
        self.send_text_cmd(CMD_SET_CLIPBOARD, text);
    }

    pub fn send_set_vm_display(&self, w: i32, h: i32, dpi: i32) {
        let packed = ((w as u32) & 0xFFFF) | (((h as u32) & 0xFFFF) << 16);
        self.enqueue(CMD_SET_VM_DISPLAY, packed as i32, dpi, 1, None);
    }

    pub fn send_reset_vm_display(&self) {
        self.enqueue(CMD_SET_VM_DISPLAY, 0, 0, 0, None);
    }

    fn send_text_cmd(&self, cmd: i32, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut bytes = text.as_bytes().to_vec();
        if bytes.len() > 16384 {
            let mut end = 16384;
            while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
                end -= 1;
            }
            bytes.truncate(end);
        }
        self.enqueue(cmd, bytes.len() as i32, 0, 0, Some(bytes));
    }

    pub fn send_stop_and_close(&self) {
        self.enqueue(CMD_STOP, 0, 0, 0, None);
        let (lock, cvar) = &*self.shared;
        let deadline = std::time::Instant::now() + Duration::from_millis(140);
        let mut st = lock.lock().unwrap();
        if !st.closed {
            st.closed = true;
            st.wake_pending = true;
            cvar.notify_all();
        }
        while !st.writer_done {
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            let res = cvar.wait_timeout(st, rem).unwrap();
            st = res.0;
        }
        self.stream.close();
    }
}

impl Drop for ControlClient {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if !st.closed {
            st.closed = true;
            st.wake_pending = true;
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_event_ring_conflation_and_wire_serialization() {
        let mut ring = ControlEventRing::new();
        ring.push(ControlEvent { seq: 1, cmd: CMD_DOWN, p1: 1000, p2: 2000, p3: 0, text: None });
        ring.push(ControlEvent { seq: 2, cmd: CMD_MOVE, p1: 1100, p2: 2100, p3: 0, text: None });
        ring.push(ControlEvent { seq: 3, cmd: CMD_MOVE, p1: 1200, p2: 2200, p3: 0, text: None });
        ring.push(ControlEvent { seq: 4, cmd: CMD_UP, p1: 1200, p2: 2200, p3: 0, text: None });

        let mut drained = Vec::new();
        let mut coalesced = Vec::new();
        ring.drain_into(&mut drained);
        ControlEventRing::coalesce(&drained, &mut coalesced);
        assert_eq!(coalesced.len(), 3);
        assert_eq!(coalesced[1].cmd, CMD_MOVE);
        assert_eq!(coalesced[1].p1, 1200);
        assert_eq!(coalesced[1].seq, 3);

        ring.push(ControlEvent { seq: 10, cmd: CMD_SCROLL, p1: 0x1000_1000, p2: 100, p3: -50, text: None });
        ring.push(ControlEvent { seq: 11, cmd: CMD_SCROLL, p1: 0x2000_2000, p2: 250, p3: 20, text: None });
        ring.drain_into(&mut drained);
        ControlEventRing::coalesce(&drained, &mut coalesced);
        assert_eq!(coalesced.len(), 1);
        assert_eq!(coalesced[0].p2, 350);
        assert_eq!(coalesced[0].p3, -30);

        let mut wire = Vec::new();
        let packed_fold = (2208u32 & 0xFFFF) | ((1840u32 & 0xFFFF) << 16);
        let events = vec![
            ControlEvent { seq: 1, cmd: CMD_SET_CLIPBOARD, p1: 3, p2: 0, p3: 0, text: Some(b"abc".to_vec()) },
            ControlEvent { seq: 2, cmd: CMD_SET_VM_DISPLAY, p1: packed_fold as i32, p2: 420, p3: 1, text: None },
        ];
        ControlEventRing::serialize(&events, &mut wire);
        assert_eq!(wire.len(), 19 + 24);
    }
}
