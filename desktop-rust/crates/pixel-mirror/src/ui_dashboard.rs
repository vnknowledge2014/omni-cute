use crate::app::{
    display_omnidrop_dir, draw_dashboard_pill, format_relative_time_vi, save_clip_image_if_needed,
    ConnectionMode, LaunchTarget, OmniDropKind, PixelMirrorApp, UiEvent, UnifiedDevice,
};
use crate::fonts::font_semibold;
use crate::icons::{
    self, Icon, ACCENT_BLUE, ACCENT_GREEN, ACCENT_ORANGE, ACCENT_RED, BG_CANVAS, BG_CARD,
    BG_CARD_HOVER, BORDER_ONLINE, BORDER_SUBTLE, BORDER_WARN, TEXT_PRIMARY, TEXT_SECONDARY,
    TEXT_TERTIARY,
};
use crate::macos_native;
use crate::notifications;
use eframe::egui;
use pixel_core::continuity::ContinuityPeer;
use pixel_core::discovery::format_host_port;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

impl PixelMirrorApp {
    pub(crate) fn ensure_app_icon_tex(&mut self, ctx: &egui::Context) {
        if self.app_icon_tex.is_some() {
            return;
        }
        const ICON_PNG: &[u8] = include_bytes!("../../../assets/omni-cute-icon-256.png");
        if let Ok((rgba, w, h)) = crate::app::decode_png_to_rgba(ICON_PNG) {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            self.app_icon_tex =
                Some(ctx.load_texture("omni_cute_app_icon", img, egui::TextureOptions::LINEAR));
        }
    }

    pub(crate) fn ui_render_dashboard(&mut self, ctx: &egui::Context) {
        self.ensure_app_icon_tex(ctx);

        if self.last_device_probe.elapsed() >= Duration::from_secs(4) {
            self.last_device_probe = Instant::now();
            self.trigger_device_probe(false);
        }
        #[cfg(feature = "gap-agent")]
        self.gap_host.refresh_adb_status_if_due(&self.v7_prefs, false);

        let mut open_mcast_watch = false;
        let dropped_files = ctx.input(|i| i.raw.dropped_files.clone());
        let hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Pinned macOS 28px Titlebar (left-aligned after traffic lights, drag-to-move)
        #[cfg(target_os = "macos")]
        {
            egui::TopBottomPanel::top("dash_titlebar")
                .exact_height(28.0)
                .frame(egui::Frame::none().fill(BG_CANVAS))
                .show(ctx, |ui| {
                    let bar_rect = ui.max_rect();
                    let drag = ui.interact(bar_rect, ui.id().with("dash_drag"), egui::Sense::drag());
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    ui.painter().text(
                        egui::pos2(bar_rect.min.x + 76.0, bar_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Omni-Cute",
                        font_semibold(12.5),
                        TEXT_PRIMARY,
                    );
                });
        }

        // Pinned Bottom Dock: Recent OmniDrop Strip + Continuity Card + Hairline + 2-Row Footer + AWDL + Status
        #[cfg(feature = "gap-agent")]
        let gap_inline = self.show_gap_modal;
        #[cfg(not(feature = "gap-agent"))]
        let gap_inline = false;

        let screen_h = ctx.screen_rect().height();
        let (omnidrop_max_h, continuity_max_h) =
            compute_dash_scroll_caps(screen_h, !self.omnidrop_cards.is_empty());

        egui::TopBottomPanel::bottom("dash_bottom_dock")
            .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(egui::Margin {
                left: 18.0,
                right: 18.0,
                top: 4.0,
                bottom: 10.0,
            }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;

                if !gap_inline {
                // 1. Recent OmniDrop Received Cards (bounded scrollable strip)
                if !self.omnidrop_cards.is_empty() {
                    let mut remove_card_id: Option<u64> = None;
                    let mut toast_after: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("dash_omnidrop_scroll")
                        .max_height(omnidrop_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for card in self.omnidrop_cards.iter_mut().take(4) {
                        let thumb_id = match &card.kind {
                            OmniDropKind::File { thumb: Some(tex), .. }
                            | OmniDropKind::ImageClip { thumb: Some(tex), .. } => Some(tex.id()),
                            _ => None,
                        };
                        let (fallback_ico, card_title, card_sub) = match &card.kind {
                            OmniDropKind::File { path, size, .. } => {
                                let name = path
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("file");
                                let kb = (*size / 1024).max(1);
                                (
                                    Icon::File,
                                    format!("{name} ({kb} KB)"),
                                    format!("Từ {} • {}", card.from_name, path.display()),
                                )
                            }
                            OmniDropKind::ImageClip { width, height, .. } => (
                                Icon::Image,
                                format!("Ảnh Clipboard ({width}×{height})"),
                                format!("Từ {} • Clipboard hệ thống", card.from_name),
                            ),
                            OmniDropKind::Url { url, title } => (
                                Icon::Link,
                                if title.is_empty() {
                                    "Liên kết OmniDrop".to_string()
                                } else {
                                    title.clone()
                                },
                                format!("Từ {} • {url}", card.from_name),
                            ),
                        };
                        egui::Frame::none()
                            .fill(BG_CARD)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .rounding(9.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                icons::split_row(
                                    ui,
                                    32.0,
                                    168.0,
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if let Some(tid) = thumb_id {
                                            ui.image((tid, egui::vec2(28.0, 28.0)));
                                        } else {
                                            icons::allocate_icon(ui, fallback_ico, 20.0, ACCENT_BLUE);
                                        }
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&card_title)
                                                        .font(font_semibold(12.0))
                                                        .color(TEXT_PRIMARY),
                                                )
                                                .truncate(),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(&card_sub)
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        match &mut card.kind {
                                            OmniDropKind::File { path, .. } => {
                                                if icons::icon_small_button(ui, Icon::Play, TEXT_PRIMARY, "Mở").clicked() {
                                                    notifications::open_file(path);
                                                }
                                                if icons::icon_small_button(ui, Icon::FolderOpen, TEXT_SECONDARY, "Thư mục").clicked() {
                                                    notifications::reveal_in_file_manager(path);
                                                }
                                            }
                                            OmniDropKind::ImageClip { png_bytes, saved_path, .. } => {
                                                if icons::icon_small_button(ui, Icon::Play, TEXT_PRIMARY, "Mở").clicked() {
                                                    if let Some(p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                        notifications::open_file(&p);
                                                    }
                                                }
                                                if icons::icon_small_button(ui, Icon::FolderOpen, TEXT_SECONDARY, "Thư mục").clicked() {
                                                    if let Some(p) = save_clip_image_if_needed(saved_path, png_bytes) {
                                                        notifications::reveal_in_file_manager(&p);
                                                    }
                                                }
                                            }
                                            OmniDropKind::Url { url, .. } => {
                                                if icons::icon_small_button(ui, Icon::Globe, ACCENT_BLUE, "Mở URL").clicked() {
                                                    notifications::open_url(url);
                                                }
                                                if icons::icon_small_button(ui, Icon::Clipboard, TEXT_SECONDARY, "Copy").clicked() {
                                                    if let Some(cb) = &mut self.clipboard {
                                                        let _ = cb.set_text(url.clone());
                                                    }
                                                    self.last_synced_clip = url.clone();
                                                    self.last_pb_change_count = macos_native::pasteboard_change_count();
                                                    toast_after = Some("Đã copy URL".to_string());
                                                }
                                            }
                                        }
                                        if icons::icon_only_button(ui, Icon::X, TEXT_SECONDARY, 20.0, false, "Đóng thẻ").clicked() {
                                            remove_card_id = Some(card.id);
                                        }
                                    },
                                );
                            });
                            }
                        });
                    if let Some(id) = remove_card_id {
                        self.remove_omnidrop_card_by_id(id);
                    }
                    if let Some(msg) = toast_after {
                        self.set_toast(msg);
                    }
                }

                // 2. Pinned OmniDrop & Continuity Card
                let mut send_img_peer: Option<(String, u16, String)> = None;
                let mut send_img_all = false;
                let card_stroke = if hovering_file {
                    egui::Stroke::new(1.5_f32, ACCENT_BLUE)
                } else {
                    egui::Stroke::new(1.0_f32, BORDER_SUBTLE)
                };
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(card_stroke)
                    .rounding(10.0)
                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let dl_hint = if hovering_file {
                            "Thả tệp vào đây để gửi ngay qua OmniDrop (PXDR v2)!".to_string()
                        } else {
                            format!(
                                "Nhận tại: {} — Kéo-thả tệp để gửi nhanh",
                                display_omnidrop_dir()
                            )
                        };
                        icons::split_row(
                            ui,
                            30.0,
                            306.0,
                            |ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new("OmniDrop & Continuity")
                                                .font(font_semibold(12.0))
                                                .color(TEXT_PRIMARY),
                                        )
                                        .truncate(),
                                    );
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                egui::RichText::new(dl_hint)
                                                    .size(10.5)
                                                    .color(if hovering_file { ACCENT_BLUE } else { TEXT_SECONDARY }),
                                            )
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_text("Bấm để mở thư mục OmniDrop")
                                        .clicked()
                                    {
                                        let dl = ContinuityPeer::default_download_dir();
                                        let _ = std::fs::create_dir_all(&dl);
                                        notifications::open_file(&dl);
                                    }
                                });
                            },
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if icons::icon_small_button(ui, Icon::Plus, TEXT_PRIMARY, "Nhập IP")
                                    .on_hover_text("Thêm IP thiết bị ADB Wi-Fi / Continuity thủ công")
                                    .clicked()
                                {
                                    let next = !self.show_peer_ip_modal;
                                    self.close_dashboard_modals();
                                    self.show_peer_ip_modal = next;
                                }
                                if icons::icon_small_button(ui, Icon::RefreshCw, TEXT_PRIMARY, "Dò peer")
                                    .clicked()
                                {
                                    if let Some(cp) = &self.continuity {
                                        cp.announce_now();
                                        self.set_toast("Đã phát tín hiệu OmniDrop / Continuity trên Wi-Fi.");
                                    }
                                }
                                if icons::icon_small_button(ui, Icon::Image, TEXT_PRIMARY, "Ảnh Clip")
                                    .on_hover_text("Phát ảnh đang có trong Clipboard")
                                    .clicked()
                                {
                                    send_img_all = true;
                                }
                                if icons::icon_small_button(ui, Icon::FolderOpen, ACCENT_BLUE, "OmniDrop")
                                    .on_hover_text("Mở thư mục Downloads/OmniDrop")
                                    .clicked()
                                {
                                    let dl = ContinuityPeer::default_download_dir();
                                    let _ = std::fs::create_dir_all(&dl);
                                    notifications::open_file(&dl);
                                }
                            },
                        );

                        ui.add_space(5.0);
                        if self.continuity_peers.is_empty() {
                            ui.label(
                                egui::RichText::new(
                                    "Chưa phát hiện peer. Mở Omni-Cute / OmniAgent trên thiết bị cùng Wi-Fi.",
                                )
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                            );
                        } else {
                            let peers = self.continuity_peers.clone();
                            egui::ScrollArea::vertical()
                                .id_salt("dash_continuity_scroll")
                                .max_height(continuity_max_h)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                            for (pidx, p) in peers.into_iter().take(6).enumerate() {
                                icons::split_row_id(
                                    ui,
                                    ("cont_peer_row", &p.ip, p.tcp_port, pidx),
                                    24.0,
                                    200.0,
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (dr, _) = ui.allocate_exact_size(
                                            egui::vec2(8.0, 8.0),
                                            egui::Sense::hover(),
                                        );
                                        if ui.is_rect_visible(dr) {
                                            ui.painter().circle_filled(dr.center(), 3.6, ACCENT_GREEN);
                                        }
                                        let role_badge = if p.role.eq_ignore_ascii_case("agent") {
                                            if p.adb_port > 0 {
                                                format!(" • Agent :{}", p.adb_port)
                                            } else {
                                                " • Agent".to_string()
                                            }
                                        } else if !p.role.is_empty() {
                                            format!(" • {}", p.role)
                                        } else {
                                            String::new()
                                        };
                                        let ap_badge = if p.appliance_port > 0 {
                                            format!(" • Vlog :{}", p.appliance_port)
                                        } else {
                                            String::new()
                                        };
                                        let peer_full = format!(
                                            "{} ({} • {}{}{})",
                                            p.name,
                                            p.os.to_uppercase(),
                                            p.ip,
                                            role_badge,
                                            ap_badge
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&peer_full)
                                                    .size(11.5)
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(peer_full);
                                    },
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        if p.appliance_port > 0
                                            && icons::icon_small_button(ui, Icon::Camera, ACCENT_BLUE, "Vlog")
                                                .on_hover_text("Mở Headless / Zero-ADB Camera2 Vlog Studio")
                                                .clicked()
                                        {
                                            self.v7_prefs.appliance_host = p.ip.clone();
                                            self.v7_prefs.appliance_port = p.appliance_port;
                                            let _ = self.v7_prefs.save_default();
                                            self.close_dashboard_modals();
                                            self.show_headless_modal = true;
                                        }
                                        if icons::icon_small_button(ui, Icon::Clipboard, TEXT_PRIMARY, "Clip")
                                            .clicked()
                                        {
                                            if let (Some(cp), Some(cb)) =
                                                (&self.continuity, &mut self.clipboard)
                                            {
                                                if let Ok(txt) = cb.get_text() {
                                                    if !txt.is_empty() {
                                                        let cp = Arc::clone(cp);
                                                        let ip = p.ip.clone();
                                                        let port = p.tcp_port;
                                                        let pname = p.name.clone();
                                                        let ev = Arc::clone(&self.events);
                                                        std::thread::spawn(move || {
                                                            match cp.send_clipboard_to(&ip, port, &txt) {
                                                                Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Đã gửi clipboard -> {pname}"))),
                                                                Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi gửi clipboard: {e}"))),
                                                            }
                                                        });
                                                    } else {
                                                        self.set_toast("Clipboard hiện tại trống");
                                                    }
                                                }
                                            }
                                        }
                                        if icons::icon_small_button(ui, Icon::Image, TEXT_PRIMARY, "Ảnh")
                                            .on_hover_text("Gửi ảnh Clipboard qua PXDR v2")
                                            .clicked()
                                        {
                                            send_img_peer =
                                                Some((p.ip.clone(), p.tcp_port, p.name.clone()));
                                        }
                                        if icons::icon_small_button(ui, Icon::Folder, TEXT_PRIMARY, "Tệp")
                                            .clicked()
                                        {
                                            if let Some(file) = rfd::FileDialog::new().pick_file() {
                                                if let Some(cp) = &self.continuity {
                                                    let cp = Arc::clone(cp);
                                                    let ip = p.ip.clone();
                                                    let port = p.tcp_port;
                                                    let pname = p.name.clone();
                                                    let ev = Arc::clone(&self.events);
                                                    std::thread::spawn(move || {
                                                        match cp.send_file_path(&ip, port, &file) {
                                                            Ok(()) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Đã gửi tệp -> {pname}"))),
                                                            Err(e) => ev.lock().unwrap().push_back(UiEvent::Status(format!("Lỗi gửi tệp: {e}"))),
                                                        }
                                                    });
                                                }
                                            }
                                        }
                                    },
                                );
                            }
                                });
                        }
                    });

                if let Some(target) = send_img_peer {
                    self.send_clipboard_image_now(Some(target));
                } else if send_img_all {
                    self.send_clipboard_image_now(None);
                }

                // Hairline
                let (hrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                ui.painter().line_segment(
                    [hrect.left_center(), hrect.right_center()],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20)),
                );

                // 3. Two-Row Footer Checkboxes (matching Swift HubApp 1:1)
                let cur_mode = ConnectionMode::from_pref(&self.prefs.connection_mode);
                let mut prefs_dirty = false;

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 4.0);
                    prefs_dirty |= icons::macos_checkbox(ui, &mut self.prefs.turn_screen_off, "Tắt màn hình máy");
                    prefs_dirty |= icons::macos_checkbox(ui, &mut self.prefs.always_on_top, "Luôn nổi");
                    prefs_dirty |= icons::macos_checkbox(ui, &mut self.prefs.auto_sync_clipboard, "Clipboard");
                    prefs_dirty |= icons::macos_checkbox(ui, &mut self.prefs.auto_copy_otp, "Tự chép OTP");
                });

                let br_mbps = (self.prefs.bitrate_bps / 1_000_000).max(2);
                let res_tag = if self.prefs.fit_vm_display {
                    "Fit".to_string()
                } else if self.prefs.max_size <= 0 {
                    "Native".to_string()
                } else {
                    format!("{}p", self.prefs.max_size)
                };
                let pill_lbl = format!("{res_tag} • {br_mbps}M");
                let scrcpy_avail = self.scrcpy_path.is_some();
                let mut open_settings = false;
                let (f2_dirty, _, _) = render_dashboard_footer_row2(
                    ui,
                    &mut self.prefs,
                    cur_mode,
                    scrcpy_avail,
                    &pill_lbl,
                    &mut open_settings,
                );
                prefs_dirty |= f2_dirty;
                if open_settings {
                    let next = !self.show_advanced_settings;
                    self.close_dashboard_modals();
                    self.show_advanced_settings = next;
                }

                if prefs_dirty {
                    self.store.save_prefs(&self.prefs);
                }

                // 4. macOS AWDL Status Bar
                #[cfg(target_os = "macos")]
                {
                    let awdl_on = self.awdl_active.load(Ordering::Relaxed);
                    icons::split_row(
                        ui,
                        22.0,
                        108.0,
                        |ui| {
                            let (ico, col, msg) = if awdl_on {
                                (
                                    Icon::AlertTriangle,
                                    ACCENT_ORANGE,
                                    "AWDL: Đang bật (AirDrop/Handoff — có thể gây khựng Wi-Fi)",
                                )
                            } else {
                                (
                                    Icon::Check,
                                    ACCENT_GREEN,
                                    "AWDL: Đã tắt — Wi-Fi ổn định tối đa",
                                )
                            };
                            icons::icon_label(
                                ui,
                                ico,
                                col,
                                egui::RichText::new(msg).size(11.0).color(col),
                            );
                        },
                        |ui| {
                            let btn_lbl = if awdl_on { "Tối ưu Wi-Fi" } else { "Bật lại AWDL" };
                            if icons::macos_text_button(ui, btn_lbl, 21.0, 11.0, false, 96.0).clicked() {
                                let target_enable = !awdl_on;
                                let ev = Arc::clone(&self.events);
                                let awdl_flag = Arc::clone(&self.awdl_active);
                                let ctx_c = ctx.clone();
                                std::thread::spawn(move || {
                                    match macos_native::set_awdl_enabled(target_enable) {
                                        Ok(()) => {
                                            let real = macos_native::is_awdl_active();
                                            awdl_flag.store(real, Ordering::Relaxed);
                                            ev.lock().unwrap().push_back(UiEvent::AwdlStatus(real));
                                            ev.lock().unwrap().push_back(UiEvent::Status(if real {
                                                "Đã bật lại AWDL (AirDrop/Handoff)".into()
                                            } else {
                                                "Đã tắt tạm AWDL — Wi-Fi ổn định tối đa".into()
                                            }));
                                        }
                                        Err(e) => {
                                            ev.lock().unwrap().push_back(UiEvent::Status(format!(
                                                "Lỗi đổi AWDL: {e}"
                                            )));
                                        }
                                    }
                                    ctx_c.request_repaint();
                                });
                            }
                        },
                    );
                }
                } else {
                    let (hrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
                    ui.painter().line_segment(
                        [hrect.left_center(), hrect.right_center()],
                        egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20)),
                    );
                }

                // 5. Live Footer Status Line
                let (status_txt, status_col) = if !self.status_msg.is_empty() {
                    (
                        self.status_msg.clone(),
                        if self.status_is_error { ACCENT_RED } else { TEXT_SECONDARY },
                    )
                } else {
                    (
                        format!("Sẵn sàng • {} • Aeron v5.0", self.active_gpu_label),
                        TEXT_TERTIARY,
                    )
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(status_txt)
                            .size(11.0)
                            .color(status_col),
                    )
                    .truncate(),
                );
            });

        // Central Area: Header + Mode Selector + Scrollable Unified Device Cards
        let top_margin = if cfg!(target_os = "macos") { 6.0 } else { 12.0 };
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(egui::Margin {
                left: 18.0,
                right: 18.0,
                top: top_margin,
                bottom: 6.0,
            }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;

                // Header Row
                let unified = self.build_unified_devices();
                let ready_count = unified
                    .iter()
                    .filter(|d| d.wifi_online || d.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false))
                    .count();
                let sub_text = if self.scanning.load(Ordering::Relaxed) {
                    format!("Đang dò Wi-Fi & USB • {ready_count} sẵn sàng")
                } else if ready_count > 0 {
                    format!("{ready_count} thiết bị sẵn sàng")
                } else {
                    "Chưa có thiết bị trực tuyến".to_string()
                };
                let notif_count = self.notifications.len();
                let icon_id = self.app_icon_tex.as_ref().map(|t| t.id());

                let compact_hdr = ui.available_width() < 640.0;
                #[cfg(feature = "gap-agent")]
                let adb_pill_data = (
                    self.gap_host.cached_adb_status.mode.clone(),
                    self.gap_host.cached_adb_status.tcp_5037_bound,
                    self.gap_host.cached_adb_status.owner.clone(),
                    self.gap_host.cached_adb_status.cedar_profile.clone(),
                    self.gap_host.cached_adb_status.uds_active,
                );
                #[cfg(feature = "gap-agent")]
                let mut open_gap_from_adb_pill = false;
                icons::split_row_id(
                    ui,
                    "dash_header_row",
                    36.0,
                    if compact_hdr { 352.0 } else { 490.0 },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if let Some(tid) = icon_id {
                            let (ico_rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter().image(
                                tid,
                                ico_rect,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                        } else {
                            let (badge_rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                            ui.painter().rect_filled(badge_rect, 7.0, ACCENT_BLUE);
                            icons::draw_icon(ui.painter(), badge_rect.shrink(6.0), Icon::Smartphone, egui::Color32::WHITE);
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new("Omni-Cute")
                                            .font(font_semibold(15.5))
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                );
                                #[cfg(feature = "gap-agent")]
                                {
                                    let (pill_txt, pill_fg, pill_bg) = adb_engine_pill_spec(
                                        &adb_pill_data.0,
                                        adb_pill_data.1,
                                        &adb_pill_data.2,
                                    );
                                    let pill_resp = ui
                                        .scope_builder(
                                            egui::UiBuilder::new()
                                                .id_salt("dash_adb_engine_pill")
                                                .sense(egui::Sense::click()),
                                            |ui| {
                                                draw_dashboard_pill(
                                                    ui,
                                                    Some(pill_fg),
                                                    pill_txt,
                                                    pill_fg,
                                                    pill_bg,
                                                );
                                            },
                                        )
                                        .response
                                        .on_hover_text(format!(
                                            "Native Rust ADB Engine ({}) • Cedar: {} • UDS: {} • Bấm để mở Control-Plane",
                                            adb_pill_data.2,
                                            adb_pill_data.3,
                                            if adb_pill_data.4 { "ON" } else { "OFF" }
                                        ));
                                    if pill_resp.clicked() {
                                        open_gap_from_adb_pill = true;
                                    }
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(sub_text)
                                        .size(11.0)
                                        .color(TEXT_SECONDARY),
                                )
                                .truncate(),
                            );
                        });
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if icons::icon_only_button(
                            ui,
                            Icon::LayoutGrid,
                            if self.fleet_grid_mode { ACCENT_BLUE } else { TEXT_PRIMARY },
                            26.0,
                            self.fleet_grid_mode,
                            if self.fleet_grid_mode {
                                "Fleet Grid (đang bật — bấm để về danh sách)"
                            } else {
                                "Fleet Grid (chế độ lưới đa thiết bị)"
                            },
                        )
                        .clicked()
                        {
                            #[cfg(feature = "gap-agent")]
                            if self.show_gap_modal {
                                self.show_gap_modal = false;
                            }
                            self.fleet_grid_mode = !self.fleet_grid_mode;
                        }
                        #[cfg(feature = "gap-agent")]
                        {
                            if self.show_gap_modal {
                                if icons::icon_text_button(
                                    ui,
                                    Icon::Smartphone,
                                    egui::Color32::WHITE,
                                    "Thiết bị",
                                    24.0,
                                    12.0,
                                    Some(ACCENT_BLUE),
                                    Some(egui::Color32::WHITE),
                                )
                                .on_hover_text("Quay lại danh sách thiết bị")
                                .clicked()
                                {
                                    self.show_gap_modal = false;
                                }
                            } else {
                                let gap_on = self.gap_host.is_running();
                                let gap_col = if gap_on { ACCENT_GREEN } else { TEXT_PRIMARY };
                                if icons::icon_button(ui, Icon::Cpu, gap_col, "AI Agent")
                                    .on_hover_text("GraphProtocol AI Agent (GAP-QL / A2A / MCP / Cedar)")
                                    .clicked()
                                {
                                    self.close_dashboard_modals();
                                    self.show_gap_modal = true;
                                    if !self.gap_host.prompt_in_flight {
                                        self.gap_host.fetch_agent_card_async(&self.v7_prefs, &self.gap_secrets);
                                    }
                                }
                            }
                        }
                        let bell_resp = icons::icon_only_button(
                            ui,
                            Icon::Bell,
                            if notif_count > 0 { ACCENT_BLUE } else { TEXT_PRIMARY },
                            26.0,
                            self.show_notif_hub,
                            "Trung tâm thông báo Android",
                        );
                        if notif_count > 0 {
                            let br = bell_resp.rect;
                            let badge = egui::pos2(br.max.x - 4.0, br.min.y + 4.0);
                            ui.painter().circle_filled(badge, 4.0, ACCENT_RED);
                        }
                        if bell_resp.clicked() {
                            let next = !self.show_notif_hub;
                            self.close_dashboard_modals();
                            self.show_notif_hub = next;
                        }
                        if icons::icon_button(
                            ui,
                            Icon::Radio,
                            ACCENT_GREEN,
                            if compact_hdr { "" } else { "Multicast" },
                        )
                        .on_hover_text("Xem & nghe luồng LAN UDP Multicast không cần ADB")
                        .clicked()
                        {
                            open_mcast_watch = true;
                        }
                        if icons::icon_button(
                            ui,
                            Icon::BookOpen,
                            TEXT_PRIMARY,
                            if compact_hdr { "" } else { "OEM" },
                        )
                        .on_hover_text("Hướng dẫn nhanh Xiaomi / Oppo / Samsung / Android 14–16")
                        .clicked()
                        {
                            let next = !self.show_oem_guide;
                            self.close_dashboard_modals();
                            self.show_oem_guide = next;
                        }
                        if icons::icon_button(
                            ui,
                            Icon::Camera,
                            if self.show_headless_modal { ACCENT_BLUE } else { TEXT_PRIMARY },
                            if compact_hdr { "" } else { "Headless" },
                        )
                        .on_hover_text("Headless / Zero-ADB Pixel Appliance Studio (Camera2 Vlog, Files, Provisioner)")
                        .clicked()
                        {
                            let next = !self.show_headless_modal;
                            self.close_dashboard_modals();
                            self.show_headless_modal = next;
                        }
                        if icons::icon_text_button(
                            ui,
                            Icon::QrCode,
                            egui::Color32::WHITE,
                            "Quét QR",
                            24.0,
                            12.0,
                            Some(ACCENT_BLUE),
                            Some(egui::Color32::WHITE),
                        )
                        .on_hover_text("Ghép nối Wireless Debugging bằng mã QR hoặc mã 6 số")
                        .clicked()
                        {
                            self.close_dashboard_modals();
                            self.start_qr_pairing_session();
                            self.show_qr_modal = true;
                        }
                        if icons::icon_only_button(
                            ui,
                            Icon::RefreshCw,
                            TEXT_PRIMARY,
                            26.0,
                            false,
                            "Quét lại Wi-Fi & USB (hoặc kiểm tra GAP Gateway)",
                        )
                        .clicked()
                        {
                            if gap_inline {
                                #[cfg(feature = "gap-agent")]
                                {
                                    self.gap_host.fetch_agent_card_async(&self.v7_prefs, &self.gap_secrets);
                                    self.set_toast("Đang kiểm tra GAP Gateway...");
                                }
                            } else {
                                self.trigger_device_probe(true);
                            }
                        }
                    },
                );
                #[cfg(feature = "gap-agent")]
                if open_gap_from_adb_pill {
                    self.close_dashboard_modals();
                    self.show_gap_modal = true;
                }

                let rendered_gap_inline = {
                    #[cfg(feature = "gap-agent")]
                    {
                        if gap_inline {
                            let mut copy_toast: Option<String> = None;
                            let mut action_toast: Option<String> = None;
                            let mut v7_changed = false;
                            let mut secrets_changed = false;

                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(10.0)
                                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let spacing_y = ui.spacing().item_spacing.y;
                                    let body_h = (ui.available_height() - spacing_y * 2.0 - 4.0).max(240.0);
                                    let _ = crate::ui_modals::render_gap_agent_body(
                                        ui,
                                        &mut self.v7_prefs,
                                        &mut self.gap_secrets,
                                        &mut self.gap_host,
                                        &mut self.gap_prompt_draft,
                                        &mut self.gap_split_ratio,
                                        &mut self.gap_console_expanded,
                                        body_h,
                                        &mut copy_toast,
                                        &mut action_toast,
                                        &mut v7_changed,
                                        &mut secrets_changed,
                                    );
                                });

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
                            true
                        } else {
                            false
                        }
                    }
                    #[cfg(not(feature = "gap-agent"))]
                    {
                        false
                    }
                };

                if !rendered_gap_inline {
                // Segmented Mode Card
                let current_mode = ConnectionMode::from_pref(&self.prefs.connection_mode);
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .rounding(10.0)
                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let tabs = [
                            (ConnectionMode::Usb, Some(Icon::Usb), ConnectionMode::Usb.label_vi()),
                            (ConnectionMode::WifiSmooth, Some(Icon::Zap), ConnectionMode::WifiSmooth.label_vi()),
                            (ConnectionMode::WifiFull, Some(Icon::Wifi), ConnectionMode::WifiFull.label_vi()),
                        ];
                        if let Some(picked) = icons::draw_segmented_bar(ui, current_mode, &tabs, 28.0, 12.0) {
                            self.prefs.connection_mode = picked.as_pref().to_string();
                            self.store.save_prefs(&self.prefs);
                        }
                        ui.add_space(5.0);
                        ui.label(
                            egui::RichText::new(current_mode.desc_vi())
                                .size(11.0)
                                .color(TEXT_SECONDARY),
                        );
                        if !self.usb_direct_ips.is_empty() || !self.v7_prefs.relay_target.trim().is_empty() {
                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                                if !self.usb_direct_ips.is_empty() {
                                    draw_dashboard_pill(
                                        ui,
                                        Some(ACCENT_GREEN),
                                        &format!("USB Direct (RNDIS/NCM): {}", self.usb_direct_ips.join(", ")),
                                        ACCENT_GREEN,
                                        egui::Color32::from_rgba_unmultiplied(48, 209, 88, 28),
                                    );
                                }
                                let rt = self.v7_prefs.relay_target.trim();
                                if !rt.is_empty() {
                                    draw_dashboard_pill(
                                        ui,
                                        Some(ACCENT_BLUE),
                                        &format!("P2P Relay: {rt}"),
                                        ACCENT_BLUE,
                                        egui::Color32::from_rgba_unmultiplied(10, 132, 255, 28),
                                    );
                                }
                            });
                        }
                    });

                // Scrollable Unified Devices List
                let mut launch_req: Option<LaunchTarget> = None;
                let mut launch_scrcpy_req: Option<(String, String, bool)> = None;
                let mut wifi_enable_req: Option<pixel_core::adb_usb::UsbAdbDevice> = None;
                let mut delete_id_req: Option<String> = None;
                let mut reset_screen_req: Option<UnifiedDeviceActionTarget> = None;
                let mut copy_ip_req: Option<String> = None;
                let mut toast_req: Option<String> = None;

                egui::ScrollArea::vertical()
                    .id_salt("dash_device_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        if unified.is_empty() {
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .rounding(10.0)
                                .inner_margin(egui::Margin::symmetric(18.0, 26.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.vertical_centered(|ui| {
                                        icons::allocate_icon(ui, Icon::Smartphone, 32.0, TEXT_TERTIARY);
                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "Chưa có thiết bị nào. Bấm \"Quét QR\" hoặc cắm cáp USB để thêm máy mới.",
                                            )
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                        );
                                        ui.add_space(8.0);
                                        if icons::macos_text_button(ui, "Thêm IP thủ công", 26.0, 11.5, false, 130.0).clicked() {
                                            let next = !self.show_peer_ip_modal;
                                            self.close_dashboard_modals();
                                            self.show_peer_ip_modal = next;
                                        }
                                    });
                                });
                        } else if self.fleet_grid_mode {
                            let preferred = (self.v7_prefs.fleet_grid_cols as usize).clamp(1, 4);
                            let max_fit = ((ui.available_width() + 10.0) / 210.0).floor().max(1.0) as usize;
                            let cols = preferred.min(max_fit).max(1);
                            let gap = 10.0_f32;
                            let avail = ui.available_width();
                            let card_outer_w = ((avail - gap * (cols as f32 - 1.0) - 2.0) / cols as f32)
                                .floor()
                                .max(180.0);
                            for row_devs in unified.chunks(cols) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for dev in row_devs {
                                        render_fleet_grid_tile(
                                            ui,
                                            dev,
                                            current_mode,
                                            card_outer_w,
                                            self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some(),
                                            &mut launch_req,
                                            &mut launch_scrcpy_req,
                                            &mut wifi_enable_req,
                                            &mut delete_id_req,
                                            &mut reset_screen_req,
                                            &mut copy_ip_req,
                                        );
                                    }
                                });
                            }
                        } else {
                            for dev in &unified {
                                let usb_ready = dev.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false);
                                let usb_unauth = dev.usb.as_ref().map(|u| u.state == "unauthorized").unwrap_or(false);
                                let usb_missing_in_usb_mode =
                                    current_mode == ConnectionMode::Usb && !usb_ready;
                                let any_ready = if current_mode == ConnectionMode::Usb {
                                    usb_ready
                                } else {
                                    dev.wifi_online || usb_ready
                                };
                                let has_wifi_endpoint = !dev.ip.is_empty() && dev.port > 0;
                                let can_connect = match current_mode {
                                    ConnectionMode::Usb => usb_ready,
                                    ConnectionMode::WifiSmooth | ConnectionMode::WifiFull => {
                                        has_wifi_endpoint
                                    }
                                };

                                let border_col = if any_ready {
                                    BORDER_ONLINE
                                } else if usb_missing_in_usb_mode || usb_unauth {
                                    BORDER_WARN
                                } else {
                                    BORDER_SUBTLE
                                };

                                let mut right_w = 104.0_f32;
                                if dev.usb.is_some() && !dev.wifi_online {
                                    right_w += 78.0;
                                }
                                if dev.is_saved {
                                    right_w += 30.0;
                                }

                                let card_interact = ui
                                    .scope_builder(
                                        egui::UiBuilder::new()
                                            .id_salt(("dev_card_ctx", &dev.id))
                                            .sense(egui::Sense::click()),
                                        |ui| {
                                            egui::Frame::none()
                                                .fill(BG_CARD)
                                                .stroke(egui::Stroke::new(1.0_f32, border_col))
                                                .rounding(10.0)
                                                .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    icons::split_row_id(
                                                        ui,
                                                        ("dev_card_split", &dev.id),
                                                        40.0,
                                                        right_w,
                                                        |ui| {
                                                            ui.spacing_mut().item_spacing.x = 10.0;
                                                            ui.style_mut().interaction.selectable_labels = false;
                                                let ico_col = if any_ready {
                                                    ACCENT_GREEN
                                                } else if usb_missing_in_usb_mode || usb_unauth {
                                                    ACCENT_ORANGE
                                                } else {
                                                    TEXT_TERTIARY
                                                };
                                                let (ico_box, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                                                ui.painter().rect_filled(ico_box, 8.0, BG_CARD_HOVER);
                                                icons::draw_icon(ui.painter(), ico_box.shrink(6.0), Icon::Smartphone, ico_col);

                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 2.0;
                                                    let pill_spec = if usb_missing_in_usb_mode {
                                                        (
                                                            None,
                                                            "Chưa cắm cáp USB",
                                                            ACCENT_ORANGE,
                                                            egui::Color32::from_rgba_unmultiplied(255, 159, 10, 34),
                                                        )
                                                    } else if dev.wifi_online {
                                                        (
                                                            Some(ACCENT_GREEN),
                                                            "Online",
                                                            ACCENT_GREEN,
                                                            egui::Color32::from_rgba_unmultiplied(48, 209, 88, 30),
                                                        )
                                                    } else if usb_ready {
                                                        (
                                                            Some(ACCENT_BLUE),
                                                            "USB",
                                                            ACCENT_BLUE,
                                                            egui::Color32::from_rgba_unmultiplied(10, 132, 255, 32),
                                                        )
                                                    } else if usb_unauth {
                                                        (
                                                            Some(ACCENT_ORANGE),
                                                            "Chờ cho phép USB",
                                                            ACCENT_ORANGE,
                                                            egui::Color32::from_rgba_unmultiplied(255, 159, 10, 30),
                                                        )
                                                    } else {
                                                        (
                                                            Some(TEXT_TERTIARY),
                                                            "Offline",
                                                            TEXT_SECONDARY,
                                                            BG_CARD_HOVER,
                                                        )
                                                    };
                                                    let _ = render_device_title_and_pill(ui, &dev.name, pill_spec);

                                                    let mut meta_parts: Vec<String> = Vec::new();
                                                    if !dev.android_version.is_empty() {
                                                        meta_parts.push(dev.android_version.clone());
                                                    }
                                                    if !dev.ip.is_empty() && dev.port > 0 {
                                                        meta_parts.push(format_host_port(&dev.ip, dev.port));
                                                    }
                                                    if !dev.serial.is_empty() {
                                                        meta_parts.push(dev.serial.clone());
                                                    }
                                                    let rel = format_relative_time_vi(dev.last_seen_ms);
                                                    if !rel.is_empty() {
                                                        meta_parts.push(format!("Lần cuối: {rel}"));
                                                    }
                                                    let meta_str = meta_parts.join(" • ");
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&meta_str)
                                                                .size(11.0)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(meta_str);
                                                });
                                            },
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                let btn_lbl = if current_mode == ConnectionMode::Usb && !usb_ready {
                                                    "Cần cáp USB"
                                                } else {
                                                    "Điều khiển"
                                                };
                                                let primary_hl = match current_mode {
                                                    ConnectionMode::Usb => usb_ready,
                                                    ConnectionMode::WifiSmooth | ConnectionMode::WifiFull => dev.wifi_online,
                                                };
                                                ui.add_enabled_ui(can_connect, |ui| {
                                                    let ctrl_btn = icons::macos_text_button(
                                                        ui,
                                                        btn_lbl,
                                                        26.0,
                                                        12.0,
                                                        primary_hl,
                                                        86.0,
                                                    )
                                                    .on_disabled_hover_text(if current_mode == ConnectionMode::Usb {
                                                        "Chế độ USB yêu cầu thiết bị đã cắm cáp và cho phép USB debugging."
                                                    } else {
                                                        "Thiết bị chưa có địa chỉ Wi-Fi ADB hợp lệ."
                                                    });
                                                    if ctrl_btn.clicked() {
                                                        match current_mode {
                                                            ConnectionMode::Usb if usb_ready => {
                                                                if let Some(usb) = &dev.usb {
                                                                    if self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                                                                        launch_scrcpy_req = Some((usb.serial.clone(), dev.name.clone(), true));
                                                                    } else {
                                                                        launch_req = Some(LaunchTarget::Usb(usb.clone()));
                                                                    }
                                                                }
                                                            }
                                                            ConnectionMode::Usb => {}
                                                            ConnectionMode::WifiSmooth => {
                                                                launch_req = Some(LaunchTarget::Wifi {
                                                                    device: dev.as_saved(),
                                                                    reliable_tcp: false,
                                                                });
                                                            }
                                                            ConnectionMode::WifiFull => {
                                                                let hp = format_host_port(&dev.ip, dev.port);
                                                                if self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                                                                    launch_scrcpy_req = Some((hp, dev.name.clone(), false));
                                                                } else {
                                                                    launch_req = Some(LaunchTarget::Wifi {
                                                                        device: dev.as_saved(),
                                                                        reliable_tcp: true,
                                                                    });
                                                                }
                                                            }
                                                        }
                                                    }
                                                });

                                                if let Some(usb) = &dev.usb {
                                                    if usb_ready && !dev.wifi_online {
                                                        if icons::macos_text_button(ui, "Bật Wi-Fi", 26.0, 11.5, false, 70.0)
                                                            .on_hover_text("Mở ADB TCP :5555 qua cáp USB")
                                                            .clicked()
                                                        {
                                                            wifi_enable_req = Some(usb.clone());
                                                        }
                                                    }
                                                }

                                                    if dev.is_saved {
                                                        if icons::icon_only_button(
                                                            ui,
                                                            Icon::Trash2,
                                                            TEXT_SECONDARY,
                                                            26.0,
                                                            false,
                                                            "Xóa thiết bị khỏi lịch sử",
                                                        )
                                                        .clicked()
                                                        {
                                                            delete_id_req = Some(dev.id.clone());
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                        },
                                    )
                                    .response;

                                if can_connect && card_interact.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if card_interact.clicked() && can_connect {
                                    match current_mode {
                                        ConnectionMode::Usb if usb_ready => {
                                            if let Some(usb) = &dev.usb {
                                                if self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                                                    launch_scrcpy_req = Some((usb.serial.clone(), dev.name.clone(), true));
                                                } else {
                                                    launch_req = Some(LaunchTarget::Usb(usb.clone()));
                                                }
                                            }
                                        }
                                        ConnectionMode::WifiFull if !dev.ip.is_empty() && dev.port > 0 => {
                                            let hp = format_host_port(&dev.ip, dev.port);
                                            if self.prefs.use_scrcpy_fallback && self.scrcpy_path.is_some() {
                                                launch_scrcpy_req = Some((hp, dev.name.clone(), false));
                                            } else {
                                                launch_req = Some(LaunchTarget::Wifi {
                                                    device: dev.as_saved(),
                                                    reliable_tcp: true,
                                                });
                                            }
                                        }
                                        ConnectionMode::WifiSmooth if !dev.ip.is_empty() && dev.port > 0 => {
                                            launch_req = Some(LaunchTarget::Wifi {
                                                device: dev.as_saved(),
                                                reliable_tcp: false,
                                            });
                                        }
                                        _ => {}
                                    }
                                }
                                card_interact.context_menu(|ui| {
                                    if ui
                                        .add_enabled(can_connect, egui::Button::new("Điều khiển ngay"))
                                        .clicked()
                                    {
                                        if current_mode == ConnectionMode::Usb && usb_ready {
                                            if let Some(usb) = &dev.usb {
                                                launch_req = Some(LaunchTarget::Usb(usb.clone()));
                                            }
                                        } else if current_mode != ConnectionMode::Usb && !dev.ip.is_empty() && dev.port > 0 {
                                            launch_req = Some(LaunchTarget::Wifi {
                                                device: dev.as_saved(),
                                                reliable_tcp: current_mode == ConnectionMode::WifiFull,
                                            });
                                        }
                                        ui.close_menu();
                                    }
                                    if let Some(usb) = &dev.usb {
                                        if usb.is_ready() && ui.button("Bật Wi-Fi ADB (:5555)").clicked() {
                                            wifi_enable_req = Some(usb.clone());
                                            ui.close_menu();
                                        }
                                    }
                                    if !dev.ip.is_empty() && ui.button("Sao chép IP").clicked() {
                                        let hp = format_host_port(&dev.ip, dev.port);
                                        if let Some(cb) = &mut self.clipboard {
                                            let _ = cb.set_text(hp.clone());
                                        }
                                        self.last_synced_clip = hp.clone();
                                        self.refresh_pb_change_count();
                                        toast_req = Some(format!("Đã sao chép {hp}"));
                                        ui.close_menu();
                                    }
                                    if (!dev.ip.is_empty() || usb_ready)
                                        && ui.button("Khôi phục màn hình (Screen ON)").clicked()
                                    {
                                        reset_screen_req = Some(UnifiedDeviceActionTarget {
                                            ip: dev.ip.clone(),
                                            port: dev.port,
                                            usb_serial: dev.usb.as_ref().map(|u| u.serial.clone()),
                                        });
                                        ui.close_menu();
                                    }
                                    if dev.is_saved && ui.button("Xóa khỏi danh sách").clicked() {
                                        delete_id_req = Some(dev.id.clone());
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                    });

                // Post-scroll action handling
                if let Some(t) = launch_req {
                    self.start_mirror_session(t, ctx);
                } else if let Some((target, label, is_usb)) = launch_scrcpy_req {
                    self.launch_scrcpy_pro(target, label, is_usb);
                }
                if let Some(usb) = wifi_enable_req {
                    self.enable_wifi_from_usb(usb);
                }
                if let Some(id) = delete_id_req {
                    self.store.remove_device(&id);
                    self.devices = self.store.load_devices();
                    self.set_toast("Đã xóa thiết bị khỏi danh sách");
                }
                if let Some(hp) = copy_ip_req {
                    if let Some(cb) = &mut self.clipboard {
                        let _ = cb.set_text(hp.clone());
                    }
                    self.last_synced_clip = hp.clone();
                    self.refresh_pb_change_count();
                    self.set_toast(format!("Đã sao chép {hp}"));
                }
                if let Some(msg) = toast_req {
                    self.set_toast(msg);
                }
                if let Some(tgt) = reset_screen_req {
                    let ev = Arc::clone(&self.events);
                    let ctx_c = ctx.clone();
                    std::thread::spawn(move || {
                        let cmd_target: Result<pixel_core::adb_usb::AdbSession, String> =
                            if let Some(serial) = tgt.usb_serial {
                                pixel_core::adb_usb::AdbHostClient::connect(&serial)
                                    .map(|c| pixel_core::adb_usb::AdbSession::Usb(Arc::new(c)))
                                    .map_err(|e| e.to_string())
                            } else {
                                pixel_core::adb_usb::connect_wifi_preferred(
                                    &tgt.ip,
                                    tgt.port,
                                    Duration::from_secs(4),
                                    None,
                                )
                            };
                        let msg = match cmd_target {
                            Ok(adb) => {
                                let _ = adb.exec_shell("input keyevent 224", Duration::from_secs(3));
                                "Đã gửi lệnh đánh thức màn hình".to_string()
                            }
                            Err(e) => format!("Không thể đánh thức: {e}"),
                        };
                        ev.lock().unwrap().push_back(UiEvent::Status(msg));
                        ctx_c.request_repaint();
                    });
                }
                }
            });

        // Dropped files on Dashboard -> broadcast/send via OmniDrop Continuity (:5567)
        if !dropped_files.is_empty() && !self.show_add_dialog && !self.show_qr_modal && !gap_inline {
            let paths: Vec<std::path::PathBuf> = dropped_files
                .into_iter()
                .filter_map(|df| df.path)
                .collect();
            if !paths.is_empty() {
                if let Some(cp) = &self.continuity {
                    let peers = self.continuity_peers.clone();
                    if peers.is_empty() {
                        self.set_toast("Chưa có máy nhận OmniDrop trực tuyến trên Wi-Fi (:5567).");
                    } else {
                        let count = paths.len();
                        let cp = Arc::clone(cp);
                        let ev = Arc::clone(&self.events);
                        let ctx_c = ctx.clone();
                        std::thread::spawn(move || {
                            let mut ok = 0usize;
                            let mut last_err = String::new();
                            for p in paths {
                                for peer in &peers {
                                    match cp.send_file_path(&peer.ip, peer.tcp_port, &p) {
                                        Ok(()) => ok += 1,
                                        Err(e) => last_err = e.to_string(),
                                    }
                                }
                            }
                            let msg = if ok > 0 && last_err.is_empty() {
                                format!("Đã gửi {count} tệp qua OmniDrop.")
                            } else if ok > 0 {
                                format!("Đã gửi {ok} lượt qua OmniDrop (lỗi: {last_err})")
                            } else {
                                format!("Lỗi gửi OmniDrop: {last_err}")
                            };
                            ev.lock().unwrap().push_back(UiEvent::Status(msg));
                            ctx_c.request_repaint();
                        });
                    }
                }
            }
        }

        if open_mcast_watch {
            self.start_multicast_watch(ctx);
        }
    }
}

fn compute_dash_scroll_caps(screen_h: f32, has_omnidrop: bool) -> (f32, f32) {
    let omnidrop_max_h = if screen_h < 580.0 { 44.0 } else { 96.0 };
    let base = if has_omnidrop { 488.0 } else { 440.0 };
    let continuity_max_h = (screen_h - base).clamp(28.0, 84.0);
    (omnidrop_max_h, continuity_max_h)
}

fn render_device_title_and_pill(
    ui: &mut egui::Ui,
    name: &str,
    pill: (Option<egui::Color32>, &str, egui::Color32, egui::Color32),
) -> (egui::Rect, egui::Rect) {
    let (dot_col, pill_txt, pill_fg, pill_bg) = pill;
    let galley = ui.painter().layout_no_wrap(
        pill_txt.to_string(),
        font_semibold(10.0),
        pill_fg,
    );
    let pill_est_w = galley.size().x + 14.0 + if dot_col.is_some() { 10.0 } else { 0.0 };
    let mut name_rect = egui::Rect::NOTHING;
    let mut pill_rect = egui::Rect::NOTHING;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let name_max_w = (ui.available_width() - pill_est_w - 6.0).max(56.0);
        name_rect = ui
            .allocate_ui_with_layout(
                egui::vec2(name_max_w, 18.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(name_max_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(name)
                                .font(font_semibold(13.5))
                                .color(TEXT_PRIMARY),
                        )
                        .truncate(),
                    )
                    .on_hover_text(name)
                },
            )
            .inner
            .rect;
        pill_rect = ui
            .scope(|ui| {
                draw_dashboard_pill(ui, dot_col, pill_txt, pill_fg, pill_bg);
            })
            .response
            .rect;
    });
    (name_rect, pill_rect)
}

fn render_dashboard_footer_row2(
    ui: &mut egui::Ui,
    prefs: &mut pixel_core::discovery::StreamPrefs,
    cur_mode: ConnectionMode,
    scrcpy_avail: bool,
    pill_lbl: &str,
    open_settings: &mut bool,
) -> (bool, egui::Rect, egui::Rect) {
    let mut prefs_dirty = false;
    let pill_galley = ui.painter().layout_no_wrap(
        pill_lbl.to_string(),
        egui::FontId::proportional(11.0),
        TEXT_PRIMARY,
    );
    let pill_btn_w = (pill_galley.size().x + 30.0).max(96.0);
    let avail = ui.available_width();
    let left_w = (avail - pill_btn_w - 8.0).max(160.0);
    let mut left_rect = egui::Rect::NOTHING;
    let mut btn_rect = egui::Rect::NOTHING;

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        left_rect = ui
            .allocate_ui_with_layout(
                egui::vec2(left_w, 22.0),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    ui.set_max_width(left_w);
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 4.0);
                    let mut audio_on = prefs.media_audio_mode > 0;
                    if icons::macos_checkbox(ui, &mut audio_on, "Âm thanh") {
                        prefs.media_audio_mode = if audio_on { 2 } else { 0 };
                        prefs_dirty = true;
                    }
                    prefs_dirty |= icons::macos_checkbox(ui, &mut prefs.smooth_mode, "Chống rung 30ms");
                    if cur_mode == ConnectionMode::WifiSmooth {
                        prefs_dirty |= icons::macos_checkbox(ui, &mut prefs.adaptive_bitrate, "ABR/FEC");
                        prefs_dirty |= icons::macos_checkbox(ui, &mut prefs.multicast_enabled, "Multicast 1→N");
                    } else {
                        ui.add_enabled_ui(scrcpy_avail, |ui| {
                            prefs_dirty |= icons::macos_checkbox(ui, &mut prefs.use_scrcpy_fallback, "scrcpy Pro");
                        });
                    }
                },
            )
            .response
            .rect;

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let b = icons::icon_small_button(ui, Icon::Sliders, TEXT_PRIMARY, pill_lbl)
                .on_hover_text("Độ phân giải, Bitrate, Multicast & GPU");
            btn_rect = b.rect;
            if b.clicked() {
                *open_settings = true;
            }
        });
    });

    (prefs_dirty, left_rect, btn_rect)
}

struct UnifiedDeviceActionTarget {
    ip: String,
    port: u16,
    usb_serial: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn render_fleet_grid_tile(
    ui: &mut egui::Ui,
    dev: &UnifiedDevice,
    current_mode: ConnectionMode,
    card_outer_w: f32,
    use_scrcpy: bool,
    launch_req: &mut Option<LaunchTarget>,
    launch_scrcpy_req: &mut Option<(String, String, bool)>,
    wifi_enable_req: &mut Option<pixel_core::adb_usb::UsbAdbDevice>,
    delete_id_req: &mut Option<String>,
    reset_screen_req: &mut Option<UnifiedDeviceActionTarget>,
    copy_ip_req: &mut Option<String>,
) -> egui::Response {
    let usb_ready = dev.usb.as_ref().map(|u| u.is_ready()).unwrap_or(false);
    let usb_unauth = dev.usb.as_ref().map(|u| u.state == "unauthorized").unwrap_or(false);
    let usb_missing = current_mode == ConnectionMode::Usb && !usb_ready;
    let any_ready = if current_mode == ConnectionMode::Usb {
        usb_ready
    } else {
        dev.wifi_online || usb_ready
    };
    let has_wifi = !dev.ip.is_empty() && dev.port > 0;
    let can_connect = match current_mode {
        ConnectionMode::Usb => usb_ready,
        ConnectionMode::WifiSmooth | ConnectionMode::WifiFull => has_wifi,
    };
    let border_col = if any_ready {
        BORDER_ONLINE
    } else if usb_missing || usb_unauth {
        BORDER_WARN
    } else {
        BORDER_SUBTLE
    };
    let inner_w = (card_outer_w - 20.0).max(160.0);
    let status_lbl = if usb_missing {
        "Chưa cắm cáp USB"
    } else if dev.wifi_online {
        "Online"
    } else if usb_ready {
        "USB"
    } else if usb_unauth {
        "Chờ cho phép USB"
    } else {
        "Offline"
    };
    let meta = if !dev.ip.is_empty() && dev.port > 0 {
        format_host_port(&dev.ip, dev.port)
    } else if !dev.serial.is_empty() {
        dev.serial.clone()
    } else {
        "USB Device".to_string()
    };
    let ver = if !dev.android_version.is_empty() {
        format!("{meta} • {}", dev.android_version)
    } else {
        meta.clone()
    };
    let tile_tip = format!("{} ({status_lbl})\n{ver}", dev.name);

    let tile_resp = ui
        .scope_builder(
            egui::UiBuilder::new()
                .id_salt(("fleet_card_ctx", &dev.id))
                .sense(egui::Sense::click()),
            |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(card_outer_w, 106.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::Frame::none()
                            .fill(BG_CARD)
                            .stroke(egui::Stroke::new(1.0_f32, border_col))
                            .rounding(10.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 9.0))
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.style_mut().interaction.selectable_labels = false;
                                ui.horizontal(|ui| {
                                    let dot_col = if any_ready {
                                        ACCENT_GREEN
                                    } else if usb_missing || usb_unauth {
                                        ACCENT_ORANGE
                                    } else {
                                        TEXT_TERTIARY
                                    };
                                    let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 3.5, dot_col);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&dev.name)
                                                .font(font_semibold(12.5))
                                                .color(TEXT_PRIMARY),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&dev.name);
                                });
                                ui.add_space(2.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&ver)
                                            .size(10.5)
                                            .color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&tile_tip);
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let primary_hl = match current_mode {
                                        ConnectionMode::Usb => usb_ready,
                                        ConnectionMode::WifiSmooth | ConnectionMode::WifiFull => dev.wifi_online,
                                    };
                                    ui.add_enabled_ui(can_connect, |ui| {
                                        if icons::macos_text_button(ui, "Mirror", 24.0, 11.5, primary_hl, 70.0).clicked() {
                                            match current_mode {
                                                ConnectionMode::Usb if usb_ready => {
                                                    if let Some(usb) = &dev.usb {
                                                        if use_scrcpy {
                                                            *launch_scrcpy_req = Some((usb.serial.clone(), dev.name.clone(), true));
                                                        } else {
                                                            *launch_req = Some(LaunchTarget::Usb(usb.clone()));
                                                        }
                                                    }
                                                }
                                                ConnectionMode::WifiSmooth => {
                                                    *launch_req = Some(LaunchTarget::Wifi {
                                                        device: dev.as_saved(),
                                                        reliable_tcp: false,
                                                    });
                                                }
                                                ConnectionMode::WifiFull => {
                                                    let hp = format_host_port(&dev.ip, dev.port);
                                                    if use_scrcpy {
                                                        *launch_scrcpy_req = Some((hp, dev.name.clone(), false));
                                                    } else {
                                                        *launch_req = Some(LaunchTarget::Wifi {
                                                            device: dev.as_saved(),
                                                            reliable_tcp: true,
                                                        });
                                                    }
                                                }
                                                ConnectionMode::Usb => {}
                                            }
                                        }
                                    });
                                    if let Some(usb) = &dev.usb {
                                        if usb_ready && !dev.wifi_online
                                            && icons::macos_text_button(ui, "Wi-Fi", 24.0, 11.0, false, 52.0).clicked()
                                        {
                                            *wifi_enable_req = Some(usb.clone());
                                        }
                                    }
                                    if dev.is_saved
                                        && icons::icon_only_button(ui, Icon::Trash2, TEXT_SECONDARY, 24.0, false, "Xóa")
                                            .clicked()
                                    {
                                        *delete_id_req = Some(dev.id.clone());
                                    }
                                });
                            });
                    },
                );
            },
        )
        .response
        .on_hover_text(tile_tip);

    tile_resp.context_menu(|ui| {
        if ui
            .add_enabled(can_connect, egui::Button::new("Điều khiển ngay"))
            .clicked()
        {
            if current_mode == ConnectionMode::Usb && usb_ready {
                if let Some(usb) = &dev.usb {
                    *launch_req = Some(LaunchTarget::Usb(usb.clone()));
                }
            } else if current_mode != ConnectionMode::Usb && !dev.ip.is_empty() && dev.port > 0 {
                *launch_req = Some(LaunchTarget::Wifi {
                    device: dev.as_saved(),
                    reliable_tcp: current_mode == ConnectionMode::WifiFull,
                });
            }
            ui.close_menu();
        }
        if let Some(usb) = &dev.usb {
            if usb.is_ready() && ui.button("Bật Wi-Fi ADB (:5555)").clicked() {
                *wifi_enable_req = Some(usb.clone());
                ui.close_menu();
            }
        }
        if !dev.ip.is_empty() && ui.button("Sao chép IP").clicked() {
            *copy_ip_req = Some(format_host_port(&dev.ip, dev.port));
            ui.close_menu();
        }
        if (!dev.ip.is_empty() || usb_ready)
            && ui.button("Khôi phục màn hình (Screen ON)").clicked()
        {
            *reset_screen_req = Some(UnifiedDeviceActionTarget {
                ip: dev.ip.clone(),
                port: dev.port,
                usb_serial: dev.usb.as_ref().map(|u| u.serial.clone()),
            });
            ui.close_menu();
        }
        if dev.is_saved && ui.button("Xóa khỏi danh sách").clicked() {
            *delete_id_req = Some(dev.id.clone());
            ui.close_menu();
        }
    });

    tile_resp
}

/// Maps Hybrid Native Rust ADB Control-Plane state to 1:1 Swift/Rust status pill presentation.
#[cfg_attr(not(feature = "gap-agent"), allow(dead_code))]
pub(crate) fn adb_engine_pill_spec(
    mode: &str,
    tcp_5037_bound: bool,
    owner: &str,
) -> (&'static str, egui::Color32, egui::Color32) {
    if tcp_5037_bound || mode == "rust_native" {
        (
            "Rust ADB :5037",
            ACCENT_GREEN,
            egui::Color32::from_rgba_unmultiplied(48, 209, 88, 30),
        )
    } else if mode == "hybrid_android_studio" || owner == "external_google_adb" {
        (
            "Hybrid • Android Studio :5037",
            ACCENT_ORANGE,
            egui::Color32::from_rgba_unmultiplied(255, 159, 10, 32),
        )
    } else {
        (
            "Rust UDS",
            ACCENT_BLUE,
            egui::Color32::from_rgba_unmultiplied(10, 132, 255, 30),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_card_buttons_receive_clicks_above_card_background() {
        struct CardTestState {
            ctrl_rect: egui::Rect,
            trash_rect: egui::Rect,
            left_target: egui::Pos2,
            ctrl_clicks: usize,
            trash_clicks: usize,
            card_clicks: usize,
        }

        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let mut st = CardTestState {
            ctrl_rect: egui::Rect::NOTHING,
            trash_rect: egui::Rect::NOTHING,
            left_target: egui::Pos2::ZERO,
            ctrl_clicks: 0,
            trash_clicks: 0,
            card_clicks: 0,
        };

        let render_card = |st: &mut CardTestState, raw: egui::RawInput| {
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let card_resp = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .id_salt(("dev_card_ctx", "dev_1"))
                                .sense(egui::Sense::click()),
                            |ui| {
                                egui::Frame::none()
                                    .fill(BG_CARD)
                                    .rounding(10.0)
                                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        icons::split_row(
                                            ui,
                                            40.0,
                                            140.0,
                                            |ui| {
                                                ui.style_mut().interaction.selectable_labels = false;
                                                let lbl = ui.label("Pixel 3 XL");
                                                st.left_target = lbl.rect.center();
                                            },
                                            |ui| {
                                                ui.add_enabled_ui(true, |ui| {
                                                    let b = icons::macos_text_button(
                                                        ui,
                                                        "Điều khiển",
                                                        26.0,
                                                        12.0,
                                                        true,
                                                        86.0,
                                                    );
                                                    st.ctrl_rect = b.rect;
                                                    if b.clicked() {
                                                        st.ctrl_clicks += 1;
                                                    }
                                                });
                                                let t = icons::icon_only_button(
                                                    ui,
                                                    Icon::Trash2,
                                                    TEXT_SECONDARY,
                                                    26.0,
                                                    false,
                                                    "Xóa",
                                                );
                                                st.trash_rect = t.rect;
                                                if t.clicked() {
                                                    st.trash_clicks += 1;
                                                }
                                            },
                                        );
                                    });
                            },
                        )
                        .response;
                    if card_resp.clicked() {
                        st.card_clicks += 1;
                    }
                });
            });
        };

        let base_input = |events: Vec<egui::Event>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 200.0),
            )),
            events,
            ..Default::default()
        };

        // Initial layout settle frames (split_row caches right width on frame 0 -> repaint)
        render_card(&mut st, base_input(Vec::new()));
        render_card(&mut st, base_input(Vec::new()));

        let click_at = |st: &mut CardTestState, pos: egui::Pos2| {
            render_card(st, base_input(vec![egui::Event::PointerMoved(pos)]));
            render_card(
                st,
                base_input(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]),
            );
            render_card(
                st,
                base_input(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]),
            );
        };

        let ctrl_center = st.ctrl_rect.center();
        click_at(&mut st, ctrl_center);
        assert_eq!(st.ctrl_clicks, 1, "Control button should receive its click");
        assert_eq!(st.trash_clicks, 0);
        assert_eq!(st.card_clicks, 0, "Card background must not steal button click");

        let trash_center = st.trash_rect.center();
        click_at(&mut st, trash_center);
        assert_eq!(st.ctrl_clicks, 1);
        assert_eq!(st.trash_clicks, 1, "Trash button should receive its click");
        assert_eq!(st.card_clicks, 0, "Card background must not steal trash click");

        let left_pt = st.left_target;
        click_at(&mut st, left_pt);
        assert_eq!(st.ctrl_clicks, 1);
        assert_eq!(st.trash_clicks, 1);
        assert_eq!(st.card_clicks, 1, "Left card area should still trigger card click");
    }

    #[test]
    fn fleet_grid_cards_fit_inside_709x635_without_horizontal_overflow() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let devs = vec![
            UnifiedDevice {
                id: "d1".into(),
                serial: "ABC123".into(),
                name: "Google Pixel 8 Pro Ultra Long Name".into(),
                ip: "192.168.1.101".into(),
                port: 5555,
                android_version: "Android 15".into(),
                last_seen_ms: 0,
                wifi_online: true,
                is_saved: true,
                usb: None,
            },
            UnifiedDevice {
                id: "d2".into(),
                serial: "DEF456".into(),
                name: "Xiaomi 14 Ultra".into(),
                ip: "192.168.1.102".into(),
                port: 5555,
                android_version: "Android 15".into(),
                last_seen_ms: 0,
                wifi_online: false,
                is_saved: true,
                usb: None,
            },
        ];

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(709.0, 635.0));
        let mut container_right = 0.0_f32;
        let mut tile_rects = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(egui::Margin {
                        left: 18.0,
                        right: 18.0,
                        top: 6.0,
                        bottom: 6.0,
                    }))
                    .show(ctx, |ui| {
                        container_right = ui.max_rect().right();
                        egui::ScrollArea::vertical()
                            .id_salt("test_fleet_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let cols = if ui.available_width() >= 900.0 { 3usize } else { 2usize };
                                let gap = 10.0_f32;
                                let avail = ui.available_width();
                                let card_outer_w = ((avail - gap * (cols as f32 - 1.0) - 2.0) / cols as f32)
                                    .floor()
                                    .max(180.0);
                                let mut launch_req = None;
                                let mut launch_scrcpy_req = None;
                                let mut wifi_enable_req = None;
                                let mut delete_id_req = None;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for dev in &devs {
                                        let resp = render_fleet_grid_tile(
                                            ui,
                                            dev,
                                            ConnectionMode::WifiSmooth,
                                            card_outer_w,
                                            false,
                                            &mut launch_req,
                                            &mut launch_scrcpy_req,
                                            &mut wifi_enable_req,
                                            &mut delete_id_req,
                                            &mut None,
                                            &mut None,
                                        );
                                        tile_rects.push(resp.rect);
                                    }
                                });
                            });
                    });
            },
        );

        assert_eq!(tile_rects.len(), 2);
        for (idx, r) in tile_rects.iter().enumerate() {
            assert!(
                r.left() >= 18.0 && r.right() <= container_right + 0.5,
                "Fleet card #{idx} overflowed horizontally: rect={r:?}, container_right={container_right}"
            );
        }
        assert!(
            (tile_rects[0].width() - tile_rects[1].width()).abs() <= 1.0,
            "Fleet columns should have equal width: {:?}",
            tile_rects
        );
        assert!(ConnectionMode::WifiSmooth.desc_vi().contains(
            "Omni-Cute v8.0 (Native Rust ADB + HEVC + Cauchy RS-FEC + VRR + Thermal ABR + Gamepad + Multicast 1→N)"
        ));
    }

    #[test]
    fn dashboard_620x520_layout_invariants() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(620.0, 520.0));
        let mut prefs = pixel_core::discovery::StreamPrefs::default();
        let (omnidrop_cap, continuity_cap) = compute_dash_scroll_caps(screen.height(), true);

        let mut device_scroll_rect = egui::Rect::NOTHING;
        let mut card_rect = egui::Rect::NOTHING;
        let mut name_rect = egui::Rect::NOTHING;
        let mut pill_rect = egui::Rect::NOTHING;
        let mut footer_left_rect = egui::Rect::NOTHING;
        let mut footer_btn_rect = egui::Rect::NOTHING;
        let mut central_right = 0.0_f32;

        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::TopBottomPanel::top("test_dash_titlebar")
                        .exact_height(28.0)
                        .show(ctx, |ui| {
                            ui.label("Omni-Cute");
                        });

                    egui::TopBottomPanel::bottom("test_dash_dock")
                        .frame(egui::Frame::none().inner_margin(egui::Margin {
                            left: 18.0,
                            right: 18.0,
                            top: 4.0,
                            bottom: 10.0,
                        }))
                        .show(ctx, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            egui::ScrollArea::vertical()
                                .id_salt("test_omnidrop_scroll")
                                .max_height(omnidrop_cap)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for i in 0..2 {
                                        egui::Frame::none()
                                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                            .show(ui, |ui| {
                                                ui.allocate_exact_size(
                                                    egui::vec2(ui.available_width(), 32.0),
                                                    egui::Sense::hover(),
                                                );
                                                let _ = i;
                                            });
                                    }
                                });

                            egui::Frame::none()
                                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                .show(ui, |ui| {
                                    ui.label("OmniDrop & Continuity");
                                    egui::ScrollArea::vertical()
                                        .id_salt("test_cont_scroll")
                                        .max_height(continuity_cap)
                                        .auto_shrink([false, true])
                                        .show(ui, |ui| {
                                            for i in 0..5 {
                                                icons::split_row_id(
                                                    ui,
                                                    ("test_peer", i),
                                                    24.0,
                                                    200.0,
                                                    |ui| {
                                                        ui.label(format!("Device Peer {i}"));
                                                    },
                                                    |ui| {
                                                        icons::macos_text_button(ui, "Tệp", 20.0, 10.5, false, 44.0);
                                                    },
                                                );
                                            }
                                        });
                                });

                            let mut open_settings = false;
                            let (_, fl, fb) = render_dashboard_footer_row2(
                                ui,
                                &mut prefs,
                                ConnectionMode::WifiSmooth,
                                true,
                                "1440p • 16M",
                                &mut open_settings,
                            );
                            footer_left_rect = fl;
                            footer_btn_rect = fb;
                        });

                    egui::CentralPanel::default()
                        .frame(egui::Frame::none().inner_margin(egui::Margin {
                            left: 18.0,
                            right: 18.0,
                            top: 6.0,
                            bottom: 6.0,
                        }))
                        .show(ctx, |ui| {
                            central_right = ui.max_rect().right();
                            icons::split_row_id(
                                ui,
                                "test_dash_hdr",
                                36.0,
                                320.0,
                                |ui| {
                                    ui.label("Omni-Cute");
                                },
                                |ui| {
                                    icons::icon_text_button(ui, Icon::QrCode, egui::Color32::WHITE, "Quét QR", 24.0, 12.0, Some(ACCENT_BLUE), Some(egui::Color32::WHITE));
                                },
                            );
                            egui::Frame::none().inner_margin(egui::Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                                ui.label("Wi-Fi Mượt • Mô tả chế độ kết nối...");
                            });
                            let scroll_out = egui::ScrollArea::vertical()
                                .id_salt("test_device_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let c = egui::Frame::none()
                                        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            icons::split_row_id(
                                                ui,
                                                "test_dev_card",
                                                40.0,
                                                120.0,
                                                |ui| {
                                                    let (nr, pr) = render_device_title_and_pill(
                                                        ui,
                                                        "Google Pixel 8 Pro Ultra Super Long Enterprise Device Name",
                                                        (Some(ACCENT_GREEN), "Online", ACCENT_GREEN, BG_CARD_HOVER),
                                                    );
                                                    name_rect = nr;
                                                    pill_rect = pr;
                                                },
                                                |ui| {
                                                    icons::macos_text_button(ui, "Điều khiển", 26.0, 12.0, true, 86.0);
                                                },
                                            );
                                        });
                                    card_rect = c.response.rect;
                                });
                            device_scroll_rect = scroll_out.inner_rect;
                        });
                },
            );
        }

        assert!(
            device_scroll_rect.height() >= 120.0,
            "dash_device_scroll squeezed below 120px at 620x520: {}",
            device_scroll_rect.height()
        );
        assert!(
            pill_rect.right() <= card_rect.right() + 1.0 && name_rect.right() <= pill_rect.left() + 2.0,
            "device name or status pill overflowed card: name={:?}, pill={:?}, card={:?}",
            name_rect,
            pill_rect,
            card_rect
        );
        assert!(
            footer_btn_rect.right() <= central_right + 1.0 && footer_left_rect.right() <= footer_btn_rect.left() + 2.0,
            "footer row 2 collided/overflowed at 620x520: left={:?}, btn={:?}, central_right={central_right}",
            footer_left_rect,
            footer_btn_rect
        );
    }

    #[test]
    fn adb_engine_pill_spec_matches_swift_parity_modes() {
        let (lbl_native, col_native, _) = adb_engine_pill_spec("rust_native", true, "omni_rust");
        assert_eq!(lbl_native, "Rust ADB :5037");
        assert_eq!(col_native, ACCENT_GREEN);

        let (lbl_hybrid, col_hybrid, _) =
            adb_engine_pill_spec("hybrid_android_studio", false, "external_google_adb");
        assert_eq!(lbl_hybrid, "Hybrid • Android Studio :5037");
        assert_eq!(col_hybrid, ACCENT_ORANGE);

        let (lbl_uds, col_uds, _) = adb_engine_pill_spec("rust_uds_only", false, "omni_rust");
        assert_eq!(lbl_uds, "Rust UDS");
        assert_eq!(col_uds, ACCENT_BLUE);
    }
}
