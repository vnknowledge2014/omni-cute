package local.mike.autowirelessadb;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

public class BootReceiver extends BroadcastReceiver {
    public static final String ACTION_ENABLE = "local.mike.autowirelessadb.ACTION_ENABLE";
    public static final String ACTION_TEST_SELF_HEAL = "local.mike.autowirelessadb.ACTION_TEST_SELF_HEAL";
    public static final String ACTION_SET_RELAY = "local.mike.autowirelessadb.ACTION_SET_RELAY";

    @Override
    public void onReceive(Context context, Intent intent) {
        String action = intent != null ? intent.getAction() : null;
        Log.i(AdbAutoEnabler.TAG, "BootReceiver.onReceive action=" + action);
        if (action == null) {
            return;
        }

        if (ACTION_SET_RELAY.equals(action)) {
            String host = intent.getStringExtra("host");
            int port = intent.getIntExtra("port", OutboundRelayClient.DEFAULT_CLOUD_PORT);
            String token = intent.getStringExtra("token");
            OutboundRelayClient.saveCloudConfig(context, host, port, token);
            OutboundRelayClient rc = AgentDaemonService.getOutboundRelayClient();
            if (rc != null) {
                rc.reloadCloudConfig();
            }
            Log.i(AdbAutoEnabler.TAG, "Updated Cloud Relay config host=" + (host != null ? host : "") + " port=" + port);
            return;
        }

        if (ACTION_TEST_SELF_HEAL.equals(action)) {
            final Context appCtx = context.getApplicationContext();
            final PendingResult pending = goAsync();
            AdbAutoEnabler.suppressAutoWatchForMs(10_000L);
            new Thread(() -> {
                try {
                    Log.i(AdbAutoEnabler.TAG, "SELF_HEAL_START");
                    boolean offOk = AdbAutoEnabler.setAdbWifiEnabled(appCtx, false);
                    AdbAutoEnabler.sleepQuietly(3500L);
                    boolean onOk = AdbAutoEnabler.setAdbWifiEnabled(appCtx, true);
                    AdbAutoEnabler.sleepQuietly(1000L);
                    boolean isNowOn = AdbAutoEnabler.isAdbWifiEnabled(appCtx);
                    if (offOk && onOk && isNowOn) {
                        Log.i(AdbAutoEnabler.TAG, "SELF_HEAL_RESULT=OK");
                    } else {
                        Log.e(AdbAutoEnabler.TAG, "SELF_HEAL_RESULT=FAIL offOk=" + offOk + " onOk=" + onOk + " isNowOn=" + isNowOn);
                    }
                } finally {
                    pending.finish();
                }
            }, "self-heal-test").start();
            return;
        }

        if (Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(action)
                || Intent.ACTION_BOOT_COMPLETED.equals(action)
                || Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)
                || ACTION_ENABLE.equals(action)) {
            AdbAutoEnabler.tryEnableIfWifi(context);
            AdbAutoEnabler.ensureSecureAccessibilityEnabled(context);
            AdbAutoEnabler.scheduleAllJobs(context);
            if (!Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(action) && AdbAutoEnabler.isUserUnlocked(context)) {
                AgentDaemonService.ensureStarted(context);
            }
        }
    }
}
