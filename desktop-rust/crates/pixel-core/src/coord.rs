pub const DEFAULT_VM_SNAP_TOLERANCE: f32 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormPoint {
    pub nx: i32,
    pub ny: i32,
    pub inside: bool,
}

pub fn compute_video_rect(view_w: f32, view_h: f32, video_aspect: f32, snap_tolerance: f32) -> VideoRect {
    if view_w <= 0.0 || view_h <= 0.0 || video_aspect <= 0.0 {
        return VideoRect {
            x: 0.0,
            y: 0.0,
            width: view_w.max(0.0),
            height: view_h.max(0.0),
        };
    }
    let bounds_aspect = view_w / view_h;
    if snap_tolerance > 0.0 && ((bounds_aspect - video_aspect).abs() / bounds_aspect) <= snap_tolerance {
        return VideoRect {
            x: 0.0,
            y: 0.0,
            width: view_w,
            height: view_h,
        };
    }
    if bounds_aspect > video_aspect {
        let vid_w = view_h * video_aspect;
        let x = (view_w - vid_w) * 0.5;
        VideoRect {
            x,
            y: 0.0,
            width: vid_w,
            height: view_h,
        }
    } else {
        let vid_h = view_w / video_aspect;
        let y = (view_h - vid_h) * 0.5;
        VideoRect {
            x: 0.0,
            y,
            width: view_w,
            height: vid_h,
        }
    }
}

pub fn map_touch_to_normalized(
    pt_x: f32,
    pt_y: f32,
    view_w: f32,
    view_h: f32,
    video_aspect: f32,
    snap_tolerance: f32,
) -> NormPoint {
    let r = compute_video_rect(view_w, view_h, video_aspect, snap_tolerance);
    let inside = r.width > 0.0
        && r.height > 0.0
        && pt_x >= r.x
        && pt_x <= r.x + r.width
        && pt_y >= r.y
        && pt_y <= r.y + r.height;

    let rel_x = ((pt_x - r.x) / r.width.max(1.0)).clamp(0.0, 1.0);
    let rel_y = ((pt_y - r.y) / r.height.max(1.0)).clamp(0.0, 1.0);
    NormPoint {
        nx: (rel_x * 65535.0).round() as i32,
        ny: (rel_y * 65535.0).round() as i32,
        inside,
    }
}

pub fn rotated_aspect(src_video_aspect: f32, rot_quarter: u8) -> f32 {
    if src_video_aspect <= 0.0 {
        return src_video_aspect;
    }
    if (rot_quarter & 3) % 2 == 1 {
        1.0 / src_video_aspect
    } else {
        src_video_aspect
    }
}

pub fn compute_video_rect_rotated(
    view_w: f32,
    view_h: f32,
    src_video_aspect: f32,
    snap_tolerance: f32,
    rot_quarter: u8,
) -> VideoRect {
    compute_video_rect(
        view_w,
        view_h,
        rotated_aspect(src_video_aspect, rot_quarter),
        snap_tolerance,
    )
}

/// Maps a point in `(0..view_w, 0..view_h)` on the rotated displayed rect back to normalized
/// `(0..65535)` source coordinates using inverse rotation for `rot_quarter` (`0=0°, 1=90°CW, 2=180°, 3=270°CW`).
/// `src_video_aspect` is the unrotated source video aspect (`vid_w / vid_h`).
pub fn map_touch_rotated(
    pt_x: f32,
    pt_y: f32,
    view_w: f32,
    view_h: f32,
    src_video_aspect: f32,
    snap_tolerance: f32,
    rot_quarter: u8,
) -> NormPoint {
    let rq = rot_quarter & 3;
    let disp_aspect = rotated_aspect(src_video_aspect, rq);
    let r = compute_video_rect(view_w, view_h, disp_aspect, snap_tolerance);
    let inside = r.width > 0.0
        && r.height > 0.0
        && pt_x >= r.x
        && pt_x <= r.x + r.width
        && pt_y >= r.y
        && pt_y <= r.y + r.height;

    let u = ((pt_x - r.x) / r.width.max(1.0)).clamp(0.0, 1.0);
    let v = ((pt_y - r.y) / r.height.max(1.0)).clamp(0.0, 1.0);
    let (sx, sy) = match rq {
        1 => (v, 1.0 - u),
        2 => (1.0 - u, 1.0 - v),
        3 => (1.0 - v, u),
        _ => (u, v),
    };
    NormPoint {
        nx: (sx * 65535.0).round() as i32,
        ny: (sy * 65535.0).round() as i32,
        inside,
    }
}

/// Rotates screen-space scroll `(h_milli, v_milli)` (Android `+H`=right, `+V`=up)
/// into the unrotated Android display frame when displayed rotated by `90° CW * rot_quarter`.
pub fn rotate_scroll_delta(h_milli: i32, v_milli: i32, rot_quarter: u8) -> (i32, i32) {
    match rot_quarter & 3 {
        1 => (-v_milli, h_milli),
        2 => (-h_milli, -v_milli),
        3 => (v_milli, -h_milli),
        _ => (h_milli, v_milli),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinate_mapping_and_full_bleed_snap() {
        let portrait = 1440.0 / 2960.0;
        let rect = compute_video_rect(1080.0, 2220.0, portrait, 0.0);
        let center = map_touch_to_normalized(540.0, 1110.0, 1080.0, 2220.0, portrait, 0.0);
        assert!(center.inside && (center.nx - 32768).abs() <= 1 && (center.ny - 32768).abs() <= 1);

        let tl = map_touch_to_normalized(rect.x, rect.y, 1080.0, 2220.0, portrait, 0.0);
        assert!(tl.inside && tl.nx == 0 && tl.ny == 0);

        let snap = compute_video_rect(1080.0, 2092.0, 736.0 / 1440.0, DEFAULT_VM_SNAP_TOLERANCE);
        assert_eq!(snap.width, 1080.0);
        assert_eq!(snap.height, 2092.0);

        // Unstretched portrait inside landscape window even with 3% snap tolerance
        let unfolded = compute_video_rect(2208.0, 1840.0, portrait, DEFAULT_VM_SNAP_TOLERANCE);
        assert!(unfolded.width < 1100.0 && unfolded.x > 500.0);
    }

    #[test]
    fn rotated_touch_and_scroll_all_four_angles() {
        let src_w = 1000.0;
        let src_h = 2000.0;
        let src_aspect = src_w / src_h; // 0.5

        // rot=0: 0° (1000x2000 view)
        let p0 = map_touch_rotated(100.0, 200.0, 1000.0, 2000.0, src_aspect, 0.0, 0);
        assert!(p0.inside);
        assert!((p0.nx - 6554).abs() <= 2 && (p0.ny - 6554).abs() <= 2);
        assert_eq!(rotate_scroll_delta(120, -40, 0), (120, -40));

        // rot=1: 90°CW -> displayed aspect swaps to 2.0 (2000x1000 view)
        let r1 = compute_video_rect_rotated(2000.0, 1000.0, src_aspect, 0.0, 1);
        assert_eq!((r1.width, r1.height), (2000.0, 1000.0));
        // Displayed top-left (u=0, v=0) -> source bottom-left (0, 1)
        let p1_tl = map_touch_rotated(0.0, 0.0, 2000.0, 1000.0, src_aspect, 0.0, 1);
        assert!(p1_tl.inside && p1_tl.nx == 0 && p1_tl.ny == 65535);
        // Displayed top-right (u=1, v=0) -> source top-left (0, 0)
        let p1_tr = map_touch_rotated(2000.0, 0.0, 2000.0, 1000.0, src_aspect, 0.0, 1);
        assert!(p1_tr.inside && p1_tr.nx == 0 && p1_tr.ny == 0);
        // Scroll right (h=+100, v=0) on 90°CW view points towards source top (+V=100)
        assert_eq!(rotate_scroll_delta(100, 0, 1), (0, 100));
        assert_eq!(rotate_scroll_delta(0, 100, 1), (-100, 0));

        // rot=2: 180° (1000x2000 view)
        let p2_tl = map_touch_rotated(0.0, 0.0, 1000.0, 2000.0, src_aspect, 0.0, 2);
        assert!(p2_tl.inside && p2_tl.nx == 65535 && p2_tl.ny == 65535);
        assert_eq!(rotate_scroll_delta(100, -50, 2), (-100, 50));

        // rot=3: 270°CW -> displayed aspect swaps to 2.0 (2000x1000 view)
        let p3_tl = map_touch_rotated(0.0, 0.0, 2000.0, 1000.0, src_aspect, 0.0, 3);
        assert!(p3_tl.inside && p3_tl.nx == 65535 && p3_tl.ny == 0);
        let p3_bl = map_touch_rotated(0.0, 1000.0, 2000.0, 1000.0, src_aspect, 0.0, 3);
        assert!(p3_bl.inside && p3_bl.nx == 0 && p3_bl.ny == 0);
        assert_eq!(rotate_scroll_delta(100, 0, 3), (0, -100));
        assert_eq!(rotate_scroll_delta(0, 100, 3), (100, 0));
    }
}
