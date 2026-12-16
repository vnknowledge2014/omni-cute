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
mod gpu_video;
mod icons;
mod notifications;

use eframe::egui;
use pixel_core::discovery::DeviceStore;

pub const EMBEDDED_SERVER_JAR: &[u8] = include_bytes!("../../../assets/udp-mirror-server.jar");

fn load_window_icon() -> Option<std::sync::Arc<egui::IconData>> {
    const ICON_PNG: &[u8] = include_bytes!("../../../assets/omni-cute-icon-256.png");
    let (rgba, width, height) = app::decode_png_to_rgba(ICON_PNG).ok()?;
    Some(std::sync::Arc::new(egui::IconData {
        rgba,
        width,
        height,
    }))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli::try_run_cli(&args) {
        std::process::exit(code);
    }

    let prefs = DeviceStore::open_default().load_prefs();
    let power_preference = match prefs.gpu_preference.trim().to_ascii_lowercase().as_str() {
        "integrated" | "igpu" | "onboard" => wgpu::PowerPreference::LowPower,
        _ => wgpu::PowerPreference::HighPerformance,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([580.0, 780.0])
        .with_min_inner_size([400.0, 540.0])
        .with_title("Omni-Cute");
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
        Box::new(|cc| Ok(Box::new(app::PixelMirrorApp::new(cc)))),
    ) {
        eprintln!("GUI failed to start: {e}");
        std::process::exit(1);
    }
}
