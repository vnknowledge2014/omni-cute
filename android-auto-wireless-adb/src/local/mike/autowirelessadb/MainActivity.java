package local.mike.autowirelessadb;

import android.app.Activity;
import android.graphics.Typeface;
import android.os.Bundle;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

public class MainActivity extends Activity {
    private TextView statusView;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        int pad = (int) (24 * getResources().getDisplayMetrics().density);
        root.setPadding(pad, pad, pad, pad);

        TextView title = new TextView(this);
        title.setText("Auto Wireless ADB");
        title.setTextSize(22);
        title.setTypeface(null, Typeface.BOLD);

        statusView = new TextView(this);
        statusView.setTextSize(15);
        statusView.setPadding(0, pad / 2, 0, pad / 2);

        Button btn = new Button(this);
        btn.setText("Enable Wireless ADB & Schedule Jobs");
        btn.setOnClickListener(v -> applyAndRefresh());

        root.addView(title);
        root.addView(statusView);
        root.addView(btn);
        setContentView(root);

        applyAndRefresh();
    }

    @Override
    protected void onResume() {
        super.onResume();
        refreshStatusText();
    }

    private void applyAndRefresh() {
        if (AdbAutoEnabler.hasWriteSecureSettings(this)) {
            AdbAutoEnabler.setAdbWifiEnabled(this, true);
        }
        AdbAutoEnabler.scheduleAllJobs(this);
        refreshStatusText();
    }

    private void refreshStatusText() {
        boolean granted = AdbAutoEnabler.hasWriteSecureSettings(this);
        boolean wifi = AdbAutoEnabler.isWifiConnected(this);
        boolean adbWifi = AdbAutoEnabler.isAdbWifiEnabled(this);
        int pendingJobs = AdbAutoEnabler.countPendingJobs(this);

        statusView.setText(
                "WRITE_SECURE_SETTINGS: " + (granted ? "GRANTED" : "NOT GRANTED") + "\n"
                + "adb_wifi_enabled: " + (adbWifi ? "1 (ON)" : "0 (OFF)") + "\n"
                + "Wi-Fi connected: " + (wifi ? "YES" : "NO") + "\n"
                + "Scheduled persisted jobs: " + pendingJobs
        );
    }
}
