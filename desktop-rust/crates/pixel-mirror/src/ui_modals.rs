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
    parse_ipv4_be, CAMERA_STREAM_FRONT, CAMERA_STREAM_REAR, CAMERA_STREAM_SCREEN,
    MIC_STATE_BT_HFP_ACTIVE, MIC_STATE_NONROOT_USE_BT_HFP, MIC_STATE_SW_INJ, ORIENT_FOLLOW_SOURCE,
    ORIENT_FORCE_LANDSCAPE, ORIENT_FORCE_PORTRAIT, ORIENT_FORCE_REV_LANDSCAPE,
    ORIENT_FORCE_REV_PORTRAIT, ORIENT_INDEPENDENT_REMOTE, VIDEO_CODEC_AUTO, VIDEO_CODEC_AV1,
    VIDEO_CODEC_H264, VIDEO_CODEC_HEVC,
};
use pixel_core::discovery::{split_host_port, DeviceStore};
use pixel_core::tunnel::RelayEndpoint;
#[cfg(feature = "gap-agent")]
use pixel_gap::policy::GuardDecision;
#[cfg(feature = "gap-agent")]
use pixel_gap::{LLM_PROVIDER_PRESETS, S1ProviderPreset, S1_PROVIDER_PRESETS};
use std::sync::atomic::Ordering;
use std::sync::Arc;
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

fn draw_selectable_chip(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    icons::icon_text_button(
        ui,
        if selected { Icon::Check } else { Icon::CircleDot },
        egui::Color32::TRANSPARENT,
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
) {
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
    let frame_resp = egui::Frame::none()
        .fill(BG_CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(12.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(tex) = &n.icon_tex {
                    ui.image((tex.id(), egui::vec2(28.0, 28.0)));
                } else {
                    icons::allocate_icon(ui, Icon::Bell, 20.0, ACCENT_BLUE);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("[{dev}] {app}"))
                                .size(11.0)
                                .color(ACCENT_BLUE),
                        );
                        if !n.payload.sub_text.is_empty() {
                            ui.label(
                                egui::RichText::new(&n.payload.sub_text)
                                    .size(10.5)
                                    .color(TEXT_TERTIARY),
                            );
                        }
                    });
                    if !n.payload.title.is_empty() {
                        ui.label(
                            egui::RichText::new(&n.payload.title)
                                .font(font_semibold(12.5))
                                .color(TEXT_PRIMARY),
                        );
                    }
                    if !n.payload.text.is_empty() {
                        ui.label(
                            egui::RichText::new(&n.payload.text)
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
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
                    if is_banner
                        && icons::macos_text_button(ui, "Ẩn", 20.0, 10.5, false, 32.0)
                            .on_hover_text("Ẩn banner (giữ trong Hub)")
                            .clicked()
                    {
                        n.banner_dismissed = true;
                    }
                });
            });

            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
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
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut n.reply_draft)
                            .hint_text("Nhập trả lời nhanh...")
                            .desired_width(210.0),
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
}

impl PixelMirrorApp {
    pub(crate) fn ui_render_modals_and_toast(&mut self, ctx: &egui::Context) {
        let esc_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));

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
                    let mut close = esc_pressed;
                    let pop_w = (ctx.screen_rect().width() - 20.0).clamp(280.0, 344.0);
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
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Capture: {} • Mic: {mic_state_str}",
                                                    st.backend_label()
                                                ))
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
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
                    if close {
                        m.show_audio_popover = false;
                    }
                }

                // 2. Orientation Popover
                if m.show_orient_popover {
                    let mut close = esc_pressed;
                    egui::Area::new(egui::Id::new("mirror_orient_popover"))
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 38.0))
                        .show(ctx, |ui| {
                            ui.set_width(310.0);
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
                    if close {
                        m.show_orient_popover = false;
                    }
                }

                // 3. Settings Popover (works in BOTH Normal & Watch-only modes)
                if m.show_settings_popover {
                    let mut close = esc_pressed;
                    let pop_w = (ctx.screen_rect().width() - 20.0).clamp(280.0, 356.0);
                    egui::Area::new(egui::Id::new("mirror_settings_popover"))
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
                                    ui.set_max_width(pop_w - 24.0);
                                    draw_graphite_card_header(
                                        ui,
                                        Icon::Settings,
                                        ACCENT_BLUE,
                                        "Cài đặt, Chất lượng & Sức khỏe",
                                        &mut close,
                                    );

                                    let max_sh = (ctx.screen_rect().height() - 120.0).clamp(260.0, 520.0);
                                    egui::ScrollArea::vertical().max_height(max_sh).show(ui, |ui| {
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
                                                        m.video_w,
                                                        m.video_h,
                                                        m.decoder.backend_label(),
                                                    ))
                                                    .font(font_mono(11.0))
                                                    .color(TEXT_PRIMARY),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&self.active_gpu_label)
                                                            .size(10.5)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .wrap(),
                                                );
                                                let abr_mbps = if m.transport_stats.applied_bitrate_kbps > 0 {
                                                    m.transport_stats.applied_bitrate_kbps as f32 / 1000.0
                                                } else {
                                                    self.prefs.bitrate_bps as f32 / 1_000_000.0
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
                                                            video_codec_label(m.active_video_codec),
                                                            m.telemetry.rs_fec_recovered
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
                                                            m.transport_stats.fec_label(),
                                                            if m.transport_stats.vrr_idle {
                                                                "Idle"
                                                            } else if self.v7_prefs.vrr_idle_enabled {
                                                                "On"
                                                            } else {
                                                                "Off"
                                                            },
                                                            if m.transport_stats.thermal_throttled {
                                                                "Throttled"
                                                            } else {
                                                                "OK"
                                                            },
                                                            m.transport_stats.pacing_us_per_pkt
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
                                                            m.telemetry.nack_sent,
                                                            m.telemetry.nack_recovered,
                                                            m.transport_stats.nack_retransmits_total,
                                                            m.telemetry.jitter_ms,
                                                            m.rtt_ms
                                                        ))
                                                        .size(10.5)
                                                        .color(ACCENT_GREEN),
                                                    )
                                                    .wrap(),
                                                );
                                            });

                                        // Device Health Card
                                        if let Some(dh) = m.device_health {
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
                                        if !watch_only {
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
                                                            if draw_compact_pill(ui, self.prefs.bitrate_bps == bps, lbl) {
                                                                self.prefs.bitrate_bps = bps;
                                                                prefs_dirty = true;
                                                                bitrate_dirty = true;
                                                            }
                                                        }
                                                    });
                                                    ui.add_space(4.0);
                                                    if icons::macos_checkbox(
                                                        ui,
                                                        &mut self.prefs.fit_vm_display,
                                                        "Khớp độ phân giải VM theo cửa sổ này",
                                                    ) {
                                                        prefs_dirty = true;
                                                        m.last_fitted_aspect = 0.0;
                                                        if !self.prefs.fit_vm_display {
                                                            m.last_sent_vm_dims = (0, 0);
                                                            reset_vm_dims_ctrl = true;
                                                        }
                                                    }
                                                    if icons::macos_checkbox(
                                                        ui,
                                                        &mut self.prefs.adaptive_bitrate,
                                                        "Aeron ABR/FEC tự động theo Wi-Fi",
                                                    ) {
                                                        m.abr_enabled_atomic.store(self.prefs.adaptive_bitrate, Ordering::Relaxed);
                                                        prefs_dirty = true;
                                                        abr_dirty = true;
                                                    }
                                                    if icons::macos_checkbox(
                                                        ui,
                                                        &mut m.pixel_screen_on,
                                                        "Bật màn hình vật lý trên Pixel",
                                                    ) {
                                                        if let Some(cc) = &m.ctrl {
                                                            cc.send_screen_power(m.pixel_screen_on);
                                                        }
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
                                                        egui::RichText::new("Omni-Cute v7.0 Codec, VRR & App Stream:")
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
                                                            if draw_compact_pill(ui, self.v7_prefs.video_codec_mode == cid, lbl) {
                                                                self.v7_prefs.video_codec_mode = cid;
                                                                v7_prefs_dirty = true;
                                                                v7_codec_dirty = true;
                                                            }
                                                        }
                                                    });
                                                    if icons::macos_checkbox(
                                                        ui,
                                                        &mut self.v7_prefs.rs_fec_enabled,
                                                        "RS-FEC (Reed-Solomon chống mất gói Wi-Fi)",
                                                    ) {
                                                        v7_prefs_dirty = true;
                                                        v7_codec_dirty = true;
                                                    }
                                                    if icons::macos_checkbox(
                                                        ui,
                                                        &mut self.v7_prefs.vrr_idle_enabled,
                                                        "Idle-Zero VRR (giảm FPS & pin khi màn hình tĩnh)",
                                                    ) {
                                                        v7_prefs_dirty = true;
                                                        v7_thermal_dirty = true;
                                                        v7_codec_dirty = true;
                                                    }
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label(egui::RichText::new("Giới hạn nhiệt:").size(11.0).color(TEXT_SECONDARY));
                                                        for (cap, lbl) in [
                                                            (0u16, "Off"),
                                                            (380u16, "38C"),
                                                            (400u16, "40C"),
                                                            (420u16, "42C"),
                                                        ] {
                                                            if draw_compact_pill(ui, self.v7_prefs.thermal_cap_tenths_c == cap, lbl) {
                                                                self.v7_prefs.thermal_cap_tenths_c = cap;
                                                                v7_prefs_dirty = true;
                                                                v7_thermal_dirty = true;
                                                            }
                                                        }
                                                    });
                                                    ui.add_space(4.0);
                                                    ui.horizontal(|ui| {
                                                        ui.add(
                                                            egui::TextEdit::singleline(&mut self.v7_prefs.virtual_display_pkg)
                                                                .hint_text("App package (VD: com.android.chrome)")
                                                                .desired_width((pop_w - 178.0).max(90.0)),
                                                        );
                                                        if icons::icon_small_button(ui, Icon::Monitor, ACCENT_BLUE, "App Display").clicked() {
                                                            let pkg = self.v7_prefs.virtual_display_pkg.trim().to_string();
                                                            m.virtual_display_active = true;
                                                            v7_prefs_dirty = true;
                                                            action_virtual_disp = Some((
                                                                true,
                                                                if pkg.is_empty() { None } else { Some(pkg) },
                                                            ));
                                                        }
                                                        if icons::macos_text_button(ui, "Màn 0", 22.0, 10.5, !m.virtual_display_active, 48.0).clicked() {
                                                            m.virtual_display_active = false;
                                                            action_virtual_disp = Some((false, None));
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
                                                            if draw_compact_pill(ui, m.active_camera_mode == mode, lbl) {
                                                                m.active_camera_mode = mode;
                                                                self.v7_prefs.virtual_camera_mode = mode;
                                                                v7_prefs_dirty = true;
                                                                action_camera_stream = Some(mode);
                                                            }
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        icons::allocate_icon(ui, Icon::Gamepad, 13.0, if m.gamepad.active { ACCENT_GREEN } else { TEXT_SECONDARY });
                                                        if icons::macos_checkbox(
                                                            ui,
                                                            &mut m.gamepad.active,
                                                            "Gamepad (WASD/Arrows/J-K-U-I)",
                                                        ) {
                                                            self.v7_prefs.gamepad_enabled = m.gamepad.active;
                                                            v7_prefs_dirty = true;
                                                            if !m.gamepad.active {
                                                                action_gamepad_reset = true;
                                                            }
                                                        }
                                                    });
                                                });

                                            if m.mode == ConnectionMode::WifiSmooth {
                                                let next_mcast = !m.multicast_active_local;
                                                let mcast_lbl = if m.multicast_active_local {
                                                    "Tắt phát Multicast 1→N"
                                                } else {
                                                    "Bật phát Multicast 1→N"
                                                };
                                                if icons::icon_text_button(
                                                    ui,
                                                    Icon::Radio,
                                                    if m.multicast_active_local {
                                                        egui::Color32::WHITE
                                                    } else {
                                                        ACCENT_GREEN
                                                    },
                                                    mcast_lbl,
                                                    26.0,
                                                    11.5,
                                                    if m.multicast_active_local {
                                                        Some(ACCENT_GREEN)
                                                    } else {
                                                        None
                                                    },
                                                    None,
                                                )
                                                .clicked()
                                                {
                                                    action_toggle_mcast = Some(next_mcast);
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
                                                            m.show_files_modal = true;
                                                            m.files_tab_apps = false;
                                                            m.show_settings_popover = false;
                                                            action_reload_dir = Some(current_dir.clone());
                                                            action_load_apps = true;
                                                        }
                                                        if icons::icon_small_button(ui, Icon::Camera, ACCENT_GREEN, "Chụp ảnh VM")
                                                            .clicked()
                                                        {
                                                            action_screenshot = true;
                                                        }
                                                        if icons::icon_small_button(ui, Icon::Image, TEXT_PRIMARY, "Gửi Ảnh Clip")
                                                            .clicked()
                                                        {
                                                            action_send_clip_img = true;
                                                        }
                                                        if icons::icon_small_button(ui, Icon::Upload, TEXT_PRIMARY, "Đẩy tệp / APK")
                                                            .clicked()
                                                        {
                                                            action_push_pick = true;
                                                        }
                                                    });
                                                    ui.add_space(5.0);
                                                    ui.horizontal(|ui| {
                                                        let resp = ui.add(
                                                            egui::TextEdit::singleline(&mut m.quick_text_draft)
                                                                .hint_text("Gõ tiếng Việt / Unicode...")
                                                                .desired_width((pop_w - 118.0).max(120.0)),
                                                        );
                                                        let enter = resp.lost_focus()
                                                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                                        if (icons::macos_text_button(ui, "Gửi", 22.0, 11.0, true, 52.0).clicked() || enter)
                                                            && !m.quick_text_draft.trim().is_empty()
                                                        {
                                                            if let Some(cc) = &m.ctrl {
                                                                cc.send_commit_text(&m.quick_text_draft);
                                                            }
                                                            m.quick_text_draft.clear();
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
                                            exit_mirror = true;
                                        }
                                    });
                                });
                        });
                    if close {
                        m.show_settings_popover = false;
                    }
                }

                // 4. VM File Explorer & App Manager Sheet
                if m.show_files_modal && !watch_only {
                    let mut close = esc_pressed;
                    let sheet_w = (ctx.screen_rect().width() - 24.0).clamp(300.0, 456.0);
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
                                                    .max_height(310.0)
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
                                                            for f in &sorted {
                                                                icons::split_row(
                                                                    ui,
                                                                    22.0,
                                                                    92.0,
                                                                    |ui| {
                                                                        if f.is_dir {
                                                                            if icons::icon_small_button(ui, Icon::Folder, ACCENT_ORANGE, &f.name)
                                                                                .clicked()
                                                                            {
                                                                                let next = if m.current_dir.ends_with('/') {
                                                                                    format!("{}{}", m.current_dir, f.name)
                                                                                } else {
                                                                                    format!("{}/{}", m.current_dir, f.name)
                                                                                };
                                                                                action_reload_dir = Some(next);
                                                                            }
                                                                        } else {
                                                                            icons::icon_label(
                                                                                ui,
                                                                                Icon::File,
                                                                                TEXT_SECONDARY,
                                                                                egui::RichText::new(&f.name)
                                                                                    .size(11.5)
                                                                                    .color(TEXT_PRIMARY),
                                                                            );
                                                                        }
                                                                    },
                                                                    |ui| {
                                                                        if !f.is_dir {
                                                                            let kb = (f.size / 1024).max(1);
                                                                            ui.label(
                                                                                egui::RichText::new(format!("{kb} KB"))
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
                                                    .max_height(310.0)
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
                                                                icons::split_row(
                                                                    ui,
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
                                                                        );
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
        // B. QR Pairing Sheet (260x260 white QR card + Live Poll + Manual 6-digit switch)
        // -------------------------------------------------------------------
        if self.show_qr_modal {
            let mut close = esc_pressed;
            let mut regen = false;
            let mut open_manual = false;
            egui::Area::new(egui::Id::new("qr_pairing_sheet"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(370.0);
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
                                let size = 260.0_f32;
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
                                        ui.label(
                                            egui::RichText::new(&self.qr_status)
                                                .size(11.5)
                                                .color(if self.qr_paired_ok { ACCENT_GREEN } else { TEXT_PRIMARY }),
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
            if regen {
                self.start_qr_pairing_session();
            }
            if open_manual {
                self.show_manual_code_modal = true;
            }
            if close {
                self.show_qr_modal = false;
                self.qr_poll_active.store(false, Ordering::SeqCst);
            }
        }

        // -------------------------------------------------------------------
        // C. Manual 6-Digit Pairing Sheet
        // -------------------------------------------------------------------
        if self.show_manual_code_modal {
            let mut close = esc_pressed;
            let mut submit = false;
            egui::Area::new(egui::Id::new("manual_pair_code_sheet"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(340.0);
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
            }
        }

        // -------------------------------------------------------------------
        // D. 4-Tab OEM Guide Sheet (matching Swift OEMGuidePopoverController)
        // -------------------------------------------------------------------
        if self.show_oem_guide {
            let mut close = esc_pressed;
            egui::Area::new(egui::Id::new("oem_guide_sheet"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(500.0);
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
            }
        }

        // -------------------------------------------------------------------
        // E. Add IP / Continuity Peer Unified Sheet
        // -------------------------------------------------------------------
        if self.show_peer_ip_modal || self.show_add_dialog {
            let mut close = esc_pressed;
            let mut connect_now = false;
            egui::Area::new(egui::Id::new("add_ip_unified_sheet"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(370.0);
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
            }
        }

        // -------------------------------------------------------------------
        // F. Dashboard Advanced Quality, Multicast & GPU Sheet
        // -------------------------------------------------------------------
        if self.show_advanced_settings && self.active.is_none() {
            let mut close = esc_pressed;
            let mut changed = false;
            egui::Area::new(egui::Id::new("dash_advanced_sheet"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_width(450.0);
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
            if changed {
                self.store.save_prefs(&self.prefs);
            }
            if close {
                self.show_advanced_settings = false;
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
            let mut close = esc_pressed;

            let y_off = if self.active.is_some() { 38.0 } else { 36.0 };
            let hub_w = (ctx.screen_rect().width() - 20.0).clamp(280.0, 368.0);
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

                            ui.horizontal(|ui| {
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
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !self.notifications.is_empty()
                                        && icons::macos_text_button(ui, "Xóa hết", 21.0, 10.5, false, 58.0)
                                            .clicked()
                                    {
                                        clear_all = true;
                                    }
                                });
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
                                    .min_scrolled_height(280.0)
                                    .max_height(360.0)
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
            }
            if prefs_dirty {
                self.store.save_prefs(&self.prefs);
            }
            if clear_all {
                let keys: Vec<String> = self
                    .notifications
                    .iter()
                    .filter(|n| !n.payload.notif_key.is_empty())
                    .map(|n| n.payload.notif_key.clone())
                    .collect();
                for k in keys {
                    self.dismiss_mirrored_notif(&k);
                }
                self.notifications.clear();
            } else if let Some(idx) = dismiss_empty_idx {
                if idx < self.notifications.len() {
                    self.notifications.remove(idx);
                }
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
            egui::Area::new(egui::Id::new("notif_floating_banners"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, y_off))
                .show(ctx, |ui| {
                    ui.set_max_width(336.0);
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
                if idx < self.notifications.len() {
                    self.notifications.remove(idx);
                }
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
                    egui::Area::new(egui::Id::new("omnidrop_mirror_card"))
                        .order(egui::Order::Foreground)
                        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -16.0))
                        .show(ctx, |ui| {
                            ui.set_max_width(320.0);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(12.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        match &card.kind {
                                            OmniDropKind::File { thumb: Some(tex), .. }
                                            | OmniDropKind::ImageClip { thumb: Some(tex), .. } => {
                                                ui.image((tex.id(), egui::vec2(36.0, 36.0)));
                                            }
                                            _ => {}
                                        }
                                        ui.vertical(|ui| {
                                            match &mut card.kind {
                                                OmniDropKind::File { path, size, .. } => {
                                                    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
                                                    let kb = (*size / 1024).max(1);
                                                    icons::icon_label(
                                                        ui,
                                                        Icon::File,
                                                        ACCENT_BLUE,
                                                        egui::RichText::new(format!("{name} ({kb} KB)"))
                                                            .font(font_semibold(12.0))
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    ui.horizontal(|ui| {
                                                        if icons::macos_text_button(ui, "Mở ngay", 21.0, 10.5, false, 58.0).clicked() {
                                                            notifications::open_file(path);
                                                        }
                                                        if icons::macos_text_button(ui, "Thư mục", 21.0, 10.5, false, 58.0).clicked() {
                                                            notifications::reveal_in_file_manager(path);
                                                        }
                                                    });
                                                }
                                                OmniDropKind::ImageClip { width, height, png_bytes, saved_path, .. } => {
                                                    icons::icon_label(
                                                        ui,
                                                        Icon::Image,
                                                        ACCENT_BLUE,
                                                        egui::RichText::new(format!("Ảnh Clip ({width}×{height})"))
                                                            .font(font_semibold(12.0))
                                                            .color(TEXT_PRIMARY),
                                                    );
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
                                                OmniDropKind::Url { url, title } => {
                                                    let ttl = if title.is_empty() { "Liên kết OmniDrop" } else { title.as_str() };
                                                    icons::icon_label(
                                                        ui,
                                                        Icon::Link,
                                                        ACCENT_BLUE,
                                                        egui::RichText::new(ttl)
                                                            .font(font_semibold(12.0))
                                                            .color(TEXT_PRIMARY),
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
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                            if icons::icon_only_button(ui, Icon::X, TEXT_SECONDARY, 20.0, false, "Đóng").clicked() {
                                                close_card = true;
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
                        self.omnidrop_cards.pop_front();
                    }
                }
            }
        }

        // -------------------------------------------------------------------
        // I2. GraphProtocol AI Agent (GAP v7.0) Modal
        // -------------------------------------------------------------------
        #[cfg(feature = "gap-agent")]
        if self.show_gap_modal {
            let mut close = esc_pressed;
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
                self.set_toast(format!("Đã copy: {txt}"));
            }
            if v7_changed {
                self.v7_prefs.save_default();
            }
            if secrets_changed {
                self.gap_secrets.save_default();
            }
            if close {
                self.show_gap_modal = false;
            }
        }

        // -------------------------------------------------------------------
        // J. Toast Overlay
        // -------------------------------------------------------------------
        if let Some((msg, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(4) {
                let y_off = if self.active.is_some() { -18.0 } else { -18.0 };
                egui::Area::new(egui::Id::new("toast_overlay"))
                    .order(egui::Order::Tooltip)
                    .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, y_off))
                    .show(ctx, |ui| {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(38, 39, 44, 244))
                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .rounding(10.0)
                            .inner_margin(egui::Margin::symmetric(14.0, 8.0))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(msg).color(TEXT_PRIMARY).size(12.0));
                            });
                    });
            } else {
                self.toast = None;
            }
        }
    }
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
#[allow(clippy::too_many_arguments)]
fn render_gap_agent_modal(
    ctx: &egui::Context,
    v7_prefs: &mut crate::v7_prefs::V7Prefs,
    gap_secrets: &mut crate::v7_prefs::GapSecrets,
    gap_host: &mut crate::gap_host::GapHost,
    prompt_draft: &mut String,
    close: &mut bool,
    copy_toast: &mut Option<String>,
    action_toast: &mut Option<String>,
    v7_changed: &mut bool,
    secrets_changed: &mut bool,
) -> (egui::Rect, Option<egui::Rect>, Option<egui::Rect>) {
    let mut modal_rect = egui::Rect::NOTHING;
    let mut send_btn_rect: Option<egui::Rect> = None;
    let mut audit_card_rect: Option<egui::Rect> = None;

    egui::Area::new(egui::Id::new("gap_ai_agent_sheet"))
        .constrain(true)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let screen = ctx.screen_rect();
            let mw = if screen.width() <= 740.0 {
                (screen.width() - 32.0).clamp(380.0, 620.0)
            } else {
                (screen.width() - 48.0).clamp(620.0, 880.0)
            };
            let modal_max_h = if screen.height() <= 660.0 {
                (screen.height() - 55.0).clamp(320.0, 580.0)
            } else {
                (screen.height() - 56.0).clamp(580.0, 960.0)
            };
            let inner_w = (mw - 28.0).max(340.0);
            ui.set_width(mw);

            let outer_resp = egui::Frame::none()
                .fill(BG_CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                .rounding(14.0)
                .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.set_max_height((modal_max_h - 24.0).max(280.0));
                    draw_graphite_card_header(
                        ui,
                        Icon::Cpu,
                        ACCENT_GREEN,
                        "GraphProtocol AI Agent (GAP v1.4.1)",
                        close,
                    );

                    let running = gap_host.is_running();
                    let status_snap = gap_host.status();
                    let scroll_max_h = (modal_max_h - 72.0).max(220.0);
                    let card_w = (inner_w - 4.0).max(320.0);
                    let frame_inner_w = (card_w - 20.0).max(280.0);

                    egui::ScrollArea::vertical()
                        .id_salt("gap_modal_scroll")
                        .auto_shrink([false, true])
                        .max_height(scroll_max_h)
                        .show(ui, |ui| {
                            ui.set_max_width(card_w);
                            ui.spacing_mut().item_spacing.y = 4.5;

                            // 1. Runtime Control & Cedar Safety Profile
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 3.5;
                                icons::split_row(
                                    ui,
                                    24.0,
                                    136.0,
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
                                            (
                                                ACCENT_GREEN,
                                                format!("GAP v1.4.1 • S1:{r_tag} • LLM:{llm_tag}"),
                                            )
                                        } else {
                                            (TEXT_SECONDARY, "GAP Gateway đang dừng".to_string())
                                        };
                                        icons::icon_label(
                                            ui,
                                            Icon::Terminal,
                                            st_col,
                                            egui::RichText::new(st_txt)
                                                .font(font_semibold(11.5))
                                                .color(st_col),
                                        );
                                    },
                                    |ui| {
                                        if running {
                                            if icons::macos_text_button(
                                                ui,
                                                "Dừng Agent",
                                                22.0,
                                                11.0,
                                                false,
                                                104.0,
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
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 3.0);
                                    ui.label(
                                        egui::RichText::new("Cedar Profile:")
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                    for (pid, lbl) in [
                                        ("strict", "Strict"),
                                        ("standard", "Standard"),
                                        ("allow-secure", "AllowSecure"),
                                    ] {
                                        if icons::macos_text_button(
                                            ui,
                                            lbl,
                                            20.0,
                                            10.5,
                                            v7_prefs.gap_safety_profile == pid,
                                            42.0,
                                        )
                                        .clicked()
                                        {
                                            v7_prefs.gap_safety_profile = pid.to_string();
                                            gap_host.set_profile(pid);
                                            *v7_changed = true;
                                        }
                                    }
                                });
                                // Compact 1-row Dual-Brain selectors (Decision S1 + LLM Planner S2)
                                let s1_preset_curr =
                                    S1ProviderPreset::for_id(&v7_prefs.gap_s1_provider);
                                let llm_preset_curr =
                                    pixel_gap::LlmProviderPreset::for_id(&v7_prefs.gap_llm_provider);

                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    ui.label(
                                        egui::RichText::new("S1 Decision:")
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                    );
                                    egui::ComboBox::from_id_salt("gap_s1_combo")
                                        .width(126.0)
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
                                                            "Bấm Áp dụng hoặc khởi động lại GAP cho S1 mới"
                                                                .to_string(),
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                    ui.label(
                                        egui::RichText::new("LLM:")
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                    );
                                    egui::ComboBox::from_id_salt("gap_llm_combo")
                                        .width(136.0)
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
                                                            "Bấm Áp dụng hoặc khởi động lại GAP cho LLM mới"
                                                                .to_string(),
                                                        );
                                                    }
                                                }
                                            }
                                        });
                                    if running {
                                        if icons::macos_text_button(
                                            ui,
                                            "Áp dụng",
                                            19.0,
                                            10.0,
                                            false,
                                            52.0,
                                        )
                                        .clicked()
                                        {
                                            gap_host.stop();
                                            if let Err(e) =
                                                gap_host.start_with_secrets(v7_prefs, gap_secrets)
                                            {
                                                *action_toast = Some(format!("Lỗi restart GAP: {e}"));
                                            } else {
                                                *action_toast =
                                                    Some("Đã khởi động lại GAP với cấu hình mới".to_string());
                                            }
                                        }
                                    }
                                });
                                if !v7_prefs.gap_llm_provider.trim().is_empty()
                                    && !v7_prefs.gap_llm_provider.eq_ignore_ascii_case("disabled")
                                {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        ui.label(
                                            egui::RichText::new("LLM Endpoint:")
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(
                                                    &mut v7_prefs.gap_llm_endpoint,
                                                )
                                                .hint_text(llm_preset_curr.default_endpoint)
                                                .desired_width((frame_inner_w - 166.0).max(120.0)),
                                            )
                                            .changed()
                                        {
                                            *v7_changed = true;
                                        }
                                        let test_resp = icons::macos_text_button(
                                            ui,
                                            if gap_host.prompt_in_flight { "..." } else { "Test LLM" },
                                            20.0,
                                            10.0,
                                            false,
                                            68.0,
                                        );
                                        if test_resp.clicked() && !gap_host.prompt_in_flight {
                                            gap_host.test_llm_async(v7_prefs, gap_secrets);
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        ui.label(
                                            egui::RichText::new("Model:")
                                                .size(10.5)
                                                .color(TEXT_SECONDARY),
                                        );
                                        let third_w = ((frame_inner_w - 154.0) / 3.0).max(66.0);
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
                                    });
                                }
                                if s1_preset_curr.id != "disabled" {
                                    if s1_preset_curr.needs_endpoint {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            ui.label(
                                                egui::RichText::new("S1 Endpoint:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_s1_endpoint,
                                                    )
                                                    .hint_text(s1_preset_curr.default_endpoint)
                                                    .desired_width((frame_inner_w - 166.0).max(120.0)),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                            let test_s1_resp = icons::macos_text_button(
                                                ui,
                                                if gap_host.prompt_in_flight { "..." } else { "Test S1" },
                                                20.0,
                                                10.0,
                                                false,
                                                68.0,
                                            );
                                            if test_s1_resp.clicked() && !gap_host.prompt_in_flight {
                                                gap_host.test_s1_async(v7_prefs, gap_secrets);
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new("S1 Model:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            let need_auth = s1_preset_curr.id != "ollama_local";
                                            let m_w = if need_auth {
                                                ((frame_inner_w - 170.0) / 3.0).max(64.0)
                                            } else {
                                                (frame_inner_w - 72.0).max(140.0)
                                            };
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
                                            if need_auth {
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
                                            }
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            ui.label(
                                                egui::RichText::new("S1 Model:")
                                                    .size(10.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                            if ui
                                                .add(
                                                    egui::TextEdit::singleline(
                                                        &mut v7_prefs.gap_s1_model,
                                                    )
                                                    .hint_text("trống = Built-in F16 (hoặc .safetensors)")
                                                    .desired_width((frame_inner_w - 156.0).max(120.0)),
                                                )
                                                .changed()
                                            {
                                                *v7_changed = true;
                                            }
                                            let test_s1_resp = icons::macos_text_button(
                                                ui,
                                                if gap_host.prompt_in_flight { "..." } else { "Test S1" },
                                                20.0,
                                                10.0,
                                                false,
                                                68.0,
                                            );
                                            if test_s1_resp.clicked() && !gap_host.prompt_in_flight {
                                                gap_host.test_s1_async(v7_prefs, gap_secrets);
                                            }
                                        });
                                    }
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 3.0);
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

                            // 2. Transport Endpoints (Compact 2-Column Grid)
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.label(
                                    egui::RichText::new("Transport Endpoints (GraphQL / A2A / MCP / IPC):")
                                        .font(font_semibold(11.5))
                                        .color(TEXT_PRIMARY),
                                );
                                let base_http = status_snap
                                    .as_ref()
                                    .and_then(|s| s.http_endpoint.clone())
                                    .unwrap_or_else(|| format!("http://{}", v7_prefs.gap_http_addr));
                                let effective_ipc = crate::v7_prefs::resolve_effective_gap_ipc_path(
                                    &v7_prefs.gap_ipc_path,
                                );
                                let ipc_ep = status_snap
                                    .as_ref()
                                    .and_then(|s| s.ipc_endpoint.clone())
                                    .unwrap_or_else(|| {
                                        if cfg!(windows) {
                                            effective_ipc
                                        } else {
                                            format!("unix://{effective_ipc}")
                                        }
                                    });
                                let mut ep_rows = vec![
                                    ("GraphQL", format!("{base_http}/graphql")),
                                    ("A2A", format!("{base_http}/a2a")),
                                    ("MCP", format!("{base_http}/mcp")),
                                    ("IPC", ipc_ep),
                                ];
                                if let Some(pqc) =
                                    status_snap.as_ref().and_then(|s| s.lan_pqc_endpoint.as_ref())
                                {
                                    ep_rows.push(("LAN+PQC", pqc.clone()));
                                }
                                let col_w = ((frame_inner_w - 8.0) * 0.5).floor().max(150.0);
                                for pair in ep_rows.chunks(2) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        for (name, url) in pair {
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(col_w, 20.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    icons::split_row(
                                                        ui,
                                                        20.0,
                                                        22.0,
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(format!(
                                                                        "{name}: {url}"
                                                                    ))
                                                                    .font(font_mono(10.0))
                                                                    .color(TEXT_SECONDARY),
                                                                )
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(url.as_str());
                                                        },
                                                        |ui| {
                                                            if icons::icon_only_button(
                                                                ui,
                                                                Icon::Clipboard,
                                                                ACCENT_BLUE,
                                                                19.0,
                                                                false,
                                                                &format!("Copy {name}"),
                                                            )
                                                            .clicked()
                                                            {
                                                                *copy_toast = Some(url.clone());
                                                            }
                                                        },
                                                    );
                                                },
                                            );
                                        }
                                    });
                                }
                            });

                            // 3. Interactive Vi/En Prompt Console + Quick Chips
                            gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.label(
                                    egui::RichText::new("Thử lệnh AI Agent (Tiếng Việt / English):")
                                        .font(font_semibold(11.5))
                                        .color(TEXT_PRIMARY),
                                );
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let input_w = (frame_inner_w - 118.0).max(160.0);
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(prompt_draft)
                                            .hint_text(
                                                "VD: nhấn nút Home / kiểm tra pin / đọc thông báo...",
                                            )
                                            .desired_width(input_w),
                                    );
                                    let enter = resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    let send_resp = icons::icon_text_button(
                                        ui,
                                        Icon::Send,
                                        egui::Color32::WHITE,
                                        if gap_host.prompt_in_flight {
                                            "Đang hỏi AI..."
                                        } else {
                                            "Gửi A2A"
                                        },
                                        23.0,
                                        11.0,
                                        Some(ACCENT_BLUE),
                                        Some(egui::Color32::WHITE),
                                    );
                                    send_btn_rect = Some(send_resp.rect);
                                    if (enter || send_resp.clicked())
                                        && !prompt_draft.trim().is_empty()
                                        && !gap_host.prompt_in_flight
                                    {
                                        let p = prompt_draft.clone();
                                        gap_host.send_prompt_async(&p);
                                    }
                                });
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
                                            && !gap_host.prompt_in_flight
                                        {
                                            *prompt_draft = chip_cmd.to_string();
                                            gap_host.send_prompt_async(chip_cmd);
                                        }
                                    }
                                });
                                if gap_host.prompt_in_flight {
                                    ui.label(
                                        egui::RichText::new("Đang hỏi AI Model (S1/S2)...")
                                            .size(10.5)
                                            .color(ACCENT_ORANGE),
                                    );
                                }
                                if !gap_host.last_prompt_output.is_empty() {
                                    let out_col = match gap_host.last_prompt_allowed {
                                        Some(true) => ACCENT_GREEN,
                                        Some(false) => ACCENT_RED,
                                        None => TEXT_SECONDARY,
                                    };
                                    let out_max_h = (modal_max_h - 360.0).clamp(96.0, 340.0);
                                    let mut clear_output = false;
                                    let mut copy_output = false;
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(14, 16, 20))
                                        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .rounding(7.0)
                                        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                                        .show(ui, |ui| {
                                            ui.set_width((frame_inner_w - 16.0).max(240.0));
                                            icons::split_row(
                                                ui,
                                                20.0,
                                                116.0,
                                                |ui| {
                                                    icons::icon_label(
                                                        ui,
                                                        Icon::Terminal,
                                                        out_col,
                                                        egui::RichText::new(
                                                            "Live JSON / S1 / LLM Output",
                                                        )
                                                        .font(font_semibold(10.5))
                                                        .color(TEXT_PRIMARY),
                                                    );
                                                },
                                                |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        if icons::macos_text_button(
                                                            ui,
                                                            "Copy",
                                                            18.0,
                                                            10.0,
                                                            false,
                                                            48.0,
                                                        )
                                                        .clicked()
                                                        {
                                                            copy_output = true;
                                                        }
                                                        if icons::macos_text_button(
                                                            ui,
                                                            "Clear",
                                                            18.0,
                                                            10.0,
                                                            false,
                                                            50.0,
                                                        )
                                                        .clicked()
                                                        {
                                                            clear_output = true;
                                                        }
                                                    });
                                                },
                                            );
                                            ui.add_space(2.0);
                                            egui::ScrollArea::vertical()
                                                .id_salt("gap_output_scroll")
                                                .auto_shrink([false, true])
                                                .max_height(out_max_h)
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(
                                                                &gap_host.last_prompt_output,
                                                            )
                                                            .font(font_mono(10.0))
                                                            .color(out_col),
                                                        )
                                                        .wrap(),
                                                    );
                                                });
                                        });
                                    if copy_output {
                                        *copy_toast = Some(gap_host.last_prompt_output.clone());
                                    }
                                    if clear_output {
                                        gap_host.last_prompt_output.clear();
                                    }
                                }
                                if let Some(err) = &gap_host.last_error {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(err)
                                                .size(10.5)
                                                .color(ACCENT_RED),
                                        )
                                        .wrap(),
                                    );
                                }
                            });

                            // 4. BLAKE3 Hash-Chained Audit Log Feed
                            let audit_resp = gap_well_frame().show(ui, |ui| {
                                ui.set_width(frame_inner_w);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                icons::split_row(
                                    ui,
                                    22.0,
                                    108.0,
                                    |ui| {
                                        icons::icon_label(
                                            ui,
                                            Icon::Shield,
                                            ACCENT_BLUE,
                                            egui::RichText::new("BLAKE3 Audit Log")
                                                .font(font_semibold(11.5))
                                                .color(TEXT_PRIMARY),
                                        );
                                    },
                                    |ui| {
                                        if icons::macos_text_button(
                                            ui,
                                            "Verify Chain",
                                            20.0,
                                            10.5,
                                            false,
                                            92.0,
                                        )
                                        .clicked()
                                        {
                                            match gap_host.verify_audit_chain() {
                                                Ok(()) => {
                                                    *action_toast = Some(
                                                        "BLAKE3 audit chain hợp lệ 100%".to_string(),
                                                    );
                                                }
                                                Err(e) => {
                                                    *action_toast =
                                                        Some(format!("Cảnh báo chain: {e}"));
                                                }
                                            }
                                        }
                                    },
                                );
                                let logs = gap_host.audit_log();
                                if logs.is_empty() {
                                    ui.label(
                                        egui::RichText::new("Chưa có sự kiện audit nào.")
                                            .size(10.5)
                                            .color(TEXT_TERTIARY),
                                    );
                                } else {
                                    for rec in logs.iter().rev().take(8) {
                                        let col = match rec.decision {
                                            GuardDecision::Allow => ACCENT_GREEN,
                                            GuardDecision::Deny => ACCENT_RED,
                                        };
                                        let short_hash =
                                            &rec.chain_hash[..rec.chain_hash.len().min(10)];
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!(
                                                    "#{} [{}] {} ({}) -> {} #{short_hash}",
                                                    rec.seq,
                                                    rec.profile.as_str(),
                                                    rec.action,
                                                    rec.target,
                                                    rec.decision.as_str()
                                                ))
                                                .font(font_mono(10.0))
                                                .color(col),
                                            )
                                            .truncate(),
                                        );
                                    }
                                }
                            });
                            audit_card_rect = Some(audit_resp.response.rect);
                        });
                });
            modal_rect = outer_resp.response.rect;
        });

    (modal_rect, send_btn_rect, audit_card_rect)
}

#[cfg(all(test, feature = "gap-agent"))]
mod tests {
    use super::*;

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

    #[test]
    fn gap_modal_fits_inside_709x635_without_vertical_clipping() {
        assert_gap_modal_fits_viewport(true);
    }

    #[test]
    fn gap_modal_fits_with_default_egui_fallback_fonts() {
        assert_gap_modal_fits_viewport(false);
    }

    #[test]
    fn gap_modal_expands_on_tall_viewport() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut v7_prefs = crate::v7_prefs::V7Prefs::default();
        let mut gap_secrets = crate::v7_prefs::GapSecrets::default();
        let mut gap_host = crate::gap_host::GapHost::new();
        gap_host.last_prompt_allowed = Some(true);
        gap_host.last_prompt_output = (0..28)
            .map(|i| format!("line {i:02}: {{\"ok\":true,\"provider\":\"ollama_local\",\"model\":\"laya:322m-multilingual-bf16\"}}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut draft = String::new();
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
}
