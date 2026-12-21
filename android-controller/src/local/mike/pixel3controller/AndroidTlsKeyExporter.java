package local.mike.pixel3controller;

import android.net.ssl.SSLSockets;
import android.os.Build;

import javax.net.ssl.SSLSocket;
import java.io.IOException;

import local.mike.pixel3controller.core.AdbPairingClient;

/**
 * Android 12+ (API 31+) implementation of {@link AdbPairingClient.TlsKeyExporter} using the
 * 100% public {@link android.net.ssl.SSLSockets#exportKeyingMaterial} SDK API (zero reflection,
 * zero Hidden API usage).
 *
 * <p>Conscrypt's {@code NativeSsl.exportKeyingMaterial} encodes {@code label} via US-ASCII, so
 * passing {@code "adb-label\u0000"} yields the exact 10-byte AOSP {@code "adb-label\0"} label.
 */
public final class AndroidTlsKeyExporter implements AdbPairingClient.TlsKeyExporter {
    public static boolean isSupported() {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.S;
    }

    @Override
    public byte[] exportKeyingMaterial(SSLSocket socket, String label, byte[] context, int length)
            throws IOException {
        if (!isSupported()) {
            throw new IOException("Ghép nối Wireless Debugging trực tiếp yêu cầu Android 12+ (API 31+)");
        }
        if (socket == null) {
            throw new IOException("SSLSocket is null");
        }
        return Api31Impl.export(socket, label, context, length);
    }

    private static final class Api31Impl {
        static byte[] export(SSLSocket socket, String label, byte[] context, int length)
                throws IOException {
            if (!SSLSockets.isSupportedSocket(socket)) {
                throw new IOException("SSLSocket không được hỗ trợ bởi Conscrypt TLS exporter");
            }
            byte[] out = SSLSockets.exportKeyingMaterial(socket, label, context, length);
            if (out == null || out.length != length) {
                throw new IOException("SSLSockets.exportKeyingMaterial trả về độ dài không hợp lệ");
            }
            return out;
        }
    }
}
