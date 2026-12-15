use eframe::egui;
use std::path::Path;

pub fn configure_vietnamese_fonts(ctx: &egui::Context) {
    let candidates: &[&str] = &[
        // macOS
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial Unicode.ttf",
        // Ubuntu / Debian / Arch Linux
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        // NixOS system profile & per-user profile
        "/run/current-system/sw/share/X11/fonts/DejaVuSans.ttf",
        "/run/current-system/sw/share/fonts/truetype/NotoSans-Regular.ttf",
        // Windows
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ];

    for p in candidates {
        if Path::new(p).exists() {
            if let Ok(bytes) = std::fs::read(p) {
                install_font_bytes(ctx, bytes);
                return;
            }
        }
    }

    // Fallback scan across XDG_DATA_DIRS (covers NixOS home-manager/nixos fonts)
    if let Ok(xdg) = std::env::var("XDG_DATA_DIRS") {
        for base in xdg.split(':') {
            for rel in [
                "fonts/truetype/noto/NotoSans-Regular.ttf",
                "fonts/noto/NotoSans-Regular.ttf",
                "fonts/truetype/dejavu/DejaVuSans.ttf",
                "fonts/TTF/DejaVuSans.ttf",
            ] {
                let candidate = Path::new(base).join(rel);
                if candidate.exists() {
                    if let Ok(bytes) = std::fs::read(&candidate) {
                        install_font_bytes(ctx, bytes);
                        return;
                    }
                }
            }
        }
    }
}

fn install_font_bytes(ctx: &egui::Context, bytes: Vec<u8>) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "os_ui".to_owned(),
        egui::FontData::from_owned(bytes).into(),
    );
    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        fam.insert(0, "os_ui".to_owned());
    }
    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        fam.push("os_ui".to_owned());
    }
    ctx.set_fonts(fonts);
}
