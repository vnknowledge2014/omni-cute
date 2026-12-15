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
}
