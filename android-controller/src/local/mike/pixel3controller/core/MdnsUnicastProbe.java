package local.mike.pixel3controller.core;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.SocketTimeoutException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * Pure-Java RFC 6762 §6.7 legacy unicast-reply DNS-SD prober for Android controllers.
 * Sends PTR/SRV queries from an ephemeral UDP source port (never :5353) so responders
 * reply directly via UDP Unicast — working around Mesh Wi-Fi multicast drops and VPN
 * routing when paired with {@link NetworkSocketBinder}.
 */
public final class MdnsUnicastProbe {
    public static final String MDNS_GROUP_V4 = "224.0.0.251";
    public static final int MDNS_PORT = 5353;
    public static final int DNS_TYPE_A = 1;
    public static final int DNS_TYPE_PTR = 12;
    public static final int DNS_TYPE_SRV = 33;
    public static final int DNS_CLASS_IN = 1;

    private static final int MAX_HINT_IPS = 24;
    private static final int MAX_JUMPS = 32;

    public static final class ServiceRecord {
        public final String instanceName;
        public final String serviceType;
        public final String host;
        public final int port;

        public ServiceRecord(String instanceName, String serviceType, String host, int port) {
            this.instanceName = instanceName == null ? "" : instanceName;
            this.serviceType = serviceType == null ? "" : serviceType;
            this.host = host == null ? "" : host;
            this.port = port;
        }
    }

    public static final class ParseResult {
        public final List<ServiceRecord> records;
        public final List<String> missingSrvInstances;

        public ParseResult(List<ServiceRecord> records, List<String> missingSrvInstances) {
            this.records = records;
            this.missingSrvInstances = missingSrvInstances;
        }
    }

    private static final class DnsName {
        final String name;
        final int nextOffset;

        DnsName(String name, int nextOffset) {
            this.name = name;
            this.nextOffset = nextOffset;
        }
    }

    private static final class SrvEntry {
        final String fqdn;
        final String host;
        final int port;

        SrvEntry(String fqdn, String host, int port) {
            this.fqdn = fqdn;
            this.host = host;
            this.port = port;
        }
    }

    private MdnsUnicastProbe() {}

    public static String normalizeServiceFqdn(String serviceType) {
        String s = serviceType == null ? "" : serviceType.trim();
        while (s.endsWith(".")) {
            s = s.substring(0, s.length() - 1);
        }
        if (s.toLowerCase(Locale.US).endsWith(".local")) {
            return s;
        }
        return s + ".local";
    }

    public static byte[] buildQueryPacket(int txId, String qname, int qtype) {
        String[] labels = qname == null ? new String[0] : qname.trim().split("\\.");
        int cap = 12 + 4 + 1 + (qname == null ? 0 : qname.length() + 4);
        byte[] out = new byte[cap];
        int p = 0;
        out[p++] = (byte) ((txId >>> 8) & 0xFF);
        out[p++] = (byte) (txId & 0xFF);
        out[p++] = 0; // flags hi
        out[p++] = 0; // flags lo
        out[p++] = 0; // QDCOUNT hi
        out[p++] = 1; // QDCOUNT lo
        p += 6; // ANCOUNT/NSCOUNT/ARCOUNT = 0
        for (String label : labels) {
            if (label.isEmpty()) continue;
            byte[] lb = label.getBytes(StandardCharsets.UTF_8);
            if (lb.length == 0 || lb.length > 63) continue;
            if (p + 1 + lb.length + 5 > out.length) {
                byte[] grown = new byte[out.length + lb.length + 32];
                System.arraycopy(out, 0, grown, 0, p);
                out = grown;
            }
            out[p++] = (byte) lb.length;
            System.arraycopy(lb, 0, out, p, lb.length);
            p += lb.length;
        }
        out[p++] = 0;
        out[p++] = (byte) ((qtype >>> 8) & 0xFF);
        out[p++] = (byte) (qtype & 0xFF);
        out[p++] = 0;
        out[p++] = (byte) DNS_CLASS_IN;
        byte[] exact = new byte[p];
        System.arraycopy(out, 0, exact, 0, p);
        return exact;
    }

    private static int readU16BE(byte[] buf, int off) {
        if (off < 0 || off + 2 > buf.length) return -1;
        return ((buf[off] & 0xFF) << 8) | (buf[off + 1] & 0xFF);
    }

    private static DnsName parseDnsName(byte[] buf, int len, int startOffset) {
        StringBuilder sb = new StringBuilder();
        int off = startOffset;
        int nextOffset = startOffset;
        boolean jumped = false;
        int jumps = 0;

        while (true) {
            if (off < 0 || off >= len) return null;
            int labelLen = buf[off] & 0xFF;
            if (labelLen == 0) {
                if (!jumped) nextOffset = off + 1;
                break;
            }
            if ((labelLen & 0xC0) == 0xC0) {
                if (off + 1 >= len) return null;
                jumps++;
                if (jumps > MAX_JUMPS) return null;
                int ptr = ((labelLen & 0x3F) << 8) | (buf[off + 1] & 0xFF);
                if (ptr < 0 || ptr >= len) return null;
                if (!jumped) {
                    nextOffset = off + 2;
                    jumped = true;
                }
                off = ptr;
            } else if ((labelLen & 0xC0) != 0) {
                return null;
            } else {
                int s = off + 1;
                int e = s + labelLen;
                if (e > len) return null;
                if (sb.length() > 0) sb.append('.');
                sb.append(new String(buf, s, labelLen, StandardCharsets.UTF_8));
                off = e;
            }
        }
        return new DnsName(sb.toString(), nextOffset);
    }

    private static String stripTrailingDots(String s) {
        String out = s == null ? "" : s.trim();
        while (out.endsWith(".")) {
            out = out.substring(0, out.length() - 1);
        }
        return out;
    }

    private static String stripInstanceFromFqdn(String fqdn, String svcFqdn) {
        String clean = stripTrailingDots(fqdn);
        String suffix = "." + svcFqdn.toLowerCase(Locale.US);
        if (clean.toLowerCase(Locale.US).endsWith(suffix) && clean.length() > suffix.length()) {
            return clean.substring(0, clean.length() - suffix.length());
        }
        return clean;
    }

    public static ParseResult parseResponsePacket(byte[] data, int len, String serviceType, String senderIp) {
        List<ServiceRecord> records = new ArrayList<>();
        List<String> missingSrv = new ArrayList<>();
        if (data == null || len < 12 || len > data.length) {
            return new ParseResult(records, missingSrv);
        }
        int flags = readU16BE(data, 2);
        if ((flags & 0x8000) == 0 || (flags & 0x000F) != 0) {
            return new ParseResult(records, missingSrv);
        }
        int qd = readU16BE(data, 4);
        int an = readU16BE(data, 6);
        int ns = readU16BE(data, 8);
        int ar = readU16BE(data, 10);

        String svcFqdn = normalizeServiceFqdn(serviceType);
        String svcLower = svcFqdn.toLowerCase(Locale.US);
        String svcSuffix = "." + svcLower;

        int off = 12;
        for (int i = 0; i < qd; i++) {
            DnsName qn = parseDnsName(data, len, off);
            if (qn == null || qn.nextOffset + 4 > len) {
                return new ParseResult(records, missingSrv);
            }
            off = qn.nextOffset + 4;
        }

        List<String> ptrTargets = new ArrayList<>();
        Set<String> ptrSeen = new HashSet<>();
        Map<String, SrvEntry> srvMap = new LinkedHashMap<>();
        Map<String, List<String>> aMap = new HashMap<>();

        int totalRR = Math.min(an + ns + ar, 256);
        for (int i = 0; i < totalRR; i++) {
            DnsName rrNameParsed = parseDnsName(data, len, off);
            if (rrNameParsed == null || rrNameParsed.nextOffset + 10 > len) break;
            int rrType = readU16BE(data, rrNameParsed.nextOffset);
            int rdlen = readU16BE(data, rrNameParsed.nextOffset + 8);
            int rdataStart = rrNameParsed.nextOffset + 10;
            int rdataEnd = rdataStart + rdlen;
            if (rdlen < 0 || rdataEnd > len) break;

            String rrName = stripTrailingDots(rrNameParsed.name);
            String rrLower = rrName.toLowerCase(Locale.US);

            if (rrType == DNS_TYPE_PTR) {
                DnsName targetParsed = parseDnsName(data, len, rdataStart);
                if (targetParsed != null) {
                    String target = stripTrailingDots(targetParsed.name);
                    String tLower = target.toLowerCase(Locale.US);
                    if ((rrLower.equals(svcLower) || tLower.endsWith(svcSuffix))
                            && tLower.endsWith(svcSuffix)
                            && ptrSeen.add(tLower)) {
                        ptrTargets.add(target);
                    }
                }
            } else if (rrType == DNS_TYPE_SRV && rdlen >= 7) {
                int port = readU16BE(data, rdataStart + 4);
                DnsName hostParsed = parseDnsName(data, len, rdataStart + 6);
                if (port > 0 && hostParsed != null && rrLower.endsWith(svcSuffix)) {
                    String host = stripTrailingDots(hostParsed.name);
                    srvMap.put(rrLower, new SrvEntry(rrName, host, port));
                    if (ptrSeen.add(rrLower)) {
                        ptrTargets.add(rrName);
                    }
                }
            } else if (rrType == DNS_TYPE_A && rdlen == 4) {
                int b0 = data[rdataStart] & 0xFF;
                int b1 = data[rdataStart + 1] & 0xFF;
                int b2 = data[rdataStart + 2] & 0xFF;
                int b3 = data[rdataStart + 3] & 0xFF;
                if (b0 != 127 && b0 != 0 && b0 < 224) {
                    String ip = b0 + "." + b1 + "." + b2 + "." + b3;
                    List<String> list = aMap.get(rrLower);
                    if (list == null) {
                        list = new ArrayList<>();
                        aMap.put(rrLower, list);
                    }
                    list.add(ip);
                }
            }
            off = rdataEnd;
        }

        String cleanSender = senderIp == null ? "" : senderIp.trim();
        for (String targetFqdn : ptrTargets) {
            String key = targetFqdn.toLowerCase(Locale.US);
            SrvEntry srv = srvMap.get(key);
            if (srv == null) {
                missingSrv.add(targetFqdn);
                continue;
            }
            String instance = stripInstanceFromFqdn(srv.fqdn, svcFqdn);
            if (instance.isEmpty()) continue;

            List<String> aList = aMap.get(srv.host.toLowerCase(Locale.US));
            Set<String> ips = new LinkedHashSet<>();
            // Prioritize senderIp to avoid `Android.local.` collisions.
            if (isUsableSenderIpv4(cleanSender, aList == null || aList.isEmpty())) {
                ips.add(cleanSender);
            }
            if (aList != null) {
                ips.addAll(aList);
            }
            for (String ip : ips) {
                records.add(new ServiceRecord(instance, serviceType, ip, srv.port));
            }
        }
        return new ParseResult(records, missingSrv);
    }

    private static boolean isUsableSenderIpv4(String ip, boolean allowLoopback) {
        if (ip == null || ip.isEmpty() || "0.0.0.0".equals(ip)) return false;
        if (!allowLoopback && ip.startsWith("127.")) return false;
        String[] parts = ip.split("\\.");
        if (parts.length != 4) return false;
        for (String part : parts) {
            try {
                int v = Integer.parseInt(part);
                if (v < 0 || v > 255) return false;
            } catch (NumberFormatException ignored) {
                return false;
            }
        }
        return true;
    }

    private static boolean isPrivateUnicastIpv4(String ip) {
        if (!isUsableSenderIpv4(ip, false)) return false;
        String[] p = ip.split("\\.");
        int b0 = Integer.parseInt(p[0]);
        int b1 = Integer.parseInt(p[1]);
        int b3 = Integer.parseInt(p[3]);
        if (b0 >= 224 || b3 == 0 || b3 == 255) return false;
        return b0 == 10
                || (b0 == 172 && b1 >= 16 && b1 <= 31)
                || (b0 == 192 && b1 == 168);
    }

    public static List<ServiceRecord> probeServices(
            String[] serviceTypes,
            Collection<String> hintIps,
            int timeoutMs,
            NetworkSocketBinder binder
    ) {
        return probeServicesOnPort(serviceTypes, hintIps, MDNS_PORT, true, timeoutMs, binder);
    }

    public static List<ServiceRecord> probeServicesOnPort(
            String[] serviceTypes,
            Collection<String> hintIps,
            int port,
            boolean sendMulticast,
            int timeoutMs,
            NetworkSocketBinder binder
    ) {
        List<ServiceRecord> out = new ArrayList<>();
        if (serviceTypes == null || serviceTypes.length == 0) return out;

        List<InetAddress> unicastTargets = new ArrayList<>();
        Set<String> seenTargets = new HashSet<>();
        if (hintIps != null) {
            for (String raw : hintIps) {
                if (unicastTargets.size() >= MAX_HINT_IPS) break;
                if (raw == null) continue;
                String clean = raw.trim();
                boolean ok = sendMulticast ? isPrivateUnicastIpv4(clean) : isUsableSenderIpv4(clean, true);
                if (!ok || !seenTargets.add(clean)) continue;
                try {
                    InetAddress addr = InetAddress.getByName(clean);
                    if (addr instanceof Inet4Address) {
                        unicastTargets.add(addr);
                    }
                } catch (Throwable ignored) {}
            }
        }

        DatagramSocket sock = null;
        try {
            sock = new DatagramSocket();
            if (binder != null) {
                binder.bindDatagramSocket(sock);
            }
            sock.setSoTimeout(80);

            InetAddress mcastAddr = sendMulticast ? InetAddress.getByName(MDNS_GROUP_V4) : null;
            for (int i = 0; i < serviceTypes.length; i++) {
                String fqdn = normalizeServiceFqdn(serviceTypes[i]);
                byte[] query = buildQueryPacket(0x5151 + i, fqdn, DNS_TYPE_PTR);
                if (mcastAddr != null) {
                    try {
                        sock.send(new DatagramPacket(query, query.length, mcastAddr, port));
                    } catch (Throwable ignored) {}
                }
                for (InetAddress target : unicastTargets) {
                    try {
                        sock.send(new DatagramPacket(query, query.length, target, port));
                    } catch (Throwable ignored) {}
                }
            }

            long deadline = System.currentTimeMillis() + Math.max(80L, timeoutMs);
            byte[] buf = new byte[4096];
            Set<String> seenRecords = new HashSet<>();
            Set<String> queriedSrv = new HashSet<>();

            while (System.currentTimeMillis() < deadline) {
                DatagramPacket pkt = new DatagramPacket(buf, buf.length);
                try {
                    sock.receive(pkt);
                } catch (SocketTimeoutException ignored) {
                    continue;
                }
                String senderIp = (pkt.getAddress() instanceof Inet4Address)
                        ? pkt.getAddress().getHostAddress()
                        : "";
                int srcPort = pkt.getPort();
                for (String svcType : serviceTypes) {
                    ParseResult parsed = parseResponsePacket(pkt.getData(), pkt.getLength(), svcType, senderIp);
                    for (String fqdn : parsed.missingSrvInstances) {
                        String qk = senderIp + "|" + fqdn.toLowerCase(Locale.US);
                        if (queriedSrv.add(qk) && pkt.getAddress() != null) {
                            byte[] srvQ = buildQueryPacket(0x5160, fqdn, DNS_TYPE_SRV);
                            try {
                                sock.send(new DatagramPacket(srvQ, srvQ.length, pkt.getAddress(), srcPort));
                            } catch (Throwable ignored) {}
                        }
                    }
                    for (ServiceRecord rec : parsed.records) {
                        String rk = rec.serviceType + "|" + rec.instanceName + "|" + rec.host + "|" + rec.port;
                        if (seenRecords.add(rk)) {
                            out.add(rec);
                        }
                    }
                }
            }
        } catch (Throwable ignored) {
        } finally {
            if (sock != null) {
                try { sock.close(); } catch (Throwable ignored) {}
            }
        }
        return out;
    }
}
