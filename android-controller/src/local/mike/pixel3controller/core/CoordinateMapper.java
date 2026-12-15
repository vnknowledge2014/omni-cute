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

    public static final float DEFAULT_VM_SNAP_TOLERANCE = 0.03f;

    private CoordinateMapper() {}

    public static VideoRect computeVideoRect(int viewW, int viewH, float videoAspect) {
        return computeVideoRect(viewW, viewH, videoAspect, 0f);
    }

    public static VideoRect computeVideoRect(int viewW, int viewH, float videoAspect, float snapTolerance) {
        if (viewW <= 0 || viewH <= 0 || videoAspect <= 0f) {
            return new VideoRect(0f, 0f, Math.max(0, viewW), Math.max(0, viewH));
        }
        float w = viewW;
        float h = viewH;
        float boundsAspect = w / h;
        if (snapTolerance > 0f && Math.abs(boundsAspect - videoAspect) / boundsAspect <= snapTolerance) {
            return new VideoRect(0f, 0f, w, h);
        }
        if (boundsAspect > videoAspect) {
            float vidW = h * videoAspect;
            float x = (w - vidW) * 0.5f;
            return new VideoRect(x, 0f, vidW, h);
        } else {
            float vidH = w / videoAspect;
            float y = (h - vidH) * 0.5f;
            return new VideoRect(0f, y, w, vidH);
        }
    }

    public static NormPoint mapTouchToNormalized(float ptX, float ptY, int viewW, int viewH, float videoAspect) {
        return mapTouchToNormalized(ptX, ptY, viewW, viewH, videoAspect, 0f);
    }

    public static NormPoint mapTouchToNormalized(
            float ptX,
            float ptY,
            int viewW,
            int viewH,
            float videoAspect,
            float snapTolerance
    ) {
        VideoRect r = computeVideoRect(viewW, viewH, videoAspect, snapTolerance);
        boolean inside = r.width > 0f
                && r.height > 0f
                && ptX >= r.x
                && ptX <= r.x + r.width
                && ptY >= r.y
                && ptY <= r.y + r.height;

        float vw = Math.max(1.0f, r.width);
        float vh = Math.max(1.0f, r.height);
        float relX = clamp01((ptX - r.x) / vw);
        float relY = clamp01((ptY - r.y) / vh);
        int nx = Math.round(relX * 65535.0f);
        int ny = Math.round(relY * 65535.0f);
        return new NormPoint(nx, ny, inside);
    }

    private static float clamp01(float v) {
        return Math.max(0.0f, Math.min(1.0f, v));
    }
}
