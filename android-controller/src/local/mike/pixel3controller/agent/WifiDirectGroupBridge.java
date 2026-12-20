package local.mike.pixel3controller.agent;

import android.content.Context;
import android.net.wifi.p2p.WifiP2pGroup;
import android.net.wifi.p2p.WifiP2pManager;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

/**
 * On-demand Wi-Fi Direct Autonomous Group Owner (no router needed) for Android devices
 * without Wi-Fi Aware hardware or behind strict AP Isolation.
 */
public final class WifiDirectGroupBridge {
    private static final String TAG = "OmniDirectP2P";

    private final Context appCtx;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private WifiP2pManager p2pManager;
    private WifiP2pManager.Channel channel;

    private volatile boolean active = false;
    private volatile String ssid = "";
    private volatile String passphrase = "";
    private volatile String groupOwnerIp = "192.168.49.1";
    private volatile String statusSummary = "Stopped";

    private final Runnable infoPollRunnable = new Runnable() {
        @Override
        public void run() {
            if (!active) return;
            requestGroupInfoNow();
            if (ssid.isEmpty() || passphrase.isEmpty()) {
                mainHandler.postDelayed(this, 1000L);
            }
        }
    };

    public WifiDirectGroupBridge(Context context) {
        this.appCtx = context.getApplicationContext();
        try {
            this.p2pManager = (WifiP2pManager) appCtx.getSystemService(Context.WIFI_P2P_SERVICE);
        } catch (Throwable ignored) {
            this.p2pManager = null;
        }
    }

    public boolean isActive() {
        return active && !ssid.isEmpty() && !passphrase.isEmpty();
    }

    public boolean isStartingOrActive() {
        return active;
    }

    public String getSsid() {
        return ssid;
    }

    public String getPassphrase() {
        return passphrase;
    }

    public String getGroupOwnerIp() {
        return groupOwnerIp;
    }

    public String getStatusSummary() {
        return statusSummary;
    }

    public synchronized void startGroup() {
        if (p2pManager == null) {
            statusSummary = "Device has no Wi-Fi Direct";
            AgentDaemonService.notifyStatusListeners();
            return;
        }
        try {
            if (channel == null) {
                channel = p2pManager.initialize(appCtx, Looper.getMainLooper(), () -> {
                    active = false;
                    ssid = "";
                    passphrase = "";
                    statusSummary = "Wi-Fi Direct disconnected";
                    AgentDaemonService.notifyStatusListeners();
                });
            }
        } catch (Throwable t) {
            statusSummary = "Init error: " + t.getMessage();
            AgentDaemonService.notifyStatusListeners();
            return;
        }
        if (channel == null) {
            statusSummary = "Wi-Fi Direct unavailable";
            AgentDaemonService.notifyStatusListeners();
            return;
        }
        active = true;
        statusSummary = "Starting group...";
        AgentDaemonService.notifyStatusListeners();

        try {
            p2pManager.createGroup(channel, new WifiP2pManager.ActionListener() {
                @Override
                public void onSuccess() {
                    statusSummary = "Group created (reading info...)";
                    mainHandler.removeCallbacks(infoPollRunnable);
                    mainHandler.postDelayed(infoPollRunnable, 350L);
                    AgentDaemonService.notifyStatusListeners();
                }

                @Override
                public void onFailure(int reason) {
                    if (reason == WifiP2pManager.BUSY) {
                        statusSummary = "Reading existing group...";
                        mainHandler.removeCallbacks(infoPollRunnable);
                        mainHandler.postDelayed(infoPollRunnable, 350L);
                    } else {
                        active = false;
                        ssid = "";
                        passphrase = "";
                        statusSummary = "Create failed (code " + reason + ")";
                        Log.w(TAG, statusSummary);
                    }
                    AgentDaemonService.notifyStatusListeners();
                }
            });
        } catch (SecurityException se) {
            active = false;
            ssid = "";
            passphrase = "";
            statusSummary = "Grant Location / Nearby Wi-Fi permission";
            AgentDaemonService.notifyStatusListeners();
        } catch (Throwable t) {
            active = false;
            ssid = "";
            passphrase = "";
            statusSummary = "Error: " + t.getMessage();
            AgentDaemonService.notifyStatusListeners();
        }
    }

    public synchronized void stopGroup() {
        mainHandler.removeCallbacks(infoPollRunnable);
        active = false;
        ssid = "";
        passphrase = "";
        statusSummary = "Stopped";
        if (p2pManager != null && channel != null) {
            try {
                p2pManager.removeGroup(channel, new WifiP2pManager.ActionListener() {
                    @Override
                    public void onSuccess() {
                        AgentDaemonService.notifyStatusListeners();
                    }

                    @Override
                    public void onFailure(int reason) {
                        AgentDaemonService.notifyStatusListeners();
                    }
                });
            } catch (Throwable ignored) {}
        }
        AgentDaemonService.notifyStatusListeners();
    }

    private void requestGroupInfoNow() {
        if (p2pManager == null || channel == null) return;
        try {
            p2pManager.requestGroupInfo(channel, (WifiP2pGroup group) -> {
                if (!active) return;
                if (group != null && group.isGroupOwner()) {
                    String s = group.getNetworkName();
                    String p = group.getPassphrase();
                    if (s != null && !s.isEmpty()) ssid = s;
                    if (p != null && !p.isEmpty()) passphrase = p;
                    groupOwnerIp = "192.168.49.1";
                    if (!ssid.isEmpty() && !passphrase.isEmpty()) {
                        statusSummary = "Active: " + ssid + " (" + groupOwnerIp + ")";
                    } else {
                        statusSummary = "Group active (awaiting credentials...)";
                    }
                    AgentDaemonService.notifyStatusListeners();
                }
            });
        } catch (SecurityException se) {
            statusSummary = "Grant Location / Nearby Wi-Fi permission";
            AgentDaemonService.notifyStatusListeners();
        } catch (Throwable t) {
            statusSummary = "Info error: " + t.getMessage();
            AgentDaemonService.notifyStatusListeners();
        }
    }
}
