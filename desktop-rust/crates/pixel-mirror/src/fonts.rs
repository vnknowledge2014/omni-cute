use eframe::egui;
use std::path::Path;
use std::sync::Arc;

pub fn font_semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(Arc::from("semibold")))
}

#[allow(dead_code)]
pub fn font_bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(Arc::from("bold")))
}

pub fn font_mono(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Monospace)
}

fn read_first_existing(candidates: &[&str], xdg_rel_paths: &[&str]) -> Option<Vec<u8>> {
    for p in candidates {
        if Path::new(p).exists() {
            if let Ok(bytes) = std::fs::read(p) {
                return Some(bytes);
            }
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_DIRS") {
        for base in xdg.split(':') {
            for rel in xdg_rel_paths {
                let candidate = Path::new(base).join(rel);
                if candidate.exists() {
                    if let Ok(bytes) = std::fs::read(&candidate) {
                        return Some(bytes);
                    }
                }
            }
        }
    }
    None
}

pub fn configure_vietnamese_fonts(ctx: &egui::Context) {
    let regular_bytes = read_first_existing(
        &[
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial Unicode.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/run/current-system/sw/share/X11/fonts/DejaVuSans.ttf",
            "/run/current-system/sw/share/fonts/truetype/NotoSans-Regular.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ],
        &[
            "fonts/truetype/noto/NotoSans-Regular.ttf",
            "fonts/noto/NotoSans-Regular.ttf",
            "fonts/truetype/dejavu/DejaVuSans.ttf",
            "fonts/TTF/DejaVuSans.ttf",
        ],
    );

    let mut fonts = egui::FontDefinitions::default();

    if let Some(bytes) = regular_bytes {
        fonts
            .font_data
            .insert("os_ui".to_owned(), egui::FontData::from_owned(bytes).into());
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            fam.insert(0, "os_ui".to_owned());
        }
    }

    // Semibold & Bold families
    let mut semi_list: Vec<String> = Vec::new();
    let mut bold_list: Vec<String> = Vec::new();

    if Path::new("/System/Library/Fonts/HelveticaNeue.ttc").exists() {
        if let Ok(ttc_bytes) = std::fs::read("/System/Library/Fonts/HelveticaNeue.ttc") {
            let mut reg_fd = egui::FontData::from_owned(ttc_bytes.clone());
            reg_fd.index = 0; // Helvetica Neue Regular — unified macOS UI family
            fonts.font_data.insert("os_hn_reg".to_owned(), reg_fd.into());
            if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                fam.insert(0, "os_hn_reg".to_owned());
            }

            let mut semi_fd = egui::FontData::from_owned(ttc_bytes.clone());
            semi_fd.index = 10; // Helvetica Neue Medium
            fonts.font_data.insert("os_semibold".to_owned(), semi_fd.into());
            semi_list.push("os_semibold".to_owned());

            let mut bold_fd = egui::FontData::from_owned(ttc_bytes);
            bold_fd.index = 1; // Helvetica Neue Bold
            fonts.font_data.insert("os_bold".to_owned(), bold_fd.into());
            bold_list.push("os_bold".to_owned());
        }
    } else if let Some(b_bytes) = read_first_existing(
        &[
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            r"C:\Windows\Fonts\seguisb.ttf",
            r"C:\Windows\Fonts\segoeuib.ttf",
        ],
        &[
            "fonts/truetype/noto/NotoSans-Bold.ttf",
            "fonts/noto/NotoSans-Bold.ttf",
            "fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ],
    ) {
        fonts
            .font_data
            .insert("os_bold".to_owned(), egui::FontData::from_owned(b_bytes).into());
        semi_list.push("os_bold".to_owned());
        bold_list.push("os_bold".to_owned());
    }

    if fonts.font_data.contains_key("os_ui") {
        semi_list.push("os_ui".to_owned());
        bold_list.push("os_ui".to_owned());
    }
    if let Some(prop_default) = fonts.families.get(&egui::FontFamily::Proportional) {
        for fallback in prop_default {
            if !semi_list.contains(fallback) {
                semi_list.push(fallback.clone());
            }
            if !bold_list.contains(fallback) {
                bold_list.push(fallback.clone());
            }
        }
    }
    fonts
        .families
        .insert(egui::FontFamily::Name(Arc::from("semibold")), semi_list);
    fonts
        .families
        .insert(egui::FontFamily::Name(Arc::from("bold")), bold_list);

    // Monospace numeric/telemetry family
    if let Some(mono_bytes) = read_first_existing(
        &[
            "/System/Library/Fonts/SFNSMono.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ],
        &[
            "fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "fonts/TTF/DejaVuSansMono.ttf",
        ],
    ) {
        fonts
            .font_data
            .insert("os_mono".to_owned(), egui::FontData::from_owned(mono_bytes).into());
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            fam.insert(0, "os_mono".to_owned());
        }
    }
    if fonts.font_data.contains_key("os_ui") {
        if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            fam.push("os_ui".to_owned());
        }
    }

    ctx.set_fonts(fonts);
}
