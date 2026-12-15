package local.mike.pixel3controller;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;

import java.net.DatagramSocket;
import java.net.Socket;

import local.mike.pixel3controller.core.NetworkSocketBinder;

/**
 * Tracks the active non-VPN Wi-Fi Network and binds LAN TCP/UDP sockets to it so
 * local ADB probing, control streams, and UDP video bypass active VPN tunnels cleanly.
 */
public final class WifiNetworkHelper implements NetworkSocketBinder {
    private final ConnectivityManager cm;
    private volatile Network wifiNetwork;
    private ConnectivityManager.NetworkCallback callback;

    public WifiNetworkHelper(Context ctx) {
        this.cm = (ConnectivityManager) ctx.getApplicationContext().getSystemService(Context.CONNECTIVITY_SERVICE);
        refreshCachedNetwork();
    }

    public void register() {
        if (cm == null || callback != null) return;
        NetworkRequest req = new NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build();
        callback = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network network) {
                wifiNetwork = network;
            }

            @Override
            public void onLost(Network network) {
                if (network != null && network.equals(wifiNetwork)) {
                    wifiNetwork = null;
                    refreshCachedNetwork();
                }
            }
        };
        try {
            cm.registerNetworkCallback(req, callback);
        } catch (Throwable ignored) {}
    }

    public void unregister() {
        if (cm != null && callback != null) {
            try {
                cm.unregisterNetworkCallback(callback);
            } catch (Throwable ignored) {}
            callback = null;
        }
    }

    @SuppressWarnings("deprecation")
    public void refreshCachedNetwork() {
        if (cm == null) return;
        try {
            for (Network net : cm.getAllNetworks()) {
                NetworkCapabilities nc = cm.getNetworkCapabilities(net);
                if (nc != null
                        && nc.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                    wifiNetwork = net;
                    return;
                }
            }
        } catch (Throwable ignored) {}
    }

    @SuppressWarnings("deprecation")
    public boolean isVpnActive() {
        if (cm == null) return false;
        try {
            Network active = cm.getActiveNetwork();
            if (active != null) {
                NetworkCapabilities anc = cm.getNetworkCapabilities(active);
                if (anc != null && anc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    return true;
                }
            }
            for (Network net : cm.getAllNetworks()) {
                NetworkCapabilities nc = cm.getNetworkCapabilities(net);
                if (nc != null && nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    return true;
                }
            }
        } catch (Throwable ignored) {}
        return false;
    }

    @Override
    public void bindSocket(Socket socket) {
        Network net = wifiNetwork;
        if (net == null) {
            refreshCachedNetwork();
            net = wifiNetwork;
        }
        if (net != null && socket != null) {
            try {
                net.bindSocket(socket);
            } catch (Throwable ignored) {
                // Gracefully fall back to default routing if Lockdown VPN restricts bindSocket
            }
        }
    }

    @Override
    public void bindDatagramSocket(DatagramSocket socket) {
        Network net = wifiNetwork;
        if (net == null) {
            refreshCachedNetwork();
            net = wifiNetwork;
        }
        if (net != null && socket != null) {
            try {
                net.bindSocket(socket);
            } catch (Throwable ignored) {}
        }
    }
}
