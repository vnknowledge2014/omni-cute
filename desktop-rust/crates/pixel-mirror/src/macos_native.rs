#[cfg(target_os = "macos")]
pub mod imp {
    use std::ffi::{c_void, CString};
    use std::process::{Command, Stdio};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};

    pub type Id = *mut c_void;
    pub type Sel = *const c_void;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum MacTrayEvent {
        ShowDashboard,
        QuickConnect(usize),
        SyncClipboard,
        ToggleGapAgent,
        Quit,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct MacTraySnapshot {
        pub status_line: String,
        pub gap_running: bool,
        pub devices: Vec<(String, bool)>, // (display_label, online)
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const i8) -> Id;
        fn sel_registerName(name: *const i8) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_allocateClassPair(superclass: Id, name: *const i8, extra_bytes: usize) -> Id;
        fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const i8) -> u8;
        fn objc_registerClassPair(cls: Id);
    }

    unsafe fn msg0(obj: Id, sel: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel)
    }

    unsafe fn msg_u8(obj: Id, sel: Sel) -> u8 {
        let f: unsafe extern "C" fn(Id, Sel) -> u8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel)
    }

    unsafe fn msg_isize(obj: Id, sel: Sel) -> isize {
        let f: unsafe extern "C" fn(Id, Sel) -> isize =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel)
    }

    unsafe fn msg_void(obj: Id, sel: Sel) {
        let f: unsafe extern "C" fn(Id, Sel) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel);
    }

    unsafe fn msg_void_id(obj: Id, sel: Sel, arg: Id) {
        let f: unsafe extern "C" fn(Id, Sel, Id) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg);
    }

    #[allow(dead_code)]
    unsafe fn msg_void_sel(obj: Id, sel: Sel, arg: Sel) {
        let f: unsafe extern "C" fn(Id, Sel, Sel) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg);
    }

    unsafe fn msg_void_u8(obj: Id, sel: Sel, arg: u8) {
        let f: unsafe extern "C" fn(Id, Sel, u8) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg);
    }

    unsafe fn msg_void_isize(obj: Id, sel: Sel, arg: isize) {
        let f: unsafe extern "C" fn(Id, Sel, isize) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg);
    }

    unsafe fn msg_id_u8(obj: Id, sel: Sel, arg: Id) -> u8 {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> u8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg)
    }

    unsafe fn msg_id_id(obj: Id, sel: Sel, arg: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, arg)
    }

    unsafe fn msg_perform_haptic(obj: Id, sel: Sel, pattern: isize, perf_time: usize) {
        let f: unsafe extern "C" fn(Id, Sel, isize, usize) =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel, pattern, perf_time);
    }

    unsafe fn nsstring(s: &str) -> Id {
        let cls = objc_getClass(c"NSString".as_ptr());
        let sel = sel_registerName(c"stringWithUTF8String:".as_ptr());
        if cls.is_null() || sel.is_null() {
            return std::ptr::null_mut();
        }
        let Ok(cs) = CString::new(s) else {
            return std::ptr::null_mut();
        };
        let f: unsafe extern "C" fn(Id, Sel, *const i8) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(cls, sel, cs.as_ptr())
    }

    unsafe fn is_main_thread() -> bool {
        let cls = objc_getClass(c"NSThread".as_ptr());
        if cls.is_null() {
            return false;
        }
        msg_u8(cls, sel_registerName(c"isMainThread".as_ptr())) != 0
    }

    /// Generates an 18x18 RGBA monochrome template icon (alpha mask) for macOS menu bar.
    fn render_template_tray_png() -> Vec<u8> {
        let w = 18usize;
        let h = 18usize;
        let mut rgba = vec![0u8; w * h * 4];
        let mut set_px = |x: usize, y: usize| {
            if x < w && y < h {
                let idx = (y * w + x) * 4;
                rgba[idx] = 0;
                rgba[idx + 1] = 0;
                rgba[idx + 2] = 0;
                rgba[idx + 3] = 255;
            }
        };
        // Clean phone silhouette (x: 4..=13, y: 2..=15)
        for y in 2..=15 {
            for x in 4..=13 {
                let is_corner = (x == 4 || x == 13) && (y == 2 || y == 15);
                if is_corner {
                    continue;
                }
                let is_border = x == 4 || x == 13 || y == 2 || y == 15;
                if is_border {
                    set_px(x, y);
                }
            }
        }
        // Speaker pill & inner mirror dot
        for x in 7..=10 {
            set_px(x, 4);
        }
        for y in 7..=11 {
            set_px(7, y);
            set_px(10, y);
        }
        for x in 8..=9 {
            set_px(x, 7);
            set_px(x, 11);
        }
        // Active dot in corner
        set_px(15, 3);
        set_px(16, 3);
        set_px(15, 4);
        set_px(16, 4);

        let mut png_bytes = Vec::with_capacity(512);
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            if let Ok(mut writer) = enc.write_header() {
                let _ = writer.write_image_data(&rgba);
            }
        }
        png_bytes
    }

    struct AppKitTrayInner {
        status_item: Id,
        menu: Id,
        target: Id,
        tx: mpsc::Sender<MacTrayEvent>,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    // Safety: pointers are only dereferenced on the macOS AppKit main thread inside TRAY_STATE mutex.
    unsafe impl Send for AppKitTrayInner {}

    static TRAY_STATE: OnceLock<Mutex<Option<AppKitTrayInner>>> = OnceLock::new();

    fn tray_lock() -> &'static Mutex<Option<AppKitTrayInner>> {
        TRAY_STATE.get_or_init(|| Mutex::new(None))
    }

    unsafe extern "C" fn on_tray_menu_action(_self: Id, _cmd: Sel, sender: Id) {
        if sender.is_null() {
            return;
        }
        let tag = msg_isize(sender, sel_registerName(c"tag".as_ptr()));
        let event = match tag {
            1 => MacTrayEvent::ShowDashboard,
            2 => MacTrayEvent::SyncClipboard,
            3 => MacTrayEvent::ToggleGapAgent,
            99 => MacTrayEvent::Quit,
            t if t >= 100 => MacTrayEvent::QuickConnect((t - 100) as usize),
            _ => return,
        };
        if let Ok(guard) = tray_lock().lock() {
            if let Some(inner) = guard.as_ref() {
                let _ = inner.tx.send(event);
                if let Some(cb) = &inner.repaint {
                    cb();
                }
            }
        }
    }

    unsafe fn ensure_target_class() -> Id {
        let existing = objc_getClass(c"OmniCuteTrayTarget".as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let super_cls = objc_getClass(c"NSObject".as_ptr());
        if super_cls.is_null() {
            return std::ptr::null_mut();
        }
        let cls = objc_allocateClassPair(super_cls, c"OmniCuteTrayTarget".as_ptr(), 0);
        if cls.is_null() {
            return std::ptr::null_mut();
        }
        let sel_act = sel_registerName(c"onTrayMenuAction:".as_ptr());
        class_addMethod(
            cls,
            sel_act,
            on_tray_menu_action as *const c_void,
            c"v@:@".as_ptr(),
        );
        objc_registerClassPair(cls);
        cls
    }

    unsafe fn build_menu(target: Id, snap: &MacTraySnapshot) -> Id {
        let menu_cls = objc_getClass(c"NSMenu".as_ptr());
        let item_cls = objc_getClass(c"NSMenuItem".as_ptr());
        if menu_cls.is_null() || item_cls.is_null() {
            return std::ptr::null_mut();
        }

        let sel_alloc = sel_registerName(c"alloc".as_ptr());
        let sel_init_title = sel_registerName(c"initWithTitle:".as_ptr());
        let sel_set_auto_en = sel_registerName(c"setAutoenablesItems:".as_ptr());
        let sel_add_item = sel_registerName(c"addItem:".as_ptr());
        let sel_sep = sel_registerName(c"separatorItem".as_ptr());
        let sel_init_item: unsafe extern "C" fn(Id, Sel, Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let sel_init_mi = sel_registerName(c"initWithTitle:action:keyEquivalent:".as_ptr());
        let sel_set_enabled = sel_registerName(c"setEnabled:".as_ptr());
        let sel_set_tag = sel_registerName(c"setTag:".as_ptr());
        let sel_set_target = sel_registerName(c"setTarget:".as_ptr());
        let sel_release = sel_registerName(c"release".as_ptr());
        let sel_action = sel_registerName(c"onTrayMenuAction:".as_ptr());

        let menu = msg_id_id(msg0(menu_cls, sel_alloc), sel_init_title, nsstring("Omni-Cute"));
        if menu.is_null() {
            return std::ptr::null_mut();
        }
        msg_void_u8(menu, sel_set_auto_en, 0);

        let add_entry = |title: &str, tag: isize, enabled: bool| {
            let mi = sel_init_item(
                msg0(item_cls, sel_alloc),
                sel_init_mi,
                nsstring(title),
                if enabled { sel_action } else { std::ptr::null() },
                nsstring(""),
            );
            if !mi.is_null() {
                msg_void_u8(mi, sel_set_enabled, if enabled { 1 } else { 0 });
                msg_void_isize(mi, sel_set_tag, tag);
                if enabled {
                    msg_void_id(mi, sel_set_target, target);
                }
                msg_void_id(menu, sel_add_item, mi);
                msg_void(mi, sel_release);
            }
        };

        add_entry(&snap.status_line, 0, false);
        msg_void_id(menu, sel_add_item, msg0(item_cls, sel_sep));
        add_entry("Mở Omni-Cute", 1, true);
        add_entry("Đồng bộ Clipboard", 2, true);
        let gap_label = if snap.gap_running {
            "Tắt AI Agent (GAP)"
        } else {
            "Bật AI Agent (GAP)"
        };
        add_entry(gap_label, 3, true);

        let online_devices: Vec<(usize, &str)> = snap
            .devices
            .iter()
            .enumerate()
            .filter(|(_, (_, online))| *online)
            .map(|(idx, (name, _))| (idx, name.as_str()))
            .take(8)
            .collect();
        if !online_devices.is_empty() {
            msg_void_id(menu, sel_add_item, msg0(item_cls, sel_sep));
            add_entry("Kết nối nhanh thiết bị", 0, false);
            for (idx, name) in online_devices {
                let lbl = format!("Mirror: {name}");
                add_entry(&lbl, 100 + idx as isize, true);
            }
        }

        msg_void_id(menu, sel_add_item, msg0(item_cls, sel_sep));
        add_entry("Thoát hẳn Omni-Cute", 99, true);
        menu
    }

    pub fn setup_status_bar(
        tx: mpsc::Sender<MacTrayEvent>,
        snap: &MacTraySnapshot,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> bool {
        unsafe {
            if !is_main_thread() {
                return false;
            }
            let pool = objc_autoreleasePoolPush();
            let ok = setup_status_bar_inner(tx, snap, repaint);
            objc_autoreleasePoolPop(pool);
            ok
        }
    }

    unsafe fn setup_status_bar_inner(
        tx: mpsc::Sender<MacTrayEvent>,
        snap: &MacTraySnapshot,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> bool {
        let mut guard = tray_lock().lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return true;
        }
        let bar_cls = objc_getClass(c"NSStatusBar".as_ptr());
        let data_cls = objc_getClass(c"NSData".as_ptr());
        let img_cls = objc_getClass(c"NSImage".as_ptr());
        if bar_cls.is_null() {
            return false;
        }
        let target_cls = ensure_target_class();
        if target_cls.is_null() {
            return false;
        }
        let target = msg0(
            msg0(target_cls, sel_registerName(c"alloc".as_ptr())),
            sel_registerName(c"init".as_ptr()),
        );
        if target.is_null() {
            return false;
        }

        let sys_bar = msg0(bar_cls, sel_registerName(c"systemStatusBar".as_ptr()));
        if sys_bar.is_null() {
            msg_void(target, sel_registerName(c"release".as_ptr()));
            return false;
        }

        let fn_status_item: unsafe extern "C" fn(Id, Sel, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        // NSVariableStatusItemLength = -1.0
        let item = fn_status_item(sys_bar, sel_registerName(c"statusItemWithLength:".as_ptr()), -1.0);
        if item.is_null() {
            msg_void(target, sel_registerName(c"release".as_ptr()));
            return false;
        }
        msg0(item, sel_registerName(c"retain".as_ptr()));

        let button = msg0(item, sel_registerName(c"button".as_ptr()));
        if !button.is_null() {
            let mut img_applied = false;
            if !data_cls.is_null() && !img_cls.is_null() {
                let png_data = render_template_tray_png();
                let fn_data: unsafe extern "C" fn(Id, Sel, *const c_void, usize) -> Id =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let ns_data = fn_data(
                    data_cls,
                    sel_registerName(c"dataWithBytes:length:".as_ptr()),
                    png_data.as_ptr() as *const c_void,
                    png_data.len(),
                );
                if !ns_data.is_null() {
                    let img = msg_id_id(
                        msg0(img_cls, sel_registerName(c"alloc".as_ptr())),
                        sel_registerName(c"initWithData:".as_ptr()),
                        ns_data,
                    );
                    if !img.is_null() {
                        msg_void_u8(img, sel_registerName(c"setTemplate:".as_ptr()), 1);
                        msg_void_id(button, sel_registerName(c"setImage:".as_ptr()), img);
                        msg_void(img, sel_registerName(c"release".as_ptr()));
                        img_applied = true;
                    }
                }
            }
            if !img_applied {
                msg_void_id(
                    button,
                    sel_registerName(c"setTitle:".as_ptr()),
                    nsstring("Omni"),
                );
            }
            msg_void_id(
                button,
                sel_registerName(c"setToolTip:".as_ptr()),
                nsstring("Omni-Cute v7.0"),
            );
        }

        let menu = build_menu(target, snap);
        if !menu.is_null() {
            msg_void_id(item, sel_registerName(c"setMenu:".as_ptr()), menu);
        }

        *guard = Some(AppKitTrayInner {
            status_item: item,
            menu,
            target,
            tx,
            repaint,
        });
        true
    }

    pub fn update_status_bar(snap: &MacTraySnapshot) {
        unsafe {
            if !is_main_thread() {
                return;
            }
            let pool = objc_autoreleasePoolPush();
            if let Ok(mut guard) = tray_lock().lock() {
                if let Some(inner) = guard.as_mut() {
                    let new_menu = build_menu(inner.target, snap);
                    if !new_menu.is_null() {
                        msg_void_id(
                            inner.status_item,
                            sel_registerName(c"setMenu:".as_ptr()),
                            new_menu,
                        );
                        if !inner.menu.is_null() {
                            msg_void(inner.menu, sel_registerName(c"release".as_ptr()));
                        }
                        inner.menu = new_menu;
                    }
                }
            }
            objc_autoreleasePoolPop(pool);
        }
    }

    pub fn teardown_status_bar() {
        unsafe {
            if !is_main_thread() {
                return;
            }
            let pool = objc_autoreleasePoolPush();
            if let Ok(mut guard) = tray_lock().lock() {
                if let Some(inner) = guard.take() {
                    let bar_cls = objc_getClass(c"NSStatusBar".as_ptr());
                    if !bar_cls.is_null() && !inner.status_item.is_null() {
                        let sys_bar = msg0(bar_cls, sel_registerName(c"systemStatusBar".as_ptr()));
                        if !sys_bar.is_null() {
                            msg_void_id(
                                sys_bar,
                                sel_registerName(c"removeStatusItem:".as_ptr()),
                                inner.status_item,
                            );
                        }
                    }
                    let sel_rel = sel_registerName(c"release".as_ptr());
                    if !inner.status_item.is_null() {
                        msg_void(inner.status_item, sel_rel);
                    }
                    if !inner.menu.is_null() {
                        msg_void(inner.menu, sel_rel);
                    }
                    if !inner.target.is_null() {
                        msg_void(inner.target, sel_rel);
                    }
                }
            }
            objc_autoreleasePoolPop(pool);
        }
    }

    pub fn activate_app_window() {
        unsafe {
            if !is_main_thread() {
                return;
            }
            let pool = objc_autoreleasePoolPush();
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            if !app_cls.is_null() {
                let app = msg0(app_cls, sel_registerName(c"sharedApplication".as_ptr()));
                if !app.is_null() {
                    msg_void_id(
                        app,
                        sel_registerName(c"unhide:".as_ptr()),
                        std::ptr::null_mut(),
                    );
                    msg_void_u8(
                        app,
                        sel_registerName(c"activateIgnoringOtherApps:".as_ptr()),
                        1,
                    );
                }
            }
            objc_autoreleasePoolPop(pool);
        }
    }

    pub fn probe_status_bar_symbols() -> Result<String, String> {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let bar_cls = objc_getClass(c"NSStatusBar".as_ptr());
            let menu_cls = objc_getClass(c"NSMenu".as_ptr());
            let app_cls = objc_getClass(c"NSApplication".as_ptr());
            let png_len = render_template_tray_png().len();
            objc_autoreleasePoolPop(pool);
            if bar_cls.is_null() || menu_cls.is_null() || app_cls.is_null() || png_len == 0 {
                return Err("AppKit NSStatusBar/NSMenu/NSApplication classes unavailable".to_string());
            }
            Ok(format!("AppKit NSStatusBar + template PNG ({png_len}B) ready"))
        }
    }

    pub fn trigger_haptic(kind: u8) {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let cls = objc_getClass(c"NSHapticFeedbackManager".as_ptr());
            if !cls.is_null() {
                let sel_def = sel_registerName(c"defaultPerformer".as_ptr());
                let performer = msg0(cls, sel_def);
                if !performer.is_null() {
                    let sel_perf = sel_registerName(c"performFeedbackPattern:performanceTime:".as_ptr());
                    let pattern: isize = if kind == 3 { 0 } else { 2 };
                    msg_perform_haptic(performer, sel_perf, pattern, 0);
                }
            }
            objc_autoreleasePoolPop(pool);
        }
    }

    pub fn pasteboard_change_count() -> Option<i64> {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let cls = objc_getClass(c"NSPasteboard".as_ptr());
            let out = if !cls.is_null() {
                let gp = msg0(cls, sel_registerName(c"generalPasteboard".as_ptr()));
                if !gp.is_null() {
                    let cc = msg_isize(gp, sel_registerName(c"changeCount".as_ptr()));
                    Some(cc as i64)
                } else {
                    None
                }
            } else {
                None
            };
            objc_autoreleasePoolPop(pool);
            out
        }
    }

    pub fn pasteboard_has_file_url() -> bool {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let mut has = false;
            let cls = objc_getClass(c"NSPasteboard".as_ptr());
            if !cls.is_null() {
                let gp = msg0(cls, sel_registerName(c"generalPasteboard".as_ptr()));
                if !gp.is_null() {
                    let types = msg0(gp, sel_registerName(c"types".as_ptr()));
                    if !types.is_null() {
                        let sel_contains = sel_registerName(c"containsObject:".as_ptr());
                        let f_url = nsstring("public.file-url");
                        let f_old = nsstring("NSFilenamesPboardType");
                        if !f_url.is_null() && msg_id_u8(types, sel_contains, f_url) != 0 {
                            has = true;
                        } else if !f_old.is_null() && msg_id_u8(types, sel_contains, f_old) != 0 {
                            has = true;
                        }
                    }
                }
            }
            objc_autoreleasePoolPop(pool);
            has
        }
    }

    pub fn is_awdl_active() -> bool {
        let out = Command::new("/sbin/ifconfig")
            .arg("awdl0")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let Ok(out) = out else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        s.contains("status: active") || (s.contains("<UP,") && s.contains("RUNNING"))
    }

    pub fn set_awdl_enabled(enabled: bool) -> Result<(), String> {
        let cmd_str = if enabled {
            "/sbin/ifconfig awdl0 up"
        } else {
            "/sbin/ifconfig awdl0 down"
        };
        let script = format!("do shell script \"{cmd_str}\" with administrator privileges");
        let out = Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                "Không thể thay đổi trạng thái AWDL".into()
            } else {
                err
            })
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub mod imp {
    pub fn trigger_haptic(_kind: u8) {}
    pub fn activate_app_window() {}
    pub fn pasteboard_change_count() -> Option<i64> {
        None
    }
    pub fn pasteboard_has_file_url() -> bool {
        false
    }
    pub fn is_awdl_active() -> bool {
        false
    }
    pub fn set_awdl_enabled(_enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

pub use imp::{
    activate_app_window, is_awdl_active, pasteboard_change_count, pasteboard_has_file_url,
    set_awdl_enabled, trigger_haptic,
};
