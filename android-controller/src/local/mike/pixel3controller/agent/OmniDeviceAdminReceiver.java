package local.mike.pixel3controller.agent;

import android.app.admin.DeviceAdminReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

/**
 * Optional Device Owner receiver for Zero-ADB non-root Pixel appliances.
 * Preserves locked bootloader and Google Wallet Play Integrity while enabling
 * silent runtime grants, Wi-Fi management, and remote reboot.
 */
public final class OmniDeviceAdminReceiver extends DeviceAdminReceiver {
    private static final String TAG = "OmniDeviceAdmin";

    @Override
    public void onEnabled(Context context, Intent intent) {
        super.onEnabled(context, intent);
        Log.i(TAG, "OmniDeviceAdminReceiver enabled");
        DeviceOwnerManager.grantStandardPermissionsSilently(context);
        DeviceOwnerManager.keepAccessibilityPermitted(context);
    }

    @Override
    public void onDisabled(Context context, Intent intent) {
        super.onDisabled(context, intent);
        Log.i(TAG, "OmniDeviceAdminReceiver disabled");
    }
}
