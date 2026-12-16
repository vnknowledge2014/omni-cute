package local.mike.pixel3controller;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ArrayAdapter;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.List;

/**
 * Helper utilities for crisp tinted VectorDrawable UI icons across Android Controller activities.
 */
public final class UiIcons {
    private UiIcons() {}

    public static final class IconChoice {
        public final String label;
        public final int iconRes;
        public final int tintColor;

        public IconChoice(String label, int iconRes, int tintColor) {
            this.label = label;
            this.iconRes = iconRes;
            this.tintColor = tintColor;
        }
    }

    public static int dp(Context ctx, int v) {
        return Math.round(v * ctx.getResources().getDisplayMetrics().density);
    }

    public static Drawable getTinted(Context ctx, int resId, int dpSize, int color) {
        if (ctx == null || resId == 0) return null;
        try {
            Drawable dr = ctx.getResources().getDrawable(resId, ctx.getTheme());
            if (dr == null) return null;
            dr = dr.mutate();
            dr.setTint(color);
            int px = dp(ctx, dpSize);
            dr.setBounds(0, 0, px, px);
            return dr;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static void applyStartIcon(TextView tv, int resId, int dpSize, int color) {
        if (tv == null) return;
        Drawable dr = getTinted(tv.getContext(), resId, dpSize, color);
        tv.setCompoundDrawablesRelative(dr, null, null, null);
        tv.setCompoundDrawablePadding(dr != null ? dp(tv.getContext(), 6) : 0);
    }

    public static ImageView makeIconView(Context ctx, int resId, int dpSize, int color) {
        ImageView iv = new ImageView(ctx);
        int px = dp(ctx, dpSize);
        iv.setLayoutParams(new LinearLayout.LayoutParams(px, px));
        iv.setScaleType(ImageView.ScaleType.FIT_CENTER);
        Drawable dr = getTinted(ctx, resId, dpSize, color);
        if (dr != null) {
            iv.setImageDrawable(dr);
        }
        return iv;
    }

    public static ArrayAdapter<IconChoice> makeDialogAdapter(Context ctx, List<IconChoice> items) {
        final float density = ctx.getResources().getDisplayMetrics().density;
        return new ArrayAdapter<IconChoice>(ctx, 0, items) {
            @Override
            public View getView(int position, View convertView, ViewGroup parent) {
                IconChoice item = getItem(position);
                LinearLayout row;
                ImageView iv;
                TextView tv;
                if (convertView instanceof LinearLayout) {
                    row = (LinearLayout) convertView;
                    iv = (ImageView) row.getChildAt(0);
                    tv = (TextView) row.getChildAt(1);
                } else {
                    row = new LinearLayout(ctx);
                    row.setOrientation(LinearLayout.HORIZONTAL);
                    row.setGravity(Gravity.CENTER_VERTICAL);
                    int padH = Math.round(18 * density);
                    int padV = Math.round(12 * density);
                    row.setPadding(padH, padV, padH, padV);

                    iv = new ImageView(ctx);
                    int iconPx = Math.round(20 * density);
                    LinearLayout.LayoutParams lpIcon = new LinearLayout.LayoutParams(iconPx, iconPx);
                    lpIcon.setMarginEnd(Math.round(14 * density));
                    iv.setLayoutParams(lpIcon);
                    iv.setScaleType(ImageView.ScaleType.FIT_CENTER);

                    tv = new TextView(ctx);
                    tv.setTextSize(14.5f);
                    tv.setTextColor(0xFFF1F5F9);
                    row.addView(iv);
                    row.addView(tv);
                }
                if (item != null) {
                    Drawable dr = getTinted(ctx, item.iconRes, 20, item.tintColor);
                    iv.setImageDrawable(dr);
                    iv.setVisibility(dr != null ? View.VISIBLE : View.GONE);
                    tv.setText(item.label);
                }
                return row;
            }
        };
    }
}
