package local.mike.pixel3controller;

import android.content.Context;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.WifiNetworkSpecifier;
import android.os.Build;

import java.io.IOException;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.Socket;
import java.util.Enumeration;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArrayList;

import local.mike.pixel3controller.core.NetworkSocketBinder;

/**
 * Tracks active non-VPN Wi-Fi Networks and LinkProperties, binds LAN TCP/UDP sockets to the
 * subnet-matching Wi-Fi interface to bypass VPN tunnels, surfaces explicit EPERM/Lockdown VPN
 * diagnostics, and notifies listeners on Wi-Fi recovery/roaming.
 */
public final class WifiNetworkHelper implements NetworkSocketBinder {
    public interface NetworkChangeListener {
        void onWifiNetworkChanged(Network network);
    }

    private final Context appCtx;
    private final ConnectivityManager cm;
    private final ConcurrentHashMap<Network, LinkProperties> wifiLinkProps = new ConcurrentHashMap<>();
    private final CopyOnWriteArrayList<NetworkChangeListener> listeners = new CopyOnWriteArrayList<>();

    private volatile Network wifiNetwork;
    private ConnectivityManager.NetworkCallback callback;
    private ConnectivityManager.NetworkCallback requestedCallback;
    private ConnectivityManager.NetworkCallback directP2pCallback;
    private volatile Network directP2pNetwork;
    private volatile boolean lastBindBlockedByVpn = false;
    private volatile String lastBindError = "";
    private volatile boolean lastCreateFallbackUnbound = false;

    public WifiNetworkHelper(Context ctx) {
        this.appCtx = ctx.getApplicationContext();
        this.cm = (ConnectivityManager) appCtx.getSystemService(Context.CONNECTIVITY_SERVICE);
        refreshCachedNetwork();
    }

    public void addListener(NetworkChangeListener l) {
        if (l != null) {
            listeners.addIfAbsent(l);
        }
    }

    public void removeListener(NetworkChangeListener l) {
        listeners.remove(l);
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
                if (network == null) return;
                wifiNetwork = network;
                try {
                    LinkProperties lp = cm.getLinkProperties(network);
                    if (lp != null) {
                        wifiLinkProps.put(network, lp);
                    }
                } catch (Throwable ignored) {}
                notifyListeners(network);
            }

            @Override
            public void onCapabilitiesChanged(Network network, NetworkCapabilities nc) {
                if (network != null && nc != null
                        && nc.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                    if (wifiNetwork == null) {
                        wifiNetwork = network;
                    }
                }
            }

            @Override
            public void onLinkPropertiesChanged(Network network, LinkProperties linkProperties) {
                if (network == null) return;
                if (linkProperties != null) {
                    wifiLinkProps.put(network, linkProperties);
                }
                if (wifiNetwork == null) {
                    wifiNetwork = network;
                }
                notifyListeners(network);
            }

            @Override
            public void onLost(Network network) {
                if (network != null) {
                    wifiLinkProps.remove(network);
                    if (network.equals(wifiNetwork)) {
                        wifiNetwork = null;
                        refreshCachedNetwork();
                    }
                }
            }
        };
        try {
            cm.registerNetworkCallback(req, callback);
        } catch (Throwable ignored) {}

        if (appCtx.checkSelfPermission("android.permission.CHANGE_NETWORK_STATE")
                == PackageManager.PERMISSION_GRANTED && requestedCallback == null) {
            ConnectivityManager.NetworkCallback reqCb = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    if (network == null) return;
                    wifiNetwork = network;
                    try {
                        LinkProperties lp = cm.getLinkProperties(network);
                        if (lp != null) {
                            wifiLinkProps.put(network, lp);
                        }
                    } catch (Throwable ignored) {}
                    notifyListeners(network);
                }

                @Override
                public void onLost(Network network) {
                    if (network != null) {
                        wifiLinkProps.remove(network);
                    }
                }
            };
            try {
                cm.requestNetwork(req, reqCb);
                requestedCallback = reqCb;
            } catch (Throwable ignored) {
                requestedCallback = null;
            }
        }
    }

    public interface DirectP2pCallback {
        void onConnected(Network network);
        void onUnavailable(String reason);
    }

    public void requestWifiDirectGroup(String ssid, String passphrase, DirectP2pCallback cb) {
        releaseWifiDirectGroup();
        if (Build.VERSION.SDK_INT < 29) {
            if (cb != null) cb.onUnavailable("Wi-Fi Direct join tự động yêu cầu Android 10+");
            return;
        }
        if (cm == null || ssid == null || ssid.isEmpty() || passphrase == null || passphrase.isEmpty()) {
            if (cb != null) cb.onUnavailable("Thiếu SSID / mật khẩu Wi-Fi Direct");
            return;
        }
        try {
            WifiNetworkSpecifier spec = new WifiNetworkSpecifier.Builder()
                    .setSsid(ssid)
                    .setWpa2Passphrase(passphrase)
                    .build();
            NetworkRequest req = new NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                    .setNetworkSpecifier(spec)
                    .build();
            ConnectivityManager.NetworkCallback p2pCb = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    directP2pNetwork = network;
                    wifiNetwork = network;
                    try {
                        LinkProperties lp = cm.getLinkProperties(network);
                        if (lp != null) wifiLinkProps.put(network, lp);
                    } catch (Throwable ignored) {}
                    notifyListeners(network);
                    if (cb != null) cb.onConnected(network);
                }

                @Override
                public void onUnavailable() {
                    directP2pNetwork = null;
                    if (cb != null) cb.onUnavailable("Không thể nối vào nhóm Wi-Fi Direct " + ssid);
                }

                @Override
                public void onLost(Network network) {
                    if (network != null && network.equals(directP2pNetwork)) {
                        directP2pNetwork = null;
                    }
                    if (network != null) wifiLinkProps.remove(network);
                }
            };
            directP2pCallback = p2pCb;
            cm.requestNetwork(req, p2pCb, 15_000);
        } catch (Throwable t) {
            directP2pCallback = null;
            if (cb != null) cb.onUnavailable("Lỗi nối Wi-Fi Direct: " + t.getMessage());
        }
    }

    public void releaseWifiDirectGroup() {
        ConnectivityManager.NetworkCallback p2pCb = directP2pCallback;
        directP2pCallback = null;
        directP2pNetwork = null;
        if (cm != null && p2pCb != null) {
            try { cm.unregisterNetworkCallback(p2pCb); } catch (Throwable ignored) {}
        }
    }

    public void unregister() {
        releaseWifiDirectGroup();
        if (cm != null && callback != null) {
            try {
                cm.unregisterNetworkCallback(callback);
            } catch (Throwable ignored) {}
            callback = null;
        }
        if (cm != null && requestedCallback != null) {
            try {
                cm.unregisterNetworkCallback(requestedCallback);
            } catch (Throwable ignored) {}
            requestedCallback = null;
        }
    }

    private void notifyListeners(Network network) {
        for (NetworkChangeListener l : listeners) {
            try {
                l.onWifiNetworkChanged(network);
            } catch (Throwable ignored) {}
        }
    }

    @SuppressWarnings("deprecation")
    public void refreshCachedNetwork() {
        if (cm == null) return;
        try {
            Network firstWifi = null;
            for (Network net : cm.getAllNetworks()) {
                NetworkCapabilities nc = cm.getNetworkCapabilities(net);
                if (nc != null
                        && nc.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                    LinkProperties lp = null;
                    try {
                        lp = cm.getLinkProperties(net);
                        if (lp != null) {
                            wifiLinkProps.put(net, lp);
                        }
                    } catch (Throwable ignored) {}
                    if (firstWifi == null || hasSiteIpv4(lp)) {
                        firstWifi = net;
                        if (hasSiteIpv4(lp)) {
                            wifiNetwork = net;
                        }
                    }
                }
            }
            if (wifiNetwork == null && firstWifi != null) {
                wifiNetwork = firstWifi;
            }
        } catch (Throwable ignored) {}
    }

    public Network selectWifiNetwork(String targetIp) {
        String prefix = prefix24(targetIp);
        if (!prefix.isEmpty()) {
            for (Map.Entry<Network, LinkProperties> e : wifiLinkProps.entrySet()) {
                if (hasIpv4Prefix(e.getValue(), prefix)) {
                    return e.getKey();
                }
            }
        }
        for (Map.Entry<Network, LinkProperties> e : wifiLinkProps.entrySet()) {
            if (hasSiteIpv4(e.getValue())) {
                return e.getKey();
            }
        }
        Network net = wifiNetwork;
        if (net == null) {
            refreshCachedNetwork();
            net = wifiNetwork;
        }
        return net;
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
    public boolean isLastBindBlockedByVpn() {
        return lastBindBlockedByVpn;
    }

    @Override
    public String getLastBindError() {
        return lastBindError;
    }

    @Override
    public boolean lastCreateUsedUnboundFallback() {
        return lastCreateFallbackUnbound;
    }

    @Override
    public Socket createBoundSocketForTarget(String targetIp) throws IOException {
        Network net = selectWifiNetwork(targetIp);
        if (net != null) {
            try {
                Socket factorySock = net.getSocketFactory().createSocket();
                if (factorySock != null) {
                    lastBindBlockedByVpn = false;
                    lastBindError = "";
                    lastCreateFallbackUnbound = false;
                    return factorySock;
                }
            } catch (Throwable factoryErr) {
                recordBindFailure(factoryErr);
            }
            Socket directSock = new Socket();
            try {
                net.bindSocket(directSock);
                lastBindBlockedByVpn = false;
                lastBindError = "";
                lastCreateFallbackUnbound = false;
                return directSock;
            } catch (Throwable bindErr) {
                recordBindFailure(bindErr);
                lastCreateFallbackUnbound = true;
                return directSock;
            }
        }
        lastCreateFallbackUnbound = true;
        return new Socket();
    }

    @Override
    public void bindSocket(Socket socket) {
        if (socket == null) return;
        Network net = selectWifiNetwork(null);
        if (net != null) {
            try {
                net.bindSocket(socket);
                lastBindBlockedByVpn = false;
                lastBindError = "";
            } catch (Throwable t) {
                recordBindFailure(t);
            }
        }
    }

    @Override
    public void bindDatagramSocket(DatagramSocket socket) {
        if (socket == null) return;
        Network net = selectWifiNetwork(null);
        if (net != null) {
            try {
                net.bindSocket(socket);
            } catch (Throwable t) {
                recordBindFailure(t);
            }
        }
    }

    private void recordBindFailure(Throwable t) {
        String msg = extractThrowableChain(t);
        lastBindError = msg;
        String lower = msg.toLowerCase(Locale.US);
        boolean permErr = lower.contains("eperm")
                || lower.contains("operation not permitted")
                || lower.contains("permission denied")
                || lower.contains("eacces");
        if (permErr && isVpnActive()) {
            lastBindBlockedByVpn = true;
        }
    }

    private static String extractThrowableChain(Throwable t) {
        StringBuilder sb = new StringBuilder();
        Throwable cur = t;
        int depth = 0;
        while (cur != null && depth < 4) {
            String m = cur.getMessage();
            if (m != null && !m.isEmpty()) {
                if (sb.length() > 0) sb.append(": ");
                sb.append(m);
            }
            cur = cur.getCause();
            depth++;
        }
        return sb.length() > 0 ? sb.toString() : (t != null ? t.getClass().getSimpleName() : "");
    }

    public String getLocalWlanIp() {
        try {
            Network preferred = selectWifiNetwork(null);
            if (preferred != null) {
                String ip = firstNonLoopbackIpv4(wifiLinkProps.get(preferred));
                if (!ip.isEmpty()) return ip;
            }
            for (LinkProperties lp : wifiLinkProps.values()) {
                String ip = firstNonLoopbackIpv4(lp);
                if (!ip.isEmpty()) return ip;
            }
        } catch (Throwable ignored) {}
        String fallback = "";
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String name = nif.getName();
                if (name != null && (name.startsWith("tun") || name.startsWith("ppp") || name.startsWith("rmnet"))) {
                    continue;
                }
                Enumeration<InetAddress> addrs = nif.getInetAddresses();
                while (addrs != null && addrs.hasMoreElements()) {
                    InetAddress a = addrs.nextElement();
                    if (a instanceof Inet4Address && !a.isLoopbackAddress()) {
                        String host = a.getHostAddress();
                        if (host != null && !host.isEmpty()) {
                            if (name != null && name.startsWith("wlan")) {
                                return host;
                            }
                            if (fallback.isEmpty()) {
                                fallback = host;
                            }
                        }
                    }
                }
            }
        } catch (Throwable ignored) {}
        return fallback;
    }

    private static String firstNonLoopbackIpv4(LinkProperties lp) {
        if (lp == null) return "";
        for (LinkAddress la : lp.getLinkAddresses()) {
            InetAddress addr = la.getAddress();
            if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                String ip = addr.getHostAddress();
                if (ip != null && !ip.isEmpty()) {
                    return ip;
                }
            }
        }
        return "";
    }

    private static boolean hasIpv4Prefix(LinkProperties lp, String prefix) {
        if (lp == null || prefix.isEmpty()) return false;
        for (LinkAddress la : lp.getLinkAddresses()) {
            InetAddress addr = la.getAddress();
            if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                String ip = addr.getHostAddress();
                if (ip != null && ip.startsWith(prefix)) {
                    return true;
                }
            }
        }
        return false;
    }

    private static boolean hasSiteIpv4(LinkProperties lp) {
        if (lp == null) return false;
        for (LinkAddress la : lp.getLinkAddresses()) {
            InetAddress addr = la.getAddress();
            if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                return true;
            }
        }
        return false;
    }

    private static String prefix24(String ip) {
        if (ip == null) return "";
        int lastDot = ip.lastIndexOf('.');
        if (lastDot <= 0) return "";
        return ip.substring(0, lastDot + 1);
    }
}
