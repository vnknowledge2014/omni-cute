mod app;
mod audio;
#[cfg(target_os = "linux")]
mod audio_linux;
#[cfg(target_os = "macos")]
mod audio_macos;
#[cfg(target_os = "windows")]
mod audio_win;
mod cli;
mod decoder;
#[cfg(target_os = "linux")]
mod decoder_linux;
#[cfg(target_os = "macos")]
mod decoder_vt;
#[cfg(target_os = "windows")]
mod decoder_win;
mod fonts;
mod gamepad;
mod gap_host;
mod gpu_video;
mod icons;
mod macos_native;
mod notifications;
mod tray;
mod ui_dashboard;
mod ui_mirror;
mod ui_modals;
mod v7_prefs;

use eframe::egui;
use pixel_core::discovery::DeviceStore;

pub const EMBEDDED_SERVER_JAR: &[u8] = include_bytes!("../../../assets/udp-mirror-server.jar");

#[derive(Debug, Clone, Default)]
pub struct GuiLaunchArgs {
    pub connect: Option<String>,
    pub mode: Option<String>,
    pub qa_panel: Option<String>,
}

fn load_window_icon() -> Option<std::sync::Arc<egui::IconData>> {
    const ICON_PNG: &[u8] = include_bytes!("../../../assets/omni-cute-icon-256.png");
    let (rgba, width, height) = app::decode_png_to_rgba(ICON_PNG).ok()?;
    Some(std::sync::Arc::new(egui::IconData {
        rgba,
        width,
        height,
    }))
}

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    let eq_prefix = format!("{flag}=");
    let mut i = 1;
    while i < args.len() {
        if args[i] == flag {
            if let Some(val) = args.get(i + 1) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        } else if let Some(rest) = args[i].strip_prefix(&eq_prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        i += 1;
    }
    None
}

fn parse_gui_launch_args(args: &[String]) -> GuiLaunchArgs {
    GuiLaunchArgs {
        connect: parse_flag_value(args, "--connect"),
        mode: parse_flag_value(args, "--mode"),
        qa_panel: parse_flag_value(args, "--qa-panel"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli::try_run_cli(&args) {
        std::process::exit(code);
    }
    let launch_args = parse_gui_launch_args(&args);

    let prefs = DeviceStore::open_default().load_prefs();
    let power_preference = match prefs.gpu_preference.trim().to_ascii_lowercase().as_str() {
        "integrated" | "igpu" | "onboard" => wgpu::PowerPreference::LowPower,
        _ => wgpu::PowerPreference::HighPerformance,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([710.0, 650.0])
        .with_min_inner_size([640.0, 540.0])
        .with_title("Omni-Cute");
    #[cfg(target_os = "macos")]
    {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            power_preference,
            desired_maximum_frame_latency: Some(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            ..Default::default()
        },
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "Omni-Cute",
        options,
        Box::new(move |cc| Ok(Box::new(app::PixelMirrorApp::new_with_args(cc, launch_args)))),
    ) {
        eprintln!("GUI failed to start: {e}");
        std::process::exit(1);
    }
}
