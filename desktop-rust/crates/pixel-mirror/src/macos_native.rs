#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{c_void, CString};
    use std::process::{Command, Stdio};

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const i8) -> Id;
        fn sel_registerName(name: *const i8) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    unsafe fn msg0(obj: Id, sel: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel)
    }

    unsafe fn msg_isize(obj: Id, sel: Sel) -> isize {
        let f: unsafe extern "C" fn(Id, Sel) -> isize =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(obj, sel)
    }

    unsafe fn msg_id_u8(obj: Id, sel: Sel, arg: Id) -> u8 {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> u8 =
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

    pub fn trigger_haptic(kind: u8) {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let cls = objc_getClass(c"NSHapticFeedbackManager".as_ptr());
            if !cls.is_null() {
                let sel_def = sel_registerName(c"defaultPerformer".as_ptr());
                let performer = msg0(cls, sel_def);
                if !performer.is_null() {
                    let sel_perf = sel_registerName(c"performFeedbackPattern:performanceTime:".as_ptr());
                    // 0 = Alignment, 1 = LevelChange, 2 = Generic (AppKit NSHapticFeedbackPattern)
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
mod imp {
    pub fn trigger_haptic(_kind: u8) {}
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
    is_awdl_active, pasteboard_change_count, pasteboard_has_file_url, set_awdl_enabled,
    trigger_haptic,
};
