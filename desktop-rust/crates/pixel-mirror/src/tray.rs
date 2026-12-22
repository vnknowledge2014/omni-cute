use std::sync::mpsc::{self, Receiver};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::mpsc::Sender;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ShowDashboard,
    QuickConnect(String),
    SyncClipboard,
    ToggleGapAgent,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayDeviceEntry {
    pub id_or_ip: String,
    pub label: String,
    pub online: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraySnapshot {
    pub status_line: String,
    pub gap_running: bool,
    pub devices: Vec<TrayDeviceEntry>,
}

impl Default for TraySnapshot {
    fn default() -> Self {
        Self {
            status_line: "Omni-Cute v8.0 • Sẵn sàng".to_string(),
            gap_running: false,
            devices: Vec::new(),
        }
    }
}

pub struct SystemTray {
    #[cfg(not(target_os = "macos"))]
    rx: Receiver<TrayAction>,
    #[cfg(target_os = "macos")]
    mac_rx: Receiver<crate::macos_native::imp::MacTrayEvent>,
    last_snapshot: TraySnapshot,
    active: bool,
    #[cfg(target_os = "linux")]
    inner: Option<linux::LinuxTray>,
    #[cfg(target_os = "windows")]
    inner: Option<win::WinTray>,
}

impl SystemTray {
    pub fn new(repaint: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let initial = TraySnapshot::default();

        #[cfg(target_os = "macos")]
        {
            let (tx, mac_rx) = mpsc::channel();
            let mac_snap = to_mac_snapshot(&initial);
            let active = crate::macos_native::imp::setup_status_bar(tx, &mac_snap, repaint);
            Self {
                mac_rx,
                last_snapshot: initial,
                active,
            }
        }

        #[cfg(target_os = "linux")]
        {
            let (tx, rx) = mpsc::channel();
            let inner = linux::LinuxTray::try_spawn(tx, initial.clone(), repaint);
            let active = inner.is_some();
            Self {
                rx,
                last_snapshot: initial,
                active,
                inner,
            }
        }

        #[cfg(target_os = "windows")]
        {
            let (tx, rx) = mpsc::channel();
            let inner = win::WinTray::try_spawn(tx, initial.clone(), repaint);
            let active = inner.is_some();
            Self {
                rx,
                last_snapshot: initial,
                active,
                inner,
            }
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let (_tx, rx) = mpsc::channel();
            let _ = repaint;
            Self {
                rx,
                last_snapshot: initial,
                active: false,
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn update(&mut self, snap: TraySnapshot) {
        if !self.active || snap == self.last_snapshot {
            return;
        }
        self.last_snapshot = snap.clone();

        #[cfg(target_os = "macos")]
        {
            let mac_snap = to_mac_snapshot(&snap);
            crate::macos_native::imp::update_status_bar(&mac_snap);
        }

        #[cfg(target_os = "linux")]
        if let Some(inner) = &self.inner {
            inner.update(snap);
        }

        #[cfg(target_os = "windows")]
        if let Some(inner) = &self.inner {
            inner.update(snap);
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut out = Vec::new();
        #[cfg(target_os = "macos")]
        while let Ok(act) = self.mac_rx.try_recv() {
            use crate::macos_native::imp::MacTrayEvent;
            let mapped = match act {
                MacTrayEvent::ShowDashboard => TrayAction::ShowDashboard,
                MacTrayEvent::SyncClipboard => TrayAction::SyncClipboard,
                MacTrayEvent::ToggleGapAgent => TrayAction::ToggleGapAgent,
                MacTrayEvent::Quit => TrayAction::Quit,
                MacTrayEvent::QuickConnect(idx) => {
                    let Some(dev) = self.last_snapshot.devices.get(idx) else {
                        continue;
                    };
                    TrayAction::QuickConnect(dev.id_or_ip.clone())
                }
            };
            out.push(mapped);
        }
        #[cfg(not(target_os = "macos"))]
        while let Ok(act) = self.rx.try_recv() {
            out.push(act);
        }
        out
    }

    pub fn activate_window() {
        crate::macos_native::activate_app_window();
    }
}

impl Drop for SystemTray {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if self.active {
            crate::macos_native::imp::teardown_status_bar();
        }
        #[cfg(target_os = "linux")]
        if let Some(inner) = self.inner.take() {
            inner.shutdown();
        }
        #[cfg(target_os = "windows")]
        if let Some(inner) = self.inner.take() {
            inner.shutdown();
        }
    }
}

#[cfg(target_os = "macos")]
fn to_mac_snapshot(snap: &TraySnapshot) -> crate::macos_native::imp::MacTraySnapshot {
    crate::macos_native::imp::MacTraySnapshot {
        status_line: snap.status_line.clone(),
        gap_running: snap.gap_running,
        devices: snap
            .devices
            .iter()
            .map(|d| (d.label.clone(), d.online))
            .collect(),
    }
}

/// Non-invasive tray subsystem probe used by `--check` (does NOT instantiate OS tray icon).
pub fn tray_self_check() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        crate::macos_native::imp::probe_status_bar_symbols()
    }
    #[cfg(target_os = "linux")]
    {
        let pix = linux::build_sni_icon_argb32();
        if pix.width <= 0 || pix.height <= 0 || pix.data.is_empty() {
            return Err("Linux SNI tray icon generation failed".to_string());
        }
        let dbus_set = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
            .is_some_and(|v| !v.is_empty());
        Ok(format!(
            "Linux StatusNotifierItem (ksni zbus pure-Rust) ready ({}x{} ARGB32, dbus_session={dbus_set})",
            pix.width, pix.height
        ))
    }
    #[cfg(target_os = "windows")]
    {
        Ok("Windows Shell_NotifyIconW + TrackPopupMenu tray ready".to_string())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Ok("Tray stub OK".to_string())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use ksni::blocking::TrayMethods;

    pub(super) struct OmniCuteSniTray {
        tx: Sender<TrayAction>,
        snapshot: TraySnapshot,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
        icon: Vec<ksni::Icon>,
    }

    pub(super) fn build_sni_icon_argb32() -> ksni::Icon {
        let w = 24i32;
        let h = 24i32;
        let mut data = vec![0u8; (w * h * 4) as usize];
        for y in 3..=20 {
            for x in 6..=17 {
                let border = x == 6 || x == 17 || y == 3 || y == 20;
                let accent = (8..=15).contains(&x) && (6..=16).contains(&y);
                if border || accent {
                    let idx = ((y * w + x) * 4) as usize;
                    // ARGB32 big-endian (alpha, R, G, B)
                    data[idx] = 255;
                    if border {
                        data[idx + 1] = 235;
                        data[idx + 2] = 235;
                        data[idx + 3] = 242;
                    } else {
                        data[idx + 1] = 10;
                        data[idx + 2] = 132;
                        data[idx + 3] = 255;
                    }
                }
            }
        }
        ksni::Icon {
            width: w,
            height: h,
            data,
        }
    }

    impl OmniCuteSniTray {
        fn emit(&self, action: TrayAction) {
            let _ = self.tx.send(action);
            if let Some(cb) = &self.repaint {
                cb();
            }
        }
    }

    impl ksni::Tray for OmniCuteSniTray {
        fn id(&self) -> String {
            "omni-cute".to_string()
        }

        fn title(&self) -> String {
            "Omni-Cute".to_string()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.emit(TrayAction::ShowDashboard);
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::*;
            let mut items: Vec<MenuItem<Self>> = Vec::new();
            items.push(MenuItem::Standard(StandardItem {
                label: self.snapshot.status_line.clone(),
                enabled: false,
                ..Default::default()
            }));
            items.push(MenuItem::Separator);
            items.push(MenuItem::Standard(StandardItem {
                label: "Mở Omni-Cute".to_string(),
                activate: Box::new(|this: &mut Self| this.emit(TrayAction::ShowDashboard)),
                ..Default::default()
            }));
            items.push(MenuItem::Standard(StandardItem {
                label: "Đồng bộ Clipboard".to_string(),
                activate: Box::new(|this: &mut Self| this.emit(TrayAction::SyncClipboard)),
                ..Default::default()
            }));
            let gap_label = if self.snapshot.gap_running {
                "Tắt AI Agent (GAP)"
            } else {
                "Bật AI Agent (GAP)"
            };
            items.push(MenuItem::Standard(StandardItem {
                label: gap_label.to_string(),
                activate: Box::new(|this: &mut Self| this.emit(TrayAction::ToggleGapAgent)),
                ..Default::default()
            }));

            let online: Vec<&TrayDeviceEntry> = self
                .snapshot
                .devices
                .iter()
                .filter(|d| d.online)
                .take(8)
                .collect();
            if !online.is_empty() {
                items.push(MenuItem::Separator);
                for dev in online {
                    let target = dev.id_or_ip.clone();
                    items.push(MenuItem::Standard(StandardItem {
                        label: format!("Mirror: {}", dev.label),
                        activate: Box::new(move |this: &mut Self| {
                            this.emit(TrayAction::QuickConnect(target.clone()));
                        }),
                        ..Default::default()
                    }));
                }
            }

            items.push(MenuItem::Separator);
            items.push(MenuItem::Standard(StandardItem {
                label: "Thoát hẳn Omni-Cute".to_string(),
                activate: Box::new(|this: &mut Self| this.emit(TrayAction::Quit)),
                ..Default::default()
            }));
            items
        }
    }

    pub(super) struct LinuxTray {
        handle: ksni::blocking::Handle<OmniCuteSniTray>,
    }

    impl LinuxTray {
        pub(super) fn try_spawn(
            tx: Sender<TrayAction>,
            snapshot: TraySnapshot,
            repaint: Option<Arc<dyn Fn() + Send + Sync>>,
        ) -> Option<Self> {
            let has_dbus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
                .is_some_and(|v| !v.is_empty());
            if !has_dbus {
                return None;
            }
            let tray = OmniCuteSniTray {
                tx,
                snapshot,
                repaint,
                icon: vec![build_sni_icon_argb32()],
            };
            match tray.disable_dbus_name(true).spawn() {
                Ok(handle) => Some(Self { handle }),
                Err(_) => None,
            }
        }

        pub(super) fn update(&self, snap: TraySnapshot) {
            self.handle.update(move |tray| {
                tray.snapshot = snap;
            });
        }

        pub(super) fn shutdown(self) {
            self.handle.shutdown().wait();
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use std::thread::JoinHandle;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW,
        PostMessageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, TrackPopupMenu,
        TranslateMessage, HICON, HWND_MESSAGE, IDI_APPLICATION, MF_GRAYED, MF_SEPARATOR,
        MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK,
        WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSEXW,
    };

    const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
    const CMD_SHOW: usize = 1;
    const CMD_CLIPBOARD: usize = 2;
    const CMD_TOGGLE_GAP: usize = 3;
    const CMD_QUIT: usize = 99;
    const CMD_DEV_BASE: usize = 100;

    static WIN_TRAY_SHARED: OnceLock<Mutex<Option<WinShared>>> = OnceLock::new();

    struct WinShared {
        tx: Sender<TrayAction>,
        snapshot: TraySnapshot,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    fn shared_lock() -> &'static Mutex<Option<WinShared>> {
        WIN_TRAY_SHARED.get_or_init(|| Mutex::new(None))
    }

    fn wide_str(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn emit_win_action(action: TrayAction) {
        if let Ok(guard) = shared_lock().lock() {
            if let Some(st) = guard.as_ref() {
                let _ = st.tx.send(action);
                if let Some(cb) = &st.repaint {
                    cb();
                }
            }
        }
    }

    unsafe fn show_context_menu(hwnd: HWND) {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };
        let snap = shared_lock()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.snapshot.clone()))
            .unwrap_or_default();

        let w_status = wide_str(&snap.status_line);
        let _ = AppendMenuW(hmenu, MF_STRING | MF_GRAYED, 0, PCWSTR(w_status.as_ptr()));
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

        let w_open = wide_str("Mở Omni-Cute");
        let _ = AppendMenuW(hmenu, MF_STRING, CMD_SHOW, PCWSTR(w_open.as_ptr()));
        let w_clip = wide_str("Đồng bộ Clipboard");
        let _ = AppendMenuW(hmenu, MF_STRING, CMD_CLIPBOARD, PCWSTR(w_clip.as_ptr()));
        let w_gap = wide_str(if snap.gap_running {
            "Tắt AI Agent (GAP)"
        } else {
            "Bật AI Agent (GAP)"
        });
        let _ = AppendMenuW(hmenu, MF_STRING, CMD_TOGGLE_GAP, PCWSTR(w_gap.as_ptr()));

        let online: Vec<(usize, String)> = snap
            .devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.online)
            .map(|(i, d)| (i, d.label.clone()))
            .take(8)
            .collect();
        if !online.is_empty() {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            for (idx, label) in &online {
                let w_dev = wide_str(&format!("Mirror: {label}"));
                let _ = AppendMenuW(hmenu, MF_STRING, CMD_DEV_BASE + *idx, PCWSTR(w_dev.as_ptr()));
            }
        }

        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let w_quit = wide_str("Thoát hẳn Omni-Cute");
        let _ = AppendMenuW(hmenu, MF_STRING, CMD_QUIT, PCWSTR(w_quit.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(hmenu);

        let id = cmd.0 as usize;
        match id {
            CMD_SHOW => emit_win_action(TrayAction::ShowDashboard),
            CMD_CLIPBOARD => emit_win_action(TrayAction::SyncClipboard),
            CMD_TOGGLE_GAP => emit_win_action(TrayAction::ToggleGapAgent),
            CMD_QUIT => emit_win_action(TrayAction::Quit),
            other if other >= CMD_DEV_BASE => {
                let idx = other - CMD_DEV_BASE;
                if let Some(dev) = snap.devices.get(idx) {
                    emit_win_action(TrayAction::QuickConnect(dev.id_or_ip.clone()));
                }
            }
            _ => {}
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY_CALLBACK => {
                let ev = (lparam.0 as u32) & 0xFFFF;
                if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                    emit_win_action(TrayAction::ShowDashboard);
                } else if ev == WM_RBUTTONUP {
                    show_context_menu(hwnd);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub(super) struct WinTray {
        hwnd: HWND,
        thread: Option<JoinHandle<()>>,
    }

    unsafe impl Send for WinTray {}

    impl WinTray {
        pub(super) fn try_spawn(
            tx: Sender<TrayAction>,
            snapshot: TraySnapshot,
            repaint: Option<Arc<dyn Fn() + Send + Sync>>,
        ) -> Option<Self> {
            *shared_lock().lock().unwrap_or_else(|e| e.into_inner()) = Some(WinShared {
                tx,
                snapshot,
                repaint,
            });
            let (ready_tx, ready_rx) = mpsc::sync_channel::<isize>(1);
            let thread = std::thread::spawn(move || unsafe {
                let cls_name = wide_str("OmniCuteTrayWindow");
                let mut wc = WNDCLASSEXW::default();
                wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
                wc.lpfnWndProc = Some(tray_wnd_proc);
                wc.lpszClassName = PCWSTR(cls_name.as_ptr());
                let atom = RegisterClassExW(&wc);
                if atom == 0 {
                    let _ = ready_tx.send(0);
                    return;
                }
                let win_title = wide_str("Omni-Cute Tray");
                let Ok(hwnd) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(cls_name.as_ptr()),
                    PCWSTR(win_title.as_ptr()),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    None,
                    None,
                ) else {
                    let _ = ready_tx.send(0);
                    return;
                };

                let icon: HICON = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
                let mut nid = NOTIFYICONDATAW::default();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                nid.uCallbackMessage = WM_TRAY_CALLBACK;
                nid.hIcon = icon;
                let tip_u16: Vec<u16> = "Omni-Cute v8.0".encode_utf16().collect();
                let n = tip_u16.len().min(nid.szTip.len().saturating_sub(1));
                nid.szTip[..n].copy_from_slice(&tip_u16[..n]);
                let added: BOOL = Shell_NotifyIconW(NIM_ADD, &nid);
                if added.as_bool() {
                    let _ = ready_tx.send(hwnd.0 as isize);
                } else {
                    let _ = DestroyWindow(hwnd);
                    let _ = ready_tx.send(0);
                    return;
                }

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                if !icon.is_invalid() {
                    let _ = DestroyIcon(icon);
                }
            });

            let raw_hwnd = ready_rx.recv().unwrap_or(0);
            if raw_hwnd == 0 {
                let _ = thread.join();
                return None;
            }
            Some(Self {
                hwnd: HWND(raw_hwnd as *mut core::ffi::c_void),
                thread: Some(thread),
            })
        }

        pub(super) fn update(&self, snap: TraySnapshot) {
            if let Ok(mut guard) = shared_lock().lock() {
                if let Some(st) = guard.as_mut() {
                    st.snapshot = snap;
                }
            }
        }

        pub(super) fn shutdown(mut self) {
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_self_check_passes_without_window_server() {
        let res = tray_self_check();
        assert!(res.is_ok(), "tray self-check failed: {res:?}");
    }
}
