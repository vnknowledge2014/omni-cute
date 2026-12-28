use crate::app::{
    normalized_multicast_endpoint, save_clip_image_if_needed, ConnectionMode, MirroredNotif,
    OmniDropKind, PixelMirrorApp, UiEvent,
};
use crate::decoder::{video_codec_label, GpuPreference};
use crate::fonts::{font_mono, font_semibold};
use crate::gpu_video::is_zero_copy_metal_active;
use crate::icons::{
    self, Icon, ACCENT_BLUE, ACCENT_GREEN, ACCENT_ORANGE, ACCENT_RED, BG_CARD, BG_CARD_HOVER,
    BG_WELL, BORDER_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use crate::notifications;
use eframe::egui;
use pixel_core::adb_usb::connect_wifi_preferred;
use pixel_core::continuity::{ContinuityPeer, NotificationPayload, CONTINUITY_DEFAULT_PORT};
use pixel_core::control::{
    parse_ipv4_be, DeviceHealth, TransportStats, CAMERA_STREAM_FRONT, CAMERA_STREAM_REAR,
    CAMERA_STREAM_SCREEN, MIC_STATE_BT_HFP_ACTIVE, MIC_STATE_NONROOT_USE_BT_HFP,
    MIC_STATE_SW_INJ, ORIENT_FOLLOW_SOURCE, ORIENT_FORCE_LANDSCAPE, ORIENT_FORCE_PORTRAIT,
    ORIENT_FORCE_REV_LANDSCAPE, ORIENT_FORCE_REV_PORTRAIT, ORIENT_INDEPENDENT_REMOTE,
    VIDEO_CODEC_AUTO, VIDEO_CODEC_AV1, VIDEO_CODEC_H264, VIDEO_CODEC_HEVC,
};
use pixel_core::discovery::{split_host_port, DeviceStore, StreamPrefs};
use pixel_core::tunnel::RelayEndpoint;
use pixel_core::video::{VideoCodec, VideoTelemetry};
#[cfg(feature = "gap-agent")]
use pixel_gap::policy::GuardDecision;
#[cfg(feature = "gap-agent")]
use pixel_gap::{LLM_PROVIDER_PRESETS, S1ProviderPreset, S1_PROVIDER_PRESETS};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn draw_graphite_card_header(
    ui: &mut egui::Ui,
    icon: Icon,
    icon_color: egui::Color32,
    title: &str,
    close_clicked: &mut bool,
) {
    icons::split_row(
        ui,
        24.0,
        30.0,
        |ui| {
            icons::icon_label(
                ui,
                icon,
                icon_color,
                egui::RichText::new(title)
                    .font(font_semibold(13.5))
                    .color(TEXT_PRIMARY),
            );
        },
        |ui| {
            if icons::icon_only_button(ui, Icon::X, TEXT_SECONDARY, 22.0, false, "Đóng").clicked() {
                *close_clicked = true;
            }
        },
    );
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [r.left_center(), r.right_center()],
        egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20)),
    );
    ui.add_space(6.0);
}

fn format_byte_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", (bytes / 1024).max(1))
    } else {
        format!("{bytes} B")
    }
}

fn draw_selectable_chip(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    icons::icon_text_button(
        ui,
        if selected { Icon::Check } else { Icon::CircleDot },
        if selected {
            egui::Color32::WHITE
        } else {
            TEXT_SECONDARY
        },
        label,
        22.0,
        11.0,
        Some(if selected { ACCENT_BLUE } else { BG_CARD_HOVER }),
        Some(if selected { egui::Color32::WHITE } else { TEXT_PRIMARY }),
    )
    .clicked()
}

fn draw_compact_pill(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    icons::macos_text_button(ui, label, 22.0, 11.0, selected, 42.0).clicked()
}

fn render_notif_card_graphite(
    ui: &mut egui::Ui,
    n: &mut MirroredNotif,
    is_banner: bool,
    copy_otp_val: &mut Option<String>,
    open_notif: &mut Option<NotificationPayload>,
    dismiss_key: &mut Option<String>,
    dismiss_no_key: &mut bool,
    reply_submit: &mut Option<(String, String)>,
) -> egui::Rect {
    let dev = if n.payload.from_name.is_empty() {
        n.payload.from_ip.as_str()
    } else {
        n.payload.from_name.as_str()
    };
    let app = if n.payload.app_name.is_empty() {
        n.payload.pkg.as_str()
    } else {
        n.payload.app_name.as_str()
    };
    let card_inner_w = (ui.available_width() - 20.0).max(160.0);
    let frame_resp = egui::Frame::none()
        .fill(if is_banner { BG_CARD } else { BG_WELL })
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(if is_banner { 12.0 } else { 9.0 })
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(card_inner_w);
            ui.set_min_width(card_inner_w);
            ui.set_max_width(card_inner_w);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            icons::split_row_id(
                ui,
                ("notif_card_hdr", &n.payload.notif_key, dev, app),
                24.0,
                if is_banner { 64.0 } else { 24.0 },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(tex) = &n.icon_tex {
                        ui.image((tex.id(), egui::vec2(22.0, 22.0)));
                    } else {
                        icons::allocate_icon(ui, Icon::Bell, 16.0, ACCENT_BLUE);
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("[{dev}] {app}"))
                                .size(11.0)
                                .color(ACCENT_BLUE),
                        )
                        .truncate(),
                    );
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if is_banner
                        && icons::macos_text_button(ui, "Ẩn", 20.0, 10.5, false, 32.0)
                            .on_hover_text("Ẩn banner (giữ trong Hub)")
                            .clicked()
                    {
                        n.banner_dismissed = true;
                    }
                    if icons::icon_only_button(
                        ui,
                        Icon::X,
                        TEXT_SECONDARY,
                        20.0,
                        false,
                        "Đóng thông báo 2 chiều",
                    )
                    .clicked()
                    {
                        if n.payload.notif_key.is_empty() {
                            n.banner_dismissed = true;
                            *dismiss_no_key = true;
                        } else {
                            *dismiss_key = Some(n.payload.notif_key.clone());
                        }
                    }
                },
            );
            if !n.payload.sub_text.is_empty() {
                ui.label(
                    egui::RichText::new(&n.payload.sub_text)
                        .size(10.5)
                        .color(TEXT_TERTIARY),
                );
            }
            if !n.payload.title.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&n.payload.title)
                            .font(font_semibold(12.5))
                            .color(TEXT_PRIMARY),
                    )
                    .wrap(),
                );
            }
            if !n.payload.text.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&n.payload.text)
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );
            }

            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
                if !n.payload.otp.is_empty()
                    && icons::icon_small_button(
                        ui,
                        Icon::Key,
                        ACCENT_ORANGE,
                        &format!("Copy OTP: {}", n.payload.otp),
                    )
                    .clicked()
                {
                    *copy_otp_val = Some(n.payload.otp.clone());
                }
                if !n.payload.pkg.is_empty()
                    && icons::icon_small_button(ui, Icon::Smartphone, ACCENT_GREEN, "Mở App")
                        .clicked()
                {
                    *open_notif = Some(n.payload.clone());
                }
                if n.payload.can_reply
                    && icons::icon_small_button(
                        ui,
                        Icon::MessageSquare,
                        ACCENT_BLUE,
                        "Trả lời",
                    )
                    .clicked()
                {
                    n.reply_open = !n.reply_open;
                }
            });

            if n.reply_open && n.payload.can_reply {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    let reply_w = (ui.available_width() - 56.0).clamp(90.0, 260.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut n.reply_draft)
                            .hint_text("Nhập trả lời nhanh...")
                            .desired_width(reply_w),
                    );
                    let enter =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (icons::macos_text_button(ui, "Gửi", 22.0, 11.0, true, 48.0).clicked()
                        || enter)
                        && !n.reply_draft.trim().is_empty()
                    {
                        *reply_submit = Some((n.payload.notif_key.clone(), n.reply_draft.clone()));
                        n.reply_draft.clear();
                        n.reply_open = false;
                    }
                });
            }
        });

    if is_banner && (frame_resp.response.hovered() || n.reply_open) {
        n.received_at = Instant::now();
    }
    frame_resp.response.rect
}

impl PixelMirrorApp {
    pub(crate) fn ui_render_modals_and_toast(&mut self, ctx: &egui::Context) {
        let mut esc_available = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let pop_scroll_max_h = (ctx.screen_rect().height() - 104.0).max(160.0);

        // -------------------------------------------------------------------
        // A. Active Mirror Popovers & Sheets (Settings / Audio / Orient / Files & Apps)
        // -------------------------------------------------------------------
        if self.active.is_some() {
            let mut prefs_dirty = false;
            let mut audio_cfg_dirty = false;
            let mut sync_delay_dirty = false;
            let mut mic_toggle_dirty = false;
            let mut orient_dirty = false;
            let mut bitrate_dirty = false;
            let mut abr_dirty = false;
            let mut v7_prefs_dirty = false;
            let mut v7_codec_dirty = false;
            let mut v7_thermal_dirty = false;
            let mut action_virtual_disp: Option<(bool, Option<String>)> = None;
            let mut action_camera_stream: Option<u8> = None;
            let mut action_gamepad_reset = false;
            let mut action_toggle_mcast: Option<bool> = None;
            let mut exit_mirror = false;

            let mut action_push_pick = false;
            let mut action_apk_pick = false;
            let mut action_screenshot = false;
            let mut action_send_clip_img = false;
            let mut action_load_apps = false;
            let mut action_reload_dir: Option<String> = None;
            let mut action_pull_file: Option<(String, String)> = None;
            let mut action_launch_pkg: Option<String> = None;
            let mut action_stop_pkg: Option<String> = None;
            let mut action_uninstall_pkg: Option<String> = None;
            let mut reset_vm_dims_ctrl = false;

            if let Some(m) = &mut self.active {
                let watch_only = m.watch_only_multicast;
                let adb_opt = m.adb.clone();
                let current_dir = m.current_dir.clone();

                // 1. Audio Mixer Popover
                if m.show_audio_popover && !watch_only {
                    let mut close = esc_available;
                    let pop_w = (ctx.screen_rect().width() - 20.0).clamp(260.0, 344.0);
                    egui::Area::new(egui::Id::new("mirror_audio_popover"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 38.0))
                        .show(ctx, |ui| {
                            ui.set_width(pop_w);
                            ui.set_max_width(pop_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(12.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    draw_graphite_card_header(
                                        ui,
                                        Icon::Volume2,
                                        ACCENT_GREEN,
                                        "Bộ trộn Âm thanh & Mic Uplink",
                                        &mut close,
                                    );
                                    egui::ScrollArea::vertical()
                                        .id_salt("mirror_audio_scroll")
                                        .auto_shrink([false, true])
                                        .max_height(pop_scroll_max_h)
                                        .show(ui, |ui| {

                                    // Media Audio
                                    egui::Frame::none()
                                        .fill(BG_WELL)
                                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .rounding(9.0)
                                        .inner_margin(9.0)
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            icons::icon_label(
                                                ui,
                                                Icon::Music,
                                                ACCENT_BLUE,
                                                egui::RichText::new("Media Audio (Nhạc / Video / Game)")
                                                    .font(font_semibold(12.0))
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.add_space(5.0);
                                            let tabs = [
                                                (0u8, None, "Máy gốc"),
                                                (1u8, None, "Đồng bộ 2 máy"),
                                                (2u8, None, "Chỉ Remote"),
                                            ];
                                            if let Some(v) = icons::draw_segmented_bar(
                                                ui,
                                                self.prefs.media_audio_mode,
                                                &tabs,
                                                25.0,
                                                11.0,
                                            ) {
                                                self.prefs.media_audio_mode = v;
                                                audio_cfg_dirty = true;
                                                prefs_dirty = true;
                                            }
                                            ui.add_space(5.0);
                                            let mut mute_sys = !self.prefs.keep_system_audio_on_source;
                                            if icons::icon_checkbox(
                                                ui,
                                                &mut mute_sys,
                                                Icon::BellOff,
                                                ACCENT_ORANGE,
                                                "Tắt tiếng bàn phím/thông báo máy gốc",
                                            ) {
                                                self.prefs.keep_system_audio_on_source = !mute_sys;
                                                audio_cfg_dirty = true;
                                                prefs_dirty = true;
                                            }
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("Sync Delay:")
                                                        .size(11.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                let resp = ui.add(
                                                    egui::Slider::new(
                                                        &mut self.prefs.audio_sync_delay_ms,
                                                        0..=120,
                                                    )
                                                    .suffix(" ms"),
                                                );
                                                if resp.changed() {
                                                    sync_delay_dirty = true;
                                                }
                                                if resp.drag_stopped() {
                                                    prefs_dirty = true;
                                                }
                                            });
                                        });

                                    ui.add_space(6.0);

                                    // Call Audio + Mic Uplink
                                    egui::Frame::none()
                                        .fill(BG_WELL)
                                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .rounding(9.0)
                                        .inner_margin(9.0)
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            icons::split_row(
                                                ui,
                                                20.0,
                                                90.0,
                                                |ui| {
                                                    icons::icon_label(
                                                        ui,
                                                        Icon::Phone,
                                                        ACCENT_GREEN,
                                                        egui::RichText::new("Đàm thoại Audio")
                                                            .font(font_semibold(12.0))
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                },
                                                |ui| {
                                                    if m.audio_status.in_call {
                                                        icons::status_dot_label(
                                                            ui,
                                                            ACCENT_GREEN,
                                                            egui::RichText::new("Đang gọi")
                                                                .size(11.0)
                                                                .color(ACCENT_GREEN),
                                                        );
                                                    }
                                                },
                                            );
                                            ui.add_space(5.0);
                                            let call_tabs = [
                                                (0u8, None, "Máy gốc"),
                                                (1u8, None, "Đồng bộ"),
                                                (2u8, None, "Chỉ Remote"),
                                            ];
                                            if let Some(v) = icons::draw_segmented_bar(
                                                ui,
                                                self.prefs.call_audio_mode,
                                                &call_tabs,
                                                25.0,
                                                11.0,
                                            ) {
                                                self.prefs.call_audio_mode = v;
                                                audio_cfg_dirty = true;
                                                prefs_dirty = true;
                                            }
                                            ui.add_space(5.0);
                                            if icons::icon_checkbox(
                                                ui,
                                                &mut self.prefs.mic_uplink_enabled,
                                                Icon::Mic,
                                                ACCENT_BLUE,
                                                "Gửi Mic desktop vào cuộc gọi VM",
                                            ) {
                                                audio_cfg_dirty = true;
                                                mic_toggle_dirty = true;
                                                prefs_dirty = true;
                                            }
                                            if icons::icon_checkbox(
                                                ui,
                                                &mut self.prefs.prefer_bt_hfp,
                                                Icon::Headphones,
                                                TEXT_SECONDARY,
                                                "Ưu tiên Bluetooth HFP Mic",
                                            ) {
                                                audio_cfg_dirty = true;
                                                prefs_dirty = true;
                                            }

                                            ui.add_space(3.0);
                                            let st = &m.audio_status;
                                            let mic_state_str = match st.mic_uplink_state {
                                                MIC_STATE_BT_HFP_ACTIVE => "BT HFP đang chạy",
                                                MIC_STATE_SW_INJ => "SW Inject (Root)",
                                                MIC_STATE_NONROOT_USE_BT_HFP => {
                                                    "Non-root (cần BT HFP)"
                                                }
                                                _ => "Chờ Mic",
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(format!(
                                                        "Capture: {} • Mic: {mic_state_str}",
                                                        st.backend_label()
                                                    ))
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                                )
                                                .wrap(),
                                            );
                                            if st.feedback_tripped {
                                                ui.add_space(3.0);
                                                icons::icon_label(
                                                    ui,
                                                    Icon::AlertTriangle,
                                                    ACCENT_ORANGE,
                                                    egui::RichText::new(
                                                        "Phát hiện vọng/hú âm — đã bật chống lặp tự động",
                                                    )
                                                    .size(10.5)
                                                    .color(ACCENT_ORANGE),
                                                );
                                            }
                                        });
                                    });
                                });
                        });
                    if close {
                        m.show_audio_popover = false;
                        esc_available = false;
                    }
                }

                // 2. Orientation Popover
                if m.show_orient_popover {
                    let mut close = esc_available;
                    let pop_w = (ctx.screen_rect().width() - 20.0).clamp(260.0, 316.0);
                    egui::Area::new(egui::Id::new("mirror_orient_popover"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 38.0))
                        .show(ctx, |ui| {
                            ui.set_width(pop_w);
                            ui.set_max_width(pop_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(12.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    draw_graphite_card_header(
                                        ui,
                                        Icon::RotateCw,
                                        ACCENT_BLUE,
                                        "Xoay màn hình & Định hướng",
                                        &mut close,
                                    );
                                    egui::ScrollArea::vertical()
                                        .id_salt("mirror_orient_scroll")
                                        .auto_shrink([false, true])
                                        .max_height(pop_scroll_max_h)
                                        .show(ui, |ui| {

                                    egui::Frame::none()
                                        .fill(BG_WELL)
                                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .rounding(9.0)
                                        .inner_margin(9.0)
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            let cur_deg = match self.prefs.remote_local_rot & 3 {
                                                1 => "90° CW",
                                                2 => "180°",
                                                3 => "270° (-90°)",
                                                _ => "0° (Mặc định)",
                                            };
                                            ui.label(
                                                egui::RichText::new(format!("Xoay nhanh trên cửa sổ này: {cur_deg}"))
                                                    .font(font_semibold(11.5))
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.add_space(5.0);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                if icons::icon_small_button(ui, Icon::RotateCcw, TEXT_PRIMARY, "-90°").clicked() {
                                                    self.prefs.orientation_mode = ORIENT_INDEPENDENT_REMOTE as u8;
                                                    self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 3) & 3;
                                                    prefs_dirty = true;
                                                    orient_dirty = true;
                                                }
                                                if icons::macos_text_button(ui, "0°", 22.0, 11.5, (self.prefs.remote_local_rot & 3) == 0, 56.0).clicked() {
                                                    self.prefs.remote_local_rot = 0;
                                                    prefs_dirty = true;
                                                    orient_dirty = true;
                                                }
                                                if icons::icon_small_button(ui, Icon::RotateCw, TEXT_PRIMARY, "+90°").clicked() {
                                                    self.prefs.orientation_mode = ORIENT_INDEPENDENT_REMOTE as u8;
                                                    self.prefs.remote_local_rot = (self.prefs.remote_local_rot + 1) & 3;
                                                    prefs_dirty = true;
                                                    orient_dirty = true;
                                                }
                                            });
                                        });

                                    ui.add_space(6.0);
                                    if !watch_only {
                                        egui::Frame::none()
                                            .fill(BG_WELL)
                                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                            .rounding(9.0)
                                            .inner_margin(9.0)
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                ui.label(
                                                    egui::RichText::new("Chế độ xoay nguồn (Pixel):")
                                                        .font(font_semibold(11.5))
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.add_space(5.0);
                                                for (mode_i, lbl) in [
                                                    (ORIENT_FOLLOW_SOURCE, "Theo máy gốc (Auto)"),
                                                    (ORIENT_INDEPENDENT_REMOTE, "Độc lập trên máy này"),
                                                    (ORIENT_FORCE_PORTRAIT, "Ép dọc (Portrait)"),
                                                    (ORIENT_FORCE_LANDSCAPE, "Ép ngang (Landscape)"),
                                                    (ORIENT_FORCE_REV_PORTRAIT, "Ép dọc ngược (180°)"),
                                                    (ORIENT_FORCE_REV_LANDSCAPE, "Ép ngang ngược (270°)"),
                                                ] {
                                                    let sel = self.prefs.orientation_mode as i32 == mode_i;
                                                    if icons::macos_text_button(ui, lbl, 24.0, 11.5, sel, ui.available_width()).clicked() {
                                                        let prev_mode = self.prefs.orientation_mode as i32;
                                                        self.prefs.orientation_mode = mode_i as u8;
                                                        if mode_i != ORIENT_INDEPENDENT_REMOTE {
                                                            self.prefs.remote_local_rot = 0;
                                                        }
                                                        if mode_i >= 2 && prev_mode < 2 {
                                                            self.prefs.force_ignore_app_orient = true;
                                                        }
                                                        prefs_dirty = true;
                                                        orient_dirty = true;
                                                    }
                                                }
                                                ui.add_space(5.0);
                                                if icons::macos_checkbox(
                                                    ui,
                                                    &mut self.prefs.force_ignore_app_orient,
                                                    "Ép bỏ qua xoay tự động của App",
                                                ) {
                                                    prefs_dirty = true;
                                                    orient_dirty = true;
                                                }
                                            });
                                    }
                                    });
                                });
                        });
                    if close {
                        m.show_orient_popover = false;
                        esc_available = false;
                    }
                }

                // 3. Settings Popover (works in BOTH Normal & Watch-only modes)
                if m.show_settings_popover {
                    let mut close = esc_available;
                    let dec_lbl = m.decoder.backend_label().to_string();
                    let stats_view = MirrorSettingsStatsView {
                        video_w: m.video_w,
                        video_h: m.video_h,
                        decoder_label: &dec_lbl,
                        active_gpu_label: &self.active_gpu_label,
                        watch_only,
                        mode: m.mode,
                        active_video_codec: m.active_video_codec,
                        transport_stats: m.transport_stats,
                        telemetry: m.telemetry.clone(),
                        rtt_ms: m.rtt_ms,
                        device_health: m.device_health,
                        abr_enabled_atomic: &m.abr_enabled_atomic,
                        current_dir: &current_dir,
                    };
                    let mut state_view = MirrorSettingsMutView {
                        pixel_screen_on: &mut m.pixel_screen_on,
                        last_fitted_aspect: &mut m.last_fitted_aspect,
                        last_sent_vm_dims: &mut m.last_sent_vm_dims,
                        virtual_display_active: &mut m.virtual_display_active,
                        active_camera_mode: &mut m.active_camera_mode,
                        gamepad_active: &mut m.gamepad.active,
                        multicast_active_local: m.multicast_active_local,
                        quick_text_draft: &mut m.quick_text_draft,
                    };
                    let (_, out) = render_mirror_settings_popover(
                        ctx,
                        &mut self.prefs,
                        &mut self.v7_prefs,
                        &stats_view,
                        &mut state_view,
                        &mut close,
                    );
                    prefs_dirty |= out.prefs_dirty;
                    bitrate_dirty |= out.bitrate_dirty;
                    abr_dirty |= out.abr_dirty;
                    reset_vm_dims_ctrl |= out.reset_vm_dims_ctrl;
                    v7_prefs_dirty |= out.v7_prefs_dirty;
                    v7_codec_dirty |= out.v7_codec_dirty;
                    v7_thermal_dirty |= out.v7_thermal_dirty;
                    if let Some(on) = out.screen_power_cmd {
                        if let Some(cc) = &m.ctrl {
                            cc.send_screen_power(on);
                        }
                    }
                    if let Some(txt) = out.commit_text_cmd {
                        if let Some(cc) = &m.ctrl {
                            cc.send_commit_text(&txt);
                        }
                    }
                    if let Some(vd) = out.action_virtual_disp {
                        action_virtual_disp = Some(vd);
                    }
                    if let Some(cam) = out.action_camera_stream {
                        action_camera_stream = Some(cam);
                    }
                    action_gamepad_reset |= out.action_gamepad_reset;
                    if let Some(mc) = out.action_toggle_mcast {
                        action_toggle_mcast = Some(mc);
                    }
                    if out.open_files_modal {
                        m.show_files_modal = true;
                        m.files_tab_apps = false;
                        m.show_settings_popover = false;
                    }
                    if let Some(dir) = out.action_reload_dir {
                        action_reload_dir = Some(dir);
                    }
                    action_load_apps |= out.action_load_apps;
                    action_screenshot |= out.action_screenshot;
                    action_send_clip_img |= out.action_send_clip_img;
                    action_push_pick |= out.action_push_pick;
                    exit_mirror |= out.exit_mirror;
                    if close {
                        m.show_settings_popover = false;
                        esc_available = false;
                    }
                }

                // 4. VM File Explorer & App Manager Sheet
                if m.show_files_modal && !watch_only {
                    let mut close = esc_available;
                    let sheet_w = (ctx.screen_rect().width() - 24.0).clamp(290.0, 456.0);
                    let list_max_h = (ctx.screen_rect().height() - 230.0).clamp(130.0, 310.0);
                    egui::Area::new(egui::Id::new("vm_files_apps_sheet"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 8.0))
                        .show(ctx, |ui| {
                            ui.set_width(sheet_w);
                            ui.set_max_width(sheet_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(14.0)
                                .inner_margin(14.0)
                                .show(ui, |ui| {
                                    draw_graphite_card_header(
                                        ui,
                                        Icon::FolderOpen,
                                        ACCENT_BLUE,
                                        "Quản lý Tệp & Ứng dụng VM",
                                        &mut close,
                                    );

                                    let tabs = [
                                        (false, Some(Icon::Folder), "Tệp trên VM"),
                                        (true, Some(Icon::Package), "Ứng dụng VM"),
                                    ];
                                    if let Some(tab) = icons::draw_segmented_bar(
                                        ui,
                                        m.files_tab_apps,
                                        &tabs,
                                        26.0,
                                        11.5,
                                    ) {
                                        m.files_tab_apps = tab;
                                        if tab && m.vm_apps.is_empty() {
                                            action_load_apps = true;
                                        } else if !tab && m.remote_files.is_empty() {
                                            action_reload_dir = Some(m.current_dir.clone());
                                        }
                                    }

                                    ui.add_space(6.0);
                                    if !m.files_tab_apps {
                                        // Files Tab
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                                            for dir in [
                                                "/sdcard/Download",
                                                "/sdcard/DCIM/Camera",
                                                "/sdcard/Pictures",
                                                "/sdcard/Documents",
                                                "/sdcard",
                                            ] {
                                                let lbl = if dir == "/sdcard" {
                                                    "sdcard"
                                                } else {
                                                    dir.rsplit('/').next().unwrap_or(dir)
                                                };
                                                if draw_selectable_chip(ui, m.current_dir == dir, lbl) {
                                                    action_reload_dir = Some(dir.to_string());
                                                }
                                            }
                                        });
                                        ui.add_space(4.0);
                                        icons::split_row(
                                            ui,
                                            24.0,
                                            212.0,
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&m.current_dir)
                                                            .font(font_mono(11.0))
                                                            .color(ACCENT_BLUE),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if icons::icon_small_button(ui, Icon::ArrowUp, TEXT_PRIMARY, "Lên")
                                                    .clicked()
                                                {
                                                    let trimmed = m.current_dir.trim_end_matches('/');
                                                    let parent = match trimmed.rsplit_once('/') {
                                                        Some(("", _)) | None => "/sdcard",
                                                        Some((p, _)) if p.is_empty() => "/sdcard",
                                                        Some((p, _)) => p,
                                                    };
                                                    action_reload_dir = Some(parent.to_string());
                                                }
                                                if icons::icon_small_button(ui, Icon::Upload, ACCENT_GREEN, "Đẩy tệp")
                                                    .clicked()
                                                {
                                                    action_push_pick = true;
                                                }
                                                if icons::icon_only_button(
                                                    ui,
                                                    Icon::FolderOpen,
                                                    TEXT_PRIMARY,
                                                    22.0,
                                                    false,
                                                    "Mở Downloads/OmniDrop",
                                                )
                                                .clicked()
                                                {
                                                    let dl = ContinuityPeer::default_download_dir();
                                                    let _ = std::fs::create_dir_all(&dl);
                                                    notifications::open_file(&dl);
                                                }
                                                if icons::icon_only_button(
                                                    ui,
                                                    Icon::RefreshCw,
                                                    TEXT_PRIMARY,
                                                    22.0,
                                                    false,
                                                    "Làm mới",
                                                )
                                                .clicked()
                                                {
                                                    action_reload_dir = Some(m.current_dir.clone());
                                                }
                                            },
                                        );
                                        ui.add_space(4.0);
                                        egui::Frame::none()
                                            .fill(BG_WELL)
                                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                            .rounding(9.0)
                                            .inner_margin(8.0)
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                egui::ScrollArea::vertical()
                                                    .id_salt("vm_files_scroll")
                                                    .max_height(list_max_h)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        if m.remote_files.is_empty() {
                                                            ui.label(
                                                                egui::RichText::new("Thư mục trống hoặc bấm Làm mới.")
                                                                    .size(11.5)
                                                                    .color(TEXT_SECONDARY),
                                                            );
                                                        } else {
                                                            let mut sorted = m.remote_files.clone();
                                                            sorted.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
                                                            let mut reload_left: Option<String> = None;
                                                            let mut reload_right: Option<String> = None;
                                                            for f in &sorted {
                                                                icons::split_row_id(
                                                                    ui,
                                                                    ("vm_file_row", &f.name, f.is_dir),
                                                                    22.0,
                                                                    if f.is_dir { 28.0 } else { 96.0 },
                                                                    |ui| {
                                                                        if f.is_dir {
                                                                            if icons::icon_label_truncated(
                                                                                ui,
                                                                                Icon::Folder,
                                                                                ACCENT_ORANGE,
                                                                                13.0,
                                                                                &f.name,
                                                                                TEXT_PRIMARY,
                                                                                11.5,
                                                                            )
                                                                            .clicked()
                                                                            {
                                                                                let next = if m.current_dir.ends_with('/') {
                                                                                    format!("{}{}", m.current_dir, f.name)
                                                                                } else {
                                                                                    format!("{}/{}", m.current_dir, f.name)
                                                                                };
                                                                                reload_left = Some(next);
                                                                            }
                                                                        } else {
                                                                            icons::icon_label_truncated(
                                                                                ui,
                                                                                Icon::File,
                                                                                TEXT_SECONDARY,
                                                                                13.0,
                                                                                &f.name,
                                                                                TEXT_PRIMARY,
                                                                                11.5,
                                                                            );
                                                                        }
                                                                    },
                                                                    |ui| {
                                                                        if f.is_dir {
                                                                            if icons::icon_only_button(
                                                                                ui,
                                                                                Icon::FolderOpen,
                                                                                ACCENT_ORANGE,
                                                                                20.0,
                                                                                false,
                                                                                "Mở thư mục",
                                                                            )
                                                                            .clicked()
                                                                            {
                                                                                let next = if m.current_dir.ends_with('/') {
                                                                                    format!("{}{}", m.current_dir, f.name)
                                                                                } else {
                                                                                    format!("{}/{}", m.current_dir, f.name)
                                                                                };
                                                                                reload_right = Some(next);
                                                                            }
                                                                        } else {
                                                                            let sz_str = format_byte_size(u64::from(f.size));
                                                                            ui.label(
                                                                                egui::RichText::new(sz_str)
                                                                                    .size(10.5)
                                                                                    .color(TEXT_TERTIARY),
                                                                            );
                                                                            if icons::icon_only_button(
                                                                                ui,
                                                                                Icon::Download,
                                                                                ACCENT_BLUE,
                                                                                20.0,
                                                                                false,
                                                                                "Tải về Downloads/OmniDrop",
                                                                            )
                                                                            .clicked()
                                                                            {
                                                                                let full = if m.current_dir.ends_with('/') {
                                                                                    format!("{}{}", m.current_dir, f.name)
                                                                                } else {
                                                                                    format!("{}/{}", m.current_dir, f.name)
                                                                                };
                                                                                action_pull_file = Some((full, f.name.clone()));
                                                                            }
                                                                        }
                                                                    },
                                                                );
                                                            }
                                                            if let Some(next) = reload_left.or(reload_right) {
                                                                action_reload_dir = Some(next);
                                                            }
                                                        }
                                                    });
                                            });
                                    } else {
                                        // Apps Tab
                                        icons::split_row(
                                            ui,
                                            24.0,
                                            118.0,
                                            |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut m.app_search)
                                                        .hint_text("Tìm package ứng dụng...")
                                                        .desired_width(ui.available_width() - 6.0),
                                                );
                                            },
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if icons::icon_small_button(ui, Icon::Upload, ACCENT_GREEN, "Cài APK")
                                                    .clicked()
                                                {
                                                    action_apk_pick = true;
                                                }
                                                if icons::icon_only_button(ui, Icon::RefreshCw, TEXT_PRIMARY, 22.0, false, "Tải lại")
                                                    .clicked()
                                                {
                                                    action_load_apps = true;
                                                }
                                            },
                                        );
                                        ui.add_space(4.0);
                                        egui::Frame::none()
                                            .fill(BG_WELL)
                                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                            .rounding(9.0)
                                            .inner_margin(8.0)
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                egui::ScrollArea::vertical()
                                                    .id_salt("vm_apps_scroll")
                                                    .max_height(list_max_h)
                                                    .auto_shrink([false, false])
                                                    .show(ui, |ui| {
                                                        let q = m.app_search.trim().to_ascii_lowercase();
                                                        let filtered: Vec<String> = m
                                                            .vm_apps
                                                            .iter()
                                                            .filter(|p| q.is_empty() || p.to_ascii_lowercase().contains(&q))
                                                            .cloned()
                                                            .collect();
                                                        if filtered.is_empty() {
                                                            ui.label(
                                                                egui::RichText::new("Chưa có dữ liệu ứng dụng — bấm Tải lại.")
                                                                    .size(11.5)
                                                                    .color(TEXT_SECONDARY),
                                                            );
                                                        } else {
                                                            for pkg in filtered {
                                                                let confirming = m.pending_uninstall_pkg.as_deref() == Some(pkg.as_str());
                                                                icons::split_row_id(
                                                                    ui,
                                                                    ("vm_app_row", &pkg),
                                                                    24.0,
                                                                    if confirming { 140.0 } else { 88.0 },
                                                                    |ui| {
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                egui::RichText::new(&pkg)
                                                                                    .font(font_mono(11.0))
                                                                                    .color(TEXT_PRIMARY),
                                                                            )
                                                                            .truncate(),
                                                                        )
                                                                        .on_hover_text(&pkg);
                                                                    },
                                                                    |ui| {
                                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                                        if confirming {
                                                                            if icons::macos_text_button(ui, "Xác nhận gỡ", 21.0, 10.5, true, 78.0)
                                                                                .clicked()
                                                                            {
                                                                                action_uninstall_pkg = Some(pkg.clone());
                                                                                m.pending_uninstall_pkg = None;
                                                                            }
                                                                            if icons::macos_text_button(ui, "Hủy", 21.0, 10.5, false, 44.0)
                                                                                .clicked()
                                                                            {
                                                                                m.pending_uninstall_pkg = None;
                                                                            }
                                                                        } else {
                                                                            if icons::icon_only_button(ui, Icon::Play, ACCENT_GREEN, 21.0, false, "Mở App")
                                                                                .clicked()
                                                                            {
                                                                                action_launch_pkg = Some(pkg.clone());
                                                                            }
                                                                            if icons::icon_only_button(ui, Icon::Power, ACCENT_ORANGE, 21.0, false, "Force Stop")
                                                                                .clicked()
                                                                            {
                                                                                action_stop_pkg = Some(pkg.clone());
                                                                            }
                                                                            if icons::icon_only_button(ui, Icon::Trash2, ACCENT_RED, 21.0, false, "Gỡ cài đặt")
                                                                                .clicked()
                                                                            {
                                                                                m.pending_uninstall_pkg = Some(pkg.clone());
                                                                            }
                                                                        }
                                                                    },
                                                                );
                                                            }
                                                        }
                                                    });
                                            });
                                    }
                                });
                        });
                    if close {
                        m.show_files_modal = false;
                        m.pending_uninstall_pkg = None;
                        esc_available = false;
                    }
                }

                // Clear local borrow before post-UI async work
                let _ = adb_opt;
            }

            if prefs_dirty {
                self.store.save_prefs(&self.prefs);
            }
            if reset_vm_dims_ctrl {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_reset_vm_display();
                    }
                }
            }
            if audio_cfg_dirty {
                self.sync_audio_config();
            } else if sync_delay_dirty {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_audio_sync_offset(self.prefs.audio_sync_delay_ms);
                    }
                }
            }
            if mic_toggle_dirty {
                self.sync_mic_capture();
            }
            if orient_dirty {
                if let Some(m) = &mut self.active {
                    m.last_fitted_aspect = 0.0;
                    m.last_sent_vm_dims = (0, 0);
                    if let Some(cc) = &m.ctrl {
                        cc.send_orientation(
                            self.prefs.orientation_mode as i32,
                            self.prefs.force_ignore_app_orient,
                        );
                    }
                }
            }
            if abr_dirty {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_receiver_status(
                            m.telemetry.loss_permille,
                            m.telemetry.fec_permille,
                            m.telemetry.jitter_ms.round().clamp(0.0, 65535.0) as u16,
                            m.rtt_ms,
                            0,
                            self.prefs.adaptive_bitrate,
                        );
                    }
                }
            }
            if bitrate_dirty {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_set_bitrate(self.prefs.bitrate_bps);
                    }
                }
            }
            if v7_prefs_dirty {
                self.v7_prefs.save_default();
            }
            if v7_codec_dirty || v7_thermal_dirty {
                self.sync_v7_control_policies();
                if v7_codec_dirty {
                    if let Some(m) = &self.active {
                        if let Some(cc) = &m.ctrl {
                            cc.send_request_idr();
                        }
                    }
                }
            }
            if let Some((active, pkg)) = action_virtual_disp {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_set_virtual_display(active, 1080, 1920, 420, pkg.as_deref());
                        cc.send_request_idr();
                    }
                }
            }
            if let Some(cam_mode) = action_camera_stream {
                if let Some(m) = &self.active {
                    if let Some(cc) = &m.ctrl {
                        cc.send_set_camera_stream(cam_mode, 1280, 720, 30);
                        cc.send_request_idr();
                    }
                }
            }
            if action_gamepad_reset {
                if let Some(m) = &mut self.active {
                    let evs = m.gamepad.reset_events();
                    if let Some(cc) = &m.ctrl {
                        for gev in evs {
                            cc.send_gamepad_event(gev);
                        }
                    }
                }
            }
            if let Some(enable) = action_toggle_mcast {
                self.toggle_session_multicast(enable);
            }

            let adb_handle = self.active.as_ref().and_then(|m| m.adb.clone());
            let dir_now = self
                .active
                .as_ref()
                .map(|m| m.current_dir.clone())
                .unwrap_or_else(|| "/sdcard/Download".to_string());
            if action_push_pick {
                if let (Some(adb), Some(path)) = (adb_handle.clone(), rfd::FileDialog::new().pick_file()) {
                    self.push_or_install_path_async(adb, path, dir_now.clone());
                }
            }
            if action_apk_pick {
                if let (Some(adb), Some(path)) = (
                    adb_handle.clone(),
                    rfd::FileDialog::new()
                        .add_filter("Android APK", &["apk"])
                        .pick_file(),
                ) {
                    self.push_or_install_path_async(adb, path, dir_now);
                }
            }
            if action_screenshot {
                if let Some(adb) = adb_handle.clone() {
                    self.capture_screenshot_async(adb);
                }
            }
            if action_load_apps {
                if let Some(adb) = adb_handle.clone() {
                    self.load_apps_async(adb);
                }
            }
            if let Some(dir) = action_reload_dir {
                if let Some(adb) = adb_handle.clone() {
                    self.fetch_dir_async(adb, dir);
                }
            }
            if let Some((rp, name)) = action_pull_file {
                if let Some(adb) = adb_handle.clone() {
                    self.pull_file_async(adb, rp, name);
                }
            }
            if let Some(pkg) = action_launch_pkg {
                if let Some(adb) = adb_handle.clone() {
                    let ev = Arc::clone(&self.events);
                    let ctx_c = ctx.clone();
                    std::thread::spawn(move || {
                        let msg = match adb.exec_shell(
                            &format!("monkey -p '{pkg}' -c android.intent.category.LAUNCHER 1"),
                            Duration::from_secs(4),
                        ) {
                            Ok(out) => {
                                let trimmed = out.trim();
                                if trimmed.contains("No activities found")
                                    || trimmed.to_ascii_lowercase().contains("error")
                                {
                                    format!("Không mở được {pkg}: {trimmed}")
                                } else {
                                    format!("Đã mở {pkg}")
                                }
                            }
                            Err(e) => format!("Lỗi mở {pkg}: {e}"),
                        };
                        ev.lock().unwrap().push_back(UiEvent::Status(msg));
                        ctx_c.request_repaint();
                    });
                }
            }
            if let Some(pkg) = action_stop_pkg {
                if let Some(adb) = adb_handle.clone() {
                    let ev = Arc::clone(&self.events);
                    let ctx_c = ctx.clone();
                    std::thread::spawn(move || {
                        let msg = match adb.exec_shell(&format!("am force-stop '{pkg}'"), Duration::from_secs(4)) {
                            Ok(_) => format!("Đã dừng {pkg}"),
                            Err(e) => format!("Lỗi dừng {pkg}: {e}"),
                        };
                        ev.lock().unwrap().push_back(UiEvent::Status(msg));
                        ctx_c.request_repaint();
                    });
                }
            }
            if let Some(pkg) = action_uninstall_pkg {
                if let Some(adb) = adb_handle {
                    let ev = Arc::clone(&self.events);
                    let ctx_c = ctx.clone();
                    std::thread::spawn(move || {
                        match adb.exec_shell(&format!("pm uninstall '{pkg}'"), Duration::from_secs(15)) {
                            Ok(out) => {
                                ev.lock()
                                    .unwrap()
                                    .push_back(UiEvent::Status(format!("Gỡ {pkg}: {}", out.trim())));
                                if let Ok(raw) = adb.exec_shell("pm list packages -3", Duration::from_secs(5)) {
                                    let mut pkgs: Vec<String> = raw
                                        .lines()
                                        .filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.trim().to_string()))
                                        .collect();
                                    pkgs.sort();
                                    ev.lock().unwrap().push_back(UiEvent::VmApps(pkgs));
                                }
                            }
                            Err(e) => {
                                ev.lock()
                                    .unwrap()
                                    .push_back(UiEvent::Status(format!("Lỗi gỡ {pkg}: {e}")));
                            }
                        }
                        ctx_c.request_repaint();
                    });
                }
            }
            if action_send_clip_img {
                self.send_clipboard_image_now(None);
            }
            if exit_mirror {
                self.handle_exit_mirror(ctx);
            }
        }

        // -------------------------------------------------------------------
        // B & C. Manual 6-Digit Pairing Sheet (render top check first for Esc consumption)
        // -------------------------------------------------------------------
        if self.show_manual_code_modal {
            let mut close = esc_available;
            let mut submit = false;
            let mw = (ctx.screen_rect().width() - 24.0).clamp(280.0, 340.0);
            egui::Area::new(egui::Id::new("manual_pair_code_sheet"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(mw);
                    ui.set_max_width(mw);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, ACCENT_BLUE))
                        .rounding(14.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::Key,
                                ACCENT_BLUE,
                                "Ghép nối bằng mã 6 chữ số",
                                &mut close,
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Chọn 'Ghép nối thiết bị bằng mã ghép nối' trên điện thoại rồi nhập mã 6 số (kèm IP:Cổng nếu mDNS chưa hiện):",
                                )
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("Mã 6 chữ số:").size(11.5).color(TEXT_PRIMARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.manual_pair_code)
                                    .hint_text("VD: 482910")
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("IP hoặc IP:Cổng (tuỳ chọn):").size(11.5).color(TEXT_PRIMARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.manual_pair_addr)
                                    .hint_text("VD: 192.168.1.50:37123")
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if icons::macos_text_button(ui, "Ghép nối ngay", 26.0, 12.0, true, 120.0).clicked() {
                                    submit = true;
                                }
                                if icons::macos_text_button(ui, "Hủy", 26.0, 12.0, false, 70.0).clicked() {
                                    close = true;
                                }
                            });
                        });
                });
            if submit {
                self.submit_manual_pair_code();
            }
            if close {
                self.show_manual_code_modal = false;
                esc_available = false;
            }
        }

        if self.show_qr_modal {
            let mut close = esc_available;
            let mut regen = false;
            let mut open_manual = false;
            let qrw = (ctx.screen_rect().width() - 24.0).clamp(300.0, 370.0);
            let qr_scroll_max = (ctx.screen_rect().height() - 96.0).max(200.0);
            egui::Area::new(egui::Id::new("qr_pairing_sheet"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(qrw);
                    ui.set_max_width(qrw);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(14.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::QrCode,
                                ACCENT_BLUE,
                                "Ghép nối Wireless Debugging QR",
                                &mut close,
                            );

                            egui::ScrollArea::vertical()
                                .id_salt("qr_modal_scroll")
                                .auto_shrink([false, true])
                                .max_height(qr_scroll_max)
                                .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Trên điện thoại: Tùy chọn nhà phát triển -> Gỡ lỗi qua Wi-Fi -> Ghép nối thiết bị bằng mã QR.",
                                )
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                            ui.add_space(10.0);

                            ui.vertical_centered(|ui| {
                                let n = self.qr_matrix.len();
                                let size = 260.0_f32.min(qrw - 48.0);
                                let (rect, _) =
                                    ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                                let painter = ui.painter();
                                painter.rect_filled(rect, 10.0, egui::Color32::WHITE);
                                if n > 0 {
                                    let pad = 14.0_f32;
                                    let cell = (size - pad * 2.0) / (n as f32);
                                    for (r, row) in self.qr_matrix.iter().enumerate() {
                                        for (c, &dark) in row.iter().enumerate() {
                                            if dark {
                                                let min = egui::pos2(
                                                    rect.min.x + pad + c as f32 * cell,
                                                    rect.min.y + pad + r as f32 * cell,
                                                );
                                                painter.rect_filled(
                                                    egui::Rect::from_min_size(
                                                        min,
                                                        egui::vec2(cell + 0.3, cell + 0.3),
                                                    ),
                                                    0.0,
                                                    egui::Color32::BLACK,
                                                );
                                            }
                                        }
                                    }
                                }
                            });

                            ui.add_space(10.0);
                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(8.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if self.qr_busy {
                                            ui.add(egui::Spinner::new().size(14.0).color(ACCENT_BLUE));
                                        } else if self.qr_paired_ok {
                                            icons::allocate_icon(ui, Icon::Check, 14.0, ACCENT_GREEN);
                                        } else {
                                            icons::allocate_icon(ui, Icon::Wifi, 14.0, TEXT_SECONDARY);
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&self.qr_status)
                                                    .size(11.5)
                                                    .color(if self.qr_paired_ok { ACCENT_GREEN } else { TEXT_PRIMARY }),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if icons::icon_small_button(ui, Icon::RefreshCw, TEXT_PRIMARY, "Tạo mã mới").clicked() {
                                    regen = true;
                                }
                                if icons::icon_small_button(ui, Icon::Key, ACCENT_BLUE, "Nhập mã 6 số").clicked() {
                                    open_manual = true;
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if icons::macos_text_button(ui, "Đóng", 24.0, 11.5, false, 64.0).clicked() {
                                        close = true;
                                    }
                                });
                            });
                            });
                        });
                });
            if regen {
                self.start_qr_pairing_session();
            }
            if open_manual {
                self.show_manual_code_modal = true;
            }
            if close {
                self.show_qr_modal = false;
                self.qr_poll_active.store(false, Ordering::SeqCst);
                esc_available = false;
            }
        }

        // -------------------------------------------------------------------
        // D. 4-Tab OEM Guide Sheet (matching Swift OEMGuidePopoverController)
        // -------------------------------------------------------------------
        if self.show_oem_guide {
            let mut close = esc_available;
            let oem_w = (ctx.screen_rect().width() - 24.0).clamp(320.0, 500.0);
            let oem_max_h = (ctx.screen_rect().height() - 96.0).max(180.0);
            egui::Area::new(egui::Id::new("oem_guide_sheet"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(oem_w);
                    ui.set_max_width(oem_w);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(14.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::BookOpen,
                                ACCENT_BLUE,
                                "Hướng dẫn nhanh OEM (Android 10–16)",
                                &mut close,
                            );

                            let tabs = [
                                (0usize, None, "Xiaomi"),
                                (1usize, None, "Oppo / OnePlus"),
                                (2usize, None, "Samsung"),
                                (3usize, None, "Android 14–16"),
                            ];
                            if let Some(t) = icons::draw_segmented_bar(ui, self.oem_tab, &tabs, 26.0, 11.5) {
                                self.oem_tab = t;
                            }
                            ui.add_space(8.0);
                            egui::ScrollArea::vertical()
                                .id_salt("oem_guide_scroll")
                                .auto_shrink([false, true])
                                .max_height(oem_max_h)
                                .show(ui, |ui| {
                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(9.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let (title, body) = match self.oem_tab {
                                        0 => (
                                            "Xiaomi / Redmi / POCO (MIUI / HyperOS)",
                                            "1. Bật 'USB debugging (Security settings)' để cho phép cảm ứng & bàn phím từ xa.\n\
                                             2. Nếu bị chặn cài APK hoặc tạo màn hình ảo, bật 'Install via USB' / tắt 'MIUI Optimization' (nếu có).\n\
                                             3. Cài đặt ứng dụng -> Omni Agent -> Bật Tự khởi chạy (Autostart) + Tiết kiệm pin: 'Không hạn chế' và khóa app trong Đa nhiệm.",
                                        ),
                                        1 => (
                                            "Oppo / Realme / OnePlus (ColorOS / OxygenOS)",
                                            "1. Vào Tùy chọn nhà phát triển -> cuối danh sách bật 'Disable Permission Monitoring'.\n\
                                             2. Bật Autostart & Cho phép chạy nền / gỡ tối ưu pin cho Omni Agent để giữ Continuity :5567, OTP & OmniDrop ổn định.",
                                        ),
                                        2 => (
                                            "Samsung (One UI)",
                                            "1. Cấp quyền Notification Access cho Omni Agent; vào Pin -> Ứng dụng không ngủ để giữ kết nối PXDR :5567.\n\
                                             2. Nếu dùng Mock GPS / chia sẻ vị trí, chọn Omni Agent trong 'Select mock location app'.",
                                        ),
                                        _ => (
                                            "Android 14 / 15 / 16 (Pixel & AOSP)",
                                            "1. Với APK cài ngoài: App Info -> nút ⋮ góc trên -> 'Allow restricted settings' trước khi bật Accessibility & Notification Listener.\n\
                                             2. Cấp quyền POST_NOTIFICATIONS và Wi-Fi LAN; bấm 'Quét QR' trên Omni-Cute để ghép nối không cần cáp.",
                                        ),
                                    };
                                    ui.label(
                                        egui::RichText::new(title)
                                            .font(font_semibold(13.0))
                                            .color(ACCENT_BLUE),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(body)
                                            .size(12.0)
                                            .color(TEXT_PRIMARY),
                                    );
                                });
                            });
                            ui.add_space(8.0);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icons::macos_text_button(ui, "Đóng", 24.0, 11.5, false, 70.0).clicked() {
                                    close = true;
                                }
                            });
                        });
                });
            if close {
                self.show_oem_guide = false;
                esc_available = false;
            }
        }

        // -------------------------------------------------------------------
        // D2. Headless / Zero-ADB Pixel Appliance Studio (v8.2)
        // -------------------------------------------------------------------
        if self.show_headless_modal {
            let mut close = esc_available;
            let scr = ctx.screen_rect();
            let mod_w = (scr.width() - 28.0).clamp(320.0, 560.0);
            let mod_h = (scr.height() - 36.0).clamp(280.0, 560.0);
            egui::Area::new(egui::Id::new("headless_appliance_modal"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(12.0)
                        .inner_margin(egui::Margin::same(12.0))
                        .shadow(egui::epaint::Shadow {
                            offset: egui::vec2(0.0, 8.0),
                            blur: 24.0,
                            spread: 0.0,
                            color: egui::Color32::from_black_alpha(150),
                        })
                        .show(ui, |ui| {
                            ui.set_width(mod_w - 24.0);
                            egui::ScrollArea::vertical()
                                .id_salt("headless_modal_scroll")
                                .max_height(mod_h - 24.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    let close_clicked = render_headless_appliance_body(
                                        ui,
                                        &mut self.v7_prefs,
                                        &mut self.gap_secrets,
                                        &mut self.headless_lens,
                                        &mut self.headless_torch,
                                        &mut self.headless_grant_pm,
                                        &mut self.headless_enable_dm,
                                        self.headless_busy,
                                        self.headless_health.as_ref(),
                                        &self.headless_files,
                                        self.headless_preview_tex.as_ref(),
                                        &self.headless_log,
                                        &self.events,
                                        &self.devices,
                                        ctx,
                                        &mut self.headless_busy,
                                    );
                                    if close_clicked {
                                        close = true;
                                    }
                                });
                        });
                });
            if close {
                self.show_headless_modal = false;
                esc_available = false;
            }
        }

        // -------------------------------------------------------------------
        // E. Add IP / Continuity Peer Unified Sheet
        // -------------------------------------------------------------------
        if self.show_peer_ip_modal || self.show_add_dialog {
            let mut close = esc_available;
            let mut connect_now = false;
            let add_w = (ctx.screen_rect().width() - 24.0).clamp(290.0, 370.0);
            egui::Area::new(egui::Id::new("add_ip_unified_sheet"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(add_w);
                    ui.set_max_width(add_w);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(14.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::Plus,
                                ACCENT_BLUE,
                                "Thêm IP LAN (ADB Wi-Fi & Continuity)",
                                &mut close,
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Nhập địa chỉ IP LAN (ví dụ 192.168.1.50 hoặc IP:cổng) để kết nối cả Continuity :5567 lẫn ADB :5555:",
                                )
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("IP hoặc IP:Cổng:").size(11.5).color(TEXT_PRIMARY));
                            let ip_buf = if self.show_add_dialog {
                                &mut self.add_ip
                            } else {
                                &mut self.manual_peer_ip
                            };
                            let ip_resp = ui.add(
                                egui::TextEdit::singleline(ip_buf)
                                    .hint_text("192.168.1.50:5555")
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("Tên gợi ý (tuỳ chọn):").size(11.5).color(TEXT_PRIMARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_name)
                                    .hint_text("Pixel 3 XL")
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("P2P Relay Server (tuỳ chọn):").size(11.5).color(TEXT_PRIMARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_relay_spec)
                                    .hint_text("relay://relay.example.com:5570/token")
                                    .desired_width(ui.available_width()),
                            );
                            if ip_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                connect_now = true;
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if icons::macos_text_button(ui, "Dò & Lưu", 26.0, 12.0, true, 96.0).clicked() {
                                    connect_now = true;
                                }
                                if icons::macos_text_button(ui, "Hủy", 26.0, 12.0, false, 68.0).clicked() {
                                    close = true;
                                }
                            });
                        });
                });
            if connect_now {
                let relay_trimmed = self.add_relay_spec.trim().to_string();
                if relay_trimmed.is_empty() {
                    self.v7_prefs.relay_target.clear();
                    self.v7_prefs.save_default();
                } else {
                    match RelayEndpoint::parse(&relay_trimmed) {
                        Ok(ep) => {
                            self.v7_prefs.relay_target = relay_trimmed.clone();
                            self.v7_prefs.save_default();
                            if let Some(m) = &self.active {
                                if let Some(cc) = &m.ctrl {
                                    let ip_be = parse_ipv4_be(&ep.host);
                                    if ip_be != 0 {
                                        cc.send_set_relay_target(ip_be, ep.port);
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            self.set_toast(format!("P2P Relay không hợp lệ: {err}"));
                        }
                    }
                }
                let raw = if self.show_add_dialog {
                    self.add_ip.trim().to_string()
                } else {
                    self.manual_peer_ip.trim().to_string()
                };
                let def_port = self.add_port.trim().parse::<u16>().unwrap_or(5555);
                let (ip, port) = split_host_port(&raw, def_port);
                let name_hint = self.add_name.trim().to_string();
                if !ip.is_empty() {
                    if let Some(cp) = &self.continuity {
                        cp.add_hint_ip(&ip);
                        cp.add_manual_peer(
                            format!("manual_{ip}"),
                            if name_hint.is_empty() { ip.clone() } else { name_hint.clone() },
                            "lan".into(),
                            ip.clone(),
                            CONTINUITY_DEFAULT_PORT,
                        );
                        cp.announce_now();
                    }
                    let ev = Arc::clone(&self.events);
                    let ctx_c = ctx.clone();
                    let ip_c = ip.clone();
                    std::thread::spawn(move || {
                        let st = DeviceStore::open_default();
                        match connect_wifi_preferred(&ip_c, port, Duration::from_secs(4), None) {
                            Ok(adb) => {
                                let props = adb
                                    .exec_shell(
                                        "getprop ro.product.model; echo '|'; getprop ro.build.version.release; echo '|'; getprop ro.serialno",
                                        Duration::from_secs(3),
                                    )
                                    .unwrap_or_default();
                                let parts: Vec<&str> = props.split('|').collect();
                                let model = parts.first().map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or(&ip_c);
                                let resolved_name = if name_hint.is_empty() {
                                    model.to_string()
                                } else {
                                    name_hint.clone()
                                };
                                let rel = parts.get(1).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("");
                                let ser = parts.get(2).map(|s| s.trim()).unwrap_or("");
                                st.upsert_device_with_serial(&resolved_name, &ip_c, port, rel, ser);
                                adb.close();
                                ev.lock().unwrap().push_back(UiEvent::Status(format!(
                                    "Đã thêm & kết nối {resolved_name} ({ip_c}:{port})"
                                )));
                            }
                            Err(_) => {
                                let saved_name = if name_hint.is_empty() {
                                    format!("Android ({ip_c})")
                                } else {
                                    name_hint
                                };
                                st.upsert_device(&saved_name, &ip_c, port, "");
                                ev.lock().unwrap().push_back(UiEvent::Status(format!(
                                    "Đã thêm Continuity peer {ip_c} (ADB :{port} chưa phản hồi)"
                                )));
                            }
                        }
                        let devs = st.load_devices();
                        let usbs = pixel_core::adb_usb::list_usb_devices().unwrap_or_default();
                        let lip = pixel_core::discovery::local_ipv4_for_target(&ip_c);
                        ev.lock().unwrap().push_back(UiEvent::DevicesRefreshed(devs, usbs, lip));
                        ctx_c.request_repaint();
                    });
                    self.set_toast(format!("Đang dò OmniDrop & ADB tại {ip}:{port}..."));
                    self.show_peer_ip_modal = false;
                    self.show_add_dialog = false;
                }
            }
            if close {
                self.show_peer_ip_modal = false;
                self.show_add_dialog = false;
                esc_available = false;
            }
        }

        // -------------------------------------------------------------------
        // F. Dashboard Advanced Quality, Multicast & GPU Sheet
        // -------------------------------------------------------------------
        if self.show_advanced_settings && self.active.is_none() {
            let mut close = esc_available;
            let mut changed = false;
            let adv_w = (ctx.screen_rect().width() - 24.0).clamp(300.0, 450.0);
            let adv_max_h = (ctx.screen_rect().height() - 96.0).max(180.0);
            egui::Area::new(egui::Id::new("dash_advanced_sheet"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(adv_w);
                    ui.set_max_width(adv_w);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(14.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::Sliders,
                                ACCENT_BLUE,
                                "Chất lượng hình ảnh, Multicast & GPU",
                                &mut close,
                            );
                            egui::ScrollArea::vertical()
                                .id_salt("dash_adv_scroll")
                                .auto_shrink([false, true])
                                .max_height(adv_max_h)
                                .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;

                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(9.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("Độ phân giải tối đa & Bitrate:")
                                            .font(font_semibold(12.0))
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        for (ms, lbl) in [
                                            (0, "Native"),
                                            (1920, "1920p"),
                                            (1440, "1440p"),
                                            (1080, "1080p"),
                                        ] {
                                            if draw_compact_pill(ui, self.prefs.max_size == ms, lbl) {
                                                self.prefs.max_size = ms;
                                                changed = true;
                                            }
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        for (bps, lbl) in [
                                            (4_000_000, "4M"),
                                            (8_000_000, "8M"),
                                            (12_000_000, "12M"),
                                            (16_000_000, "16M"),
                                            (24_000_000, "24M"),
                                            (28_000_000, "28M"),
                                        ] {
                                            if draw_compact_pill(ui, self.prefs.bitrate_bps == bps, lbl) {
                                                self.prefs.bitrate_bps = bps;
                                                changed = true;
                                            }
                                        }
                                    });
                                    changed |= icons::macos_checkbox(
                                        ui,
                                        &mut self.prefs.fit_vm_display,
                                        "Khớp độ phân giải máy ảo theo cửa sổ desktop",
                                    );
                                });

                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(9.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("Multicast LAN Endpoint:")
                                            .font(font_semibold(12.0))
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("Group:").size(11.5).color(TEXT_SECONDARY));
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut self.prefs.multicast_group)
                                                    .desired_width(120.0),
                                            )
                                            .changed()
                                        {
                                            changed = true;
                                        }
                                        ui.label("V:");
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut self.mcast_vid_port_edit)
                                                    .desired_width(54.0),
                                            )
                                            .changed()
                                        {
                                            if let Ok(p) = self.mcast_vid_port_edit.trim().parse::<u16>() {
                                                if p > 0 {
                                                    self.prefs.multicast_video_port = p;
                                                    changed = true;
                                                }
                                            }
                                        }
                                        ui.label("A:");
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut self.mcast_aud_port_edit)
                                                    .desired_width(54.0),
                                            )
                                            .changed()
                                        {
                                            if let Ok(p) = self.mcast_aud_port_edit.trim().parse::<u16>() {
                                                if p > 0 {
                                                    self.prefs.multicast_audio_port = p;
                                                    changed = true;
                                                }
                                            }
                                        }
                                    });
                                    let (g, vp, ap) = normalized_multicast_endpoint(&self.prefs);
                                    ui.label(
                                        egui::RichText::new(format!("Đang cấu hình: {g}:{vp}/{ap}"))
                                            .size(10.5)
                                            .color(TEXT_TERTIARY),
                                    );
                                });

                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(9.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        egui::RichText::new("Tăng tốc phần cứng & GPU:")
                                            .font(font_semibold(12.0))
                                            .color(TEXT_PRIMARY),
                                    );
                                    let cur_pref = GpuPreference::from_str_pref(&self.prefs.gpu_preference);
                                    ui.horizontal_wrapped(|ui| {
                                        for pref in [
                                            GpuPreference::Auto,
                                            GpuPreference::Discrete,
                                            GpuPreference::Integrated,
                                            GpuPreference::CpuOnly,
                                        ] {
                                            if icons::macos_text_button(
                                                ui,
                                                pref.label_vi(),
                                                23.0,
                                                11.0,
                                                cur_pref == pref,
                                                72.0,
                                            )
                                            .clicked()
                                            {
                                                self.prefs.gpu_preference = pref.as_str().to_string();
                                                changed = true;
                                                self.set_toast(format!(
                                                    "Đã chọn GPU: {} (khởi động lại app để đổi adapter wgpu)",
                                                    pref.label_vi()
                                                ));
                                            }
                                        }
                                    });
                                    if !self.gpu_adapters.is_empty() {
                                        let summary: Vec<String> = self
                                            .gpu_adapters
                                            .iter()
                                            .map(|g| {
                                                let kind = if g.is_discrete {
                                                    "dGPU"
                                                } else if g.is_integrated {
                                                    "iGPU"
                                                } else {
                                                    &g.device_type
                                                };
                                                format!("{} [{} • {}]", g.name, kind, g.backend)
                                            })
                                            .collect();
                                        ui.label(
                                            egui::RichText::new(format!("GPU phát hiện: {}", summary.join(" | ")))
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                    }
                                });
                            });
                        });
                });
            if changed {
                self.store.save_prefs(&self.prefs);
            }
            if close {
                self.show_advanced_settings = false;
                esc_available = false;
            }
        }

        // -------------------------------------------------------------------
        // G. Notification Hub Sheet (Dark Graphite, zero raw Window chrome)
        // -------------------------------------------------------------------
        if self.show_notif_hub {
            let mut copy_otp_val: Option<String> = None;
            let mut open_notif: Option<NotificationPayload> = None;
            let mut dismiss_key: Option<String> = None;
            let mut dismiss_empty_idx: Option<usize> = None;
            let mut reply_submit: Option<(String, String)> = None;
            let mut clear_all = false;
            let mut prefs_dirty = false;
            let mut close = esc_available;

            let y_off = if self.active.is_some() { 38.0 } else { 36.0 };
            let hub_w = (ctx.screen_rect().width() - 20.0).clamp(280.0, 368.0);
            let hub_list_max = (ctx.screen_rect().height() - 160.0).clamp(140.0, 360.0);
            egui::Area::new(egui::Id::new("notif_hub_popover"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, y_off))
                .show(ctx, |ui| {
                    ui.set_width(hub_w);
                    ui.set_max_width(hub_w);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(14.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            draw_graphite_card_header(
                                ui,
                                Icon::Bell,
                                ACCENT_BLUE,
                                "Trung tâm thông báo Android",
                                &mut close,
                            );

                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                                if icons::icon_checkbox(
                                    ui,
                                    &mut self.prefs.auto_copy_otp,
                                    Icon::Key,
                                    ACCENT_ORANGE,
                                    "Tự copy OTP",
                                ) {
                                    prefs_dirty = true;
                                }
                                if icons::icon_checkbox(
                                    ui,
                                    &mut self.prefs.native_notifications,
                                    Icon::Bell,
                                    ACCENT_BLUE,
                                    "Thông báo OS",
                                ) {
                                    prefs_dirty = true;
                                }
                                if !self.notifications.is_empty()
                                    && icons::macos_text_button(ui, "Xóa hết", 21.0, 10.5, false, 58.0)
                                        .clicked()
                                {
                                    clear_all = true;
                                }
                            });
                            ui.add_space(6.0);

                            if self.notifications.is_empty() {
                                egui::Frame::none()
                                    .fill(BG_WELL)
                                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(9.0)
                                    .inner_margin(16.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.vertical_centered(|ui| {
                                            icons::allocate_icon(ui, Icon::BellOff, 24.0, TEXT_TERTIARY);
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new("Chưa có thông báo nào từ OmniAgent.")
                                                    .size(11.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                        });
                                    });
                            } else {
                                egui::ScrollArea::vertical()
                                    .id_salt("notif_hub_list_scroll")
                                    .auto_shrink([false, true])
                                    .min_scrolled_height(120.0)
                                    .max_height(hub_list_max)
                                    .show(ui, |ui| {
                                    for (idx, n) in self.notifications.iter_mut().enumerate() {
                                        let mut drop_empty = false;
                                        render_notif_card_graphite(
                                            ui,
                                            n,
                                            false,
                                            &mut copy_otp_val,
                                            &mut open_notif,
                                            &mut dismiss_key,
                                            &mut drop_empty,
                                            &mut reply_submit,
                                        );
                                        if drop_empty {
                                            dismiss_empty_idx = Some(idx);
                                        }
                                        ui.add_space(6.0);
                                    }
                                });
                            }
                        });
                });

            if close {
                self.show_notif_hub = false;
                esc_available = false;
            }
            if prefs_dirty {
                self.store.save_prefs(&self.prefs);
            }
            if clear_all {
                self.clear_all_mirrored_notifs();
            } else if let Some(idx) = dismiss_empty_idx {
                self.remove_notif_at(idx);
            }
            if let Some(otp) = copy_otp_val {
                self.last_synced_clip = otp.clone();
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(otp.clone());
                }
                self.refresh_pb_change_count();
                self.set_toast(format!("Đã copy OTP: {otp}"));
            }
            if let Some((key, txt)) = reply_submit {
                self.send_reply_for_notif(&key, &txt);
            }
            if let Some(key) = dismiss_key {
                self.dismiss_mirrored_notif(&key);
            }
            if let Some(payload) = open_notif {
                self.open_app_from_notif(payload, ctx);
            }
        }

        // -------------------------------------------------------------------
        // H. Floating Notification Banners (top-right, max 2, hover pauses timer)
        // -------------------------------------------------------------------
        let has_banner = !self.show_notif_hub
            && self.notifications.iter().any(|n| {
                !n.banner_dismissed
                    && (n.reply_open || n.received_at.elapsed() < Duration::from_secs(12))
            });
        if has_banner {
            let mut copy_otp_val: Option<String> = None;
            let mut open_notif: Option<NotificationPayload> = None;
            let mut dismiss_key: Option<String> = None;
            let mut dismiss_empty_idx: Option<usize> = None;
            let mut reply_submit: Option<(String, String)> = None;
            let y_off = if self.active.is_some() { 42.0 } else { 36.0 };
            let banner_w = (ctx.screen_rect().width() - 20.0).clamp(240.0, 336.0);
            egui::Area::new(egui::Id::new("notif_floating_banners"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, y_off))
                .show(ctx, |ui| {
                    ui.set_width(banner_w);
                    ui.set_max_width(banner_w);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    let mut shown = 0usize;
                    for (idx, n) in self.notifications.iter_mut().enumerate() {
                        if n.banner_dismissed
                            || (!n.reply_open && n.received_at.elapsed() >= Duration::from_secs(12))
                        {
                            continue;
                        }
                        let mut drop_empty = false;
                        render_notif_card_graphite(
                            ui,
                            n,
                            true,
                            &mut copy_otp_val,
                            &mut open_notif,
                            &mut dismiss_key,
                            &mut drop_empty,
                            &mut reply_submit,
                        );
                        if drop_empty {
                            dismiss_empty_idx = Some(idx);
                        }
                        ui.add_space(6.0);
                        shown += 1;
                        if shown >= 2 {
                            break;
                        }
                    }
                });
            if let Some(idx) = dismiss_empty_idx {
                self.remove_notif_at(idx);
            }
            if let Some(otp) = copy_otp_val {
                self.last_synced_clip = otp.clone();
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(otp.clone());
                }
                self.refresh_pb_change_count();
                self.set_toast(format!("Đã copy OTP: {otp}"));
            }
            if let Some((key, txt)) = reply_submit {
                self.send_reply_for_notif(&key, &txt);
            }
            if let Some(key) = dismiss_key {
                self.dismiss_mirrored_notif(&key);
            }
            if let Some(payload) = open_notif {
                self.open_app_from_notif(payload, ctx);
            }
        }

        // -------------------------------------------------------------------
        // I. Recent OmniDrop Floating Card during Active Mirror
        // -------------------------------------------------------------------
        if self.active.is_some() {
            if let Some(card) = self.omnidrop_cards.front_mut() {
                if card.received_at.elapsed() < Duration::from_secs(10) {
                    let mut close_card = false;
                    let mut copied_url = None;
                    let card_w = (ctx.screen_rect().width() - 24.0).clamp(240.0, 320.0);
                    egui::Area::new(egui::Id::new("omnidrop_mirror_card"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -16.0))
                        .show(ctx, |ui| {
                            ui.set_width(card_w);
                            ui.set_max_width(card_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(12.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_max_width(card_w - 20.0);
                                    let thumb_id = match &card.kind {
                                        OmniDropKind::File { thumb: Some(tex), .. }
                                        | OmniDropKind::ImageClip { thumb: Some(tex), .. } => Some(tex.id()),
                                        _ => None,
                                    };
                                    icons::split_row_id(
                                        ui,
                                        "omnidrop_mirror_hdr",
                                        24.0,
                                        24.0,
                                        |ui| {
                                            match &card.kind {
                                                OmniDropKind::File { path, size, .. } => {
                                                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
                                                    let sz_s = format_byte_size(*size);
                                                    icons::icon_label_truncated(
                                                        ui,
                                                        Icon::File,
                                                        ACCENT_BLUE,
                                                        14.0,
                                                        &format!("{name} ({sz_s})"),
                                                        TEXT_PRIMARY,
                                                        12.0,
                                                    );
                                                }
                                                OmniDropKind::ImageClip { width, height, .. } => {
                                                    icons::icon_label_truncated(
                                                        ui,
                                                        Icon::Image,
                                                        ACCENT_BLUE,
                                                        14.0,
                                                        &format!("Ảnh Clip ({width}×{height})"),
                                                        TEXT_PRIMARY,
                                                        12.0,
                                                    );
                                                }
                                                OmniDropKind::Url { title, .. } => {
                                                    let ttl = if title.is_empty() { "Liên kết OmniDrop" } else { title.as_str() };
                                                    icons::icon_label_truncated(
                                                        ui,
                                                        Icon::Link,
                                                        ACCENT_BLUE,
                                                        14.0,
                                                        ttl,
                                                        TEXT_PRIMARY,
                                                        12.0,
                                                    );
                                                }
                                            }
                                        },
                                        |ui| {
                                            if icons::icon_only_button(ui, Icon::X, TEXT_SECONDARY, 20.0, false, "Đóng").clicked() {
                                                close_card = true;
                                            }
                                        },
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if let Some(tid) = thumb_id {
                                            ui.image((tid, egui::vec2(32.0, 32.0)));
                                        }
                                        ui.vertical(|ui| {
                                            match &mut card.kind {
                                                OmniDropKind::File { path, .. } => {
                                                    ui.horizontal(|ui| {
                                                        if icons::macos_text_button(ui, "Mở ngay", 21.0, 10.5, false, 58.0).clicked() {
                                                            notifications::open_file(path);
                                                        }
                                                        if icons::macos_text_button(ui, "Thư mục", 21.0, 10.5, false, 58.0).clicked() {
                                                            notifications::reveal_in_file_manager(path);
                                                        }
                                                    });
                                                }
                                                OmniDropKind::ImageClip { png_bytes, saved_path, .. } => {
                                                    ui.horizontal(|ui| {
                                                        if icons::macos_text_button(ui, "Mở ngay", 21.0, 10.5, false, 58.0).clicked() {
                                                            if let Some(ref p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                                notifications::open_file(p);
                                                            }
                                                        }
                                                        if icons::macos_text_button(ui, "Thư mục", 21.0, 10.5, false, 58.0).clicked() {
                                                            if let Some(ref p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                                notifications::reveal_in_file_manager(p);
                                                            }
                                                        }
                                                    });
                                                }
                                                OmniDropKind::Url { url, .. } => {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(url.as_str())
                                                                .size(10.5)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .wrap(),
                                                    );
                                                    ui.horizontal(|ui| {
                                                        if icons::macos_text_button(ui, "Mở URL", 21.0, 10.5, true, 56.0).clicked() {
                                                            notifications::open_url(url);
                                                        }
                                                        if icons::macos_text_button(ui, "Copy", 21.0, 10.5, false, 48.0).clicked() {
                                                            copied_url = Some(url.clone());
                                                        }
                                                    });
                                                }
                                            }
                                        });
                                    });
                                });
                        });
                    if let Some(url) = copied_url {
                        if let Some(cb) = &mut self.clipboard {
                            let _ = cb.set_text(url.clone());
                        }
                        self.last_synced_clip = url;
                        self.refresh_pb_change_count();
                        self.set_toast("Đã copy URL");
                    }
                    if close_card {
                        self.pop_front_omnidrop_card();
                    }
                }
            }
        }

        // -------------------------------------------------------------------
        // I2. GraphProtocol AI Agent (GAP v7.0) Modal
        // -------------------------------------------------------------------
        #[cfg(feature = "gap-agent")]
        if self.show_gap_modal && self.active.is_some() {
            let mut close = esc_available;
            let mut copy_toast: Option<String> = None;
            let mut action_toast: Option<String> = None;
            let mut v7_changed = false;
            let mut secrets_changed = false;
            let _modal_rect = render_gap_agent_modal(
                ctx,
                &mut self.v7_prefs,
                &mut self.gap_secrets,
                &mut self.gap_host,
                &mut self.gap_prompt_draft,
                &mut self.gap_split_ratio,
                &mut self.gap_console_expanded,
                &mut close,
                &mut copy_toast,
                &mut action_toast,
                &mut v7_changed,
                &mut secrets_changed,
            );
            if let Some(msg) = action_toast {
                self.set_toast(msg);
            }
            if let Some(txt) = copy_toast {
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(txt.clone());
                }
                if txt.chars().count() > 64 || txt.contains('\n') {
                    self.set_toast("Đã copy log GAP vào Clipboard");
                } else {
                    self.set_toast(format!("Đã copy: {txt}"));
                }
            }
            if v7_changed {
                self.v7_prefs.save_default();
            }
            if secrets_changed {
                self.gap_secrets.save_default();
            }
            if close {
                self.show_gap_modal = false;
                esc_available = false;
            }
        }
        let _ = esc_available;

        // -------------------------------------------------------------------
        // J. Toast Overlay
        // -------------------------------------------------------------------
        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(4) {
                let y_off = if self.active.is_some() { -18.0 } else { -14.0 };
                let max_w = (ctx.screen_rect().width() - 32.0).clamp(200.0, 420.0);
                egui::Area::new(egui::Id::new("toast_overlay"))
                    .constrain(true)
                    .order(egui::Order::Tooltip)
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, y_off))
                    .show(ctx, |ui| {
                        ui.set_max_width(max_w);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(38, 39, 44, 244))
                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .rounding(10.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 8.0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(msg).color(TEXT_PRIMARY).size(12.0),
                                    )
                                    .wrap(),
                                );
                            });
                    });
            } else {
                self.toast = None;
            }
        }
    }
}

struct MirrorSettingsStatsView<'a> {
    video_w: i32,
    video_h: i32,
    decoder_label: &'a str,
    active_gpu_label: &'a str,
    watch_only: bool,
    mode: ConnectionMode,
    active_video_codec: VideoCodec,
    transport_stats: TransportStats,
    telemetry: VideoTelemetry,
    rtt_ms: u16,
    device_health: Option<DeviceHealth>,
    abr_enabled_atomic: &'a std::sync::atomic::AtomicBool,
    current_dir: &'a str,
}

struct MirrorSettingsMutView<'a> {
    pixel_screen_on: &'a mut bool,
    last_fitted_aspect: &'a mut f32,
    last_sent_vm_dims: &'a mut (i32, i32),
    virtual_display_active: &'a mut bool,
    active_camera_mode: &'a mut u8,
    gamepad_active: &'a mut bool,
    multicast_active_local: bool,
    quick_text_draft: &'a mut String,
}

#[derive(Default)]
struct MirrorSettingsPopoverOut {
    prefs_dirty: bool,
    bitrate_dirty: bool,
    abr_dirty: bool,
    reset_vm_dims_ctrl: bool,
    v7_prefs_dirty: bool,
    v7_codec_dirty: bool,
    v7_thermal_dirty: bool,
    screen_power_cmd: Option<bool>,
    commit_text_cmd: Option<String>,
    action_virtual_disp: Option<(bool, Option<String>)>,
    action_camera_stream: Option<u8>,
    action_gamepad_reset: bool,
    action_toggle_mcast: Option<bool>,
    open_files_modal: bool,
    action_reload_dir: Option<String>,
    action_load_apps: bool,
    action_screenshot: bool,
    action_send_clip_img: bool,
    action_push_pick: bool,
    exit_mirror: bool,
}

fn render_mirror_settings_popover(
    ctx: &egui::Context,
    prefs: &mut StreamPrefs,
    v7_prefs: &mut crate::v7_prefs::V7Prefs,
    stats: &MirrorSettingsStatsView<'_>,
    state: &mut MirrorSettingsMutView<'_>,
    close: &mut bool,
) -> (egui::Rect, MirrorSettingsPopoverOut) {
    let mut out = MirrorSettingsPopoverOut::default();
    let mut pop_rect = egui::Rect::NOTHING;
    let pop_w = (ctx.screen_rect().width() - 20.0).clamp(260.0, 356.0);
    egui::Area::new(egui::Id::new("mirror_settings_popover"))
        .constrain(true)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 38.0))
        .show(ctx, |ui| {
            ui.set_width(pop_w);
            ui.set_max_width(pop_w);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            let card_resp = egui::Frame::none()
                .fill(BG_CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                .rounding(12.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_max_width(pop_w - 24.0);
                    draw_graphite_card_header(
                        ui,
                        Icon::Settings,
                        ACCENT_BLUE,
                        "Cài đặt, Chất lượng & Sức khỏe",
                        close,
                    );

                    let max_sh = (ctx.screen_rect().height() - 104.0).clamp(160.0, 520.0);
                    egui::ScrollArea::vertical()
                        .id_salt("mirror_settings_scroll")
                        .auto_shrink([false, true])
                        .max_height(max_sh)
                        .show(ui, |ui| {
                            ui.set_max_width(pop_w - 28.0);
                            ui.spacing_mut().item_spacing.y = 6.0;

                            // Telemetry + Aeron v5.0 Card
                            egui::Frame::none()
                                .fill(BG_WELL)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(9.0)
                                .inner_margin(9.0)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    icons::icon_label(
                                        ui,
                                        Icon::Activity,
                                        ACCENT_GREEN,
                                        egui::RichText::new(format!(
                                            "{}×{} • {}",
                                            stats.video_w,
                                            stats.video_h,
                                            stats.decoder_label,
                                        ))
                                        .font(font_mono(11.0))
                                        .color(TEXT_PRIMARY),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(stats.active_gpu_label)
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .wrap(),
                                    );
                                    let abr_mbps = if stats.transport_stats.applied_bitrate_kbps > 0 {
                                        stats.transport_stats.applied_bitrate_kbps as f32 / 1000.0
                                    } else {
                                        prefs.bitrate_bps as f32 / 1_000_000.0
                                    };
                                    let zc_txt = if is_zero_copy_metal_active() {
                                        "Zero-Copy IOSurface->Metal"
                                    } else {
                                        "GPU YUV Upload"
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "{} • {zc_txt} • RS-FEC +{}",
                                                video_codec_label(stats.active_video_codec),
                                                stats.telemetry.rs_fec_recovered
                                            ))
                                            .size(10.5)
                                            .color(if is_zero_copy_metal_active() {
                                                ACCENT_GREEN
                                            } else {
                                                ACCENT_BLUE
                                            }),
                                        )
                                        .wrap(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "ABR: {abr_mbps:.2} Mbps • FEC: {} • VRR: {} • Thermal: {} • Pacing: {} µs",
                                                stats.transport_stats.fec_label(),
                                                if stats.transport_stats.vrr_idle {
                                                    "Idle"
                                                } else if v7_prefs.vrr_idle_enabled {
                                                    "On"
                                                } else {
                                                    "Off"
                                                },
                                                if stats.transport_stats.thermal_throttled {
                                                    "Throttled"
                                                } else {
                                                    "OK"
                                                },
                                                stats.transport_stats.pacing_us_per_pkt
                                            ))
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                        )
                                        .wrap(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "NAK gửi: {} • NAK cứu: {} (Retx: {}) • Jitter: {:.1} ms • RTT: {} ms",
                                                stats.telemetry.nack_sent,
                                                stats.telemetry.nack_recovered,
                                                stats.transport_stats.nack_retransmits_total,
                                                stats.telemetry.jitter_ms,
                                                stats.rtt_ms
                                            ))
                                            .size(10.5)
                                            .color(ACCENT_GREEN),
                                        )
                                        .wrap(),
                                    );
                                });

                            // Device Health Card
                            if let Some(dh) = stats.device_health {
                                egui::Frame::none()
                                    .fill(BG_WELL)
                                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(9.0)
                                    .inner_margin(9.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        let chg = if dh.charging { " (Đang sạc)" } else { "" };
                                        icons::icon_label(
                                            ui,
                                            if dh.charging { Icon::BatteryCharging } else { Icon::Battery },
                                            if dh.battery_pct <= 15 { ACCENT_RED } else { ACCENT_GREEN },
                                            egui::RichText::new(format!(
                                                "Pin {}%{chg} • Nhiệt {:.1}°C • RAM trống {} MB",
                                                dh.battery_pct,
                                                dh.temp_celsius(),
                                                dh.free_ram_mb
                                            ))
                                            .size(11.5)
                                            .color(TEXT_PRIMARY),
                                        );
                                        icons::icon_label(
                                            ui,
                                            Icon::Signal,
                                            ACCENT_BLUE,
                                            egui::RichText::new(format!(
                                                "Wi-Fi {} dBm ({}/4) • Android SDK {}",
                                                dh.wifi_rssi,
                                                dh.wifi_signal_level,
                                                dh.android_sdk
                                            ))
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                        );
                                    });
                            }

                            // Bitrate & Display Presets
                            if !stats.watch_only {
                                egui::Frame::none()
                                    .fill(BG_WELL)
                                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(9.0)
                                    .inner_margin(9.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("Bitrate (áp dụng nhanh):")
                                                .font(font_semibold(11.5))
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.horizontal_wrapped(|ui| {
                                            for (bps, lbl) in [
                                                (6_000_000, "6M"),
                                                (12_000_000, "12M"),
                                                (16_000_000, "16M"),
                                                (24_000_000, "24M"),
                                                (28_000_000, "28M"),
                                            ] {
                                                if draw_compact_pill(ui, prefs.bitrate_bps == bps, lbl) {
                                                    prefs.bitrate_bps = bps;
                                                    out.prefs_dirty = true;
                                                    out.bitrate_dirty = true;
                                                }
                                            }
                                        });
                                        ui.add_space(4.0);
                                        if icons::macos_checkbox(
                                            ui,
                                            &mut prefs.fit_vm_display,
                                            "Khớp độ phân giải VM theo cửa sổ này",
                                        ) {
                                            out.prefs_dirty = true;
                                            *state.last_fitted_aspect = 0.0;
                                            if !prefs.fit_vm_display {
                                                *state.last_sent_vm_dims = (0, 0);
                                                out.reset_vm_dims_ctrl = true;
                                            }
                                        }
                                        if icons::macos_checkbox(
                                            ui,
                                            &mut prefs.adaptive_bitrate,
                                            "Aeron ABR/FEC tự động theo Wi-Fi",
                                        ) {
                                            stats.abr_enabled_atomic.store(prefs.adaptive_bitrate, Ordering::Relaxed);
                                            out.prefs_dirty = true;
                                            out.abr_dirty = true;
                                        }
                                        if icons::macos_checkbox(
                                            ui,
                                            state.pixel_screen_on,
                                            "Bật màn hình vật lý trên Pixel",
                                        ) {
                                            out.screen_power_cmd = Some(*state.pixel_screen_on);
                                        }
                                    });

                                // v7.0 Studio Engine: Codec, RS-FEC, VRR, Thermal Cap, App Stream, Camera & Gamepad
                                egui::Frame::none()
                                    .fill(BG_WELL)
                                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(9.0)
                                    .inner_margin(9.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        icons::icon_label(
                                            ui,
                                            Icon::Cpu,
                                            ACCENT_BLUE,
                                            egui::RichText::new("Omni-Cute v8.0 Codec, VRR & App Stream:")
                                                .font(font_semibold(11.5))
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            for (cid, lbl) in [
                                                (VIDEO_CODEC_AUTO as u8, "Auto HEVC"),
                                                (VIDEO_CODEC_H264 as u8, "H.264"),
                                                (VIDEO_CODEC_HEVC as u8, "HEVC"),
                                                (VIDEO_CODEC_AV1 as u8, "AV1"),
                                            ] {
                                                if draw_compact_pill(ui, v7_prefs.video_codec_mode == cid, lbl) {
                                                    v7_prefs.video_codec_mode = cid;
                                                    out.v7_prefs_dirty = true;
                                                    out.v7_codec_dirty = true;
                                                }
                                            }
                                        });
                                        if icons::macos_checkbox(
                                            ui,
                                            &mut v7_prefs.rs_fec_enabled,
                                            "RS-FEC (Reed-Solomon chống mất gói Wi-Fi)",
                                        ) {
                                            out.v7_prefs_dirty = true;
                                            out.v7_codec_dirty = true;
                                        }
                                        if icons::macos_checkbox(
                                            ui,
                                            &mut v7_prefs.vrr_idle_enabled,
                                            "Idle-Zero VRR (giảm FPS & pin khi màn hình tĩnh)",
                                        ) {
                                            out.v7_prefs_dirty = true;
                                            out.v7_thermal_dirty = true;
                                            out.v7_codec_dirty = true;
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(egui::RichText::new("Giới hạn nhiệt:").size(11.0).color(TEXT_SECONDARY));
                                            for (cap, lbl) in [
                                                (0u16, "Off"),
                                                (380u16, "38C"),
                                                (400u16, "40C"),
                                                (420u16, "42C"),
                                            ] {
                                                if draw_compact_pill(ui, v7_prefs.thermal_cap_tenths_c == cap, lbl) {
                                                    v7_prefs.thermal_cap_tenths_c = cap;
                                                    out.v7_prefs_dirty = true;
                                                    out.v7_thermal_dirty = true;
                                                }
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::TextEdit::singleline(&mut v7_prefs.virtual_display_pkg)
                                                .hint_text("App package (VD: com.android.chrome)")
                                                .desired_width(ui.available_width()),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            if icons::icon_small_button(ui, Icon::Monitor, ACCENT_BLUE, "App Display").clicked() {
                                                let pkg = v7_prefs.virtual_display_pkg.trim().to_string();
                                                *state.virtual_display_active = true;
                                                out.v7_prefs_dirty = true;
                                                out.action_virtual_disp = Some((
                                                    true,
                                                    if pkg.is_empty() { None } else { Some(pkg) },
                                                ));
                                            }
                                            if icons::macos_text_button(ui, "Màn 0", 22.0, 10.5, !*state.virtual_display_active, 52.0).clicked() {
                                                *state.virtual_display_active = false;
                                                out.action_virtual_disp = Some((false, None));
                                            }
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            icons::allocate_icon(ui, Icon::Video, 13.0, ACCENT_BLUE);
                                            ui.label(egui::RichText::new("Virtual Webcam:").size(11.0).color(TEXT_SECONDARY));
                                            for (mode, lbl) in [
                                                (CAMERA_STREAM_SCREEN as u8, "Màn hình"),
                                                (CAMERA_STREAM_REAR as u8, "Cam Sau"),
                                                (CAMERA_STREAM_FRONT as u8, "Cam Trước"),
                                            ] {
                                                if draw_compact_pill(ui, *state.active_camera_mode == mode, lbl) {
                                                    *state.active_camera_mode = mode;
                                                    v7_prefs.virtual_camera_mode = mode;
                                                    out.v7_prefs_dirty = true;
                                                    out.action_camera_stream = Some(mode);
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            icons::allocate_icon(ui, Icon::Gamepad, 13.0, if *state.gamepad_active { ACCENT_GREEN } else { TEXT_SECONDARY });
                                            if icons::macos_checkbox(
                                                ui,
                                                state.gamepad_active,
                                                "Gamepad (WASD/Arrows/J-K-U-I)",
                                            ) {
                                                v7_prefs.gamepad_enabled = *state.gamepad_active;
                                                out.v7_prefs_dirty = true;
                                                if !*state.gamepad_active {
                                                    out.action_gamepad_reset = true;
                                                }
                                            }
                                        });
                                    });

                                if stats.mode == ConnectionMode::WifiSmooth {
                                    let next_mcast = !state.multicast_active_local;
                                    let mcast_lbl = if state.multicast_active_local {
                                        "Tắt phát Multicast 1→N"
                                    } else {
                                        "Bật phát Multicast 1→N"
                                    };
                                    if icons::icon_text_button(
                                        ui,
                                        Icon::Radio,
                                        if state.multicast_active_local {
                                            egui::Color32::WHITE
                                        } else {
                                            ACCENT_GREEN
                                        },
                                        mcast_lbl,
                                        26.0,
                                        11.5,
                                        if state.multicast_active_local {
                                            Some(ACCENT_GREEN)
                                        } else {
                                            None
                                        },
                                        None,
                                    )
                                    .clicked()
                                    {
                                        out.action_toggle_mcast = Some(next_mcast);
                                    }
                                }

                                // Quick Actions & Continuity Card
                                egui::Frame::none()
                                    .fill(BG_WELL)
                                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .rounding(9.0)
                                    .inner_margin(9.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("Tệp, Ứng dụng & Tiện ích nhanh:")
                                                .font(font_semibold(11.5))
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                                            if icons::icon_small_button(ui, Icon::FolderOpen, ACCENT_BLUE, "Tệp & App VM")
                                                .clicked()
                                            {
                                                out.open_files_modal = true;
                                                out.action_reload_dir = Some(stats.current_dir.to_string());
                                                out.action_load_apps = true;
                                            }
                                            if icons::icon_small_button(ui, Icon::Camera, ACCENT_GREEN, "Chụp ảnh VM")
                                                .clicked()
                                            {
                                                out.action_screenshot = true;
                                            }
                                            if icons::icon_small_button(ui, Icon::Image, TEXT_PRIMARY, "Gửi Ảnh Clip")
                                                .clicked()
                                            {
                                                out.action_send_clip_img = true;
                                            }
                                            if icons::icon_small_button(ui, Icon::Upload, TEXT_PRIMARY, "Đẩy tệp / APK")
                                                .clicked()
                                            {
                                                out.action_push_pick = true;
                                            }
                                        });
                                        ui.add_space(5.0);
                                        ui.horizontal(|ui| {
                                            let resp = ui.add(
                                                egui::TextEdit::singleline(state.quick_text_draft)
                                                    .hint_text("Gõ tiếng Việt / Unicode...")
                                                    .desired_width((ui.available_width() - 62.0).max(90.0)),
                                            );
                                            let enter = resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                            if (icons::macos_text_button(ui, "Gửi", 22.0, 11.0, true, 52.0).clicked() || enter)
                                                && !state.quick_text_draft.trim().is_empty()
                                            {
                                                out.commit_text_cmd = Some(std::mem::take(state.quick_text_draft));
                                            }
                                        });
                                    });
                            }

                            if icons::icon_text_button(
                                ui,
                                Icon::LogOut,
                                egui::Color32::WHITE,
                                "Đóng phiên (Về Dashboard)",
                                26.0,
                                11.5,
                                Some(egui::Color32::from_rgb(138, 42, 42)),
                                Some(egui::Color32::WHITE),
                            )
                            .clicked()
                            {
                                out.exit_mirror = true;
                            }
                        });
                });
            pop_rect = card_resp.response.rect;
        });
    (pop_rect, out)
}

#[cfg(feature = "gap-agent")]
fn gap_well_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_WELL)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(9.0)
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
}

#[cfg(feature = "gap-agent")]
fn gap_safety_profile_summary(profile_id: &str) -> (&'static str, egui::Color32) {
    match profile_id {
        "strict" => (
            "Cedar Strict: Chặn FLAG_SECURE + thanh toán/xóa/gỡ cài đặt.",
            ACCENT_ORANGE,
        ),
        "allow-secure" | "allow_secure" | "allowsecure" => (
            "Cedar AllowSecure: Tự động hóa đầy đủ kèm chữ ký audit BLAKE3.",
            ACCENT_GREEN,
        ),
        _ => (
            "Cedar Standard: Bảo vệ thao tác tài chính & xóa dữ liệu; đọc UI thường.",
            ACCENT_BLUE,
        ),
    }
}

#[cfg(feature = "gap-agent")]
#[allow(clippy::too_many_arguments)]
fn render_gap_agent_modal(
    ctx: &egui::Context,
    v7_prefs: &mut crate::v7_prefs::V7Prefs,
    gap_secrets: &mut crate::v7_prefs::GapSecrets,
    gap_host: &mut crate::gap_host::GapHost,
    prompt_draft: &mut String,
    split_ratio: &mut f32,
    console_expanded: &mut bool,
    close: &mut bool,
    copy_toast: &mut Option<String>,
    action_toast: &mut Option<String>,
    v7_changed: &mut bool,
    secrets_changed: &mut bool,
) -> (egui::Rect, Option<egui::Rect>, Option<egui::Rect>) {
    let mut modal_rect = egui::Rect::NOTHING;
    let mut send_btn_rect: Option<egui::Rect> = None;
    let mut console_card_rect: Option<egui::Rect> = None;

    egui::Area::new(egui::Id::new("gap_ai_agent_sheet"))
        .constrain(true)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let screen = ctx.screen_rect();
            let mw = if screen.width() <= 740.0 {
                (screen.width() - 24.0).clamp(360.0, 620.0)
            } else {
                (screen.width() - 48.0).clamp(620.0, 880.0)
            };
            let modal_max_h = if screen.height() <= 660.0 {
                (screen.height() - 40.0).clamp(320.0, 580.0)
            } else {
                (screen.height() - 56.0).clamp(580.0, 960.0)
            };
            let inner_w = (mw - 28.0).max(320.0);
            ui.set_width(mw);
            ui.set_max_width(mw);

            let outer_resp = egui::Frame::none()
                .fill(BG_CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                .rounding(14.0)
                .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.set_max_height((modal_max_h - 24.0).max(280.0));
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    let frame_top_y = ui.cursor().top();
                    draw_graphite_card_header(
                        ui,
                        Icon::Cpu,
                        ACCENT_GREEN,
                        "GraphProtocol AI Agent (GAP v2.0.1)",
                        close,
                    );

                    let header_used_h = (ui.cursor().top() - frame_top_y).max(32.0);
                    let spacing_y = ui.spacing().item_spacing.y;
                    let body_h = (modal_max_h - 24.0 - header_used_h - spacing_y * 2.0 - 2.0).max(240.0);
                    let (sb, cc) = render_gap_agent_body(
                        ui,
                        v7_prefs,
                        gap_secrets,
                        gap_host,
                        prompt_draft,
                        split_ratio,
                        console_expanded,
                        body_h,
                        copy_toast,
                        action_toast,
                        v7_changed,
                        secrets_changed,
                    );
                    send_btn_rect = sb;
                    console_card_rect = cc;
                });
            modal_rect = outer_resp.response.rect;
        });

    (modal_rect, send_btn_rect, console_card_rect)
}

#[cfg(feature = "gap-agent")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_gap_agent_body(
    ui: &mut egui::Ui,
    v7_prefs: &mut crate::v7_prefs::V7Prefs,
    gap_secrets: &mut crate::v7_prefs::GapSecrets,
    gap_host: &mut crate::gap_host::GapHost,
    prompt_draft: &mut String,
    split_ratio: &mut f32,
    console_expanded: &mut bool,
    body_h: f32,
    copy_toast: &mut Option<String>,
    action_toast: &mut Option<String>,
    v7_changed: &mut bool,
    secrets_changed: &mut bool,
) -> (Option<egui::Rect>, Option<egui::Rect>) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    let inner_w = ui.available_width().max(320.0);
    let mut send_btn_rect: Option<egui::Rect> = None;

    let running = gap_host.is_running();
    let status_snap = gap_host.status();
    let busy = gap_host.prompt_in_flight;
                    let splitter_h = 8.0_f32;
                    let min_top = 130.0_f32.min(body_h * 0.45);
                    let min_console = 125.0_f32.min(body_h * 0.45);
                    let (top_pane_h, console_pane_h) = if *console_expanded {
                        let t = min_top;
                        let c = (body_h - t - splitter_h).max(min_console);
                        (t, c)
                    } else {
                        let r = (*split_ratio).clamp(0.25, 0.78);
                        let t = (body_h * r)
                            .clamp(min_top, (body_h - min_console - splitter_h).max(min_top));
                        let c = (body_h - t - splitter_h).max(min_console);
                        (t, c)
                    };

                    // TOP PANE: Gateway + Dual-Brain + Cedar Safety Profile + Prompt
                    egui::ScrollArea::vertical()
                        .id_salt("gap_config_scroll")
                        .min_scrolled_height(top_pane_h)
                        .max_height(top_pane_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let card_w = (ui.available_width() - 4.0).max(280.0);
                            let frame_inner_w = (card_w - 20.0).max(250.0);
                            ui.set_max_width(card_w);
                            ui.spacing_mut().item_spacing.y = 5.0;

                            // 1. Runtime & Gateway Card
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                icons::split_row_id(
                                    ui,
                                    "gap_status_hdr_row",
                                    24.0,
                                    if running { 196.0 } else { 122.0 },
                                    |ui| {
                                        let (st_col, st_txt) = if running {
                                            let r_tag = status_snap
                                                .as_ref()
                                                .map(|s| s.router_id.as_str())
                                                .unwrap_or("baseline");
                                            let llm_tag = status_snap
                                                .as_ref()
                                                .filter(|s| s.llm_enabled)
                                                .map(|s| s.llm_provider.as_str())
                                                .unwrap_or("rule");
                                            let mode_tag = status_snap
                                                .as_ref()
                                                .and_then(|s| s.http_endpoint.as_ref())
                                                .map(|ep| {
                                                    let p = ep.rsplit(':').next().unwrap_or("5577");
                                                    format!("Local + HTTP :{p}")
                                                })
                                                .unwrap_or_else(|| "Local (0 port)".to_string());
                                            (
                                                ACCENT_GREEN,
                                                format!("{mode_tag} • S1:{r_tag} • LLM:{llm_tag}"),
                                            )
                                        } else {
                                            (
                                                ACCENT_BLUE,
                                                "Local Ready (On-Demand)".to_string(),
                                            )
                                        };
                                        icons::icon_label_truncated(
                                            ui,
                                            Icon::Terminal,
                                            st_col,
                                            13.0,
                                            &st_txt,
                                            st_col,
                                            11.5,
                                        )
                                        .on_hover_text("HTTP /graphql /mcp /a2a /ag-ui • Peer UDS (~/.gap/run/omni-cute.sock) • Stdio (agent serve-stdio)");
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        if running {
                                            if icons::macos_text_button(
                                                ui,
                                                "Áp dụng",
                                                22.0,
                                                10.5,
                                                false,
                                                62.0,
                                            )
                                            .clicked()
                                            {
                                                gap_host.stop();
                                                if let Err(e) =
                                                    gap_host.start_with_secrets(v7_prefs, gap_secrets)
                                                {
                                                    *action_toast = Some(format!("Lỗi restart GAP: {e}"));
                                                } else {
                                                    *action_toast = Some(
                                                        "Đã khởi động lại GAP với cấu hình mới".to_string(),
                                                    );
                                                }
                                            }
                                            if icons::macos_text_button(
                                                ui,
                                                "Dừng Agent",
                                                22.0,
                                                10.5,
                                                false,
                                                92.0,
                                            )
                                            .clicked()
                                            {
                                                gap_host.stop();
                                            }
                                        } else if icons::icon_text_button(
                                            ui,
                                            Icon::Power,
                                            egui::Color32::WHITE,
                                            "Khởi chạy GAP",
                                            22.0,
                                            11.0,
                                            Some(ACCENT_GREEN),
                                            Some(egui::Color32::WHITE),
                                        )
                                        .clicked()
                                        {
                                            if let Err(e) = gap_host.start_with_secrets(v7_prefs, gap_secrets) {
                                                *action_toast = Some(format!("Lỗi mở GAP: {e}"));
                                            }
                                        }
                                    },
                                );
                                let mut do_fetch_agent_card = false;
                                let mut do_gql_devices = false;
                                let mut do_gql_config = false;
                                let mut do_gql_schema = false;
                                icons::split_row_id(
                                    ui,
                                    "gap_gateway_row",
                                    22.0,
                                    294.0,
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        ui.label(
                                            egui::RichText::new("Gateway:")
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                        let gw_w = (ui.available_width() - 4.0).max(80.0);
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut v7_prefs.gap_http_addr)
                                                    .hint_text("127.0.0.1:5577")
                                                    .desired_width(gw_w),
                                            )
                                            .changed()
                                        {
                                            *v7_changed = true;
                                        }
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.add_enabled_ui(!busy, |ui| {
                                            if icons::macos_text_button(
                                                ui,
                                                "Agent Card",
                                                20.0,
                                                10.0,
                                                false,
                                                66.0,
                                            )
                                            .clicked()
                                            {
                                                do_fetch_agent_card = true;
                                            }
                                            if icons::macos_text_button(
                                                ui,
                                                "GQL Devices",
                                                20.0,
                                                10.0,
                                                false,
                                                72.0,
                                            )
                                            .clicked()
                                            {
                                                do_gql_devices = true;
                                            }
                                            if icons::macos_text_button(
                                                ui,
                                                "GQL Config",
                                                20.0,
                                                10.0,
                                                false,
                                                66.0,
                                            )
                                            .clicked()
                                            {
                                                do_gql_config = true;
                                            }
                                            if icons::macos_text_button(
                                                ui,
                                                "GQL Schema",
                                                20.0,
                                                10.0,
                                                false,
                                                70.0,
                                            )
                                            .clicked()
                                            {
                                                do_gql_schema = true;
                                            }
                                        });
                                    },
                                );
                                if do_fetch_agent_card {
                                    gap_host.fetch_agent_card_async(v7_prefs, gap_secrets);
                                } else if do_gql_devices {
                                    gap_host.query_gql_devices_async(v7_prefs, gap_secrets);
                                } else if do_gql_config {
                                    gap_host.query_gql_config_async(v7_prefs, gap_secrets);
                                } else if do_gql_schema {
                                    gap_host.query_gql_schema_async(v7_prefs, gap_secrets);
                                }
                            });

                            // 2. Dual-Brain AI Models Card (S2 LLM Planner + S1 Decision Model)
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let s1_preset_curr =
                                    S1ProviderPreset::for_id(&v7_prefs.gap_s1_provider);
                                let llm_preset_curr =
                                    pixel_gap::LlmProviderPreset::for_id(&v7_prefs.gap_llm_provider);

                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                                    ui.label(
                                        egui::RichText::new("LLM:")
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                    );
                                    egui::ComboBox::from_id_salt("gap_llm_combo")
                                        .width(142.0)
                                        .wrap_mode(egui::TextWrapMode::Truncate)
                                        .selected_text(llm_preset_curr.label)
                                        .show_ui(ui, |ui| {
                                            for preset in LLM_PROVIDER_PRESETS {
                                                let sel = llm_preset_curr.id == preset.id;
                                                if ui.selectable_label(sel, preset.label).clicked() {
                                                    v7_prefs.gap_llm_provider = preset.id.to_string();
                                                    v7_prefs.gap_llm_endpoint =
                                                        preset.default_endpoint.to_string();
                                                    v7_prefs.gap_llm_model =
                                                        preset.default_model.to_string();
                                                    v7_prefs.gap_llm_api_key_env =
                                                        preset.default_api_key_env.to_string();
                                                    *v7_changed = true;
                                                    if running {
                                                        *action_toast = Some(
                                                            "Bấm Áp dụng để khởi động lại GAP cho LLM mới"
                                                                .to_string(),
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                    ui.label(
                                        egui::RichText::new("S1 Decision:")
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                    );
                                    egui::ComboBox::from_id_salt("gap_s1_combo")
                                        .width(142.0)
                                        .wrap_mode(egui::TextWrapMode::Truncate)
                                        .selected_text(s1_preset_curr.label)
                                        .show_ui(ui, |ui| {
                                            for sp in S1_PROVIDER_PRESETS {
                                                if ui
                                                    .selectable_label(
                                                        s1_preset_curr.id == sp.id,
                                                        sp.label,
                                                    )
                                                    .clicked()
                                                {
                                                    v7_prefs.gap_s1_provider = sp.id.to_string();
                                                    v7_prefs.gap_s1_endpoint =
                                                        sp.default_endpoint.to_string();
                                                    v7_prefs.gap_s1_model =
                                                        sp.default_model.to_string();
                                                    v7_prefs.gap_s1_api_key_env =
                                                        sp.default_api_key_env.to_string();
                                                    *v7_changed = true;
                                                    if running {
                                                        *action_toast = Some(
                                                            "Bấm Áp dụng để khởi động lại GAP cho S1 mới"
                                                                .to_string(),
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                });

                                if llm_preset_curr.id != "disabled" {
                                    let mut do_test_llm = false;
                                    icons::split_row_id(
                                        ui,
                                        "gap_llm_ep_row",
                                        22.0,
                                        76.0,
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            ui.label(
                                                egui::RichText::new("LLM Endpoint:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            let w = (ui.available_width() - 4.0).max(80.0);
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_llm_endpoint,
                                                    )
                                                    .hint_text(llm_preset_curr.default_endpoint)
                                                    .desired_width(w),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                        },
                                        |ui| {
                                            ui.add_enabled_ui(!busy, |ui| {
                                                if icons::macos_text_button(
                                                    ui,
                                                    "Test LLM",
                                                    20.0,
                                                    10.0,
                                                    false,
                                                    68.0,
                                                )
                                                .on_disabled_hover_text("Đang chờ tác vụ GAP trước đó...")
                                                .clicked()
                                                {
                                                    do_test_llm = true;
                                                }
                                            });
                                        },
                                    );
                                    if do_test_llm {
                                        gap_host.test_llm_async(v7_prefs, gap_secrets);
                                    }
                                    let need_llm_auth = llm_preset_curr.id != "ollama_local";
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.label(
                                            egui::RichText::new("Model:")
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                        if need_llm_auth {
                                            let third_w = ((frame_inner_w - 142.0) / 3.0).max(58.0);
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_llm_model,
                                                    )
                                                    .hint_text(llm_preset_curr.default_model)
                                                    .desired_width(third_w),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                            ui.label(
                                                egui::RichText::new("Env:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_llm_api_key_env,
                                                    )
                                                    .hint_text(llm_preset_curr.default_api_key_env)
                                                    .desired_width(third_w),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                            ui.label(
                                                egui::RichText::new("Key:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut gap_secrets.llm_api_key,
                                                    )
                                                    .password(true)
                                                    .hint_text("sk-...")
                                                    .desired_width(third_w),
                                                )
                                                .changed()
                                            {
                                                *secrets_changed = true;
                                            }
                                        } else {
                                            let w = (ui.available_width() - 4.0).max(110.0);
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_llm_model,
                                                    )
                                                    .hint_text(llm_preset_curr.default_model)
                                                    .desired_width(w),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                        }
                                    });
                                }

                                if s1_preset_curr.id != "disabled" {
                                    let mut do_test_s1 = false;
                                    if s1_preset_curr.needs_endpoint {
                                        icons::split_row_id(
                                            ui,
                                            "gap_s1_ep_row",
                                            22.0,
                                            76.0,
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                ui.label(
                                                    egui::RichText::new("S1 Endpoint:")
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                let w = (ui.available_width() - 4.0).max(80.0);
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut v7_prefs.gap_s1_endpoint,
                                                        )
                                                        .hint_text(s1_preset_curr.default_endpoint)
                                                        .desired_width(w),
                                                    )
                                                    .changed()
                                                {
                                                    *v7_changed = true;
                                                }
                                            },
                                            |ui| {
                                                ui.add_enabled_ui(!busy, |ui| {
                                                    if icons::macos_text_button(
                                                        ui,
                                                        "Test S1",
                                                        20.0,
                                                        10.0,
                                                        false,
                                                        68.0,
                                                    )
                                                    .on_disabled_hover_text("Đang chờ tác vụ GAP trước đó...")
                                                    .clicked()
                                                    {
                                                        do_test_s1 = true;
                                                    }
                                                });
                                            },
                                        );
                                        let need_s1_auth = s1_preset_curr.id != "ollama_local";
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new("S1 Model:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            if need_s1_auth {
                                                let m_w = ((frame_inner_w - 156.0) / 3.0).max(56.0);
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut v7_prefs.gap_s1_model,
                                                        )
                                                        .hint_text(s1_preset_curr.default_model)
                                                        .desired_width(m_w),
                                                    )
                                                    .changed()
                                                {
                                                    *v7_changed = true;
                                                }
                                                ui.label(
                                                    egui::RichText::new("Env:")
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut v7_prefs.gap_s1_api_key_env,
                                                        )
                                                        .hint_text(s1_preset_curr.default_api_key_env)
                                                        .desired_width(m_w),
                                                    )
                                                    .changed()
                                                {
                                                    *v7_changed = true;
                                                }
                                                ui.label(
                                                    egui::RichText::new("Key:")
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut gap_secrets.s1_api_key,
                                                        )
                                                        .password(true)
                                                        .hint_text("s1-key")
                                                        .desired_width(m_w),
                                                    )
                                                    .changed()
                                                {
                                                    *secrets_changed = true;
                                                }
                                            } else {
                                                let w = (ui.available_width() - 4.0).max(110.0);
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut v7_prefs.gap_s1_model,
                                                        )
                                                        .hint_text(s1_preset_curr.default_model)
                                                        .desired_width(w),
                                                    )
                                                    .changed()
                                                {
                                                    *v7_changed = true;
                                                }
                                            }
                                        });
                                    } else {
                                        icons::split_row_id(
                                            ui,
                                            "gap_s1_builtin_row",
                                            22.0,
                                            76.0,
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                ui.label(
                                                    egui::RichText::new("S1 Model:")
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                let w = (ui.available_width() - 4.0).max(80.0);
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(
                                                            &mut v7_prefs.gap_s1_model,
                                                        )
                                                        .hint_text("trống = Built-in F16 (hoặc .safetensors)")
                                                        .desired_width(w),
                                                    )
                                                    .changed()
                                                {
                                                    *v7_changed = true;
                                                }
                                            },
                                            |ui| {
                                                ui.add_enabled_ui(!busy, |ui| {
                                                    if icons::macos_text_button(
                                                        ui,
                                                        "Test S1",
                                                        20.0,
                                                        10.0,
                                                        false,
                                                        68.0,
                                                    )
                                                    .on_disabled_hover_text("Đang chờ tác vụ GAP trước đó...")
                                                    .clicked()
                                                    {
                                                        do_test_s1 = true;
                                                    }
                                                });
                                            },
                                        );
                                    }
                                    if do_test_s1 {
                                        gap_host.test_s1_async(v7_prefs, gap_secrets);
                                    }
                                }
                                let s1_hint = match s1_preset_curr.id {
                                    "laya_candle" => "Built-in Candle Router (zero network latency). Để trống S1 Model để dùng weights F16 tích hợp.",
                                    "ollama_local" => "Chạy S1 qua Ollama local (hỗ trợ cả laya:322m-multilingual-bf16, Qwen/Gemma, hay model :cloud).",
                                    "openjev_http" => "Chạy Laya/OpenJev HTTP S1 (/v1/systemone) trên LAN hoặc localhost.",
                                    "openrouter" | "litellm" | "anthropic" | "openai_compat" => "Dùng endpoint OpenAI/Anthropic-compatible làm S1 Decision Router.",
                                    _ => "",
                                };
                                if !s1_hint.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(s1_hint)
                                                .size(10.0)
                                                .color(TEXT_TERTIARY),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 3.0);
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_http_enabled,
                                        "HTTP :5577 (Tuỳ chọn)",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_lan_pqc,
                                        "Post-Quantum TLS LAN (lan+pqc://)",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_auto_start,
                                        "Tự mở khi chạy Omni-Cute",
                                    ) {
                                        *v7_changed = true;
                                    }
                                });
                            });

                            // 3. Cedar Safety Profile Card
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                icons::split_row_id(
                                    ui,
                                    "gap_cedar_hdr_row",
                                    22.0,
                                    198.0,
                                    |ui| {
                                        icons::icon_label_truncated(
                                            ui,
                                            Icon::Shield,
                                            ACCENT_BLUE,
                                            13.0,
                                            "Cedar Safety Profile",
                                            TEXT_PRIMARY,
                                            11.0,
                                        );
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        for (pid, lbl) in [
                                            ("strict", "Strict"),
                                            ("standard", "Standard"),
                                            ("allow-secure", "AllowSecure"),
                                        ] {
                                            if icons::macos_text_button(
                                                ui,
                                                lbl,
                                                20.0,
                                                10.0,
                                                pixel_gap::GapSafetyProfile::parse(
                                                    &v7_prefs.gap_safety_profile,
                                                )
                                                .ok()
                                                    == pixel_gap::GapSafetyProfile::parse(pid).ok(),
                                                42.0,
                                            )
                                            .clicked()
                                            {
                                                v7_prefs.gap_safety_profile = pid.to_string();
                                                gap_host.set_profile(pid);
                                                *v7_changed = true;
                                            }
                                        }
                                    },
                                );
                                let (desc, desc_col) =
                                    gap_safety_profile_summary(&v7_prefs.gap_safety_profile);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(desc).size(10.5).color(desc_col),
                                    )
                                    .wrap(),
                                );
                            });

                            // 3b. Computer Use (GAP v2.0.1 CUA: Browser AX/WebMCP • Desktop AX • KillSwitch • Doctor • Decide • Macro)
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let ks_triggered = status_snap
                                    .as_ref()
                                    .is_some_and(|s| s.kill_switch_triggered);
                                let cua_used = status_snap.as_ref().map_or(0, |s| s.cua_actions_used);
                                let cua_max = status_snap
                                    .as_ref()
                                    .map_or(v7_prefs.gap_cua_max_actions, |s| s.cua_max_actions);
                                icons::split_row_id(
                                    ui,
                                    "gap_cua_hdr_row",
                                    22.0,
                                    138.0,
                                    |ui| {
                                        icons::icon_label_truncated(
                                            ui,
                                            Icon::Cpu,
                                            ACCENT_BLUE,
                                            13.0,
                                            &format!(
                                                "Computer Use v1.5 (AX/WebMCP • {cua_used}/{cua_max})"
                                            ),
                                            TEXT_PRIMARY,
                                            11.0,
                                        );
                                    },
                                    |ui| {
                                        let ks_lbl = if ks_triggered {
                                            "Mở lại"
                                        } else {
                                            "Dừng khẩn cấp"
                                        };
                                        let ks_fill = if ks_triggered {
                                            ACCENT_GREEN
                                        } else {
                                            ACCENT_RED
                                        };
                                        if icons::icon_text_button(
                                            ui,
                                            Icon::Shield,
                                            egui::Color32::WHITE,
                                            ks_lbl,
                                            20.0,
                                            10.0,
                                            Some(ks_fill),
                                            Some(egui::Color32::WHITE),
                                        )
                                        .on_hover_text("CUA-010 KillSwitch: dừng tức thì / mở lại mọi thao tác tự động")
                                        .clicked()
                                        {
                                            gap_host.toggle_kill_switch(v7_prefs, gap_secrets);
                                        }
                                    },
                                );
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 3.0);
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_browser_cua_enabled,
                                        "Browser CUA",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    let cdp_w = (frame_inner_w - 190.0).clamp(86.0, 220.0);
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(
                                                &mut v7_prefs.gap_browser_cdp_endpoint,
                                            )
                                            .hint_text("ws://127.0.0.1:9222/devtools/browser")
                                            .desired_width(cdp_w),
                                        )
                                        .changed()
                                    {
                                        *v7_changed = true;
                                    }
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_browser_webmcp_enabled,
                                        "WebMCP",
                                    ) {
                                        *v7_changed = true;
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 3.0);
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_computer_cua_enabled,
                                        "Desktop CUA",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    let app_w = (frame_inner_w - 260.0).clamp(70.0, 150.0);
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(
                                                &mut v7_prefs.gap_computer_allowed_apps,
                                            )
                                            .hint_text("Notes")
                                            .desired_width(app_w),
                                        )
                                        .changed()
                                    {
                                        *v7_changed = true;
                                    }
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_cua_set_of_mark,
                                        "Set-of-Mark",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.gap_cua_allow_screenshots,
                                        "Ảnh CUA",
                                    ) {
                                        *v7_changed = true;
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 3.0);
                                    ui.add_enabled_ui(!busy, |ui| {
                                        if icons::macos_text_button(
                                            ui,
                                            "Doctor (CUA)",
                                            20.0,
                                            10.0,
                                            false,
                                            0.0,
                                        )
                                        .clicked()
                                        {
                                            gap_host.run_doctor_async(v7_prefs, gap_secrets);
                                        }
                                        if icons::macos_text_button(
                                            ui,
                                            "S1 Decide",
                                            20.0,
                                            10.0,
                                            false,
                                            0.0,
                                        )
                                        .clicked()
                                        {
                                            gap_host.run_decide_async(prompt_draft, v7_prefs, gap_secrets);
                                        }
                                        if icons::macos_text_button(
                                            ui,
                                            "Compile Macro",
                                            20.0,
                                            10.0,
                                            false,
                                            0.0,
                                        )
                                        .clicked()
                                        {
                                            gap_host.compile_macro_async(v7_prefs, gap_secrets);
                                        }
                                        if icons::macos_text_button(
                                            ui,
                                            "GQL Diff",
                                            20.0,
                                            10.0,
                                            false,
                                            0.0,
                                        )
                                        .clicked()
                                        {
                                            gap_host.query_screen_tree_diff_async(v7_prefs, gap_secrets);
                                        }
                                    });
                                });
                            });

                            // 3c. Native Rust ADB Control-Plane Card (1:1 Swift parity: Hybrid Status, Dual-Lane, Bloom, Opt-in Takeover)
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let adb = gap_host.cached_adb_status.clone();
                                let (mode_lbl, mode_col, _) = crate::ui_dashboard::adb_engine_pill_spec(
                                    &adb.mode,
                                    adb.tcp_5037_bound,
                                    &adb.owner,
                                );
                                icons::split_row_id(
                                    ui,
                                    "gap_adb_cp_hdr_row",
                                    22.0,
                                    168.0,
                                    |ui| {
                                        icons::icon_label_truncated(
                                            ui,
                                            Icon::Shield,
                                            mode_col,
                                            13.0,
                                            &format!("Native Rust ADB • {mode_lbl}"),
                                            TEXT_PRIMARY,
                                            11.0,
                                        );
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.label(
                                            egui::RichText::new(format!("Cedar: {}", adb.cedar_profile))
                                                .size(10.0)
                                                .color(ACCENT_BLUE),
                                        );
                                        ui.add_enabled_ui(!busy, |ui| {
                                            if icons::macos_text_button(
                                                ui,
                                                "GQL ADB",
                                                20.0,
                                                10.0,
                                                false,
                                                62.0,
                                            )
                                            .clicked()
                                            {
                                                gap_host.query_gql_adb_status_async(v7_prefs, gap_secrets);
                                            }
                                        });
                                    },
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Dual-Lane: OmniSigned(RT)={} (pkts={}, preempt={}) • ExternalAdb(Bulk)={} (pkts={})",
                                            adb.omni_signed_count,
                                            adb.realtime_dispatched,
                                            adb.realtime_preemptions,
                                            adb.external_adb_count,
                                            adb.bulk_dispatched,
                                        ))
                                        .size(10.0)
                                        .color(TEXT_SECONDARY),
                                    )
                                    .wrap(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Bloom: checks={} • hits={} • rot={} • Policy blocked={} • UDS={} • :5037={}",
                                            adb.bloom_checks,
                                            adb.bloom_hits,
                                            adb.bloom_rotations,
                                            adb.blocked_by_policy,
                                            if adb.uds_active { "ON" } else { "OFF" },
                                            if adb.tcp_5037_bound { "Rust" } else { adb.owner.as_str() },
                                        ))
                                        .size(10.0)
                                        .color(TEXT_TERTIARY),
                                    )
                                    .wrap(),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                                    if icons::macos_checkbox(
                                        ui,
                                        &mut v7_prefs.adb_auto_start_uds,
                                        "Tự mở Rust ADB UDS",
                                    ) {
                                        *v7_changed = true;
                                    }
                                    if !adb.tcp_5037_bound {
                                        ui.add_enabled_ui(!busy, |ui| {
                                            if icons::icon_text_button(
                                                ui,
                                                Icon::Zap,
                                                egui::Color32::WHITE,
                                                "Chuyển sang Rust ADB (Takeover)",
                                                21.0,
                                                10.0,
                                                Some(ACCENT_ORANGE),
                                                Some(egui::Color32::WHITE),
                                            )
                                            .on_hover_text(
                                                "Chủ động tiếp quản cổng :5037 từ Google adb/Android Studio sang Native Rust ADB (Android Studio sẽ tự nối lại ngay)",
                                            )
                                            .clicked()
                                            {
                                                gap_host.show_adb_takeover_confirm = true;
                                            }
                                        });
                                    }
                                });
                                if gap_host.show_adb_takeover_confirm {
                                    egui::Frame::none()
                                        .fill(BG_CARD_HOVER)
                                        .stroke(egui::Stroke::new(1.0_f32, ACCENT_ORANGE))
                                        .rounding(7.0)
                                        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(
                                                        "Xác nhận tiếp quản cổng :5037 sang Native Rust ADB? Android Studio sẽ tự nối lại qua giao thức chuẩn :5037.",
                                                    )
                                                    .size(10.0)
                                                    .color(TEXT_PRIMARY),
                                                )
                                                .wrap(),
                                            );
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                if icons::icon_text_button(
                                                    ui,
                                                    Icon::Check,
                                                    egui::Color32::WHITE,
                                                    "Xác nhận Takeover",
                                                    20.0,
                                                    10.0,
                                                    Some(ACCENT_ORANGE),
                                                    Some(egui::Color32::WHITE),
                                                )
                                                .clicked()
                                                {
                                                    gap_host.show_adb_takeover_confirm = false;
                                                    gap_host.adb_takeover_async(v7_prefs, gap_secrets);
                                                    *action_toast = Some(
                                                        "Đang chuyển cổng :5037 sang Native Rust ADB...".to_string(),
                                                    );
                                                }
                                                if icons::macos_text_button(
                                                    ui,
                                                    "Huỷ",
                                                    20.0,
                                                    10.0,
                                                    false,
                                                    48.0,
                                                )
                                                .clicked()
                                                {
                                                    gap_host.show_adb_takeover_confirm = false;
                                                }
                                            });
                                        });
                                }
                            });

                            // 4. Interactive Vi/En Prompt + Quick Chips Card
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let mut submit_enter = false;
                                let mut submit_click = false;
                                let is_gql = pixel_gap::looks_like_graphql_document(prompt_draft);
                                icons::split_row_id(
                                    ui,
                                    "gap_prompt_input_row",
                                    24.0,
                                    96.0,
                                    |ui| {
                                        let w = (ui.available_width() - 4.0).max(100.0);
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(prompt_draft)
                                                .hint_text(
                                                    "Nhập lệnh Vi/En hoặc GraphQL ({ devices { serial } }, mutation { ... })...",
                                                )
                                                .desired_width(w),
                                        );
                                        if resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            submit_enter = true;
                                        }
                                    },
                                    |ui| {
                                        ui.add_enabled_ui(!busy, |ui| {
                                            let send_resp = icons::icon_text_button(
                                                ui,
                                                Icon::Send,
                                                egui::Color32::WHITE,
                                                if busy {
                                                    "Đang chờ..."
                                                } else if is_gql {
                                                    "Gửi GQL"
                                                } else {
                                                    "Gửi A2A"
                                                },
                                                23.0,
                                                10.5,
                                                Some(ACCENT_BLUE),
                                                Some(egui::Color32::WHITE),
                                            );
                                            send_btn_rect = Some(send_resp.rect);
                                            if send_resp.clicked() {
                                                submit_click = true;
                                            }
                                        });
                                    },
                                );
                                if (submit_enter || submit_click) && !prompt_draft.trim().is_empty() && !busy {
                                    let p = prompt_draft.clone();
                                    gap_host.send_prompt_async(&p, v7_prefs, gap_secrets);
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 3.0);
                                    for (chip_lbl, chip_cmd) in [
                                        ("Kiểm tra pin", "kiểm tra pin"),
                                        ("Đọc thông báo", "đọc thông báo"),
                                        ("Nút Home", "nhấn nút Home"),
                                        ("Chặn Thanh toán", "chạm vào Thanh toán"),
                                    ] {
                                        if icons::macos_text_button(
                                            ui,
                                            chip_lbl,
                                            20.0,
                                            10.5,
                                            false,
                                            0.0,
                                        )
                                        .clicked()
                                            && !busy
                                        {
                                            *prompt_draft = chip_cmd.to_string();
                                            gap_host.send_prompt_async(chip_cmd, v7_prefs, gap_secrets);
                                        }
                                    }
                                    if icons::macos_text_button(
                                        ui,
                                        "Approvals",
                                        20.0,
                                        10.5,
                                        !gap_host.pending_approvals.is_empty(),
                                        0.0,
                                    )
                                    .on_hover_text("Làm mới hàng đợi ApprovalGate (GAP INPUT_REQUIRED)")
                                    .clicked()
                                        && !busy
                                    {
                                        gap_host.refresh_pending_approvals_async(v7_prefs, gap_secrets);
                                    }
                                });
                                if !gap_host.pending_approvals.is_empty() {
                                    let mut pending_decision: Option<(String, String, bool)> = None;
                                    egui::Frame::none()
                                        .fill(BG_CARD_HOVER)
                                        .stroke(egui::Stroke::new(1.0_f32, ACCENT_ORANGE))
                                        .rounding(7.0)
                                        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "ApprovalGate Queue ({} đang chờ duyệt)",
                                                    gap_host.pending_approvals.len()
                                                ))
                                                .font(font_semibold(10.5))
                                                .color(ACCENT_ORANGE),
                                            );
                                            for item in &gap_host.pending_approvals {
                                                icons::split_row_id(
                                                    ui,
                                                    ("approval_row", &item.task_id, &item.approval_id),
                                                    22.0,
                                                    124.0,
                                                    |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(format!(
                                                                    "[{}] {} ({})",
                                                                    item.side_effect, item.action, item.task_id
                                                                ))
                                                                .size(10.0)
                                                                .color(TEXT_PRIMARY),
                                                            )
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(&item.summary);
                                                    },
                                                    |ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        ui.add_enabled_ui(!busy, |ui| {
                                                            if icons::icon_text_button(
                                                                ui,
                                                                Icon::Check,
                                                                egui::Color32::WHITE,
                                                                "Duyệt",
                                                                19.0,
                                                                9.5,
                                                                Some(ACCENT_GREEN),
                                                                Some(egui::Color32::WHITE),
                                                            )
                                                            .clicked()
                                                            {
                                                                pending_decision = Some((
                                                                    item.task_id.clone(),
                                                                    item.approval_id.clone(),
                                                                    true,
                                                                ));
                                                            }
                                                            if icons::macos_text_button(
                                                                ui,
                                                                "Từ chối",
                                                                19.0,
                                                                9.5,
                                                                false,
                                                                48.0,
                                                            )
                                                            .clicked()
                                                            {
                                                                pending_decision = Some((
                                                                    item.task_id.clone(),
                                                                    item.approval_id.clone(),
                                                                    false,
                                                                ));
                                                            }
                                                        });
                                                    },
                                                );
                                            }
                                        });
                                    if let Some((tid, aid, ok)) = pending_decision {
                                        gap_host.decide_approval_async(tid, aid, ok, v7_prefs, gap_secrets);
                                    }
                                }
                            });
                        });

                    // DRAGGABLE SPLITTER BAR
                    let (split_rect, split_resp) = ui.allocate_exact_size(
                        egui::vec2(inner_w, splitter_h),
                        egui::Sense::drag(),
                    );
                    if split_resp.hovered() || split_resp.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    if split_resp.dragged() {
                        let dy = split_resp.drag_delta().y;
                        let next_top = (top_pane_h + dy).clamp(
                            min_top,
                            (body_h - min_console - splitter_h).max(min_top),
                        );
                        *split_ratio = (next_top / body_h).clamp(0.25, 0.78);
                        *console_expanded = false;
                    }
                    let mid_y = split_rect.center().y;
                    ui.painter().line_segment(
                        [
                            egui::pos2(split_rect.min.x + 10.0, mid_y),
                            egui::pos2(split_rect.max.x - 10.0, mid_y),
                        ],
                        egui::Stroke::new(1.0_f32, BORDER_SUBTLE),
                    );
                    let pill_w = 36.0_f32.min((inner_w - 40.0).max(16.0));
                    let pill_rect = egui::Rect::from_center_size(
                        egui::pos2(split_rect.center().x, mid_y),
                        egui::vec2(pill_w, 3.0),
                    );
                    ui.painter().rect_filled(
                        pill_rect,
                        1.5,
                        if split_resp.hovered() || split_resp.dragged() {
                            ACCENT_BLUE
                        } else {
                            egui::Color32::from_rgb(86, 98, 118)
                        },
                    );

                    // BOTTOM PANE: Independent Resizable Console & BLAKE3 Audit Log
                    let out_col = match gap_host.last_prompt_allowed {
                        Some(true) => ACCENT_GREEN,
                        Some(false) => ACCENT_RED,
                        None => TEXT_SECONDARY,
                    };
                    let console_inner_w = (inner_w - 18.0).max(260.0);
                    let console_resp = egui::Frame::none()
                        .fill(egui::Color32::from_rgb(14, 16, 20))
                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .rounding(9.0)
                        .inner_margin(egui::Margin::symmetric(9.0, 7.0))
                        .show(ui, |ui| {
                            ui.set_width(console_inner_w);
                            ui.set_min_height((console_pane_h - 14.0).max(100.0));
                            ui.set_max_height((console_pane_h - 14.0).max(100.0));
                            icons::split_row_id(
                                ui,
                                "gap_console_hdr_row",
                                22.0,
                                218.0,
                                |ui| {
                                    icons::icon_label_truncated(
                                        ui,
                                        Icon::Terminal,
                                        out_col,
                                        12.5,
                                        "Live JSON, LLM & Cedar Audit Responses",
                                        TEXT_PRIMARY,
                                        11.0,
                                    );
                                },
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let exp_lbl = if *console_expanded { "Thu gọn" } else { "Mở rộng" };
                                    if icons::macos_text_button(ui, exp_lbl, 19.0, 10.0, *console_expanded, 62.0)
                                        .on_hover_text("Mở rộng / thu gọn khung log (hoặc kéo thanh chia)")
                                        .clicked()
                                    {
                                        *console_expanded = !*console_expanded;
                                    }
                                    if icons::macos_text_button(ui, "Verify", 19.0, 10.0, false, 48.0)
                                        .on_hover_text("Kiểm tra chữ ký BLAKE3 Audit Chain")
                                        .clicked()
                                    {
                                        match gap_host.verify_audit_chain() {
                                            Ok(()) => {
                                                gap_host.append_log(
                                                    "BLAKE3 Verify Chain",
                                                    "{\"valid\":true,\"message\":\"BLAKE3 audit chain hợp lệ 100%\"}",
                                                );
                                                *action_toast = Some("BLAKE3 audit chain hợp lệ 100%".to_string());
                                            }
                                            Err(e) => {
                                                gap_host.append_log(
                                                    "BLAKE3 Verify Failed",
                                                    &format!("{{\"valid\":false,\"error\":\"{e}\"}}"),
                                                );
                                                *action_toast = Some(format!("Cảnh báo chain: {e}"));
                                            }
                                        }
                                    }
                                    if icons::macos_text_button(ui, "Copy", 19.0, 10.0, false, 42.0).clicked() {
                                        let txt = if gap_host.console_log.is_empty() {
                                            gap_host.last_prompt_output.clone()
                                        } else {
                                            gap_host.console_log.clone()
                                        };
                                        if !txt.is_empty() {
                                            *copy_toast = Some(txt);
                                        }
                                    }
                                    if icons::macos_text_button(ui, "Clear", 19.0, 10.0, false, 44.0).clicked() {
                                        gap_host.clear_log();
                                    }
                                },
                            );
                            ui.add_space(4.0);
                            let log_scroll_h = (console_pane_h - 46.0).max(60.0);
                            egui::ScrollArea::vertical()
                                .id_salt("gap_console_scroll")
                                .stick_to_bottom(true)
                                .min_scrolled_height(log_scroll_h)
                                .max_height(log_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_max_width((console_inner_w - 8.0).max(220.0));
                                    let log_txt = if !gap_host.console_log.is_empty() {
                                        gap_host.console_log.as_str()
                                    } else if !gap_host.last_prompt_output.is_empty() {
                                        gap_host.last_prompt_output.as_str()
                                    } else {
                                        "Bấm Test LLM / Test S1 / Agent Card hoặc Gửi A2A để xem phản hồi JSON & Audit...\nKéo thanh chia ngang phía trên hoặc bấm Mở rộng để phóng to khung log."
                                    };
                                    let txt_col = if gap_host.console_log.is_empty()
                                        && gap_host.last_prompt_output.is_empty()
                                    {
                                        TEXT_TERTIARY
                                    } else {
                                        out_col
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(log_txt)
                                                .font(font_mono(10.0))
                                                .color(txt_col),
                                        )
                                        .wrap(),
                                    );
                                    let logs = gap_host.audit_log();
                                    if !logs.is_empty() {
                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new("BLAKE3 Audit Log:")
                                                .font(font_semibold(10.5))
                                                .color(ACCENT_BLUE),
                                        );
                                        for rec in logs.iter().rev().take(10) {
                                            let r_col = match rec.decision {
                                                GuardDecision::Allow => ACCENT_GREEN,
                                                GuardDecision::Deny => ACCENT_RED,
                                            };
                                            let short_hash =
                                                &rec.chain_hash[..rec.chain_hash.len().min(10)];
                                            let line = format!(
                                                "#{} [{}] {} ({}) -> {} #{short_hash}",
                                                rec.seq,
                                                rec.profile.as_str(),
                                                rec.action,
                                                rec.target,
                                                rec.decision.as_str()
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&line)
                                                        .font(font_mono(10.0))
                                                        .color(r_col),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(line);
                                        }
                                    }
                                });
                        });
    let console_card_rect = Some(console_resp.response.rect);
    (send_btn_rect, console_card_rect)
}

#[allow(clippy::too_many_arguments)]
fn render_headless_appliance_body(
    ui: &mut egui::Ui,
    v7_prefs: &mut crate::v7_prefs::V7Prefs,
    gap_secrets: &mut crate::v7_prefs::GapSecrets,
    lens: &mut String,
    torch: &mut bool,
    grant_pm: &mut bool,
    enable_dm: &mut bool,
    busy_snapshot: bool,
    health: Option<&pixel_core::ApplianceHealth>,
    files: &[pixel_core::ApplianceFileEntry],
    preview_tex: Option<&egui::TextureHandle>,
    status_log: &str,
    events: &Arc<Mutex<std::collections::VecDeque<UiEvent>>>,
    devices: &[pixel_core::discovery::SavedDevice],
    ctx: &egui::Context,
    busy_out: &mut bool,
) -> bool {
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        icons::draw_icon(ui.painter(), icon_rect, Icon::Camera, ACCENT_BLUE);
        ui.label(
            egui::RichText::new("Headless / Zero-ADB Pixel Appliance Studio")
                .font(font_semibold(13.5))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::macos_text_button(ui, "Đóng", 22.0, 11.0, false, 58.0).clicked() {
                close_clicked = true;
            }
        });
    });
    ui.add_space(6.0);

    // Host / Port / Token bar
    let mut prefs_dirty = false;
    let mut secrets_dirty = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("IP:").size(11.0).color(TEXT_SECONDARY));
        if ui.add(egui::TextEdit::singleline(&mut v7_prefs.appliance_host).hint_text("192.168.1.196").desired_width(120.0)).changed() {
            prefs_dirty = true;
        }
        let mut port_s = v7_prefs.appliance_port.to_string();
        ui.label(egui::RichText::new("Port:").size(11.0).color(TEXT_SECONDARY));
        if ui.add(egui::TextEdit::singleline(&mut port_s).desired_width(48.0)).changed() {
            if let Ok(p) = port_s.trim().parse::<u16>() {
                if p > 0 {
                    v7_prefs.appliance_port = p;
                    prefs_dirty = true;
                }
            }
        }
        if icons::macos_text_button(ui, "Kiểm tra", 22.0, 11.0, true, 68.0).clicked() && !busy_snapshot {
            let client = pixel_core::ApplianceClient::new(&v7_prefs.appliance_host, v7_prefs.appliance_port, &gap_secrets.appliance_token);
            let ev = Arc::clone(events);
            let cc = ctx.clone();
            *busy_out = true;
            std::thread::spawn(move || {
                ev.lock().unwrap().push_back(UiEvent::ApplianceHealth(client.health()));
                cc.request_repaint();
            });
        }
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Token:").size(11.0).color(TEXT_SECONDARY));
        if ui
            .add(
                egui::TextEdit::singleline(&mut gap_secrets.appliance_token)
                    .password(true)
                    .hint_text("Owner Bearer token (0600 secret)")
                    .desired_width((ui.available_width() - 8.0).max(120.0)),
            )
            .changed()
        {
            secrets_dirty = true;
        }
    });
    if prefs_dirty {
        let _ = v7_prefs.save_default();
    }
    if secrets_dirty {
        let _ = gap_secrets.save_default();
    }

    ui.add_space(4.0);
    // Hardware profile & 4-tier badge
    if let Some(h) = health {
        let prof_name = h.profile.as_ref().map(|p| p.marketing_name.as_str()).unwrap_or(&h.model);
        let code = h.profile.as_ref().map(|p| p.codename.as_str()).unwrap_or("-");
        let dp = h.profile.as_ref().is_some_and(|p| p.has_usb_c_dp_alt_mode);
        let rfp = h.profile.as_ref().is_some_and(|p| p.has_rear_fingerprint);
        ui.label(
            egui::RichText::new(format!(
                "{prof_name} ({code}) • {} • Wallet: {} • Pin: {}% ({:.1}C)",
                h.privilege_tier,
                if h.google_wallet_safe { "AN TOÀN" } else { "Root" },
                h.battery_pct,
                h.temp_c,
            ))
            .size(11.0)
            .color(ACCENT_GREEN),
        );
        ui.label(
            egui::RichText::new(format!(
                "Xuất hình: {} • Vân tay lưng: {} • Camera2: {}",
                if dp { "USB-C DP Alt Mode (DeX)" } else { "Virtual Display / DisplayLink" },
                if rfp { "Có" } else { "Không" },
                if h.recording { format!("ĐANG QUAY {}", h.active_file) } else { "Sẵn sàng".to_string() },
            ))
            .size(10.5)
            .color(TEXT_SECONDARY),
        );
    }

    ui.add_space(6.0);
    ui.separator();
    ui.label(egui::RichText::new("Camera2 Vlog Studio (Zero MediaProjection)").font(font_semibold(11.5)).color(TEXT_PRIMARY));
    if let Some(tex) = preview_tex {
        let avail = ui.available_width().clamp(180.0, 420.0);
        ui.image((tex.id(), egui::vec2(avail, (avail * 0.5625).min(180.0))));
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
        egui::ComboBox::from_id_salt("headless_lens_combo")
            .selected_text(lens.as_str())
            .width(70.0)
            .show_ui(ui, |ui| {
                for l in ["back", "front", "wide", "tele"] {
                    if ui.selectable_label(lens.as_str() == l, l).clicked() {
                        *lens = l.to_string();
                    }
                }
            });
        ui.checkbox(torch, "Flash");
        let spawn_cam = |busy_flag: &mut bool, ev_arc: &Arc<Mutex<std::collections::VecDeque<UiEvent>>>, mode: &'static str, w: u32, h: u32| {
            let client = pixel_core::ApplianceClient::new(&v7_prefs.appliance_host, v7_prefs.appliance_port, &gap_secrets.appliance_token);
            let ln = lens.clone();
            let tr = *torch;
            let ev = Arc::clone(ev_arc);
            let cc = ctx.clone();
            *busy_flag = true;
            std::thread::spawn(move || {
                let evt = match mode {
                    "preview" => UiEvent::AppliancePreview(client.camera_preview_jpeg(&ln, 960)),
                    "photo" => UiEvent::ApplianceLog(match client.camera_photo(&ln, tr) {
                        Ok(r) => format!("Chụp ảnh: {}", r.raw),
                        Err(e) => format!("Lỗi chụp: {e}"),
                    }),
                    "rec" => UiEvent::ApplianceLog(match client.camera_record_start(&ln, w, h, 30, if w >= 3840 { 35 } else { 16 }, true, 0, 1.0, tr) {
                        Ok(r) => format!("Đang quay: {}", r.raw),
                        Err(e) => format!("Lỗi quay: {e}"),
                    }),
                    "stop" => UiEvent::ApplianceLog(match client.camera_record_stop() {
                        Ok(r) => format!("Đã dừng: {}", r.raw),
                        Err(e) => format!("Lỗi dừng: {e}"),
                    }),
                    "haptic" => UiEvent::ApplianceLog(match client.haptic("locate") {
                        Ok(r) => format!("Rung tìm máy: {}", r.raw),
                        Err(e) => format!("Lỗi rung: {e}"),
                    }),
                    _ => UiEvent::ApplianceLog("OK".to_string()),
                };
                ev.lock().unwrap().push_back(evt);
                cc.request_repaint();
            });
        };
        if icons::macos_text_button(ui, "Viewfinder", 22.0, 11.0, false, 72.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "preview", 960, 540);
        }
        if icons::macos_text_button(ui, "Chụp ảnh", 22.0, 11.0, false, 68.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "photo", 1920, 1080);
        }
        if icons::macos_text_button(ui, "Quay 1080p", 22.0, 11.0, true, 78.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "rec", 1920, 1080);
        }
        if icons::macos_text_button(ui, "Quay 4K", 22.0, 11.0, false, 64.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "rec", 3840, 2160);
        }
        if icons::macos_text_button(ui, "Dừng quay", 22.0, 11.0, false, 70.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "stop", 0, 0);
        }
        if icons::macos_text_button(ui, "Rung tìm máy", 22.0, 11.0, false, 84.0).clicked() && !busy_snapshot {
            spawn_cam(busy_out, events, "haptic", 0, 0);
        }
        if icons::macos_text_button(ui, "Làm mới tệp", 22.0, 11.0, false, 80.0).clicked() && !busy_snapshot {
            let client = pixel_core::ApplianceClient::new(&v7_prefs.appliance_host, v7_prefs.appliance_port, &gap_secrets.appliance_token);
            let ev = Arc::clone(events);
            let cc = ctx.clone();
            *busy_out = true;
            std::thread::spawn(move || {
                ev.lock().unwrap().push_back(UiEvent::ApplianceFiles(client.list_files()));
                cc.request_repaint();
            });
        }
    });

    if !files.is_empty() {
        ui.add_space(4.0);
        for f in files.iter().take(6) {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("{} ({} KB)", f.name, f.size_bytes / 1024))
                        .size(10.5)
                        .color(TEXT_PRIMARY),
                );
                if icons::icon_small_button(ui, Icon::Download, ACCENT_BLUE, "Tải về").clicked() && !busy_snapshot {
                    let client = pixel_core::ApplianceClient::new(&v7_prefs.appliance_host, v7_prefs.appliance_port, &gap_secrets.appliance_token);
                    let fname = f.name.clone();
                    let ev = Arc::clone(events);
                    let cc = ctx.clone();
                    *busy_out = true;
                    std::thread::spawn(move || {
                        let dl = ContinuityPeer::default_download_dir();
                        let msg = match client.download_file(&fname, &dl) {
                            Ok(p) => format!("Đã tải về: {}", p.display()),
                            Err(e) => format!("Lỗi tải {fname}: {e}"),
                        };
                        ev.lock().unwrap().push_back(UiEvent::ApplianceLog(msg));
                        cc.request_repaint();
                    });
                }
            });
        }
    }

    ui.add_space(6.0);
    ui.separator();
    ui.label(egui::RichText::new("Headless Provisioner 1-Chạm (ADB -> Giữ Google Wallet)").font(font_semibold(11.5)).color(TEXT_PRIMARY));
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(grant_pm, "PROJECT_MEDIA (A10–13)");
        ui.checkbox(enable_dm, "Desktop Mode (DeX)");
        if icons::macos_text_button(ui, "Provision ADB 1-Chạm", 22.0, 11.0, true, 134.0).clicked() && !busy_snapshot {
            let preferred_host = v7_prefs.appliance_host.trim().to_string();
            let serial_opt = devices
                .iter()
                .find(|d| d.online && !preferred_host.is_empty() && d.ip == preferred_host)
                .or_else(|| devices.iter().find(|d| d.online))
                .map(|d| {
                    if !d.ip.is_empty() && d.port > 0 {
                        pixel_core::discovery::format_host_port(&d.ip, d.port)
                    } else {
                        d.serial.clone()
                    }
                });
            let pm = *grant_pm;
            let dm = *enable_dm;
            let ev = Arc::clone(events);
            let cc = ctx.clone();
            *busy_out = true;
            std::thread::spawn(move || {
                let serial = serial_opt.unwrap_or_else(|| {
                    pixel_core::adb_usb::list_usb_devices()
                        .ok()
                        .and_then(|v| v.into_iter().find(|u| u.state == "device"))
                        .map(|u| u.serial)
                        .unwrap_or_else(|| format!("{preferred_host}:5555"))
                });
                let hc = pixel_core::AdbHostClient::new(&serial);
                let msg = match pixel_core::provision_device_over_adb(&serial, pm, dm, |cmd| {
                    hc.exec_shell(cmd, Duration::from_secs(6)).map_err(|e| e.to_string())
                }) {
                    Ok(rep) => format!("Provision OK ({}): {}", rep.profile.marketing_name, rep.steps.join(" | ")),
                    Err(e) => format!("Lỗi Provision: {e}"),
                };
                ev.lock().unwrap().push_back(UiEvent::ApplianceLog(msg));
                cc.request_repaint();
            });
        }
    });
    ui.label(
        egui::RichText::new("Module Root (tùy chọn): headless-module/build/omni-cute-headless-magisk-ksu.zip • BMS/NTC + Ferrite NFC • fastboot oem off-mode-charge 0")
            .size(10.0)
            .color(TEXT_SECONDARY),
    );
    ui.add_space(4.0);
    ui.label(egui::RichText::new(status_log).font(font_mono(10.0)).color(ACCENT_BLUE));
    close_clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_popover_fits_356px_without_overflow() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut prefs = StreamPrefs::default();
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        v7_prefs.virtual_display_pkg = "com.example.verylongpackagename.activity".to_string();
        let abr_atomic = std::sync::atomic::AtomicBool::new(true);
        let stats = MirrorSettingsStatsView {
            video_w: 1440,
            video_h: 2960,
            decoder_label: "VideoToolbox HEVC Zero-Copy",
            active_gpu_label: "Apple M3 Max Metal Backend (Tier-1)",
            watch_only: false,
            mode: ConnectionMode::WifiSmooth,
            active_video_codec: VideoCodec::Hevc,
            transport_stats: TransportStats::default(),
            telemetry: VideoTelemetry::default(),
            rtt_ms: 4,
            device_health: Some(DeviceHealth {
                battery_pct: 85,
                charging: true,
                battery_temp_tenths_c: 345,
                wifi_rssi: -52,
                wifi_signal_level: 4,
                screen_on: true,
                keyguard_locked: false,
                secure_screen: false,
                interactive: true,
                android_sdk: 35,
                free_ram_mb: 1840,
            }),
            abr_enabled_atomic: &abr_atomic,
            current_dir: "/sdcard/Download",
        };
        let mut pixel_screen_on = true;
        let mut last_fitted_aspect = 0.0_f32;
        let mut last_sent_vm_dims = (0, 0);
        let mut virtual_display_active = false;
        let mut active_camera_mode = CAMERA_STREAM_SCREEN as u8;
        let mut gamepad_active = false;
        let mut quick_text_draft = String::new();
        let mut close = false;

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 540.0));
        let mut pop_rect = egui::Rect::NOTHING;
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let mut state = MirrorSettingsMutView {
                        pixel_screen_on: &mut pixel_screen_on,
                        last_fitted_aspect: &mut last_fitted_aspect,
                        last_sent_vm_dims: &mut last_sent_vm_dims,
                        virtual_display_active: &mut virtual_display_active,
                        active_camera_mode: &mut active_camera_mode,
                        gamepad_active: &mut gamepad_active,
                        multicast_active_local: false,
                        quick_text_draft: &mut quick_text_draft,
                    };
                    let (r, _) = render_mirror_settings_popover(
                        ctx,
                        &mut prefs,
                        &mut v7_prefs,
                        &stats,
                        &mut state,
                        &mut close,
                    );
                    pop_rect = r;
                },
            );
        }
        assert!(pop_rect.left() >= 0.0, "settings popover clipped left: {:?}", pop_rect);
        assert!(pop_rect.right() <= 480.0, "settings popover overflowed right: {:?}", pop_rect);
        assert!(pop_rect.bottom() <= 540.0, "settings popover overflowed bottom: {:?}", pop_rect);
        assert!(pop_rect.width() <= 358.0, "settings popover width exceeded 356px: {}", pop_rect.width());
    }

    #[cfg(feature = "gap-agent")]
    fn assert_gap_modal_fits_viewport(use_vietnamese_fonts: bool) {
        let ctx = egui::Context::default();
        if use_vietnamese_fonts {
            crate::fonts::configure_vietnamese_fonts(&ctx);
        } else {
            let mut defs = egui::FontDefinitions::default();
            let prop = defs
                .families
                .get(&egui::FontFamily::Proportional)
                .cloned()
                .unwrap_or_default();
            defs.families.insert(
                egui::FontFamily::Name(std::sync::Arc::from("semibold")),
                prop.clone(),
            );
            defs.families
                .insert(egui::FontFamily::Name(std::sync::Arc::from("bold")), prop);
            ctx.set_fonts(defs);
        }
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        let mut draft = String::new();
        let mut split_ratio = 0.58_f32;
        let mut console_expanded = false;
        let mut close = false;
        let mut copy_toast = None;
        let mut action_toast = None;
        let mut v7_changed = false;
        let mut secrets_changed = false;

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(709.0, 635.0));
        let mut out = (egui::Rect::NOTHING, None, None);
        // Run two settle frames so split_row caches right-hand widths
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    out = render_gap_agent_modal(
                        ctx,
                        &mut v7_prefs,
                        &mut gap_secrets,
                        &mut gap_host,
                        &mut draft,
                        &mut split_ratio,
                        &mut console_expanded,
                        &mut close,
                        &mut copy_toast,
                        &mut action_toast,
                        &mut v7_changed,
                        &mut secrets_changed,
                    );
                },
            );
        }

        let (modal_rect, send_btn_rect, audit_card_rect) = out;
        assert!(modal_rect.width() <= 622.0, "modal width too wide: {}", modal_rect.width());
        assert!(
            modal_rect.height() <= 580.0,
            "modal height exceeds 580px cap: {}",
            modal_rect.height()
        );
        assert!(
            modal_rect.top() >= 0.0 && modal_rect.bottom() <= screen.bottom(),
            "modal clipped vertically: {:?} vs {:?}",
            modal_rect,
            screen
        );
        let send_rect = send_btn_rect.expect("Gửi A2A button must be rendered");
        assert!(
            send_rect.bottom() <= modal_rect.bottom() && send_rect.right() <= modal_rect.right(),
            "Gửi A2A button clipped: {:?} vs modal {:?}",
            send_rect,
            modal_rect
        );
        let audit_rect = audit_card_rect.expect("BLAKE3 audit card must be rendered");
        assert!(
            audit_rect.bottom() <= modal_rect.bottom() - 8.0,
            "BLAKE3 audit card sliced/clipped at bottom: {:?} vs modal {:?}",
            audit_rect,
            modal_rect
        );
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn gap_modal_fits_inside_709x635_without_vertical_clipping() {
        assert_gap_modal_fits_viewport(true);
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn gap_modal_fits_with_default_egui_fallback_fonts() {
        assert_gap_modal_fits_viewport(false);
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn gap_modal_expands_on_tall_viewport() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        gap_host.last_prompt_allowed = Some(true);
        let sample_log = (0..28)
            .map(|i| format!("line {i:02}: {{\"ok\":true,\"provider\":\"ollama_local\",\"model\":\"laya:322m-multilingual-bf16\"}}"))
            .collect::<Vec<_>>()
            .join("\n");
        gap_host.append_log("Test S1 OK", &sample_log);
        let mut draft = String::new();
        let mut split_ratio = 0.58_f32;
        let mut console_expanded = false;
        let mut close = false;
        let mut copy_toast = None;
        let mut action_toast = None;
        let mut v7_changed = false;
        let mut secrets_changed = false;

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 880.0));
        let mut out = (egui::Rect::NOTHING, None, None);
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    out = render_gap_agent_modal(
                        ctx,
                        &mut v7_prefs,
                        &mut gap_secrets,
                        &mut gap_host,
                        &mut draft,
                        &mut split_ratio,
                        &mut console_expanded,
                        &mut close,
                        &mut copy_toast,
                        &mut action_toast,
                        &mut v7_changed,
                        &mut secrets_changed,
                    );
                },
            );
        }

        let (modal_rect, _send_btn_rect, audit_card_rect) = out;
        assert!(
            modal_rect.width() > 620.0,
            "expected modal width to expand on 960px screen, got {}",
            modal_rect.width()
        );
        assert!(
            modal_rect.height() > 580.0,
            "expected modal height to expand on 880px screen, got {}",
            modal_rect.height()
        );
        assert!(
            modal_rect.top() >= 0.0 && modal_rect.bottom() <= screen.bottom(),
            "expanded modal clipped vertically: {:?} vs {:?}",
            modal_rect,
            screen
        );
        let audit_rect = audit_card_rect.expect("BLAKE3 audit card must be rendered");
        assert!(
            audit_rect.bottom() <= modal_rect.bottom() - 8.0,
            "BLAKE3 audit card clipped at bottom on tall viewport: {:?} vs modal {:?}",
            audit_rect,
            modal_rect
        );
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn gap_modal_fits_620x520_busy_and_laya() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        v7_prefs.gap_llm_provider = "openrouter".to_string();
        v7_prefs.gap_s1_provider = "ollama_local".to_string();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        gap_host.prompt_in_flight = true;
        gap_host.append_log("A2A Pending", "{\"state\":\"working\",\"model\":\"laya:322m-multilingual-bf16\"}");
        let mut draft = "kiểm tra pin và wifi".to_string();
        let mut split_ratio = 0.58_f32;
        let mut console_expanded = false;
        let mut close = false;
        let mut copy_toast = None;
        let mut action_toast = None;
        let mut v7_changed = false;
        let mut secrets_changed = false;

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(620.0, 520.0));
        let mut out = (egui::Rect::NOTHING, None, None);
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    out = render_gap_agent_modal(
                        ctx,
                        &mut v7_prefs,
                        &mut gap_secrets,
                        &mut gap_host,
                        &mut draft,
                        &mut split_ratio,
                        &mut console_expanded,
                        &mut close,
                        &mut copy_toast,
                        &mut action_toast,
                        &mut v7_changed,
                        &mut secrets_changed,
                    );
                },
            );
        }

        let (modal_rect, send_btn_rect, console_card_rect) = out;
        assert!(modal_rect.width() <= 620.0, "modal width > 620: {}", modal_rect.width());
        assert!(modal_rect.height() <= 520.0, "modal height > 520: {}", modal_rect.height());
        let send_rect = send_btn_rect.expect("Gửi A2A button must render");
        assert!(send_rect.right() <= modal_rect.right(), "send btn overflow: {:?} vs {:?}", send_rect, modal_rect);
        let console_rect = console_card_rect.expect("Console card must render");
        assert!(console_rect.height() >= 115.0, "console height too small: {}", console_rect.height());
        assert!(console_rect.bottom() <= modal_rect.bottom() - 6.0, "console overflowed modal bottom: {:?} vs {:?}", console_rect, modal_rect);
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn gap_modal_console_expand_increases_height() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        gap_host.append_log("Console", "{\"ok\":true}");
        let mut draft = String::new();
        let mut split_ratio = 0.58_f32;
        let mut console_expanded = false;
        let mut close = false;
        let mut copy_toast = None;
        let mut action_toast = None;
        let mut v7_changed = false;
        let mut secrets_changed = false;

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 640.0));
        let mut out_normal = (egui::Rect::NOTHING, None, None);
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    out_normal = render_gap_agent_modal(
                        ctx,
                        &mut v7_prefs,
                        &mut gap_secrets,
                        &mut gap_host,
                        &mut draft,
                        &mut split_ratio,
                        &mut console_expanded,
                        &mut close,
                        &mut copy_toast,
                        &mut action_toast,
                        &mut v7_changed,
                        &mut secrets_changed,
                    );
                },
            );
        }
        let h_normal = out_normal.2.expect("normal console rect").height();

        console_expanded = true;
        let mut out_exp = (egui::Rect::NOTHING, None, None);
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    out_exp = render_gap_agent_modal(
                        ctx,
                        &mut v7_prefs,
                        &mut gap_secrets,
                        &mut gap_host,
                        &mut draft,
                        &mut split_ratio,
                        &mut console_expanded,
                        &mut close,
                        &mut copy_toast,
                        &mut action_toast,
                        &mut v7_changed,
                        &mut secrets_changed,
                    );
                },
            );
        }
        let modal_rect = out_exp.0;
        let console_rect = out_exp.2.expect("expanded console rect");
        assert!(
            console_rect.height() > h_normal + 40.0,
            "expected expanded console > h_normal + 40: expanded={} vs normal={}",
            console_rect.height(),
            h_normal
        );
        assert!(
            console_rect.bottom() <= modal_rect.bottom() - 6.0,
            "expanded console overflowed modal bottom: {:?} vs {:?}",
            console_rect,
            modal_rect
        );
    }

    #[cfg(feature = "gap-agent")]
    #[test]
    fn inline_gap_body_fits_min_dashboard_without_overflow() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        gap_host.append_log("Inline", "{\"ok\":true}");
        let mut draft = String::new();
        let mut split_ratio = 0.54_f32;
        let mut console_expanded = false;
        let mut copy_toast = None;
        let mut action_toast = None;
        let mut v7_changed = false;
        let mut secrets_changed = false;

        let mut body_out = (None, None);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 540.0));
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none().inner_margin(egui::Margin::symmetric(18.0, 12.0)))
                        .show(ctx, |ui| {
                            let avail_w = ui.available_width();
                            let body_h = (ui.available_height() - 16.0).max(240.0);
                            body_out = render_gap_agent_body(
                                ui,
                                &mut v7_prefs,
                                &mut gap_secrets,
                                &mut gap_host,
                                &mut draft,
                                &mut split_ratio,
                                &mut console_expanded,
                                body_h,
                                &mut copy_toast,
                                &mut action_toast,
                                &mut v7_changed,
                                &mut secrets_changed,
                            );
                            if let Some(sb) = body_out.0 {
                                assert!(
                                    sb.right() <= ui.max_rect().left() + avail_w + 4.0,
                                    "inline GAP send button overflowed 640px min width: {:?} (avail_w={})",
                                    sb,
                                    avail_w
                                );
                            }
                            if let Some(cc) = body_out.1 {
                                assert!(
                                    cc.right() <= ui.max_rect().left() + avail_w + 4.0,
                                    "inline GAP console overflowed 640px min width: {:?} (avail_w={})",
                                    cc,
                                    avail_w
                                );
                            }
                        });
                },
            );
        }
        assert!(body_out.0.is_some(), "expected inline GAP send_btn_rect");
        assert!(body_out.1.is_some(), "expected inline GAP console_card_rect");
    }

    #[test]
    fn clearing_notifs_with_icon_texture_does_not_free_texture_on_painted_frame() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let tex_handle = ctx.load_texture(
            "notif_test_icon",
            egui::ColorImage::new([4, 4], egui::Color32::LIGHT_BLUE),
            egui::TextureOptions::LINEAR,
        );
        let tex_id = tex_handle.id();

        let mut notifs = std::collections::VecDeque::from([MirroredNotif {
            payload: NotificationPayload {
                id: "dev1".into(),
                name: "Pixel 3 XL".into(),
                os: "android".into(),
                notif_key: "0|com.example|1".into(),
                pkg: "com.example".into(),
                app_name: "Messages".into(),
                title: "OTP".into(),
                text: "Code 123456".into(),
                sub_text: String::new(),
                post_time: 1,
                can_reply: false,
                otp: "123456".into(),
                vibrate: true,
                category: String::new(),
                adb_host: "192.168.1.196".into(),
                adb_port: 5555,
                icon_png: Vec::new(),
                from_name: "Pixel 3 XL".into(),
                from_ip: "192.168.1.196".into(),
            },
            received_at: Instant::now(),
            icon_tex: Some(tex_handle),
            reply_draft: String::new(),
            reply_open: false,
            banner_dismissed: false,
        }]);
        let mut retired_textures: Vec<(egui::TextureHandle, u8)> = Vec::new();
        let tick = |graveyard: &mut Vec<(egui::TextureHandle, u8)>| {
            graveyard.retain_mut(|(_, ttl)| {
                if *ttl == 0 {
                    false
                } else {
                    *ttl -= 1;
                    true
                }
            });
        };

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 540.0));
        // Frame 0: render notif icon AND click "Xoa het" (clear + retire) in the exact same frame
        let out_clear = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                tick(&mut retired_textures);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut c_otp = None;
                    let mut o_app = None;
                    let mut d_key = None;
                    let mut d_no_key = false;
                    let mut r_sub = None;
                    for n in notifs.iter_mut() {
                        render_notif_card_graphite(
                            ui,
                            n,
                            false,
                            &mut c_otp,
                            &mut o_app,
                            &mut d_key,
                            &mut d_no_key,
                            &mut r_sub,
                        );
                    }
                });
                for mut n in std::mem::take(&mut notifs) {
                    if let Some(t) = n.icon_tex.take() {
                        retired_textures.push((t, 2));
                    }
                }
            },
        );
        let primitives_clear = ctx.tessellate(out_clear.shapes, out_clear.pixels_per_point);
        let drawn_in_clear_frame = primitives_clear.iter().any(|cp| match &cp.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.texture_id == tex_id,
            _ => false,
        });
        assert!(
            drawn_in_clear_frame,
            "expected notification icon texture to be referenced in painted frame meshes"
        );
        assert!(
            !out_clear.textures_delta.free.contains(&tex_id),
            "regression: TextureId freed in same frame it was painted (would panic in wgpu queue.submit): {:?}",
            out_clear.textures_delta.free
        );

        // Follow-up frames (3 ticks: ttl 2 -> 1 -> 0 -> drop) eventually free the retired texture
        let mut freed_later = false;
        for _ in 0..3 {
            let out_next = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    tick(&mut retired_textures);
                    egui::CentralPanel::default().show(ctx, |_ui| {});
                },
            );
            let primitives_next = ctx.tessellate(out_next.shapes, out_next.pixels_per_point);
            let drawn_next = primitives_next.iter().any(|cp| match &cp.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.texture_id == tex_id,
                _ => false,
            });
            assert!(
                !drawn_next,
                "retired notification texture should no longer be drawn on follow-up frames"
            );
            if out_next.textures_delta.free.contains(&tex_id) {
                freed_later = true;
            }
        }
        assert!(
            freed_later && retired_textures.is_empty(),
            "expected retired texture to be freed cleanly after deferred frames"
        );
    }

    #[test]
    fn notif_hub_cards_have_uniform_full_width_regardless_of_text_length() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mk = |key: &str, pkg: &str, app: &str, title: &str, text: &str, can_reply: bool, otp: &str| {
            MirroredNotif {
                payload: NotificationPayload {
                    id: "dev1".into(),
                    name: "Pixel 3 XL".into(),
                    os: "android".into(),
                    notif_key: key.into(),
                    pkg: pkg.into(),
                    app_name: app.into(),
                    title: title.into(),
                    text: text.into(),
                    sub_text: String::new(),
                    post_time: 1,
                    can_reply,
                    otp: otp.into(),
                    vibrate: false,
                    category: String::new(),
                    adb_host: "192.168.1.196".into(),
                    adb_port: 5555,
                    icon_png: Vec::new(),
                    from_name: "Pixel 3 XL".into(),
                    from_ip: "192.168.1.196".into(),
                },
                received_at: Instant::now(),
                icon_tex: None,
                reply_draft: String::new(),
                reply_open: false,
                banner_dismissed: false,
            }
        };
        let mut hub_notifs = vec![
            mk("0|tg|1", "org.telegram.messenger", "Telegram", "5 Phút Research | Channel", "Photo", false, ""),
            mk("0|wx|2", "com.google.android.googlequicksearchbox", "", "Partly cloudy, cloudy evening", "17° / 12° • See full forecast for Hanoi", false, ""),
            mk("0|ig|3", "com.instagram.barcelona", "", "1 new like", "dua_va_dau liked your reply: Mình có quán @thecosmosstation ở Cầu Giấy. Khi nào qua ủng hộ, nếu cần hỏi gì mình biết hoặc nhắn thêm cho mình nhé!", true, "482910"),
        ];
        let mut banner_notifs = vec![
            mk("0|tg|1b", "org.telegram.messenger", "Telegram", "5 Phút Research | Channel", "Photo", false, ""),
            mk("0|ig|3b", "com.instagram.barcelona", "", "1 new like", "dua_va_dau liked your reply: Mình có quán @thecosmosstation ở Cầu Giấy.", true, "482910"),
        ];

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(709.0, 635.0));
        let hub_w = (screen.width() - 20.0).clamp(280.0, 368.0);
        let banner_w = (screen.width() - 20.0).clamp(240.0, 336.0);
        let mut hub_rects = Vec::new();
        let mut banner_rects = Vec::new();
        let mut hub_area_rect = egui::Rect::NOTHING;
        let mut banner_area_rect = egui::Rect::NOTHING;

        for _ in 0..3 {
            hub_rects.clear();
            banner_rects.clear();
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let hub_out = egui::Area::new(egui::Id::new("notif_hub_popover_test"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 36.0))
                        .show(ctx, |ui| {
                            ui.set_width(hub_w);
                            ui.set_max_width(hub_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(14.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("notif_hub_list_scroll_test")
                                        .auto_shrink([false, true])
                                        .min_scrolled_height(120.0)
                                        .max_height(360.0)
                                        .show(ui, |ui| {
                                            for n in &mut hub_notifs {
                                                let mut a = None;
                                                let mut b = None;
                                                let mut c = None;
                                                let mut d = false;
                                                let mut e = None;
                                                let r = render_notif_card_graphite(
                                                    ui, n, false, &mut a, &mut b, &mut c, &mut d, &mut e,
                                                );
                                                hub_rects.push(r);
                                                ui.add_space(6.0);
                                            }
                                        });
                                });
                        });
                    hub_area_rect = hub_out.response.rect;

                    let banner_out = egui::Area::new(egui::Id::new("notif_floating_banners_test"))
                        .constrain(true)
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::LEFT_TOP, egui::vec2(10.0, 36.0))
                        .show(ctx, |ui| {
                            ui.set_width(banner_w);
                            ui.set_max_width(banner_w);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                            for n in &mut banner_notifs {
                                let mut a = None;
                                let mut b = None;
                                let mut c = None;
                                let mut d = false;
                                let mut e = None;
                                let r = render_notif_card_graphite(
                                    ui, n, true, &mut a, &mut b, &mut c, &mut d, &mut e,
                                );
                                banner_rects.push(r);
                                ui.add_space(6.0);
                            }
                        });
                    banner_area_rect = banner_out.response.rect;
                },
            );
        }

        assert_eq!(hub_rects.len(), 3);
        let first = hub_rects[0];
        assert!(first.width() >= 320.0, "expected full-width hub cards, got {first:?}");
        for (i, r) in hub_rects.iter().enumerate() {
            assert!(
                (r.width() - first.width()).abs() <= 0.5 && (r.min.x - first.min.x).abs() <= 0.5,
                "hub card[{i}] misaligned: {r:?} vs {first:?}"
            );
            assert!(
                r.max.x <= hub_area_rect.max.x + 0.5 && r.width() <= hub_w,
                "hub card[{i}] overflowed hub_w={hub_w}: {r:?} in {hub_area_rect:?}"
            );
        }

        assert_eq!(banner_rects.len(), 2);
        let bfirst = banner_rects[0];
        assert!(bfirst.width() >= banner_w - 2.0, "expected full-width banner cards, got {bfirst:?} (banner_w={banner_w})");
        for (i, r) in banner_rects.iter().enumerate() {
            assert!(
                (r.width() - bfirst.width()).abs() <= 0.5 && (r.min.x - bfirst.min.x).abs() <= 0.5,
                "banner card[{i}] misaligned: {r:?} vs {bfirst:?}"
            );
            assert!(
                r.max.x <= banner_area_rect.max.x + 0.5 && r.width() <= banner_w + 0.5,
                "banner card[{i}] overflowed banner_w={banner_w}: {r:?} in {banner_area_rect:?}"
            );
        }
    }

    #[test]
    fn headless_modal_fits_620x520_and_709x635_without_clipping() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        for (vw, vh) in [(620.0_f32, 520.0_f32), (709.0_f32, 635.0_f32)] {
            let mut prefs = crate::v7_prefs::V7Prefs::default();
            let mut secs = crate::v7_prefs::GapSecrets::default();
            let mut lens = "back".to_string();
            let mut torch = false;
            let mut gpm = true;
            let mut edm = true;
            let mut busy = false;
            let ev = Arc::new(Mutex::new(std::collections::VecDeque::new()));
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(vw, vh))),
                ..Default::default()
            };
            let mut rect = egui::Rect::NOTHING;
            let _ = ctx.run(raw, |ctx| {
                let mod_w = (ctx.screen_rect().width() - 28.0).clamp(320.0, 560.0);
                let out = egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(mod_w - 24.0);
                    let _ = render_headless_appliance_body(
                        ui,
                        &mut prefs,
                        &mut secs,
                        &mut lens,
                        &mut torch,
                        &mut gpm,
                        &mut edm,
                        false,
                        None,
                        &[],
                        None,
                        "OK",
                        &ev,
                        &[],
                        ctx,
                        &mut busy,
                    );
                });
                rect = out.response.rect;
            });
            assert!(
                rect.width() <= vw + 1.0 && rect.height() <= vh + 1.0,
                "headless modal overflowed {vw}x{vh}: {rect:?}"
            );
        }
    }
}
