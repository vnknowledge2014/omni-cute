package local.mike.udpmirror;

import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Locale;

/**
 * Pure Java HMAC-SHA256 challenge-response verifier for Zero-ADB Headless Mode (:5580).
 * Separated from Server.java so host JVM ServerV7SelfTest runs without android.jar.
 */
public final class HeadlessAuth {
    private HeadlessAuth() {}

    public static String computeHmac(String token, String nonceHex) {
        if (token == null || token.trim().isEmpty() || nonceHex == null || nonceHex.trim().isEmpty()) {
            return "";
        }
        try {
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(token.trim().getBytes(StandardCharsets.UTF_8), "HmacSHA256"));
            byte[] digest = mac.doFinal(("OMNI-HEADLESS-V1:" + nonceHex.trim()).getBytes(StandardCharsets.UTF_8));
            StringBuilder sb = new StringBuilder(digest.length * 2);
            for (byte b : digest) {
                sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
            }
            return sb.toString();
        } catch (Throwable t) {
            return "";
        }
    }

    public static boolean verifyHandshake(String expectedToken, String nonceHex, String clientHmacHex) {
        if (expectedToken == null || expectedToken.trim().isEmpty()) return false;
        if (nonceHex == null || nonceHex.trim().isEmpty()) return false;
        if (clientHmacHex == null || clientHmacHex.trim().isEmpty()) return false;
        String want = computeHmac(expectedToken, nonceHex);
        if (want.isEmpty()) return false;
        return MessageDigest.isEqual(
                want.toLowerCase(Locale.ROOT).getBytes(StandardCharsets.US_ASCII),
                clientHmacHex.trim().toLowerCase(Locale.ROOT).getBytes(StandardCharsets.US_ASCII)
        );
    }
}
