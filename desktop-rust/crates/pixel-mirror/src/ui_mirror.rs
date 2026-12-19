use crate::app::{ConnectionMode, PixelMirrorApp};
use crate::decoder::video_codec_label;
use crate::fonts::{font_mono, font_semibold};
use crate::gpu_video::{is_zero_copy_metal_active, make_video_paint_callback};
use crate::icons::{
    self, Icon, ACCENT_BLUE, ACCENT_GREEN, ACCENT_ORANGE, ACCENT_RED, BG_CARD, BG_CARD_HOVER,
    BG_MIRROR_CHROME, BG_WELL, BORDER_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use eframe::egui;
use pixel_core::control::{
    CMD_DOWN, CMD_MOVE, CMD_PINCH_DOWN, CMD_PINCH_MOVE, CMD_PINCH_UP, CMD_UP,
    ORIENT_FORCE_LANDSCAPE, ORIENT_FORCE_PORTRAIT, ORIENT_FORCE_REV_LANDSCAPE,
    ORIENT_FORCE_REV_PORTRAIT, ORIENT_INDEPENDENT_REMOTE,
};
use pixel_core::coord::{
    compute_video_rect_rotated, map_touch_rotated, rotate_scroll_delta, DEFAULT_VM_SNAP_TOLERANCE,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) fn compute_mirror_target_inner_size(eff_aspect: f32, mon_w: f32, mon_h: f32) -> (f32, f32) {
    let safe_aspect = eff_aspect.max(0.2);
    let max_w = (mon_w * 0.86).round().max(480.0);
    let max_h = (mon_h - 40.0).max(400.0);

    let (mut canvas_w, mut canvas_h) = if safe_aspect >= 1.0 {
        let h = (mon_h * 0.62).round().clamp(440.0, 720.0).min(max_h);
        let w = (h * safe_aspect).round();
        (w, h)
    } else {
        let h = (mon_h * 0.88).round().clamp(540.0, 960.0).min(max_h);
        let w = (h * safe_aspect).round();
        (w, h)
    };
    if canvas_w > max_w {
        canvas_w = max_w;
        canvas_h = (canvas_w / safe_aspect).round();
    }
    if canvas_h > max_h {
        canvas_h = max_h;
        canvas_w = (canvas_h * safe_aspect).round();
    }
    (canvas_w.max(376.0) + 4.0, canvas_h.max(344.0) + 36.0)
}

pub(crate) fn align_vm_display_dims_for_orient(vw: i32, vh: i32, orient_mode: i32) -> (i32, i32) {
    match orient_mode {
        ORIENT_FORCE_LANDSCAPE | ORIENT_FORCE_REV_LANDSCAPE => (vw.max(vh), vw.min(vh)),
        ORIENT_FORCE_PORTRAIT | ORIENT_FORCE_REV_PORTRAIT => (vw.min(vh), vw.max(vh)),
        _ => (vw, vh),
    }
}

fn paint_rounded_video_frame_mask(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    mask_color: egui::Color32,
    border_color: egui::Color32,
) {
    if !rect.is_positive() {
        return;
    }
    let r = radius.min(rect.width() * 0.45).min(rect.height() * 0.45);
    if r >= 1.5 {
        let segs = 14usize;
        let corners = [
            // Top-left
            (
                rect.left_top(),
                egui::pos2(rect.min.x + r, rect.min.y + r),
                std::f32::consts::PI,
                std::f32::consts::PI * 1.5,
            ),
            // Top-right
            (
                rect.right_top(),
                egui::pos2(rect.max.x - r, rect.min.y + r),
                -std::f32::consts::FRAC_PI_2,
                0.0,
            ),
            // Bottom-right
            (
                rect.right_bottom(),
                egui::pos2(rect.max.x - r, rect.max.y - r),
                0.0,
                std::f32::consts::FRAC_PI_2,
            ),
            // Bottom-left
            (
                rect.left_bottom(),
                egui::pos2(rect.min.x + r, rect.max.y - r),
                std::f32::consts::FRAC_PI_2,
                std::f32::consts::PI,
            ),
        ];

        for (outer, center, a0, a1) in corners {
            let mut mesh = egui::Mesh::default();
            mesh.vertices.push(egui::epaint::Vertex {
                pos: outer,
                uv: egui::epaint::WHITE_UV,
                color: mask_color,
            });
            for i in 0..=segs {
                let t = i as f32 / segs as f32;
                let a = a0 + (a1 - a0) * t;
                let pt = egui::pos2(center.x + r * a.cos(), center.y + r * a.sin());
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: pt,
                    uv: egui::epaint::WHITE_UV,
                    color: mask_color,
                });
            }
            for i in 1..=(segs as u32) {
                mesh.indices.push(0);
                mesh.indices.push(i);
                mesh.indices.push(i + 1);
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        painter.rect_stroke(
            rect,
            egui::Rounding::same(r),
            egui::Stroke::new(1.0_f32, border_color),
        );
    } else {
        painter.rect_stroke(
            rect,
            egui::Rounding::ZERO,
            egui::Stroke::new(1.0_f32, border_color),
        );
    }
}

impl PixelMirrorApp {
    pub(crate) fn ui_render_mirror(&mut self, ctx: &egui::Context) {
        let mut exit_mirror = false;
        let mut orient_dirty = false;
        let mut prefs_dirty = false;
        let mut action_toggle_fullscreen = false;
        let mut action_toggle_notif_hub = false;
        let mut action_wake_unlock = false;
        let mut action_type_secret: Option<String> = None;
        let mut pending_secure_action: Option<(String, i32, f64, f64, bool, i32, String)> = None;

        let Some(m) = self.active.as_mut() else {
            return;
        };

        if let Some(os_fs) = ctx.input(|i| i.viewport().fullscreen) {
            if Some(os_fs) != m.last_os_fullscreen {
                m.last_os_fullscreen = Some(os_fs);
                m.is_fullscreen = os_fs;
            }
        }

        if m.connected {
            if let Some(cc) = &m.ctrl {
                if m.last_keepalive.elapsed() >= Duration::from_secs(1) {
                    m.last_keepalive = Instant::now();
                    cc.send_keepalive();
                }
                if m.last_ping.elapsed() >= Duration::from_secs(2) {
                    m.last_ping = Instant::now();
                    let seq = cc.send_ping();
                    m.ping_tracker.lock().unwrap().record(seq, false);
                }
            }
        }

        let watch_only = m.watch_only_multicast;
        let rot_quarter =
            if watch_only || self.prefs.orientation_mode as i32 == ORIENT_INDEPENDENT_REMOTE {
                self.prefs.remote_local_rot & 3
            } else {
                0
            };
        let adb_opt = m.adb.clone();
        let current_dir = m.current_dir.clone();
        let device_ip_copy = m.device.ip.clone();
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let hovering_file = !watch_only && ctx.input(|i| !i.raw.hovered_files.is_empty());

        let any_popover_open = m.show_audio_popover
            || m.show_orient_popover
            || m.show_settings_popover
            || m.show_files_modal
            || self.show_notif_hub;

        // Topbar reveal logic (smooth fade in fullscreen; always visible in windowed mode matching Swift 32px chrome)
        let hover_pos = ctx.input(|i| i.pointer.hover_pos());
        let pointer_near_top = hover_pos.map(|p| p.y <= 52.0).unwrap_or(false);
        if pointer_near_top || any_popover_open || !m.connected {
            m.last_toolbar_reveal = Instant::now();
        }
        let target_alpha = if !m.is_fullscreen
            || pointer_near_top
            || any_popover_open
            || m.last_toolbar_reveal.elapsed() < Duration::from_millis(3000)
        {
            1.0
        } else {
            0.0
        };
        let alpha_delta = target_alpha - m.toolbar_alpha;
        if alpha_delta.abs() > 0.02 {
            m.toolbar_alpha += alpha_delta.signum() * alpha_delta.abs().min(0.2);
            ctx.request_repaint_after(Duration::from_millis(20));
        } else {
            m.toolbar_alpha = target_alpha;
        }

        let haptic_active = m
            .last_haptic
            .as_ref()
            .map(|(_, at)| at.elapsed() < Duration::from_millis(450))
            .unwrap_or(false);
        if haptic_active {
            ctx.request_repaint_after(Duration::from_millis(40));
        }

        // 1. Unified 32px Dark Titanium Top Chrome Bar (exact Swift 10+1 HUD order)
        let notif_n = self.notifications.len();
        let show_top_chrome = !m.is_fullscreen || m.toolbar_alpha > 0.05;
        if show_top_chrome {
            let is_fs = m.is_fullscreen;
            let screen_w = ctx.screen_rect().width();
            let hud_btn_count = if watch_only { 6.0_f32 } else { 11.0_f32 };
            let hud_stack_w = hud_btn_count * 20.0 + (hud_btn_count - 1.0) * 1.5;
            let top_frame = egui::Frame::none()
                .fill(BG_MIRROR_CHROME)
                .inner_margin(egui::Margin {
                    left: if cfg!(target_os = "macos") && !is_fs {
                        78.0
                    } else {
                        10.0
                    },
                    right: 8.0,
                    top: 0.0,
                    bottom: 0.0,
                });

            let mut draw_topbar_body = |ui: &mut egui::Ui| {
                    if m.is_fullscreen {
                        ui.set_opacity(m.toolbar_alpha);
                    }
                    let panel_rect = ui.max_rect();
                    let drag_max_x =
                        (panel_rect.max.x - hud_stack_w - 8.0).max(panel_rect.min.x + 12.0);
                    let drag_rect = egui::Rect::from_min_max(
                        panel_rect.min,
                        egui::pos2(drag_max_x, panel_rect.max.y),
                    );
                    let drag_resp = ui.interact(
                        drag_rect,
                        ui.id().with("mirror_topbar_drag"),
                        egui::Sense::drag(),
                    );
                    if drag_resp.drag_started() && !m.is_fullscreen {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }

                    let zc_label = if is_zero_copy_metal_active() {
                        "Zero-Copy IOSurface->Metal"
                    } else {
                        "GPU YUV Upload"
                    };
                    let mut tip = format!(
                        "{}×{} • {} • {} | {} | {} | RS-FEC:{} | VRR:{} | Thermal:{}",
                        m.video_w,
                        m.video_h,
                        video_codec_label(m.active_video_codec),
                        zc_label,
                        m.decoder.backend_label(),
                        self.active_gpu_label,
                        if self.v7_prefs.rs_fec_enabled { "On" } else { "Off" },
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
                            "Normal"
                        },
                    );
                    if let Some(dh) = m.device_health {
                        let wifi_part = if dh.wifi_rssi > -120 {
                            format!(" • Wi-Fi {} dBm ({}/4)", dh.wifi_rssi, dh.wifi_signal_level)
                        } else {
                            String::new()
                        };
                        tip.push_str(&format!(
                            "\nPin {}% • {:.1}°C{wifi_part} • RAM {} MB • SDK {}",
                            dh.battery_pct,
                            dh.temp_celsius(),
                            dh.free_ram_mb,
                            dh.android_sdk
                        ));
                    }

                    let avail_left_w = (panel_rect.width() - hud_stack_w - 10.0).max(0.0);

                    icons::split_row(
                        ui,
                        30.0,
                        hud_stack_w + 4.0,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let dot_col = if m.connected { ACCENT_GREEN } else { ACCENT_ORANGE };
                            let (dot_rect, _) =
                                ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 3.5, dot_col);

                            let zc_short = if is_zero_copy_metal_active() { "ZC•" } else { "" };
                            let rs_total = m.telemetry.fec_recovered + m.telemetry.rs_fec_recovered;
                            let tele_str = if !m.connected {
                                if avail_left_w >= 110.0 {
                                    "Đang kết nối...".to_string()
                                } else {
                                    "...".to_string()
                                }
                            } else if avail_left_w >= 215.0 {
                                if rs_total > 0 {
                                    format!(
                                        "{}{}fps • {:.1}M • {} • +{}",
                                        zc_short,
                                        m.telemetry.fps,
                                        m.telemetry.mbps,
                                        video_codec_label(m.active_video_codec),
                                        rs_total
                                    )
                                } else {
                                    format!(
                                        "{}{}fps • {:.1}M • {}",
                                        zc_short,
                                        m.telemetry.fps,
                                        m.telemetry.mbps,
                                        video_codec_label(m.active_video_codec)
                                    )
                                }
                            } else if avail_left_w >= 82.0 {
                                format!("{}fps • {:.1}M", m.telemetry.fps, m.telemetry.mbps)
                            } else {
                                format!("{}f", m.telemetry.fps)
                            };

                            let mode_ico = match m.mode {
                                ConnectionMode::Usb => Icon::Usb,
                                ConnectionMode::WifiSmooth => Icon::Zap,
                                ConnectionMode::WifiFull => Icon::Wifi,
                            };
                            let (mrect, _) =
                                ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                            icons::draw_icon(ui.painter(), mrect, mode_ico, TEXT_SECONDARY);

                            let lbl_resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(tele_str)
                                            .font(font_mono(11.0))
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(tip);
                            let _ = lbl_resp;

                            if let Some(dh) = m.device_health {
                                let rem_for_pill =
                                    (ui.available_width() - if haptic_active { 16.0 } else { 0.0 })
                                        .max(0.0);
                                let h_col = if dh.battery_pct <= 15 {
                                    ACCENT_RED
                                } else if dh.charging {
                                    ACCENT_GREEN
                                } else {
                                    TEXT_SECONDARY
                                };
                                let chg = if dh.charging { "+" } else { "" };
                                let mut candidates: Vec<String> = Vec::with_capacity(3);
                                if dh.wifi_rssi > -120 {
                                    candidates.push(format!(
                                        "{}%{chg} • {:.0}°C • {}dBm",
                                        dh.battery_pct,
                                        dh.temp_celsius(),
                                        dh.wifi_rssi
                                    ));
                                }
                                candidates.push(format!(
                                    "{}%{chg} • {:.0}°C",
                                    dh.battery_pct,
                                    dh.temp_celsius()
                                ));
                                candidates.push(format!("{}%", dh.battery_pct));

                                for cand in candidates {
                                    let galley = ui.painter().layout_no_wrap(
                                        cand,
                                        font_semibold(10.0),
                                        h_col,
                                    );
                                    let pill_w = galley.size().x + 12.0;
                                    if pill_w <= rem_for_pill {
                                        let (pr, _) = ui.allocate_exact_size(
                                            egui::vec2(pill_w, 16.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            pr,
                                            7.0,
                                            egui::Color32::from_white_alpha(20),
                                        );
                                        ui.painter().galley(
                                            egui::pos2(
                                                pr.min.x + 6.0,
                                                pr.center().y - galley.size().y * 0.5,
                                            ),
                                            galley,
                                            h_col,
                                        );
                                        break;
                                    }
                                }
                            }

                            if haptic_active {
                                let (hr, _) =
                                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                                icons::draw_icon(ui.painter(), hr, Icon::Vibrate, ACCENT_BLUE);
                            }
                        },
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 1.5;

                            // 1..5 Navigation & Security buttons (hidden in watch_only)
                            if !watch_only {
                                let lock_active = m
                                    .device_health
                                    .map(|d| d.keyguard_locked)
                                    .unwrap_or(false)
                                    || m.secure_ui.as_ref().map(|s| s.locked).unwrap_or(false);
                                if icons::ghost_icon_button(
                                    ui,
                                    Icon::Lock,
                                    if lock_active { ACCENT_GREEN } else { TEXT_PRIMARY },
                                    20.0,
                                    lock_active,
                                    "Đánh thức & Mở khóa (⌘U)",
                                )
                                .clicked()
                                {
                                    action_wake_unlock = true;
                                }

                                let sec_detected = m.device_health.map(|d| d.secure_screen).unwrap_or(false)
                                    || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false);
                                let sec_active = m.secure_ui_pinned
                                    || (sec_detected && !m.secure_ui_dismissed);
                                if icons::ghost_icon_button(
                                    ui,
                                    Icon::Shield,
                                    if sec_active { ACCENT_BLUE } else { TEXT_PRIMARY },
                                    20.0,
                                    sec_active,
                                    "Màn hình bảo mật (FLAG_SECURE Accessibility)",
                                )
                                .clicked()
                                {
                                    if sec_active {
                                        m.secure_ui_pinned = false;
                                        m.secure_ui_dismissed = true;
                                    } else {
                                        m.secure_ui_pinned = true;
                                        m.secure_ui_dismissed = false;
                                        pending_secure_action = Some((
                                            "refresh".into(),
                                            -1,
                                            -1.0,
                                            -1.0,
                                            false,
                                            0,
                                            String::new(),
                                        ));
                                    }
                                }

                                if icons::ghost_icon_button(
                                    ui,
                                    Icon::ChevronLeft,
                                    TEXT_PRIMARY,
                                    20.0,
                                    false,
                                    "Back (Chuột phải / ⌘B)",
                                )
                                .clicked()
                                {
                                    if let Some(cc) = &m.ctrl {
                                        cc.send_key_tap(4);
                                    }
                                }

                                if icons::ghost_icon_button(
                                    ui,
                                    Icon::CircleDot,
                                    TEXT_PRIMARY,
                                    20.0,
                                    false,
                                    "Home (⌘H)",
                                )
                                .clicked()
                                {
                                    if let Some(cc) = &m.ctrl {
                                        cc.send_key_tap(3);
                                    }
                                }

                                if icons::ghost_icon_button(
                                    ui,
                                    Icon::Layers,
                                    TEXT_PRIMARY,
                                    20.0,
                                    false,
                                    "Đa nhiệm (⌘S)",
                                )
                                .clicked()
                                {
                                    if let Some(cc) = &m.ctrl {
                                        cc.send_key_tap(187);
                                    }
                                }
                            }

                            // 6. Audio Mixer Button (1:1 Swift status coloring)
                            let (aud_ico, aud_col) = if m.audio_status.feedback_tripped {
                                (Icon::AlertTriangle, ACCENT_ORANGE)
                            } else if self.prefs.media_audio_mode == 0 && self.prefs.call_audio_mode == 0 {
                                (Icon::VolumeX, TEXT_SECONDARY)
                            } else if self.prefs.media_audio_mode == 1 {
                                (Icon::Volume2, egui::Color32::from_rgb(56, 189, 248))
                            } else {
                                (Icon::Volume2, ACCENT_GREEN)
                            };
                            if icons::ghost_icon_button(
                                ui,
                                aud_ico,
                                aud_col,
                                20.0,
                                m.show_audio_popover,
                                if watch_only {
                                    "Bật/tắt tiếng Multicast"
                                } else {
                                    "Âm thanh 3 chế độ & Mic Uplink"
                                },
                            )
                            .clicked()
                            {
                                if watch_only {
                                    self.prefs.media_audio_mode =
                                        if self.prefs.media_audio_mode == 0 { 2 } else { 0 };
                                    if let Some(p) =
                                        m.audio_player_slot.lock().unwrap().as_ref()
                                    {
                                        p.set_muted(self.prefs.media_audio_mode == 0);
                                    }
                                    prefs_dirty = true;
                                } else {
                                    m.show_audio_popover = !m.show_audio_popover;
                                    m.show_orient_popover = false;
                                    m.show_settings_popover = false;
                                }
                            }

                            // 7. Orientation Button
                            if icons::ghost_icon_button(
                                ui,
                                Icon::RotateCw,
                                if m.show_orient_popover {
                                    ACCENT_BLUE
                                } else {
                                    TEXT_PRIMARY
                                },
                                20.0,
                                m.show_orient_popover,
                                "Chế độ xoay & Xoay độc lập (⌘R xoay nhanh)",
                            )
                            .clicked()
                            {
                                m.show_orient_popover = !m.show_orient_popover;
                                m.show_audio_popover = false;
                                m.show_settings_popover = false;
                            }

                            // 8. Settings Button (works in watch_only too!)
                            let set_col = if m.show_settings_popover {
                                ACCENT_BLUE
                            } else if self.prefs.fit_vm_display {
                                egui::Color32::from_rgb(56, 189, 248)
                            } else if m.multicast_active_local {
                                ACCENT_GREEN
                            } else {
                                TEXT_PRIMARY
                            };
                            if icons::ghost_icon_button(
                                ui,
                                Icon::Settings,
                                set_col,
                                20.0,
                                m.show_settings_popover,
                                "Cài đặt, Bitrate, Tệp & Sức khỏe thiết bị",
                            )
                            .clicked()
                            {
                                m.show_settings_popover = !m.show_settings_popover;
                                m.show_audio_popover = false;
                                m.show_orient_popover = false;
                            }

                            // 9. Notification Hub Bell + Badge
                            let bell_resp = icons::ghost_icon_button(
                                ui,
                                Icon::Bell,
                                if self.show_notif_hub || notif_n > 0 {
                                    ACCENT_BLUE
                                } else {
                                    TEXT_PRIMARY
                                },
                                20.0,
                                self.show_notif_hub,
                                "Trung tâm thông báo Android",
                            );
                            if notif_n > 0 {
                                let br = bell_resp.rect;
                                ui.painter().circle_filled(
                                    egui::pos2(br.max.x - 4.0, br.min.y + 4.0),
                                    3.6,
                                    ACCENT_RED,
                                );
                            }
                            if bell_resp.clicked() {
                                action_toggle_notif_hub = true;
                            }

                            // 10. Always-on-Top Pin Button
                            if icons::ghost_icon_button(
                                ui,
                                Icon::Pin,
                                if self.prefs.always_on_top {
                                    ACCENT_BLUE
                                } else {
                                    TEXT_TERTIARY
                                },
                                20.0,
                                self.prefs.always_on_top,
                                "Ghim nổi cửa sổ",
                            )
                            .clicked()
                            {
                                self.prefs.always_on_top = !self.prefs.always_on_top;
                                prefs_dirty = true;
                            }

                            // 11. Fullscreen Button
                            let fs_ico = if m.is_fullscreen {
                                Icon::Minimize2
                            } else {
                                Icon::Maximize2
                            };
                            if icons::ghost_icon_button(
                                ui,
                                fs_ico,
                                if m.is_fullscreen {
                                    ACCENT_BLUE
                                } else {
                                    TEXT_PRIMARY
                                },
                                20.0,
                                m.is_fullscreen,
                                "Toàn màn hình (⌘F)",
                            )
                            .clicked()
                            {
                                action_toggle_fullscreen = true;
                            }
                        },
                    );
            };

            if is_fs {
                egui::Area::new(egui::Id::new("mirror_fullscreen_topbar"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(0.0, 0.0))
                    .show(ctx, |ui| {
                        top_frame.show(ui, |ui| {
                            let inner_w = (screen_w - 18.0).max(100.0);
                            ui.set_min_size(egui::vec2(inner_w, 32.0));
                            ui.set_max_size(egui::vec2(inner_w, 32.0));
                            draw_topbar_body(ui);
                        });
                    });
            } else {
                egui::TopBottomPanel::top("mirror_unified_topbar")
                    .exact_height(32.0)
                    .frame(top_frame)
                    .show(ctx, |ui| draw_topbar_body(ui));
            }
        }

        // 2. Central Video Canvas Stage (`2px` bezel in windowed, `0` in fullscreen; 22px rounded video frame mask)
        let bezel = if m.is_fullscreen { 0.0_f32 } else { 2.0_f32 };
        let corner_radius = if m.is_fullscreen { 0.0_f32 } else { 22.0_f32 };
        let mut avail_rect = ctx.screen_rect();

        let central_frame = egui::Frame::none()
            .fill(BG_MIRROR_CHROME)
            .inner_margin(egui::Margin::symmetric(bezel, bezel));

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                avail_rect = avail;
                ui.painter().rect_filled(avail, 0.0, BG_MIRROR_CHROME);

                let raw_w = m.video_w.max(1) as f32;
                let raw_h = m.video_h.max(1) as f32;
                let src_aspect = raw_w / raw_h;
                let eff_aspect = if rot_quarter % 2 == 1 {
                    1.0 / src_aspect.max(0.1)
                } else {
                    src_aspect
                };

                let orient_mode_i = self.prefs.orientation_mode as i32;
                let is_force_landscape = matches!(
                    orient_mode_i,
                    ORIENT_FORCE_LANDSCAPE | ORIENT_FORCE_REV_LANDSCAPE
                );
                let is_force_portrait = matches!(
                    orient_mode_i,
                    ORIENT_FORCE_PORTRAIT | ORIENT_FORCE_REV_PORTRAIT
                );
                let orient_axis_flipped = m.last_fitted_aspect > 0.0
                    && ((eff_aspect >= 1.0) != (m.last_fitted_aspect >= 1.0));
                let allow_resize = !self.prefs.fit_vm_display
                    || is_force_landscape
                    || is_force_portrait
                    || orient_axis_flipped
                    || (m.last_fitted_aspect == 0.0 && eff_aspect >= 1.0);

                if m.video_w > 0
                    && m.video_h > 0
                    && m.decoder.total_decoded_frames() > 0
                    && !m.is_fullscreen
                    && allow_resize
                    && (eff_aspect - m.last_fitted_aspect).abs() > 0.015
                {
                    m.last_fitted_aspect = eff_aspect;
                    let (mon_w, mon_h) = ctx
                        .input(|i| i.viewport().monitor_size.map(|s| (s.x, s.y)))
                        .unwrap_or((1512.0, 982.0));
                    let (win_w, win_h) = compute_mirror_target_inner_size(eff_aspect, mon_w, mon_h);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        win_w, win_h,
                    )));
                }

                let tol = if self.prefs.fit_vm_display {
                    DEFAULT_VM_SNAP_TOLERANCE
                } else {
                    0.0
                };
                let vr = compute_video_rect_rotated(
                    avail.width(),
                    avail.height(),
                    src_aspect,
                    tol,
                    rot_quarter,
                );
                let target_rect = egui::Rect::from_min_size(
                    egui::pos2(avail.min.x + vr.x, avail.min.y + vr.y),
                    egui::vec2(vr.width, vr.height),
                );

                let layout_matches_orient = !((is_force_landscape && avail.width() < avail.height())
                    || (is_force_portrait && avail.width() > avail.height()));
                if self.prefs.fit_vm_display
                    && m.connected
                    && layout_matches_orient
                    && m.last_resize_check.elapsed() >= Duration::from_millis(450)
                {
                    m.last_resize_check = Instant::now();
                    let ppp = ctx.pixels_per_point();
                    let raw_vw = ((avail.width() * ppp).round() as i32).clamp(480, 2560) & !1;
                    let raw_vh = ((avail.height() * ppp).round() as i32).clamp(480, 2560) & !1;
                    let (vw, vh) =
                        align_vm_display_dims_for_orient(raw_vw, raw_vh, orient_mode_i);
                    if (vw - m.last_sent_vm_dims.0).abs() > 24
                        || (vh - m.last_sent_vm_dims.1).abs() > 24
                    {
                        m.last_sent_vm_dims = (vw, vh);
                        if let Some(cc) = &m.ctrl {
                            cc.send_set_vm_display(vw, vh, 420);
                        }
                    }
                }

                if m.decoder.total_decoded_frames() > 0 {
                    ui.painter().add(make_video_paint_callback(
                        target_rect,
                        Arc::clone(&m.decoder),
                        self.wgpu_target_format,
                        rot_quarter,
                    ));
                    paint_rounded_video_frame_mask(
                        ui.painter(),
                        target_rect,
                        corner_radius,
                        BG_MIRROR_CHROME,
                        egui::Color32::from_white_alpha(20),
                    );
                } else {
                    egui::Area::new(egui::Id::new("mirror_connecting_card"))
                        .order(egui::Order::Middle)
                        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                        .show(ctx, |ui| {
                            ui.set_max_width(300.0);
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(14.0)
                                .inner_margin(egui::Margin::symmetric(20.0, 18.0))
                                .show(ui, |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.add(egui::Spinner::new().size(24.0).color(ACCENT_BLUE));
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(&m.device.name)
                                                .font(font_semibold(15.0))
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(&m.status)
                                                .size(12.0)
                                                .color(TEXT_SECONDARY),
                                        );
                                        ui.add_space(12.0);
                                        if icons::macos_text_button(
                                            ui,
                                            "Hủy & Quay lại",
                                            28.0,
                                            12.0,
                                            false,
                                            136.0,
                                        )
                                        .clicked()
                                        {
                                            exit_mirror = true;
                                        }
                                    });
                                });
                        });
                }

                // Draw cyan pinch visual indicator dots when pinching
                if m.pinch_active {
                    if let Some(((x0, y0), (x1, y1))) = m.pinch_dots {
                        for (dx, dy) in [(x0, y0), (x1, y1)] {
                            let c = egui::pos2(dx, dy);
                            ui.painter().circle_filled(
                                c,
                                10.0,
                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 170),
                            );
                            ui.painter().circle_stroke(
                                c,
                                10.0,
                                egui::Stroke::new(1.6_f32, egui::Color32::WHITE),
                            );
                        }
                        ui.painter().line_segment(
                            [egui::pos2(x0, y0), egui::pos2(x1, y1)],
                            egui::Stroke::new(
                                1.2_f32,
                                egui::Color32::from_rgba_unmultiplied(56, 189, 248, 120),
                            ),
                        );
                    }
                }

                if hovering_file {
                    ui.painter().rect_filled(
                        avail,
                        corner_radius,
                        egui::Color32::from_rgba_unmultiplied(10, 132, 255, 85),
                    );
                    let drop_ico_rect = egui::Rect::from_center_size(
                        avail.center() - egui::vec2(0.0, 24.0),
                        egui::vec2(38.0, 38.0),
                    );
                    icons::draw_icon(
                        ui.painter(),
                        drop_ico_rect,
                        Icon::Download,
                        egui::Color32::WHITE,
                    );
                    ui.painter().text(
                        avail.center() + egui::vec2(0.0, 14.0),
                        egui::Align2::CENTER_CENTER,
                        "Thả tệp / APK vào đây để gửi vào VM",
                        font_semibold(15.5),
                        egui::Color32::WHITE,
                    );
                }

                // Touch + Pinch (Trackpad & Ctrl+Drag) + Scroll + Keyboard + IME + Shortcuts
                let sec_detected = m.device_health.map(|d| d.secure_screen).unwrap_or(false)
                    || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false);
                let show_secure_overlay = !watch_only
                    && (m.secure_ui_pinned || (sec_detected && !m.secure_ui_dismissed));
                let overlay_modal_up = show_secure_overlay
                    || m.show_settings_popover
                    || m.show_audio_popover
                    || m.show_orient_popover
                    || m.show_files_modal
                    || self.show_notif_hub;
                let resp = ui.interact(
                    avail,
                    ui.id().with("video_touch"),
                    egui::Sense::click_and_drag(),
                );
                let over_overlay = overlay_modal_up || ctx.is_pointer_over_area();

                let (primary_down, primary_pressed, press_origin, latest_pos, scroll, zoom, modifiers, events, window_focused) =
                    ctx.input(|i| {
                        (
                            i.pointer.primary_down(),
                            i.pointer.button_pressed(egui::PointerButton::Primary),
                            i.pointer.press_origin(),
                            i.pointer.latest_pos(),
                            i.smooth_scroll_delta,
                            i.zoom_delta(),
                            i.modifiers,
                            i.events.clone(),
                            i.focused,
                        )
                    });
                let ctrl_only_drag_mod = modifiers.ctrl && !modifiers.mac_cmd;
                let cmd_or_ctrl = modifiers.mac_cmd || modifiers.ctrl;

                if let Some(cc) = &m.ctrl {
                    if !watch_only {
                        if !window_focused {
                            if m.pointer_down {
                                m.pointer_down = false;
                                cc.send_touch(CMD_UP, m.last_touch_nx, m.last_touch_ny);
                            }
                            if m.gamepad.active {
                                for gev in m.gamepad.reset_events() {
                                    cc.send_gamepad_event(gev);
                                }
                            }
                            if m.pinch_active {
                                if let Some(((x0, y0), (x1, y1))) = m.pinch_dots.take() {
                                    let pt0 = map_touch_rotated(
                                        x0 - avail.min.x,
                                        y0 - avail.min.y,
                                        avail.width(),
                                        avail.height(),
                                        src_aspect,
                                        tol,
                                        rot_quarter,
                                    );
                                    let pt1 = map_touch_rotated(
                                        x1 - avail.min.x,
                                        y1 - avail.min.y,
                                        avail.width(),
                                        avail.height(),
                                        src_aspect,
                                        tol,
                                        rot_quarter,
                                    );
                                    cc.send_pinch(CMD_PINCH_UP, pt0.nx, pt0.ny, pt1.nx, pt1.ny);
                                }
                                m.pinch_active = false;
                                m.pinch_idle_frames = 0;
                                m.pinch_last_zoom_at = None;
                                m.last_pinch_dist = 8000.0;
                            }
                        }
                        if !m.pointer_down && !m.pinch_active && primary_pressed && !over_overlay && window_focused {
                            if let Some(pos) = resp.interact_pointer_pos().or(press_origin) {
                                let pt = map_touch_rotated(
                                    pos.x - avail.min.x,
                                    pos.y - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                if pt.inside {
                                    if ctrl_only_drag_mod {
                                        let center = target_rect.center();
                                        let p0_screen = egui::pos2(
                                            (2.0 * center.x - pos.x).clamp(target_rect.min.x, target_rect.max.x),
                                            (2.0 * center.y - pos.y).clamp(target_rect.min.y, target_rect.max.y),
                                        );
                                        let p1_screen = egui::pos2(
                                            pos.x.clamp(target_rect.min.x, target_rect.max.x),
                                            pos.y.clamp(target_rect.min.y, target_rect.max.y),
                                        );
                                        let pt0 = map_touch_rotated(
                                            p0_screen.x - avail.min.x,
                                            p0_screen.y - avail.min.y,
                                            avail.width(),
                                            avail.height(),
                                            src_aspect,
                                            tol,
                                            rot_quarter,
                                        );
                                        let pt1 = map_touch_rotated(
                                            p1_screen.x - avail.min.x,
                                            p1_screen.y - avail.min.y,
                                            avail.width(),
                                            avail.height(),
                                            src_aspect,
                                            tol,
                                            rot_quarter,
                                        );
                                        m.pinch_active = true;
                                        m.pinch_idle_frames = 0;
                                        m.pinch_last_zoom_at = Some(Instant::now());
                                        m.pinch_dots = Some((
                                            (p0_screen.x, p0_screen.y),
                                            (p1_screen.x, p1_screen.y),
                                        ));
                                        cc.send_pinch(CMD_PINCH_DOWN, pt0.nx, pt0.ny, pt1.nx, pt1.ny);
                                    } else {
                                        m.pointer_down = true;
                                        m.last_touch_nx = pt.nx.clamp(0, 65535);
                                        m.last_touch_ny = pt.ny.clamp(0, 65535);
                                        cc.send_touch(CMD_DOWN, m.last_touch_nx, m.last_touch_ny);
                                    }
                                }
                            }
                        } else if m.pinch_active && primary_down && ctrl_only_drag_mod {
                            if let Some(pos) = resp.interact_pointer_pos().or(latest_pos) {
                                let center = target_rect.center();
                                let p0_screen = egui::pos2(
                                    (2.0 * center.x - pos.x).clamp(target_rect.min.x, target_rect.max.x),
                                    (2.0 * center.y - pos.y).clamp(target_rect.min.y, target_rect.max.y),
                                );
                                let p1_screen = egui::pos2(
                                    pos.x.clamp(target_rect.min.x, target_rect.max.x),
                                    pos.y.clamp(target_rect.min.y, target_rect.max.y),
                                );
                                let pt0 = map_touch_rotated(
                                    p0_screen.x - avail.min.x,
                                    p0_screen.y - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                let pt1 = map_touch_rotated(
                                    p1_screen.x - avail.min.x,
                                    p1_screen.y - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                m.pinch_last_zoom_at = Some(Instant::now());
                                m.pinch_dots = Some((
                                    (p0_screen.x, p0_screen.y),
                                    (p1_screen.x, p1_screen.y),
                                ));
                                cc.send_pinch(CMD_PINCH_MOVE, pt0.nx, pt0.ny, pt1.nx, pt1.ny);
                            }
                        } else if m.pinch_active
                            && (!primary_down || !ctrl_only_drag_mod)
                            && (zoom - 1.0).abs() <= 0.002
                            && m.pinch_last_zoom_at
                                .map(|t| t.elapsed() >= Duration::from_millis(200))
                                .unwrap_or(true)
                        {
                            if let Some(((x0, y0), (x1, y1))) = m.pinch_dots.take() {
                                let pt0 = map_touch_rotated(
                                    x0 - avail.min.x,
                                    y0 - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                let pt1 = map_touch_rotated(
                                    x1 - avail.min.x,
                                    y1 - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                cc.send_pinch(CMD_PINCH_UP, pt0.nx, pt0.ny, pt1.nx, pt1.ny);
                            }
                            m.pinch_active = false;
                            m.pinch_idle_frames = 0;
                            m.pinch_last_zoom_at = None;
                            m.last_pinch_dist = 8000.0;
                        } else if m.pointer_down && primary_down {
                            if let Some(pos) = resp.interact_pointer_pos().or(latest_pos) {
                                let cx = pos.x.clamp(target_rect.min.x, target_rect.max.x);
                                let cy = pos.y.clamp(target_rect.min.y, target_rect.max.y);
                                let pt = map_touch_rotated(
                                    cx - avail.min.x,
                                    cy - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                m.last_touch_nx = pt.nx.clamp(0, 65535);
                                m.last_touch_ny = pt.ny.clamp(0, 65535);
                                cc.send_touch(CMD_MOVE, m.last_touch_nx, m.last_touch_ny);
                            }
                        } else if m.pointer_down && !primary_down {
                            m.pointer_down = false;
                            if let Some(pos) = resp.interact_pointer_pos().or(latest_pos) {
                                let cx = pos.x.clamp(target_rect.min.x, target_rect.max.x);
                                let cy = pos.y.clamp(target_rect.min.y, target_rect.max.y);
                                let pt = map_touch_rotated(
                                    cx - avail.min.x,
                                    cy - avail.min.y,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                m.last_touch_nx = pt.nx.clamp(0, 65535);
                                m.last_touch_ny = pt.ny.clamp(0, 65535);
                            }
                            cc.send_touch(CMD_UP, m.last_touch_nx, m.last_touch_ny);
                        }

                        if !over_overlay && resp.secondary_clicked() {
                            cc.send_key_tap(4);
                        }
                        if !over_overlay && resp.middle_clicked() {
                            cc.send_key_tap(3);
                        }

                        if !over_overlay {
                            if let Some(hover) = resp.hover_pos() {
                                let hx = hover.x - avail.min.x;
                                let hy = hover.y - avail.min.y;
                                let pt = map_touch_rotated(
                                    hx,
                                    hy,
                                    avail.width(),
                                    avail.height(),
                                    src_aspect,
                                    tol,
                                    rot_quarter,
                                );
                                if pt.inside {
                                    if (zoom - 1.0).abs() > 0.002 {
                                        m.last_pinch_dist =
                                            (m.last_pinch_dist * zoom).clamp(2000.0, 28000.0);
                                        let px_d = (m.last_pinch_dist / 65535.0)
                                            * target_rect.height().min(target_rect.width());
                                        let y0 = (hover.y - px_d)
                                            .clamp(target_rect.min.y, target_rect.max.y);
                                        let y1 = (hover.y + px_d)
                                            .clamp(target_rect.min.y, target_rect.max.y);
                                        let p0 = map_touch_rotated(
                                            hx,
                                            y0 - avail.min.y,
                                            avail.width(),
                                            avail.height(),
                                            src_aspect,
                                            tol,
                                            rot_quarter,
                                        );
                                        let p1 = map_touch_rotated(
                                            hx,
                                            y1 - avail.min.y,
                                            avail.width(),
                                            avail.height(),
                                            src_aspect,
                                            tol,
                                            rot_quarter,
                                        );
                                        m.pinch_dots = Some(((hover.x, y0), (hover.x, y1)));
                                        m.pinch_idle_frames = 0;
                                        m.pinch_last_zoom_at = Some(Instant::now());
                                        if !m.pinch_active {
                                            m.pinch_active = true;
                                            cc.send_pinch(
                                                CMD_PINCH_DOWN,
                                                p0.nx,
                                                p0.ny,
                                                p1.nx,
                                                p1.ny,
                                            );
                                        } else {
                                            cc.send_pinch(
                                                CMD_PINCH_MOVE,
                                                p0.nx,
                                                p0.ny,
                                                p1.nx,
                                                p1.ny,
                                            );
                                        }
                                    } else if !cmd_or_ctrl
                                        && (scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5)
                                    {
                                        let vm = (scroll.y * 40.0).round() as i32;
                                        let hm = (-scroll.x * 40.0).round() as i32;
                                        let (hm_rot, vm_rot) =
                                            rotate_scroll_delta(hm, vm, rot_quarter);
                                        cc.send_scroll(pt.nx, pt.ny, vm_rot, hm_rot);
                                    }
                                }
                            }
                        }
                        if m.pinch_active {
                            ctx.request_repaint_after(Duration::from_millis(60));
                        }
                    }

                    // Gamepad Passthrough OR Keyboard + IME + Mirror Shortcuts
                    if !ctx.wants_keyboard_input() {
                        if m.gamepad.active && !watch_only && !over_overlay && window_focused {
                            let gp_events = ctx.input(|i| m.gamepad.poll_egui_input(i));
                            for gev in gp_events {
                                cc.send_gamepad_event(gev);
                            }
                        }
                        if !watch_only && !over_overlay && window_focused && !m.gamepad.active {
                            ctx.output_mut(|o| {
                                o.ime = Some(egui::output::IMEOutput {
                                    rect: target_rect,
                                    cursor_rect: egui::Rect::from_min_size(
                                        egui::pos2(target_rect.center().x, target_rect.max.y - 24.0),
                                        egui::vec2(2.0, 18.0),
                                    ),
                                });
                            });
                        }
                        if !over_overlay {
                        for ev in events {
                            match ev {
                                egui::Event::Paste(text) if !watch_only && !m.gamepad.active && !text.is_empty() => {
                                    self.last_synced_clip = text.clone();
                                    cc.send_paste_text(&text);
                                }
                                egui::Event::Copy if !watch_only && !m.gamepad.active => {
                                    cc.send_copy_sync();
                                }
                                egui::Event::Cut if !watch_only && !m.gamepad.active => {
                                    cc.send_key_action(52, 2, 0x1000);
                                }
                                egui::Event::Ime(egui::ImeEvent::Commit(s))
                                    if !watch_only && !m.gamepad.active && !s.is_empty() =>
                                {
                                    cc.send_commit_text(&s);
                                }
                                egui::Event::Text(text)
                                    if !watch_only && !m.gamepad.active && !cmd_or_ctrl && !text.is_empty() =>
                                {
                                    cc.send_commit_text(&text);
                                }
                                egui::Event::Key {
                                    key,
                                    pressed: true,
                                    modifiers: kmods,
                                    ..
                                } => {
                                    let is_cmd = kmods.mac_cmd || kmods.ctrl;
                                    if is_cmd {
                                        match key {
                                            egui::Key::W => exit_mirror = true,
                                            egui::Key::F => action_toggle_fullscreen = true,
                                            egui::Key::R => {
                                                self.prefs.orientation_mode =
                                                    ORIENT_INDEPENDENT_REMOTE as u8;
                                                self.prefs.remote_local_rot =
                                                    (self.prefs.remote_local_rot + 1) & 3;
                                                prefs_dirty = true;
                                                orient_dirty = true;
                                            }
                                            egui::Key::B if !watch_only => cc.send_key_tap(4),
                                            egui::Key::H if !watch_only => cc.send_key_tap(3),
                                            egui::Key::S if !watch_only => cc.send_key_tap(187),
                                            egui::Key::U if !watch_only => action_wake_unlock = true,
                                            egui::Key::D if !watch_only => {
                                                m.pixel_screen_on = !m.pixel_screen_on;
                                                cc.send_screen_power(m.pixel_screen_on);
                                            }
                                            egui::Key::A if !watch_only => {
                                                cc.send_key_action(29, 2, 0x1000);
                                            }
                                            _ => {}
                                        }
                                        continue;
                                    }
                                    if !watch_only && !m.gamepad.active {
                                        let code = match key {
                                            egui::Key::Enter => Some(66),
                                            egui::Key::Backspace => Some(67),
                                            egui::Key::Delete => Some(112),
                                            egui::Key::Tab => Some(61),
                                            egui::Key::Escape => Some(4),
                                            egui::Key::Home => Some(122),
                                            egui::Key::End => Some(123),
                                            egui::Key::PageUp => Some(92),
                                            egui::Key::PageDown => Some(93),
                                            egui::Key::ArrowUp => Some(19),
                                            egui::Key::ArrowDown => Some(20),
                                            egui::Key::ArrowLeft => Some(21),
                                            egui::Key::ArrowRight => Some(22),
                                            _ => None,
                                        };
                                        if let Some(kc) = code {
                                            cc.send_key_tap(kc);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        }
                    }
                }
            });

        // 3. Unlock Pill + Secure UI Overlay (ALWAYS outside toolbar_alpha so they never vanish!)
        let locked_now = !watch_only
            && m.connected
            && (m.device_health.map(|d| d.keyguard_locked).unwrap_or(false)
                || m.secure_ui.as_ref().map(|s| s.locked).unwrap_or(false));
        let sec_detected = m.device_health.map(|d| d.secure_screen).unwrap_or(false)
            || m.secure_ui.as_ref().map(|s| s.secure).unwrap_or(false);
        let show_secure_overlay = !watch_only
            && (m.secure_ui_pinned || (sec_detected && !m.secure_ui_dismissed));

        if locked_now {
            egui::Area::new(egui::Id::new("mirror_unlock_pill"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, avail_rect.min.y + 10.0))
                .show(ctx, |ui| {
                    if icons::icon_text_button(
                        ui,
                        Icon::Lock,
                        egui::Color32::WHITE,
                        "Đánh thức & Mở khóa (⌘U)",
                        28.0,
                        12.0,
                        Some(ACCENT_GREEN),
                        Some(egui::Color32::WHITE),
                    )
                    .clicked()
                    {
                        action_wake_unlock = true;
                    }
                });
        }

        if show_secure_overlay {
            let ov_w = (avail_rect.width() - 24.0).clamp(260.0, 424.0);
            let ov_h = (avail_rect.height() - 48.0).clamp(320.0, 580.0);
            let ov_pos = egui::pos2(
                (avail_rect.center().x - ov_w * 0.5).max(avail_rect.min.x + 12.0),
                (avail_rect.center().y - ov_h * 0.5).max(avail_rect.min.y + 16.0),
            );
            egui::Area::new(egui::Id::new("mirror_secure_ui_overlay"))
                .constrain(true)
                .order(egui::Order::Foreground)
                .fixed_pos(ov_pos)
                .show(ctx, |ui| {
                    ui.set_width(ov_w);
                    ui.set_max_width(ov_w);
                    ui.set_max_height(ov_h);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0_f32, ACCENT_BLUE))
                        .rounding(14.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            let ttl = m
                                .secure_ui
                                .as_ref()
                                .map(|s| {
                                    if !s.title.is_empty() {
                                        s.title.clone()
                                    } else if !s.pkg.is_empty() {
                                        s.pkg.clone()
                                    } else {
                                        "Màn hình bảo mật (FLAG_SECURE)".into()
                                    }
                                })
                                .unwrap_or_else(|| "Màn hình bảo mật (FLAG_SECURE)".into());

                            icons::split_row(
                                ui,
                                26.0,
                                118.0,
                                |ui| {
                                    icons::icon_label(
                                        ui,
                                        Icon::Shield,
                                        ACCENT_BLUE,
                                        egui::RichText::new(ttl)
                                            .font(font_semibold(12.5))
                                            .color(TEXT_PRIMARY),
                                    );
                                },
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if icons::icon_small_button(
                                        ui,
                                        Icon::RefreshCw,
                                        TEXT_PRIMARY,
                                        "Làm mới",
                                    )
                                    .clicked()
                                    {
                                        pending_secure_action = Some((
                                            "refresh".into(),
                                            -1,
                                            -1.0,
                                            -1.0,
                                            false,
                                            0,
                                            String::new(),
                                        ));
                                    }
                                    if icons::icon_only_button(
                                        ui,
                                        Icon::X,
                                        TEXT_SECONDARY,
                                        22.0,
                                        false,
                                        "Đóng lớp Secure UI",
                                    )
                                    .clicked()
                                    {
                                        m.secure_ui_pinned = false;
                                        m.secure_ui_dismissed = true;
                                    }
                                },
                            );

                            ui.label(
                                egui::RichText::new(
                                    "Android ẩn hình FLAG_SECURE khi không root. Dùng nút/ô bên dưới để điều khiển & nhập PIN/mật khẩu qua Accessibility.",
                                )
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                            );
                            ui.add_space(6.0);

                            egui::ScrollArea::vertical()
                                .id_salt("secure_ui_scroll")
                                .auto_shrink([false, true])
                                .max_height((ov_h - 90.0).max(150.0))
                                .show(ui, |ui| {
                            let canvas_h = (ov_h - 195.0).clamp(130.0, 360.0);
                            if let Some(snap) = m.secure_ui.clone() {
                                let aspect = (snap.w.max(1) as f32) / (snap.h.max(1) as f32);
                                let aw = ui.available_width().max(140.0);
                                let mut box_w = aw;
                                let mut box_h = box_w / aspect.max(0.25);
                                if box_h > canvas_h {
                                    box_h = canvas_h;
                                    box_w = box_h * aspect;
                                }
                                let (canvas_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(box_w.max(140.0), box_h.max(150.0)),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect(
                                    canvas_rect,
                                    10.0,
                                    BG_WELL,
                                    egui::Stroke::new(1.0_f32, BORDER_SUBTLE),
                                );
                                if snap.nodes.is_empty() {
                                    ui.painter().text(
                                        canvas_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "Chưa có node tương tác.\nBấm Làm mới hoặc kiểm tra Accessibility trên OmniAgent.",
                                        egui::FontId::proportional(12.0),
                                        TEXT_SECONDARY,
                                    );
                                } else {
                                    let clip = canvas_rect.intersect(ui.clip_rect());
                                    let mut canvas_ui = ui.new_child(
                                        egui::UiBuilder::new().max_rect(canvas_rect),
                                    );
                                    canvas_ui.set_clip_rect(clip);
                                    canvas_ui.style_mut().wrap_mode =
                                        Some(egui::TextWrapMode::Truncate);

                                    let cw = canvas_rect.width().max(26.0);
                                    let ch = canvas_rect.height().max(20.0);
                                    let sx = cw / (snap.w.max(1) as f32);
                                    let sy = ch / (snap.h.max(1) as f32);
                                    for node in &snap.nodes {
                                        let min_x =
                                            (node.b[0] as f32 * sx).clamp(0.0, (cw - 26.0).max(0.0));
                                        let min_y =
                                            (node.b[1] as f32 * sy).clamp(0.0, (ch - 20.0).max(0.0));
                                        let max_x = (node.b[2] as f32 * sx)
                                            .clamp((min_x + 26.0).min(cw), cw);
                                        let max_y = (node.b[3] as f32 * sy)
                                            .clamp((min_y + 20.0).min(ch), ch);
                                        let nrect = egui::Rect::from_min_max(
                                            egui::pos2(
                                                canvas_rect.min.x + min_x,
                                                canvas_rect.min.y + min_y,
                                            ),
                                            egui::pos2(
                                                canvas_rect.min.x + max_x,
                                                canvas_rect.min.y + max_y,
                                            ),
                                        );
                                        let is_input = node.e
                                            || node.k == "password"
                                            || node.k == "input";
                                        let interactive = node.c
                                            || is_input
                                            || node.k == "button"
                                            || node.k == "switch"
                                            || node.k == "check";
                                        let label = node.display_label();
                                        if interactive {
                                            let fill = if is_input {
                                                egui::Color32::from_rgb(38, 48, 66)
                                            } else if node.ck {
                                                egui::Color32::from_rgb(34, 72, 52)
                                            } else {
                                                BG_CARD_HOVER
                                            };
                                            let stroke =
                                                if node.f || node.id == m.secure_target_node {
                                                    ACCENT_BLUE
                                                } else {
                                                    BORDER_SUBTLE
                                                };
                                            let display = if is_input {
                                                format!("[] {label}")
                                            } else {
                                                label.clone()
                                            };
                                            let btn = egui::Button::new(
                                                egui::RichText::new(display)
                                                    .size(11.0)
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .fill(fill)
                                            .stroke(egui::Stroke::new(1.0_f32, stroke))
                                            .rounding(6.0);
                                            let resp = canvas_ui.put(nrect, btn);
                                            let clicked = if label.is_empty() {
                                                resp.clicked()
                                            } else {
                                                resp.on_hover_text(label).clicked()
                                            };
                                            if clicked {
                                                if is_input {
                                                    m.secure_target_node = node.id;
                                                }
                                                let cx = ((node.b[0] + node.b[2]) as f64 * 0.5)
                                                    / (snap.w.max(1) as f64);
                                                let cy = ((node.b[1] + node.b[3]) as f64 * 0.5)
                                                    / (snap.h.max(1) as f64);
                                                pending_secure_action = Some((
                                                    "click".into(),
                                                    node.id,
                                                    cx,
                                                    cy,
                                                    false,
                                                    0,
                                                    String::new(),
                                                ));
                                            }
                                        } else if !label.is_empty() {
                                            let tclip = nrect.intersect(clip);
                                            if tclip.width() >= 12.0 && tclip.height() >= 10.0 {
                                                canvas_ui.painter_at(tclip).text(
                                                    egui::pos2(nrect.min.x + 2.0, nrect.center().y),
                                                    egui::Align2::LEFT_CENTER,
                                                    label,
                                                    egui::FontId::proportional(11.0),
                                                    TEXT_SECONDARY,
                                                );
                                            }
                                        }
                                    }
                                }
                            } else {
                                ui.allocate_ui(egui::vec2(ui.available_width(), canvas_h), |ui| {
                                    ui.centered_and_justified(|ui| {
                                        ui.label(
                                            egui::RichText::new(
                                                "Đang đợi OmniAgent gửi giao diện qua :5567...",
                                            )
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                        );
                                    });
                                });
                            }

                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                                if icons::icon_text_button(
                                    ui,
                                    Icon::Lock,
                                    egui::Color32::WHITE,
                                    "Mở khóa",
                                    24.0,
                                    11.5,
                                    Some(ACCENT_GREEN),
                                    Some(egui::Color32::WHITE),
                                )
                                .clicked()
                                {
                                    action_wake_unlock = true;
                                }
                                if icons::icon_small_button(
                                    ui,
                                    Icon::ArrowLeft,
                                    TEXT_PRIMARY,
                                    "Quay lại",
                                )
                                .clicked()
                                {
                                    pending_secure_action = Some((
                                        "global".into(),
                                        -1,
                                        -1.0,
                                        -1.0,
                                        false,
                                        1,
                                        String::new(),
                                    ));
                                }
                            });

                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                                let edit_resp = ui.add(
                                    egui::TextEdit::singleline(&mut m.secure_secret_draft)
                                        .password(true)
                                        .hint_text("PIN / Mật khẩu (ẩn cục bộ)...")
                                        .desired_width((ui.available_width() - 184.0).clamp(96.0, 220.0)),
                                );
                                let enter_submit = edit_resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if (enter_submit
                                    || icons::icon_text_button(
                                        ui,
                                        Icon::Key,
                                        egui::Color32::WHITE,
                                        "Gửi Agent",
                                        24.0,
                                        11.5,
                                        Some(ACCENT_BLUE),
                                        Some(egui::Color32::WHITE),
                                    )
                                    .clicked())
                                    && !m.secure_secret_draft.is_empty()
                                {
                                    let secret = std::mem::take(&mut m.secure_secret_draft);
                                    pending_secure_action = Some((
                                        "set_text".into(),
                                        m.secure_target_node,
                                        -1.0,
                                        -1.0,
                                        true,
                                        0,
                                        secret,
                                    ));
                                }
                                if icons::icon_small_button(
                                    ui,
                                    Icon::Keyboard,
                                    TEXT_PRIMARY,
                                    "Phím cứng",
                                )
                                .clicked()
                                    && !m.secure_secret_draft.is_empty()
                                {
                                    let mut secret = std::mem::take(&mut m.secure_secret_draft);
                                    secret.push('\n');
                                    action_type_secret = Some(secret);
                                }
                            });
                                });
                        });
                });
        }

        // Apply dirty flags & actions outside ActiveMirror mutable borrow
        if action_toggle_fullscreen {
            let mut target_fs = false;
            let mut restore_top = self.prefs.always_on_top;
            if let Some(m) = &mut self.active {
                m.is_fullscreen = !m.is_fullscreen;
                target_fs = m.is_fullscreen;
                if m.is_fullscreen {
                    m.restore_pin_after_fs = self.prefs.always_on_top;
                } else {
                    if m.restore_pin_after_fs {
                        self.prefs.always_on_top = true;
                    }
                    restore_top = self.prefs.always_on_top;
                }
            }
            if target_fs {
                self.apply_window_level(ctx, false);
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.apply_window_level(ctx, restore_top);
            }
        }
        if prefs_dirty {
            self.store.save_prefs(&self.prefs);
        }
        if orient_dirty {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_orientation(
                        self.prefs.orientation_mode as i32,
                        self.prefs.force_ignore_app_orient,
                    );
                }
            }
        }
        if action_wake_unlock {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_wake_unlock(true);
                }
            }
            self.dispatch_secure_ui_action(&device_ip_copy, "wake_unlock", -1, -1.0, -1.0, false, 0, "");
            self.dispatch_secure_ui_action(&device_ip_copy, "refresh", -1, -1.0, -1.0, false, 0, "");
        }
        if let Some(secret) = action_type_secret {
            if let Some(m) = &self.active {
                if let Some(cc) = &m.ctrl {
                    cc.send_type_secret(&secret);
                }
            }
        }
        if let Some((act, node_id, nx, ny, submit, global_action, secret)) = pending_secure_action {
            self.dispatch_secure_ui_action(
                &device_ip_copy,
                &act,
                node_id,
                nx,
                ny,
                submit,
                global_action,
                &secret,
            );
        }
        if !dropped.is_empty() {
            if let Some(adb) = adb_opt {
                for df in dropped {
                    if let Some(path) = df.path {
                        self.push_or_install_path_async(adb.clone(), path, current_dir.clone());
                    }
                }
            }
        }
        if action_toggle_notif_hub {
            self.show_notif_hub = !self.show_notif_hub;
        }
        if exit_mirror {
            self.handle_exit_mirror(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_inner_size_balances_portrait_and_landscape() {
        let (pw, ph) = compute_mirror_target_inner_size(1440.0 / 2960.0, 1512.0, 982.0);
        assert!(ph > pw);
        assert!(pw >= 380.0);
        assert!(ph <= 982.0);

        let (lw, lh) = compute_mirror_target_inner_size(2560.0 / 1440.0, 1512.0, 982.0);
        assert!(lw > lh);
        assert!(lw >= 900.0 && lw <= 1340.0);
        assert!(lh >= 550.0 && lh <= 780.0);
    }

    #[test]
    fn align_vm_dims_enforces_orientation_order() {
        assert_eq!(
            align_vm_display_dims_for_orient(904, 1720, ORIENT_FORCE_LANDSCAPE),
            (1720, 904)
        );
        assert_eq!(
            align_vm_display_dims_for_orient(904, 1720, ORIENT_FORCE_REV_LANDSCAPE),
            (1720, 904)
        );
        assert_eq!(
            align_vm_display_dims_for_orient(1720, 904, ORIENT_FORCE_PORTRAIT),
            (904, 1720)
        );
        assert_eq!(
            align_vm_display_dims_for_orient(1720, 904, ORIENT_FORCE_REV_PORTRAIT),
            (904, 1720)
        );
        assert_eq!(
            align_vm_display_dims_for_orient(904, 1720, ORIENT_INDEPENDENT_REMOTE),
            (904, 1720)
        );
    }
}
