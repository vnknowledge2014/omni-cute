use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn clean_text(raw: &str, max_chars: usize) -> String {
    let normalized: String = raw
        .chars()
        .map(|c| match c {
            '\0' => ' ',
            '\r' | '\n' | '\t' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let trimmed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.chars().count() > max_chars {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        trimmed
    }
}

pub fn show_native_notification(title: &str, subtitle: &str, body: &str) {
    let title = clean_text(title, 120);
    let subtitle = clean_text(subtitle, 120);
    let body = clean_text(body, 280);
    if title.is_empty() && body.is_empty() {
        return;
    }

    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let body_arg = if body.is_empty() { title.clone() } else { body };
            let mut cmd = Command::new("/usr/bin/osascript");
            cmd.arg("-e")
                .arg("on run argv")
                .arg("-e")
                .arg("if (item 3 of argv) is \"\" then")
                .arg("-e")
                .arg("display notification (item 1 of argv) with title (item 2 of argv)")
                .arg("-e")
                .arg("else")
                .arg("-e")
                .arg("display notification (item 1 of argv) with title (item 2 of argv) subtitle (item 3 of argv)")
                .arg("-e")
                .arg("end if")
                .arg("-e")
                .arg("end run")
                .arg("--")
                .arg(&body_arg)
                .arg(&title)
                .arg(&subtitle)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.status();
        }

        #[cfg(target_os = "linux")]
        {
            let full_body = match (subtitle.is_empty(), body.is_empty()) {
                (true, true) => String::new(),
                (false, true) => subtitle,
                (true, false) => body,
                (false, false) => format!("{subtitle}\n{body}"),
            };
            let mut cmd = Command::new("notify-send");
            cmd.arg("-a")
                .arg("Omni-Cute")
                .arg(&title);
            if !full_body.is_empty() {
                cmd.arg(&full_body);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.spawn();
        }

        #[cfg(target_os = "windows")]
        {
            let full_body = match (subtitle.is_empty(), body.is_empty()) {
                (true, true) => String::new(),
                (false, true) => subtitle,
                (true, false) => body,
                (false, false) => format!("{subtitle} - {body}"),
            };
            let ps_script = r#"
$t = [System.Security.SecurityElement]::Escape($env:OMNI_NOTIF_TITLE)
$b = [System.Security.SecurityElement]::Escape($env:OMNI_NOTIF_BODY)
try {
  [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
  [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null
  $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
  $xml.LoadXml("<toast><visual><binding template='ToastGeneric'><text>$t</text><text>$b</text></binding></visual></toast>")
  $toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
  $appId = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
  [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)
} catch {
  Add-Type -AssemblyName System.Windows.Forms | Out-Null
  $n = New-Object System.Windows.Forms.NotifyIcon
  $n.Icon = [System.Drawing.SystemIcons]::Information
  $n.BalloonTipTitle = $env:OMNI_NOTIF_TITLE
  $n.BalloonTipText = $env:OMNI_NOTIF_BODY
  $n.Visible = $true
  $n.ShowBalloonTip(4000)
  Start-Sleep -Milliseconds 1500
  $n.Dispose()
}
"#;
            let mut cmd = Command::new("powershell");
            cmd.creation_flags(CREATE_NO_WINDOW)
                .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps_script])
                .env("OMNI_NOTIF_TITLE", &title)
                .env("OMNI_NOTIF_BODY", if full_body.is_empty() { &title } else { &full_body })
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.status();
        }
    });
}

pub fn open_file(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("/usr/bin/open")
                .arg(&p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("xdg-open")
                .arg(&p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let _ = Command::new("cmd")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/C", "start", ""])
                .arg(&p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    });
}

pub fn reveal_in_file_manager(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let mut cmd = Command::new("/usr/bin/open");
            if p.is_file() {
                cmd.arg("-R");
            }
            cmd.arg(&p)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let target = if p.is_dir() {
                p.as_path()
            } else {
                p.parent().unwrap_or_else(|| p.as_path())
            };
            let _ = Command::new("xdg-open")
                .arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(target_os = "windows")]
        {
            let mut cmd = Command::new("explorer");
            cmd.creation_flags(CREATE_NO_WINDOW);
            if p.is_file() {
                cmd.arg(format!("/select,{}", p.display()));
            } else {
                cmd.arg(&p);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = cmd.spawn();
        }
    });
}

pub fn is_safe_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn open_url(url: &str) -> bool {
    let Some(safe) = is_safe_http_url(url) else {
        return false;
    };
    std::thread::spawn(move || {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("/usr/bin/open")
                .arg(&safe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("xdg-open")
                .arg(&safe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        #[cfg(target_os = "windows")]
        {
            #[link(name = "shell32")]
            extern "system" {
                fn ShellExecuteW(
                    hwnd: *mut core::ffi::c_void,
                    lp_operation: *const u16,
                    lp_file: *const u16,
                    lp_parameters: *const u16,
                    lp_directory: *const u16,
                    n_show_cmd: i32,
                ) -> isize;
            }
            let op: Vec<u16> = "open\0".encode_utf16().collect();
            let target: Vec<u16> = safe.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = ShellExecuteW(
                    core::ptr::null_mut(),
                    op.as_ptr(),
                    target.as_ptr(),
                    core::ptr::null(),
                    core::ptr::null(),
                    1,
                );
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_url_validation() {
        assert_eq!(
            is_safe_http_url("  https://example.com/a?b=1&c=2  "),
            Some("https://example.com/a?b=1&c=2".to_string())
        );
        assert_eq!(
            is_safe_http_url("http://192.0.2.10:8080/hello"),
            Some("http://192.0.2.10:8080/hello".to_string())
        );
        assert_eq!(is_safe_http_url("file:///etc/passwd"), None);
        assert_eq!(is_safe_http_url("javascript:alert(1)"), None);
        assert_eq!(is_safe_http_url("https://bad url/foo"), None);
        assert_eq!(is_safe_http_url("https://bad\nurl"), None);
    }
}
