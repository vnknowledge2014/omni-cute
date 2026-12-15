package local.mike.pixel3controller.core;

/**
 * Computes aspect-fitted video rectangles and maps Android top-left touch coordinates
 * to normalized 0..65535 device coordinates.
 */
public final class CoordinateMapper {
    public static final class VideoRect {
        public final float x;
        public final float y;
        public final float width;
        public final float height;

        public VideoRect(float x, float y, float width, float height) {
            this.x = x;
            this.y = y;
            this.width = width;
            this.height = height;
        }
    }

    public static final class NormPoint {
        public final int nx;
        public final int ny;
        public final boolean inside;

        public NormPoint(int nx, int ny, boolean inside) {
            this.nx = nx;
            this.ny = ny;
            this.inside = inside;
        }
    }

    public static final class ScrollDelta {
        public final int hDelta;
        public final int vDelta;

        public ScrollDelta(int hDelta, int vDelta) {
            this.hDelta = hDelta;
            this.vDelta = vDelta;
        }
    }

    public static final float DEFAULT_VM_SNAP_TOLERANCE = 0.03f;

    private CoordinateMapper() {}

    public static int normalizeQuarter(int rotQuarter) {
        return ((rotQuarter % 4) + 4) % 4;
    }

    public static float effectiveAspect(float videoAspect, int rotQuarter) {
        if (videoAspect <= 0f) return videoAspect;
        return ((normalizeQuarter(rotQuarter) & 1) != 0) ? (1.0f / videoAspect) : videoAspect;
    }

    public static VideoRect computeVideoRect(int viewW, int viewH, float videoAspect) {
        return computeVideoRect(viewW, viewH, videoAspect, 0f);
    }

    public static VideoRect computeVideoRect(int viewW, int viewH, float videoAspect, float snapTolerance) {
        return computeVideoRect(viewW, viewH, videoAspect, snapTolerance, 0);
    }

    public static VideoRect computeVideoRect(int viewW, int viewH, float videoAspect, float snapTolerance, int rotQuarter) {
        float effAspect = effectiveAspect(videoAspect, rotQuarter);
        if (viewW <= 0 || viewH <= 0 || effAspect <= 0f) {
            return new VideoRect(0f, 0f, Math.max(0, viewW), Math.max(0, viewH));
        }
        float w = viewW;
        float h = viewH;
        float boundsAspect = w / h;
        if (snapTolerance > 0f && Math.abs(boundsAspect - effAspect) / boundsAspect <= snapTolerance) {
            return new VideoRect(0f, 0f, w, h);
        }
        if (boundsAspect > effAspect) {
            float vidW = h * effAspect;
            float x = (w - vidW) * 0.5f;
            return new VideoRect(x, 0f, vidW, h);
        } else {
            float vidH = w / effAspect;
            float y = (h - vidH) * 0.5f;
            return new VideoRect(0f, y, w, vidH);
        }
    }

    public static NormPoint mapTouchToNormalized(float ptX, float ptY, int viewW, int viewH, float videoAspect) {
        return mapTouchToNormalized(ptX, ptY, viewW, viewH, videoAspect, 0f, 0);
    }

    public static NormPoint mapTouchToNormalized(
            float ptX,
            float ptY,
            int viewW,
            int viewH,
            float videoAspect,
            float snapTolerance
    ) {
        return mapTouchToNormalized(ptX, ptY, viewW, viewH, videoAspect, snapTolerance, 0);
    }

    public static NormPoint mapTouchToNormalized(
            float ptX,
            float ptY,
            int viewW,
            int viewH,
            float videoAspect,
            float snapTolerance,
            int rotQuarter
    ) {
        int rNorm = normalizeQuarter(rotQuarter);
        VideoRect r = computeVideoRect(viewW, viewH, videoAspect, snapTolerance, rNorm);
        boolean inside = r.width > 0f
                && r.height > 0f
                && ptX >= r.x
                && ptX <= r.x + r.width
                && ptY >= r.y
                && ptY <= r.y + r.height;

        float vw = Math.max(1.0f, r.width);
        float vh = Math.max(1.0f, r.height);
        float u = clamp01((ptX - r.x) / vw);
        float v = clamp01((ptY - r.y) / vh);

        float srcX;
        float srcY;
        switch (rNorm) {
            case 1:
                srcX = v;
                srcY = 1.0f - u;
                break;
            case 2:
                srcX = 1.0f - u;
                srcY = 1.0f - v;
                break;
            case 3:
                srcX = 1.0f - v;
                srcY = u;
                break;
            case 0:
            default:
                srcX = u;
                srcY = v;
                break;
        }
        int nx = Math.round(clamp01(srcX) * 65535.0f);
        int ny = Math.round(clamp01(srcY) * 65535.0f);
        return new NormPoint(nx, ny, inside);
    }

    public static ScrollDelta rotateScrollDelta(int hDelta, int vDelta, int rotQuarter) {
        switch (normalizeQuarter(rotQuarter)) {
            case 1:
                return new ScrollDelta(-vDelta, hDelta);
            case 2:
                return new ScrollDelta(-hDelta, -vDelta);
            case 3:
                return new ScrollDelta(vDelta, -hDelta);
            case 0:
            default:
                return new ScrollDelta(hDelta, vDelta);
        }
    }

    private static float clamp01(float v) {
        return Math.max(0.0f, Math.min(1.0f, v));
    }
}
