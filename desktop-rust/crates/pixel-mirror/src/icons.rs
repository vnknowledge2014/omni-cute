use crate::fonts;
use eframe::egui::{self, Color32, Pos2, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2};
use std::collections::HashMap;
use std::sync::OnceLock;

// Apple macOS Sequoia Dark Graphite Palette (matching Omni-Cute Swift)
pub const BG_CANVAS: Color32 = Color32::from_rgb(54, 55, 60);
pub const BG_CARD: Color32 = Color32::from_rgb(41, 42, 46);
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(50, 52, 58);
pub const BG_WELL: Color32 = Color32::from_rgb(31, 32, 36);
pub const BG_BTN: Color32 = Color32::from_rgb(68, 70, 76);
pub const BG_BTN_HOVER: Color32 = Color32::from_rgb(82, 84, 92);
pub const BG_MIRROR_CHROME: Color32 = Color32::from_rgb(20, 20, 24);

pub const ACCENT_BLUE: Color32 = Color32::from_rgb(10, 132, 255);
pub const ACCENT_BLUE_HOVER: Color32 = Color32::from_rgb(36, 148, 255);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(48, 209, 88);
pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(255, 159, 10);
pub const ACCENT_RED: Color32 = Color32::from_rgb(255, 69, 58);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
pub const BORDER_BTN: Color32 = Color32::from_rgba_premultiplied(30, 30, 30, 30);
pub const BORDER_ONLINE: Color32 = Color32::from_rgba_premultiplied(20, 89, 37, 108);
pub const BORDER_WARN: Color32 = Color32::from_rgba_premultiplied(82, 51, 3, 82);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(245, 245, 247);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(164, 164, 170);
pub const TEXT_TERTIARY: Color32 = Color32::from_rgb(120, 120, 126);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Activity,
    AlertTriangle,
    ArrowLeft,
    ArrowUp,
    Battery,
    BatteryCharging,
    Bell,
    BellOff,
    BookOpen,
    Camera,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    CircleDot,
    Clipboard,
    Compass,
    CornerDownLeft,
    Cpu,
    Crosshair,
    Download,
    File,
    Film,
    Folder,
    FolderOpen,
    Gamepad,
    Globe,
    Headphones,
    Home,
    Image,
    Info,
    Key,
    Keyboard,
    Laptop,
    Layers,
    LayoutGrid,
    Link,
    Lock,
    LogOut,
    MapPin,
    Maximize2,
    MessageSquare,
    Mic,
    Minimize2,
    Monitor,
    Moon,
    Music,
    Package,
    Phone,
    Pin,
    Play,
    Plus,
    Power,
    QrCode,
    Radio,
    RefreshCw,
    Rocket,
    RotateCcw,
    RotateCw,
    Send,
    Settings,
    Shield,
    Signal,
    Sliders,
    Smartphone,
    Square,
    Sun,
    Terminal,
    Trash2,
    Upload,
    Usb,
    Vibrate,
    Video,
    Volume1,
    Volume2,
    VolumeX,
    Wifi,
    Wrench,
    X,
    Zap,
}

impl Icon {
    pub fn all() -> &'static [Icon] {
        use Icon::*;
        &[
            Activity, AlertTriangle, ArrowLeft, ArrowUp, Battery, BatteryCharging, Bell, BellOff,
            BookOpen, Camera, Check, ChevronDown, ChevronLeft, ChevronRight, CircleDot, Clipboard,
            Compass, CornerDownLeft, Cpu, Crosshair, Download, File, Film, Folder, FolderOpen,
            Gamepad, Globe, Headphones, Home, Image, Info, Key, Keyboard, Laptop, Layers,
            LayoutGrid, Link, Lock, LogOut, MapPin, Maximize2, MessageSquare, Mic, Minimize2,
            Monitor, Moon, Music, Package, Phone, Pin, Play, Plus, Power, QrCode, Radio,
            RefreshCw, Rocket, RotateCcw, RotateCw, Send, Settings, Shield, Signal, Sliders,
            Smartphone, Square, Sun, Terminal, Trash2, Upload, Usb, Vibrate, Volume1, Volume2,
            VolumeX, Wifi, Wrench, X, Zap,
        ]
    }

    pub fn svg_source(self) -> &'static str {
        use Icon::*;
        match self {
            Activity => include_str!("../../../assets/icons/ui/activity.svg"),
            AlertTriangle => include_str!("../../../assets/icons/ui/alert-triangle.svg"),
            ArrowLeft => include_str!("../../../assets/icons/ui/arrow-left.svg"),
            ArrowUp => include_str!("../../../assets/icons/ui/arrow-up.svg"),
            Battery => include_str!("../../../assets/icons/ui/battery.svg"),
            BatteryCharging => include_str!("../../../assets/icons/ui/battery-charging.svg"),
            Bell => include_str!("../../../assets/icons/ui/bell.svg"),
            BellOff => include_str!("../../../assets/icons/ui/bell-off.svg"),
            BookOpen => include_str!("../../../assets/icons/ui/book-open.svg"),
            Camera => include_str!("../../../assets/icons/ui/camera.svg"),
            Check => include_str!("../../../assets/icons/ui/check.svg"),
            ChevronDown => include_str!("../../../assets/icons/ui/chevron-down.svg"),
            ChevronLeft => r#"<svg viewBox="0 0 24 24"><path d="M15 18L9 12L15 6"/></svg>"#,
            ChevronRight => include_str!("../../../assets/icons/ui/chevron-right.svg"),
            CircleDot => include_str!("../../../assets/icons/ui/circle-dot.svg"),
            Clipboard => include_str!("../../../assets/icons/ui/clipboard.svg"),
            Compass => include_str!("../../../assets/icons/ui/compass.svg"),
            CornerDownLeft => include_str!("../../../assets/icons/ui/corner-down-left.svg"),
            Cpu => r#"<svg viewBox="0 0 24 24"><rect x="5" y="5" width="14" height="14" rx="2"/><rect x="9" y="9" width="6" height="6" rx="1"/><line x1="9" y1="2" x2="9" y2="5"/><line x1="15" y1="2" x2="15" y2="5"/><line x1="9" y1="19" x2="9" y2="22"/><line x1="15" y1="19" x2="15" y2="22"/><line x1="2" y1="9" x2="5" y2="9"/><line x1="2" y1="15" x2="5" y2="15"/><line x1="19" y1="9" x2="22" y2="9"/><line x1="19" y1="15" x2="22" y2="15"/></svg>"#,
            Crosshair => include_str!("../../../assets/icons/ui/crosshair.svg"),
            Download => include_str!("../../../assets/icons/ui/download.svg"),
            File => include_str!("../../../assets/icons/ui/file.svg"),
            Film => include_str!("../../../assets/icons/ui/film.svg"),
            Folder => include_str!("../../../assets/icons/ui/folder.svg"),
            FolderOpen => include_str!("../../../assets/icons/ui/folder-open.svg"),
            Gamepad => r#"<svg viewBox="0 0 24 24"><line x1="6" y1="11" x2="10" y2="11"/><line x1="8" y1="9" x2="8" y2="13"/><line x1="15" y1="12" x2="15.01" y2="12"/><line x1="18" y1="10" x2="18.01" y2="10"/><path d="M17.32 5H6.68a4 4 0 0 0-3.98 3.6L2 16a3 3 0 0 0 2.98 3.3 2.7 2.7 0 0 0 2.15-1.05l1.4-1.75A1.5 1.5 0 0 1 9.7 16h4.6a1.5 1.5 0 0 1 1.17.56l1.4 1.74a2.7 2.7 0 0 0 2.15 1.05A3 3 0 0 0 22 16l-.7-7.4A4 4 0 0 0 17.32 5z"/></svg>"#,
            Globe => include_str!("../../../assets/icons/ui/globe.svg"),
            Headphones => include_str!("../../../assets/icons/ui/headphones.svg"),
            Home => include_str!("../../../assets/icons/ui/home.svg"),
            Image => include_str!("../../../assets/icons/ui/image.svg"),
            Info => include_str!("../../../assets/icons/ui/info.svg"),
            Key => include_str!("../../../assets/icons/ui/key.svg"),
            Keyboard => include_str!("../../../assets/icons/ui/keyboard.svg"),
            Laptop => include_str!("../../../assets/icons/ui/laptop.svg"),
            Layers => r#"<svg viewBox="0 0 24 24"><path d="M4 8H15V19H4V8Z"/><path d="M9 5H19V15"/></svg>"#,
            LayoutGrid => r#"<svg viewBox="0 0 24 24"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/></svg>"#,
            Link => include_str!("../../../assets/icons/ui/link.svg"),
            Lock => include_str!("../../../assets/icons/ui/lock.svg"),
            LogOut => include_str!("../../../assets/icons/ui/log-out.svg"),
            MapPin => include_str!("../../../assets/icons/ui/map-pin.svg"),
            Maximize2 => r#"<svg viewBox="0 0 24 24"><path d="M15 4H20V9"/><path d="M9 20H4V15"/><path d="M20 4L14 10"/><path d="M4 20L10 14"/></svg>"#,
            MessageSquare => include_str!("../../../assets/icons/ui/message-square.svg"),
            Mic => include_str!("../../../assets/icons/ui/mic.svg"),
            Minimize2 => r#"<svg viewBox="0 0 24 24"><path d="M4 14H10V20"/><path d="M20 10H14V4"/><path d="M14 10L20 4"/><path d="M10 14L4 20"/></svg>"#,
            Monitor => r#"<svg viewBox="0 0 24 24"><rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/></svg>"#,
            Moon => include_str!("../../../assets/icons/ui/moon.svg"),
            Music => include_str!("../../../assets/icons/ui/music.svg"),
            Package => include_str!("../../../assets/icons/ui/package.svg"),
            Phone => include_str!("../../../assets/icons/ui/phone.svg"),
            Pin => r#"<svg viewBox="0 0 24 24"><path d="M9 4H15V10L17 13V15H7V13L9 10V4Z"/><path d="M12 15V21"/></svg>"#,
            Play => include_str!("../../../assets/icons/ui/play.svg"),
            Plus => include_str!("../../../assets/icons/ui/plus.svg"),
            Power => include_str!("../../../assets/icons/ui/power.svg"),
            QrCode => include_str!("../../../assets/icons/ui/qr-code.svg"),
            Radio => include_str!("../../../assets/icons/ui/radio.svg"),
            RefreshCw => include_str!("../../../assets/icons/ui/refresh-cw.svg"),
            Rocket => include_str!("../../../assets/icons/ui/rocket.svg"),
            RotateCcw => include_str!("../../../assets/icons/ui/rotate-ccw.svg"),
            RotateCw => include_str!("../../../assets/icons/ui/rotate-cw.svg"),
            Send => r#"<svg viewBox="0 0 24 24"><line x1="22" y1="2" x2="11" y2="13"/><path d="M22 2 15 22l-4-9-9-4z"/></svg>"#,
            Settings => include_str!("../../../assets/icons/ui/settings.svg"),
            Shield => include_str!("../../../assets/icons/ui/shield.svg"),
            Signal => include_str!("../../../assets/icons/ui/signal.svg"),
            Sliders => include_str!("../../../assets/icons/ui/sliders.svg"),
            Smartphone => include_str!("../../../assets/icons/ui/smartphone.svg"),
            Square => include_str!("../../../assets/icons/ui/square.svg"),
            Sun => include_str!("../../../assets/icons/ui/sun.svg"),
            Terminal => r#"<svg viewBox="0 0 24 24"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>"#,
            Trash2 => include_str!("../../../assets/icons/ui/trash-2.svg"),
            Upload => include_str!("../../../assets/icons/ui/upload.svg"),
            Usb => include_str!("../../../assets/icons/ui/usb.svg"),
            Vibrate => include_str!("../../../assets/icons/ui/vibrate.svg"),
            Video => r#"<svg viewBox="0 0 24 24"><rect x="2" y="6" width="14" height="12" rx="2"/><path d="M16 10l6-3v10l-6-3z"/></svg>"#,
            Volume1 => include_str!("../../../assets/icons/ui/volume-1.svg"),
            Volume2 => include_str!("../../../assets/icons/ui/volume-2.svg"),
            VolumeX => include_str!("../../../assets/icons/ui/volume-x.svg"),
            Wifi => include_str!("../../../assets/icons/ui/wifi.svg"),
            Wrench => include_str!("../../../assets/icons/ui/wrench.svg"),
            X => include_str!("../../../assets/icons/ui/x.svg"),
            Zap => include_str!("../../../assets/icons/ui/zap.svg"),
        }
    }
}

#[derive(Debug, Clone)]
enum VectorShape {
    Polyline { points: Vec<(f32, f32)>, closed: bool },
    Circle { cx: f32, cy: f32, r: f32 },
}

#[derive(Debug, Clone)]
struct ParsedSvg {
    shapes: Vec<VectorShape>,
}

static SVG_CACHE: OnceLock<HashMap<Icon, ParsedSvg>> = OnceLock::new();

fn cached_svg(icon: Icon) -> &'static ParsedSvg {
    let map = SVG_CACHE.get_or_init(|| {
        let mut m = HashMap::new();
        for &ic in Icon::all() {
            m.insert(ic, parse_svg(ic.svg_source()));
        }
        m
    });
    map.get(&icon).expect("all Icon variants cached")
}

pub fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height()).max(1.0);
    let ox = rect.center().x - side * 0.5;
    let oy = rect.center().y - side * 0.5;
    let scale = side / 24.0;
    let stroke_w = (1.85 * scale).max(1.15);
    let stroke = Stroke::new(stroke_w, color);

    let map_pt = |x: f32, y: f32| Pos2::new(ox + x * scale, oy + y * scale);
    let geom = cached_svg(icon);

    for shape in &geom.shapes {
        match shape {
            VectorShape::Circle { cx, cy, r } => {
                let rad = r * scale;
                if rad < 0.8 {
                    painter.circle_filled(map_pt(*cx, *cy), (stroke_w * 0.6).max(1.0), color);
                } else {
                    painter.circle_stroke(map_pt(*cx, *cy), rad, stroke);
                }
            }
            VectorShape::Polyline { points, closed } => {
                if points.is_empty() {
                    continue;
                }
                if points.len() == 1 {
                    painter.circle_filled(map_pt(points[0].0, points[0].1), stroke_w * 0.55, color);
                    continue;
                }
                if points.len() == 2 {
                    let (x0, y0) = points[0];
                    let (x1, y1) = points[1];
                    if (x0 - x1).hypot(y0 - y1) < 0.15 {
                        painter.circle_filled(map_pt(x0, y0), (stroke_w * 0.65).max(1.1), color);
                        continue;
                    }
                }
                let mut pts: Vec<Pos2> = points.iter().map(|&(x, y)| map_pt(x, y)).collect();
                if *closed && pts.len() >= 2 && pts.first() != pts.last() {
                    pts.push(pts[0]);
                }
                painter.add(egui::Shape::line(pts, stroke));
            }
        }
    }
}

pub fn allocate_icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        draw_icon(ui.painter(), rect, icon, color);
    }
    rect
}

pub fn icon_label(ui: &mut Ui, icon: Icon, icon_color: Color32, text: impl Into<egui::RichText>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        if ui.is_rect_visible(rect) {
            draw_icon(ui.painter(), rect, icon, icon_color);
        }
        ui.label(text.into());
    });
}

#[allow(dead_code)]
pub fn icon_heading(
    ui: &mut Ui,
    icon: Icon,
    icon_color: Color32,
    text: impl Into<egui::RichText>,
    icon_size: f32,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(icon_size), Sense::hover());
        if ui.is_rect_visible(rect) {
            draw_icon(ui.painter(), rect, icon, icon_color);
        }
        ui.label(text.into());
    });
}

pub fn icon_label_truncated(
    ui: &mut Ui,
    icon: Icon,
    icon_color: Color32,
    icon_size: f32,
    text: &str,
    text_color: Color32,
    font_size: f32,
) -> Response {
    let mut lbl_resp_opt: Option<Response> = None;
    let outer = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(icon_size), Sense::hover());
        if ui.is_rect_visible(rect) {
            draw_icon(ui.painter(), rect, icon, icon_color);
        }
        let r = ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .font(fonts::font_semibold(font_size))
                    .color(text_color),
            )
            .truncate(),
        );
        lbl_resp_opt = Some(r);
    });
    lbl_resp_opt.unwrap_or(outer.response).on_hover_text(text)
}

pub fn split_row(
    ui: &mut Ui,
    height: f32,
    right_width: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) -> Rect {
    let id = ui.next_auto_id();
    split_row_with_id(ui, id, height, right_width, add_left, add_right)
}

pub fn split_row_id(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    height: f32,
    right_width: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) -> Rect {
    let id = ui.make_persistent_id(id_salt);
    split_row_with_id(ui, id, height, right_width, add_left, add_right)
}

fn split_row_with_id(
    ui: &mut Ui,
    id: egui::Id,
    height: f32,
    right_width: f32,
    add_left: impl FnOnce(&mut Ui),
    add_right: impl FnOnce(&mut Ui),
) -> Rect {
    let avail_w = ui.available_width().max(1.0);
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, height), Sense::hover());
    let prev_w: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(right_width);
    let max_right = if avail_w > 64.0 {
        avail_w - 40.0
    } else {
        avail_w * 0.55
    };
    let eff_right_w = prev_w.min(max_right).max(0.0);
    let gap = if eff_right_w > 0.5 { 8.0_f32 } else { 0.0_f32 };
    let left_max_x = (row_rect.max.x - eff_right_w - gap).max(row_rect.min.x + 8.0);
    let left_rect = Rect::from_min_max(row_rect.min, Pos2::new(left_max_x, row_rect.max.y));
    let right_rect = Rect::from_min_max(
        Pos2::new(row_rect.max.x - eff_right_w, row_rect.min.y),
        row_rect.max,
    );

    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    left_ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
    add_left(&mut left_ui);

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    right_ui.set_clip_rect(row_rect.intersect(ui.clip_rect()));
    add_right(&mut right_ui);
    let measured_w = right_ui.min_rect().width().ceil();
    let next_w = if measured_w <= 1.0 { 0.0 } else { measured_w };
    if (next_w - prev_w).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, next_w));
        ui.ctx().request_repaint();
    }

    row_rect
}

fn brighten(c: Color32, delta: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r().saturating_add(delta),
        c.g().saturating_add(delta),
        c.b().saturating_add(delta),
        c.a(),
    )
}

pub fn macos_text_button(
    ui: &mut Ui,
    label: &str,
    height: f32,
    font_size: f32,
    primary: bool,
    min_width: f32,
) -> Response {
    let enabled = ui.is_enabled();
    let txt_col = if enabled {
        TEXT_PRIMARY
    } else {
        TEXT_TERTIARY
    };
    let font_id = fonts::font_semibold(font_size);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_id, txt_col);
    let desired_w = (galley.size().x + 22.0).max(min_width);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(desired_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, stroke) = if primary {
            let base = if !enabled {
                Color32::from_rgb(50, 82, 128)
            } else if resp.is_pointer_button_down_on() {
                Color32::from_rgb(0, 110, 224)
            } else if resp.hovered() {
                ACCENT_BLUE_HOVER
            } else {
                ACCENT_BLUE
            };
            (base, Stroke::NONE)
        } else {
            let base = if !enabled {
                Color32::from_rgb(46, 48, 53)
            } else if resp.is_pointer_button_down_on() {
                Color32::from_rgb(48, 50, 56)
            } else if resp.hovered() {
                BG_BTN_HOVER
            } else {
                BG_BTN
            };
            (base, Stroke::new(1.0_f32, BORDER_BTN))
        };
        let rounding = Rounding::same(6.5);
        ui.painter().rect(rect, rounding, fill, stroke);
        if primary && enabled {
            ui.painter().line_segment(
                [
                    Pos2::new(rect.min.x + 6.0, rect.min.y + 0.8),
                    Pos2::new(rect.max.x - 6.0, rect.min.y + 0.8),
                ],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
            );
        }
        ui.painter().galley(
            Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            txt_col,
        );
    }
    resp
}

pub fn icon_text_button(
    ui: &mut Ui,
    icon: Icon,
    icon_color: Color32,
    label: &str,
    height: f32,
    font_size: f32,
    fill_override: Option<Color32>,
    text_color_override: Option<Color32>,
) -> Response {
    let enabled = ui.is_enabled();
    let default_text_color = if enabled { TEXT_PRIMARY } else { TEXT_TERTIARY };
    let resolved_text_color = match text_color_override {
        Some(c) if enabled => c,
        Some(c) => c.linear_multiply(0.55),
        None => default_text_color,
    };
    let font_id = fonts::font_semibold(font_size);
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font_id,
        resolved_text_color,
    );
    let icon_sz = (font_size + 1.0).clamp(11.0, 17.0);
    let (desired_w, pad_x, gap) = if label.is_empty() {
        (height, (height - icon_sz) * 0.5, 0.0)
    } else {
        (9.5 * 2.0 + icon_sz + 5.0 + galley.size().x, 9.5, 5.0)
    };
    let desired = Vec2::new(desired_w.max(height), height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, stroke, is_solid_accent) = match fill_override {
            Some(base) => {
                let f = if !enabled {
                    base.linear_multiply(0.55)
                } else if resp.is_pointer_button_down_on() {
                    base
                } else if resp.hovered() {
                    brighten(base, 18)
                } else {
                    base
                };
                (f, Stroke::NONE, true)
            }
            None => {
                let f = if !enabled {
                    Color32::from_rgb(46, 48, 53)
                } else if resp.is_pointer_button_down_on() {
                    Color32::from_rgb(48, 50, 56)
                } else if resp.hovered() {
                    BG_BTN_HOVER
                } else {
                    BG_BTN
                };
                (f, Stroke::new(1.0_f32, BORDER_BTN), false)
            }
        };
        ui.painter().rect(rect, Rounding::same(6.5), fill, stroke);
        if is_solid_accent && enabled {
            ui.painter().line_segment(
                [
                    Pos2::new(rect.min.x + 6.0, rect.min.y + 0.8),
                    Pos2::new(rect.max.x - 6.0, rect.min.y + 0.8),
                ],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
            );
        }

        let icon_center = if label.is_empty() {
            rect.center()
        } else {
            Pos2::new(rect.left() + pad_x + icon_sz * 0.5, rect.center().y)
        };
        let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_sz));
        let effective_icon_color = if enabled {
            icon_color
        } else {
            icon_color.linear_multiply(0.45)
        };
        draw_icon(ui.painter(), icon_rect, icon, effective_icon_color);

        if !label.is_empty() {
            let text_pos = Pos2::new(
                icon_rect.right() + gap,
                rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(
                text_pos,
                galley,
                text_color_override.unwrap_or(default_text_color),
            );
        }
    }
    resp
}

pub fn icon_button(ui: &mut Ui, icon: Icon, icon_color: Color32, label: &str) -> Response {
    icon_text_button(ui, icon, icon_color, label, 24.0, 12.0, None, None)
}

pub fn icon_small_button(ui: &mut Ui, icon: Icon, icon_color: Color32, label: &str) -> Response {
    icon_text_button(ui, icon, icon_color, label, 22.0, 11.5, None, None)
}

pub fn icon_only_button(
    ui: &mut Ui,
    icon: Icon,
    icon_color: Color32,
    btn_size: f32,
    selected: bool,
    hover_text: &str,
) -> Response {
    let icon_sz = (btn_size * 0.54).clamp(11.0, 17.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(btn_size), Sense::click());
    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let fill = if selected {
            Color32::from_rgba_unmultiplied(10, 132, 255, 85)
        } else if !enabled {
            Color32::from_rgb(46, 48, 53)
        } else if resp.is_pointer_button_down_on() {
            Color32::from_rgb(48, 50, 56)
        } else if resp.hovered() {
            BG_BTN_HOVER
        } else {
            BG_BTN
        };
        let stroke = if selected {
            Stroke::new(1.0_f32, ACCENT_BLUE)
        } else {
            Stroke::new(1.0_f32, BORDER_BTN)
        };
        ui.painter()
            .rect(rect, Rounding::same(6.5), fill, stroke);
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_sz));
        let col = if enabled { icon_color } else { icon_color.linear_multiply(0.45) };
        draw_icon(ui.painter(), icon_rect, icon, col);
    }
    if hover_text.is_empty() {
        resp
    } else {
        resp.on_hover_text(hover_text)
    }
}

pub fn ghost_icon_button(
    ui: &mut Ui,
    icon: Icon,
    icon_color: Color32,
    btn_size: f32,
    selected: bool,
    hover_text: &str,
) -> Response {
    let icon_sz = (btn_size * 0.56).clamp(10.5, 16.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(btn_size), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            Color32::from_rgba_unmultiplied(10, 132, 255, 90)
        } else if resp.is_pointer_button_down_on() {
            Color32::from_rgba_unmultiplied(255, 255, 255, 36)
        } else if resp.hovered() {
            Color32::from_rgba_unmultiplied(255, 255, 255, 22)
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, Rounding::same(5.5), fill);
        }
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_sz));
        draw_icon(ui.painter(), icon_rect, icon, icon_color);
    }
    if hover_text.is_empty() {
        resp
    } else {
        resp.on_hover_text(hover_text)
    }
}

pub fn macos_checkbox(ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    let enabled = ui.is_enabled();
    let txt_col = if enabled { TEXT_PRIMARY } else { TEXT_TERTIARY };
    let font_id = egui::FontId::proportional(12.0);
    let box_sz = 15.0_f32;
    let gap = 6.0_f32;
    let max_text_w = (ui.max_rect().width() - box_sz - gap).clamp(60.0, 600.0);
    let galley = ui
        .painter()
        .layout(label.to_string(), font_id, txt_col, max_text_w);
    let total_w = box_sz + gap + galley.size().x;
    let h = 20.0_f32.max(galley.size().y);
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(total_w, h),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let mut changed = false;
    if enabled && resp.clicked() {
        *value = !*value;
        changed = true;
    }
    if ui.is_rect_visible(rect) {
        let box_rect = Rect::from_min_size(
            Pos2::new(rect.min.x, rect.center().y - box_sz * 0.5),
            Vec2::splat(box_sz),
        );
        if *value {
            let fill = if !enabled {
                ACCENT_BLUE.linear_multiply(0.45)
            } else if resp.hovered() {
                ACCENT_BLUE_HOVER
            } else {
                ACCENT_BLUE
            };
            ui.painter().rect_filled(box_rect, Rounding::same(4.0), fill);
            draw_icon(
                ui.painter(),
                box_rect.shrink(2.2),
                Icon::Check,
                if enabled { Color32::WHITE } else { TEXT_TERTIARY },
            );
        } else {
            let fill = if !enabled {
                Color32::from_rgb(32, 33, 36)
            } else if resp.hovered() {
                Color32::from_rgb(50, 52, 58)
            } else {
                Color32::from_rgb(38, 39, 43)
            };
            ui.painter().rect(
                box_rect,
                Rounding::same(4.0),
                fill,
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(255, 255, 255, if enabled { 52 } else { 24 }),
                ),
            );
        }
        ui.painter().galley(
            Pos2::new(
                box_rect.right() + gap,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            txt_col,
        );
    }
    changed
}

pub fn icon_checkbox(
    ui: &mut Ui,
    value: &mut bool,
    icon: Icon,
    icon_color: Color32,
    label: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let box_sz = 15.0_f32;
        let (box_rect, chk_resp) = ui.allocate_exact_size(Vec2::splat(box_sz), Sense::click());
        if chk_resp.clicked() {
            *value = !*value;
            changed = true;
        }
        if ui.is_rect_visible(box_rect) {
            if *value {
                let fill = if chk_resp.hovered() { ACCENT_BLUE_HOVER } else { ACCENT_BLUE };
                ui.painter().rect_filled(box_rect, Rounding::same(4.0), fill);
                draw_icon(ui.painter(), box_rect.shrink(2.2), Icon::Check, Color32::WHITE);
            } else {
                ui.painter().rect(
                    box_rect,
                    Rounding::same(4.0),
                    Color32::from_rgb(38, 39, 43),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 52)),
                );
            }
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(13.5), Sense::hover());
        if ui.is_rect_visible(rect) {
            draw_icon(ui.painter(), rect, icon, icon_color);
        }
        if ui
            .add(egui::Label::new(egui::RichText::new(label).size(12.0).color(TEXT_PRIMARY)).sense(Sense::click()))
            .clicked()
        {
            *value = !*value;
            changed = true;
        }
    });
    changed
}

pub fn status_dot_label(ui: &mut Ui, dot_color: Color32, text: impl Into<egui::RichText>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        if ui.is_rect_visible(rect) {
            ui.painter().circle_filled(rect.center(), 3.6, dot_color);
        }
        ui.label(text.into());
    });
}

/// Renders an AppKit-style N-segment capsule track (`tabs` = `(id, optional_icon, label)`).
pub fn draw_segmented_bar<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: T,
    tabs: &[(T, Option<Icon>, &str)],
    height: f32,
    font_size: f32,
) -> Option<T> {
    let mut picked = None;
    let count = tabs.len().max(1);
    egui::Frame::none()
        .fill(BG_WELL)
        .stroke(Stroke::NONE)
        .rounding(8.0)
        .inner_margin(2.5)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let tray_w = ui.available_width();
            let gap = 3.0_f32;
            let seg_w = ((tray_w - gap * (count as f32 - 1.0)) / count as f32).max(56.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (idx, &(val, opt_ico, lbl)) in tabs.iter().enumerate() {
                    let active = current == val;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(seg_w, height), Sense::click());
                    if ui.is_rect_visible(rect) {
                        let fill = if active {
                            ACCENT_BLUE
                        } else if resp.hovered() {
                            Color32::from_white_alpha(14)
                        } else {
                            Color32::TRANSPARENT
                        };
                        if fill != Color32::TRANSPARENT {
                            ui.painter().rect_filled(rect, 6.0, fill);
                        }
                        if active {
                            ui.painter().line_segment(
                                [
                                    Pos2::new(rect.min.x + 6.0, rect.min.y + 0.8),
                                    Pos2::new(rect.max.x - 6.0, rect.min.y + 0.8),
                                ],
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
                            );
                        } else if idx > 0 && current != tabs[idx - 1].0 {
                            let sx = rect.min.x - gap * 0.5;
                            ui.painter().line_segment(
                                [Pos2::new(sx, rect.min.y + 5.0), Pos2::new(sx, rect.max.y - 5.0)],
                                Stroke::new(1.0_f32, Color32::from_white_alpha(20)),
                            );
                        }
                        let txt_col = if active { Color32::WHITE } else { TEXT_PRIMARY };
                        let ico_col = if active { Color32::WHITE } else { TEXT_SECONDARY };
                        let inner_clip = rect.shrink2(Vec2::new(4.0, 0.0)).intersect(ui.clip_rect());
                        let clipped_painter = ui.painter_at(inner_clip);
                        let ico_sz = (font_size + 1.0).clamp(11.0, 14.0);
                        let ico_gap = if opt_ico.is_some() { 5.0_f32 } else { 0.0_f32 };
                        let reserved_ico = if opt_ico.is_some() { ico_sz + ico_gap } else { 0.0 };
                        let max_lbl_w = (rect.width() - 8.0 - reserved_ico).max(16.0);
                        let mut job = egui::text::LayoutJob::single_section(
                            lbl.to_string(),
                            egui::TextFormat {
                                font_id: fonts::font_semibold(font_size),
                                color: txt_col,
                                ..Default::default()
                            },
                        );
                        job.wrap.max_width = max_lbl_w;
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        let galley = ui.painter().layout_job(job);
                        if let Some(ico) = opt_ico {
                            let total_w = (ico_sz + ico_gap + galley.size().x).min(rect.width() - 6.0);
                            let start_x = rect.center().x - total_w * 0.5;
                            let ico_rect = Rect::from_center_size(
                                Pos2::new(start_x + ico_sz * 0.5, rect.center().y),
                                Vec2::splat(ico_sz),
                            );
                            draw_icon(&clipped_painter, ico_rect, ico, ico_col);
                            clipped_painter.galley(
                                Pos2::new(start_x + ico_sz + ico_gap, rect.center().y - galley.size().y * 0.5),
                                galley,
                                txt_col,
                            );
                        } else {
                            clipped_painter.galley(
                                Pos2::new(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
                                galley,
                                txt_col,
                            );
                        }
                    }
                    let clicked = resp.on_hover_text(lbl).clicked();
                    if clicked {
                        picked = Some(val);
                    }
                }
            });
        });
    picked
}

// ---------------------------------------------------------------------------
// Minimal Pure-Rust SVG Path & Primitive Parser (supports M/m, L/l, H/h, V/v, C/c, S/s, Q/q, A/a, Z/z)
// ---------------------------------------------------------------------------

fn parse_svg(svg: &str) -> ParsedSvg {
    let mut shapes = Vec::new();
    let mut pos = 0;
    while let Some(rel_lt) = svg[pos..].find('<') {
        let start = pos + rel_lt;
        let Some(rel_gt) = svg[start..].find('>') else {
            break;
        };
        let end = start + rel_gt;
        let tag = svg[start + 1..end].trim();
        pos = end + 1;

        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "path" => {
                if let Some(d) = extract_attr(tag, "d") {
                    shapes.extend(parse_path_d(d));
                }
            }
            "circle" => {
                let cx = extract_attr(tag, "cx").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let cy = extract_attr(tag, "cy").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let r = extract_attr(tag, "r").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                if r > 0.0 {
                    shapes.push(VectorShape::Circle { cx, cy, r });
                }
            }
            "line" => {
                let x1 = extract_attr(tag, "x1").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y1 = extract_attr(tag, "y1").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let x2 = extract_attr(tag, "x2").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y2 = extract_attr(tag, "y2").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                shapes.push(VectorShape::Polyline {
                    points: vec![(x1, y1), (x2, y2)],
                    closed: false,
                });
            }
            "rect" => {
                let x = extract_attr(tag, "x").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y = extract_attr(tag, "y").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let w: f32 = extract_attr(tag, "width").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let h: f32 = extract_attr(tag, "height").and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let rx: f32 = extract_attr(tag, "rx")
                    .or_else(|| extract_attr(tag, "ry"))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                if w > 0.0 && h > 0.0 {
                    shapes.push(rect_to_shape(x, y, w, h, rx));
                }
            }
            "polyline" => {
                if let Some(pts_str) = extract_attr(tag, "points") {
                    let nums = tokenize_numbers(pts_str);
                    let mut pts = Vec::new();
                    for ch in nums.chunks_exact(2) {
                        pts.push((ch[0], ch[1]));
                    }
                    if !pts.is_empty() {
                        shapes.push(VectorShape::Polyline {
                            points: pts,
                            closed: false,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    ParsedSvg { shapes }
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        if let Some(idx) = tag.find(&needle) {
            let val_start = idx + needle.len();
            if let Some(rel_end) = tag[val_start..].find(quote) {
                return Some(&tag[val_start..val_start + rel_end]);
            }
        }
    }
    None
}

fn rect_to_shape(x: f32, y: f32, w: f32, h: f32, rx: f32) -> VectorShape {
    let r = rx.max(0.0).min(w * 0.5).min(h * 0.5);
    if r < 0.05 {
        return VectorShape::Polyline {
            points: vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            closed: true,
        };
    }
    let mut pts = Vec::new();
    let corners = [
        (x + w - r, y + r, -std::f32::consts::FRAC_PI_2, 0.0),
        (x + w - r, y + h - r, 0.0, std::f32::consts::FRAC_PI_2),
        (x + r, y + h - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (x + r, y + r, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2),
    ];
    for (cx, cy, a0, a1) in corners {
        for s in 0..=4 {
            let a = a0 + (a1 - a0) * (s as f32 / 4.0);
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    VectorShape::Polyline { points: pts, closed: true }
}

enum PathTok {
    Cmd(char),
    Num(f32),
}

fn tokenize_numbers(s: &str) -> Vec<f32> {
    tokenize_path(s)
        .into_iter()
        .filter_map(|t| match t {
            PathTok::Num(n) => Some(n),
            PathTok::Cmd(_) => None,
        })
        .collect()
}

fn tokenize_path(d: &str) -> Vec<PathTok> {
    let bytes = d.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b',' {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            toks.push(PathTok::Cmd(b as char));
            i += 1;
            continue;
        }
        let start = i;
        if b == b'+' || b == b'-' {
            i += 1;
        }
        let mut seen_dot = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_digit() {
                i += 1;
            } else if c == b'.' && !seen_dot {
                seen_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if i > start {
            if let Ok(v) = d[start..i].parse::<f32>() {
                toks.push(PathTok::Num(v));
            }
        } else {
            i += 1;
        }
    }
    toks
}

fn parse_path_d(d: &str) -> Vec<VectorShape> {
    let toks = tokenize_path(d);
    let mut shapes = Vec::new();
    let mut cur_pts: Vec<(f32, f32)> = Vec::new();
    let mut cur = (0.0f32, 0.0f32);
    let mut sub_start = (0.0f32, 0.0f32);
    let mut cmd = '\0';
    let mut prev_cmd = '\0';
    let mut last_c2: Option<(f32, f32)> = None;
    let mut idx = 0;

    let read_num = |toks: &[PathTok], idx: &mut usize| -> Option<f32> {
        if *idx < toks.len() {
            if let PathTok::Num(v) = toks[*idx] {
                *idx += 1;
                return Some(v);
            }
        }
        None
    };

    while idx < toks.len() {
        if let PathTok::Cmd(c) = toks[idx] {
            cmd = c;
            idx += 1;
            if cmd == 'Z' || cmd == 'z' {
                if !cur_pts.is_empty() {
                    shapes.push(VectorShape::Polyline {
                        points: std::mem::take(&mut cur_pts),
                        closed: true,
                    });
                }
                cur = sub_start;
                last_c2 = None;
                prev_cmd = cmd;
                continue;
            }
        } else if cmd == '\0' {
            idx += 1;
            continue;
        }

        match cmd {
            'M' | 'm' => {
                let Some(x) = read_num(&toks, &mut idx) else { break };
                let Some(y) = read_num(&toks, &mut idx) else { break };
                if !cur_pts.is_empty() {
                    shapes.push(VectorShape::Polyline {
                        points: std::mem::take(&mut cur_pts),
                        closed: false,
                    });
                }
                cur = if cmd == 'm' { (cur.0 + x, cur.1 + y) } else { (x, y) };
                sub_start = cur;
                cur_pts.push(cur);
                cmd = if cmd == 'm' { 'l' } else { 'L' };
                last_c2 = None;
            }
            'L' | 'l' => {
                let Some(x) = read_num(&toks, &mut idx) else { continue };
                let Some(y) = read_num(&toks, &mut idx) else { break };
                cur = if cmd == 'l' { (cur.0 + x, cur.1 + y) } else { (x, y) };
                cur_pts.push(cur);
                last_c2 = None;
            }
            'H' | 'h' => {
                let Some(x) = read_num(&toks, &mut idx) else { continue };
                cur.0 = if cmd == 'h' { cur.0 + x } else { x };
                cur_pts.push(cur);
                last_c2 = None;
            }
            'V' | 'v' => {
                let Some(y) = read_num(&toks, &mut idx) else { continue };
                cur.1 = if cmd == 'v' { cur.1 + y } else { y };
                cur_pts.push(cur);
                last_c2 = None;
            }
            'Q' | 'q' => {
                let (Some(cx), Some(cy), Some(x), Some(y)) = (
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                ) else {
                    break;
                };
                let (cpx, cpy, nx, ny) = if cmd == 'q' {
                    (cur.0 + cx, cur.1 + cy, cur.0 + x, cur.1 + y)
                } else {
                    (cx, cy, x, y)
                };
                for s in 1..=8 {
                    let t = s as f32 / 8.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * cur.0 + 2.0 * mt * t * cpx + t * t * nx;
                    let py = mt * mt * cur.1 + 2.0 * mt * t * cpy + t * t * ny;
                    cur_pts.push((px, py));
                }
                cur = (nx, ny);
                last_c2 = None;
            }
            'C' | 'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                ) else {
                    break;
                };
                let (c1x, c1y, c2x, c2y, nx, ny) = if cmd == 'c' {
                    (cur.0 + x1, cur.1 + y1, cur.0 + x2, cur.1 + y2, cur.0 + x, cur.1 + y)
                } else {
                    (x1, y1, x2, y2, x, y)
                };
                for s in 1..=10 {
                    let t = s as f32 / 10.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * mt * cur.0
                        + 3.0 * mt * mt * t * c1x
                        + 3.0 * mt * t * t * c2x
                        + t * t * t * nx;
                    let py = mt * mt * mt * cur.1
                        + 3.0 * mt * mt * t * c1y
                        + 3.0 * mt * t * t * c2y
                        + t * t * t * ny;
                    cur_pts.push((px, py));
                }
                cur = (nx, ny);
                last_c2 = Some((c2x, c2y));
            }
            'S' | 's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                ) else {
                    break;
                };
                let (c1x, c1y) = if matches!(prev_cmd, 'C' | 'c' | 'S' | 's') {
                    if let Some((lx, ly)) = last_c2 {
                        (2.0 * cur.0 - lx, 2.0 * cur.1 - ly)
                    } else {
                        cur
                    }
                } else {
                    cur
                };
                let (c2x, c2y, nx, ny) = if cmd == 's' {
                    (cur.0 + x2, cur.1 + y2, cur.0 + x, cur.1 + y)
                } else {
                    (x2, y2, x, y)
                };
                for s in 1..=10 {
                    let t = s as f32 / 10.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * mt * cur.0
                        + 3.0 * mt * mt * t * c1x
                        + 3.0 * mt * t * t * c2x
                        + t * t * t * nx;
                    let py = mt * mt * mt * cur.1
                        + 3.0 * mt * mt * t * c1y
                        + 3.0 * mt * t * t * c2y
                        + t * t * t * ny;
                    cur_pts.push((px, py));
                }
                cur = (nx, ny);
                last_c2 = Some((c2x, c2y));
            }
            'A' | 'a' => {
                let (Some(rx), Some(ry), Some(xrot), Some(large), Some(sweep), Some(x), Some(y)) = (
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                    read_num(&toks, &mut idx),
                ) else {
                    break;
                };
                let (nx, ny) = if cmd == 'a' {
                    (cur.0 + x, cur.1 + y)
                } else {
                    (x, y)
                };
                append_svg_arc(
                    &mut cur_pts,
                    cur.0,
                    cur.1,
                    rx,
                    ry,
                    xrot,
                    large != 0.0,
                    sweep != 0.0,
                    nx,
                    ny,
                );
                cur = (nx, ny);
                last_c2 = None;
            }
            _ => {
                last_c2 = None;
                idx += 1;
            }
        }
        prev_cmd = cmd;
    }
    if !cur_pts.is_empty() {
        shapes.push(VectorShape::Polyline {
            points: cur_pts,
            closed: false,
        });
    }
    shapes
}

fn append_svg_arc(
    pts: &mut Vec<(f32, f32)>,
    x1: f32,
    y1: f32,
    rx_in: f32,
    ry_in: f32,
    phi_deg: f32,
    large_arc: bool,
    sweep: bool,
    x2: f32,
    y2: f32,
) {
    if (x1 - x2).abs() < 1e-4 && (y1 - y2).abs() < 1e-4 {
        return;
    }
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx < 1e-4 || ry < 1e-4 {
        pts.push((x2, y2));
        return;
    }

    let phi = phi_deg.to_radians();
    let cos_p = phi.cos();
    let sin_p = phi.sin();
    let dx2 = (x1 - x2) * 0.5;
    let dy2 = (y1 - y2) * 0.5;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let denom = (rx2 * y1p2 + ry2 * x1p2).max(1e-9);
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let factor = (num / denom).sqrt() * if large_arc == sweep { -1.0 } else { 1.0 };
    let cxp = factor * (rx * y1p / ry);
    let cyp = factor * (-ry * x1p / rx);

    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) * 0.5;

    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let cos_a = (dot / len.max(1e-9)).clamp(-1.0, 1.0);
        let sign = if ux * vy - uy * vx < 0.0 { -1.0 } else { 1.0 };
        sign * cos_a.acos()
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;

    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }

    let steps = ((dtheta.abs() / (std::f32::consts::PI / 10.0)).ceil() as usize).clamp(4, 24);
    for s in 1..=steps {
        let t = theta1 + dtheta * (s as f32 / steps as f32);
        let px = cos_p * (rx * t.cos()) - sin_p * (ry * t.sin()) + cx;
        let py = sin_p * (rx * t.cos()) + cos_p * (ry * t.sin()) + cy;
        pts.push((px, py));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_svg_icons_parse_and_render_cleanly() {
        for &ic in Icon::all() {
            let geom = cached_svg(ic);
            assert!(!geom.shapes.is_empty(), "Icon {:?} produced 0 shapes", ic);
            for s in &geom.shapes {
                match s {
                    VectorShape::Polyline { points, .. } => {
                        assert!(!points.is_empty(), "Icon {:?} has empty polyline", ic);
                        for &(x, y) in points {
                            assert!(
                                x >= -1.0 && x <= 25.0 && y >= -1.0 && y <= 25.0,
                                "Icon {:?} out-of-bounds point ({x}, {y})",
                                ic
                            );
                        }
                    }
                    VectorShape::Circle { cx, cy, r } => {
                        assert!(*r > 0.0 && *cx >= 0.0 && *cx <= 24.0 && *cy >= 0.0 && *cy <= 24.0);
                    }
                }
            }
        }
    }

    #[test]
    fn split_row_never_exceeds_available_width_and_resets_empty_right() {
        let ctx = egui::Context::default();
        crate::fonts::configure_vietnamese_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(220.0, 120.0));
        let mut show_right = true;
        let mut row_rect = egui::Rect::NOTHING;
        let mut right_btn_rect = egui::Rect::NOTHING;
        let mut left_lbl_rect = egui::Rect::NOTHING;
        let mut panel_right = 0.0_f32;

        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        panel_right = ui.max_rect().right();
                        split_row_id(
                            ui,
                            "test_narrow_row",
                            24.0,
                            72.0,
                            |ui| {
                                let r = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new("Very Long Device Name That Must Truncate Cleanly")
                                            .size(12.0),
                                    )
                                    .truncate(),
                                );
                                left_lbl_rect = r.rect;
                            },
                            |ui| {
                                if show_right {
                                    let b = macos_text_button(ui, "Action", 20.0, 11.0, false, 58.0);
                                    right_btn_rect = b.rect;
                                }
                            },
                        );
                        row_rect = ui.min_rect();
                    });
                },
            );
        }
        assert!(
            right_btn_rect.right() <= panel_right + 1.0,
            "right button overflowed narrow panel: right_btn={:?} vs panel_right={panel_right}",
            right_btn_rect
        );
        assert!(
            row_rect.width() <= 220.0,
            "split_row expanded beyond screen width: {}",
            row_rect.width()
        );

        // Now hide right side: cached right width must reset to 0.0 so left reclaims space
        show_right = false;
        let mut avail_w = 0.0_f32;
        for _ in 0..2 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        avail_w = ui.available_width();
                        split_row_id(
                            ui,
                            "test_narrow_row",
                            24.0,
                            72.0,
                            |ui| {
                                let r = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 20.0),
                                    egui::Sense::hover(),
                                );
                                left_lbl_rect = r.0;
                            },
                            |ui| {
                                if show_right {
                                    let b = macos_text_button(ui, "Action", 20.0, 11.0, false, 58.0);
                                    right_btn_rect = b.rect;
                                }
                            },
                        );
                    });
                },
            );
        }
        assert!(
            left_lbl_rect.width() >= avail_w - 4.0,
            "expected empty right closure to reset cached width: left_w={} vs avail_w={avail_w}",
            left_lbl_rect.width()
        );
    }
}
