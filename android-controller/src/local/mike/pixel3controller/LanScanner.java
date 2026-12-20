package local.mike.pixel3controller;

import android.content.Context;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.NetworkInterface;
import java.net.Socket;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.Deque;
import java.util.Enumeration;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import local.mike.pixel3controller.core.MdnsUnicastProbe;
import local.mike.pixel3controller.core.NetworkSocketBinder;

/**
 * Resolves the active local Wi-Fi IPv4, probes/scans LAN port 5555 devices over Wi-Fi
 * (bypassing active VPN tunnels via NetworkSocketBinder), and discovers mDNS ADB endpoints.
 */
public final class LanScanner {
    public interface MdnsCallback {
        void onServiceDiscovered(String name, String host, int port);
    }

    public static final class MdnsSession {
        private final NsdManager nsd;
        private final MdnsCallback callback;
        private final List<NsdManager.DiscoveryListener> listeners = new ArrayList<>();
        private final Deque<NsdServiceInfo> resolveQueue = new ArrayDeque<>();
        private final Object resolveLock = new Object();
        private boolean resolving = false;
        private volatile boolean stopped = false;
        private Thread unicastThread;

        MdnsSession(NsdManager nsd, MdnsCallback callback) {
            this.nsd = nsd;
            this.callback = callback;
        }

        void add(NsdManager.DiscoveryListener l) {
            listeners.add(l);
        }

        void enqueueResolve(NsdServiceInfo serviceInfo) {
            if (stopped || nsd == null || callback == null || serviceInfo == null) return;
            synchronized (resolveLock) {
                resolveQueue.addLast(serviceInfo);
                if (!resolving) {
                    startNextResolveLocked();
                }
            }
        }

        private void onResolveFinished() {
            synchronized (resolveLock) {
                resolving = false;
                if (!stopped) {
                    startNextResolveLocked();
                }
            }
        }

        @SuppressWarnings("deprecation")
        private void startNextResolveLocked() {
            while (!stopped) {
                NsdServiceInfo next = resolveQueue.pollFirst();
                if (next == null) {
                    resolving = false;
                    return;
                }
                resolving = true;
                try {
                    nsd.resolveService(next, new NsdManager.ResolveListener() {
                        @Override
                        public void onResolveFailed(NsdServiceInfo info, int errorCode) {
                            onResolveFinished();
                        }

                        @Override
                        public void onServiceResolved(NsdServiceInfo resolved) {
                            try {
                                InetAddress host = resolved.getHost();
                                int port = resolved.getPort();
                                if (!stopped && host instanceof Inet4Address && port > 0) {
                                    String ip = host.getHostAddress();
                                    if (ip != null && !ip.startsWith("127.")) {
                                        callback.onServiceDiscovered(resolved.getServiceName(), ip, port);
                                    }
                                }
                            } finally {
                                onResolveFinished();
                            }
                        }
                    });
                    return;
                } catch (Throwable ignored) {
                    resolving = false;
                }
            }
            resolveQueue.clear();
            resolving = false;
        }

        public void stop() {
            stopped = true;
            if (unicastThread != null) {
                unicastThread.interrupt();
                unicastThread = null;
            }
            synchronized (resolveLock) {
                resolveQueue.clear();
                resolving = false;
            }
            if (nsd == null) return;
            for (NsdManager.DiscoveryListener l : listeners) {
                try {
                    nsd.stopServiceDiscovery(l);
                } catch (Throwable ignored) {}
            }
            listeners.clear();
        }
    }

    private LanScanner() {}

    public static String localIPv4ForTarget(String targetIp) {
        String targetPrefix = prefix24(targetIp);
        String prefixMatch = null;
        String wlanMatch = null;
        String fallbackSite = null;

        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String name = nif.getName();
                if (name != null && (name.startsWith("tun") || name.startsWith("ppp") || name.startsWith("rmnet"))) {
                    continue;
                }
                for (InetAddress addr : Collections.list(nif.getInetAddresses())) {
                    if (!(addr instanceof Inet4Address)) continue;
                    String ip = addr.getHostAddress();
                    if (ip == null || ip.startsWith("127.")) continue;
                    if (!targetPrefix.isEmpty() && targetPrefix.equals(prefix24(ip))) {
                        prefixMatch = ip;
                        break;
                    }
                    if (name != null && name.startsWith("wlan") && addr.isSiteLocalAddress()) {
                        wlanMatch = ip;
                    }
                    if (fallbackSite == null && addr.isSiteLocalAddress()) {
                        fallbackSite = ip;
                    }
                }
                if (prefixMatch != null) break;
            }
        } catch (Throwable ignored) {}

        if (prefixMatch != null) return prefixMatch;
        if (wlanMatch != null) return wlanMatch;
        if (fallbackSite != null) return fallbackSite;
        return "0.0.0.0";
    }

    public static final class ProbeResult {
        public final boolean reachable;
        public final boolean vpnBlocked;
        public final String error;

        public ProbeResult(boolean reachable, boolean vpnBlocked, String error) {
            this.reachable = reachable;
            this.vpnBlocked = vpnBlocked;
            this.error = (error != null) ? error : "";
        }
    }

    public static boolean probeTcpPort(String ip, int port, int timeoutMs, NetworkSocketBinder binder) {
        return probeTcpPortDetailed(ip, port, timeoutMs, binder).reachable;
    }

    public static ProbeResult probeTcpPortDetailed(String ip, int port, int timeoutMs, NetworkSocketBinder binder) {
        String lastErr = "";
        boolean vpnBlocked = false;
        boolean usedUnboundFallback = false;

        try (Socket sock = (binder != null) ? binder.createBoundSocketForTarget(ip) : new Socket()) {
            usedUnboundFallback = (binder != null && binder.lastCreateUsedUnboundFallback());
            sock.connect(new InetSocketAddress(ip, port), timeoutMs);
            return new ProbeResult(true, false, "");
        } catch (Throwable t) {
            if (t.getMessage() != null) lastErr = t.getMessage();
            if (binder != null && binder.isLastBindBlockedByVpn()) {
                vpnBlocked = true;
                String bErr = binder.getLastBindError();
                if (bErr != null && !bErr.isEmpty()) lastErr = bErr;
            }
        }

        if (binder != null && !usedUnboundFallback) {
            try (Socket sock = new Socket()) {
                sock.connect(new InetSocketAddress(ip, port), Math.min(timeoutMs, 1200));
                return new ProbeResult(true, false, "");
            } catch (Throwable t) {
                if (lastErr.isEmpty() && t.getMessage() != null) {
                    lastErr = t.getMessage();
                }
            }
        }
        return new ProbeResult(false, vpnBlocked, lastErr);
    }

    public static boolean probeGatewayReachable(String localIp, NetworkSocketBinder binder) {
        String p24 = prefix24(localIp);
        if (p24.isEmpty()) return false;
        String gw = p24 + "1";
        int[] ports = new int[]{80, 443, 53};
        for (int p : ports) {
            try (Socket sock = (binder != null) ? binder.createBoundSocketForTarget(gw) : new Socket()) {
                sock.connect(new InetSocketAddress(gw, p), 700);
                return true;
            } catch (Throwable ignored) {}
        }
        return false;
    }

    public static List<String> scanLocalSubnet5555(String localIp, NetworkSocketBinder binder) {
        return scanLocalSubnet5555(localIp, binder, null);
    }

    public static List<String> scanLocalSubnet5555(
            String localIp,
            NetworkSocketBinder binder,
            java.util.Set<String> skipIps
    ) {
        List<String> found = new ArrayList<>();
        String p24 = prefix24(localIp);
        if (p24.isEmpty()) return found;

        ExecutorService pool = Executors.newFixedThreadPool(12);
        List<Future<String>> futures = new ArrayList<>(254);
        for (int last = 1; last <= 254; last++) {
            final String candidate = p24 + last;
            if (candidate.equals(localIp)) continue;
            if (skipIps != null && skipIps.contains(candidate)) continue;
            futures.add(pool.submit((Callable<String>) () -> {
                try (Socket sock = (binder != null) ? binder.createBoundSocketForTarget(candidate) : new Socket()) {
                    sock.connect(new InetSocketAddress(candidate, 5555), 220);
                    return candidate;
                } catch (Throwable t) {
                    return null;
                }
            }));
        }
        pool.shutdown();

        for (Future<String> f : futures) {
            try {
                String okIp = f.get();
                if (okIp != null) found.add(okIp);
            } catch (Throwable ignored) {}
        }
        return found;
    }

    public static MdnsSession startMdnsDiscovery(Context ctx, MdnsCallback callback) {
        return startMdnsDiscovery(ctx, null, null, callback);
    }

    @SuppressWarnings("deprecation")
    public static MdnsSession startMdnsDiscovery(
            Context ctx,
            NetworkSocketBinder binder,
            Collection<String> hintIps,
            MdnsCallback callback
    ) {
        NsdManager nsd = (NsdManager) ctx.getApplicationContext().getSystemService(Context.NSD_SERVICE);
        MdnsSession session = new MdnsSession(nsd, callback);
        if (callback == null) return session;

        final String[] types = new String[]{"_adb._tcp.", "_adb-tls-connect._tcp."};
        if (nsd != null) {
            for (String svcType : types) {
                NsdManager.DiscoveryListener dl = new NsdManager.DiscoveryListener() {
                    @Override
                    public void onStartDiscoveryFailed(String serviceType, int errorCode) {}

                    @Override
                    public void onStopDiscoveryFailed(String serviceType, int errorCode) {}

                    @Override
                    public void onDiscoveryStarted(String serviceType) {}

                    @Override
                    public void onDiscoveryStopped(String serviceType) {}

                    @Override
                    public void onServiceFound(NsdServiceInfo serviceInfo) {
                        session.enqueueResolve(serviceInfo);
                    }

                    @Override
                    public void onServiceLost(NsdServiceInfo serviceInfo) {}
                };
                try {
                    nsd.discoverServices(svcType, NsdManager.PROTOCOL_DNS_SD, dl);
                    session.add(dl);
                } catch (Throwable ignored) {}
            }
        }

        final List<String> hintsCopy = (hintIps == null) ? Collections.emptyList() : new ArrayList<>(hintIps);
        Thread probeThread = new Thread(() -> {
            for (int attempt = 0; attempt < 2 && !session.stopped; attempt++) {
                List<MdnsUnicastProbe.ServiceRecord> records =
                        MdnsUnicastProbe.probeServices(types, hintsCopy, 750, binder);
                for (MdnsUnicastProbe.ServiceRecord rec : records) {
                    if (session.stopped) return;
                    callback.onServiceDiscovered(rec.instanceName, rec.host, rec.port);
                }
                if (attempt == 0 && !session.stopped) {
                    try {
                        Thread.sleep(2500L);
                    } catch (InterruptedException ignored) {
                        return;
                    }
                }
            }
        }, "omni-mdns-unicast-probe");
        probeThread.setDaemon(true);
        session.unicastThread = probeThread;
        probeThread.start();

        return session;
    }

    private static String prefix24(String ip) {
        if (ip == null) return "";
        int lastDot = ip.lastIndexOf('.');
        if (lastDot <= 0) return "";
        return ip.substring(0, lastDot + 1);
    }
}
