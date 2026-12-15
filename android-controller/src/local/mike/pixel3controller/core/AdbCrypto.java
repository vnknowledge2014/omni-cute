package local.mike.pixel3controller.core;

import javax.crypto.Cipher;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.math.BigInteger;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.PrivateKey;
import java.security.PublicKey;
import java.security.interfaces.RSAPublicKey;
import java.security.spec.PKCS8EncodedKeySpec;
import java.security.spec.X509EncodedKeySpec;
import java.util.Base64;

/**
 * Persistent RSA-2048 ADB keypair and AOSP-compatible public key encoding / SHA-1 token signing.
 */
public final class AdbCrypto {
    public static final int KEY_BYTES = 2048 / 8;
    public static final int KEY_WORDS = KEY_BYTES / 4; // 64 32-bit limbs

    // DER DigestInfo prefix for SHA-1 (RFC 3447 / AOSP adbd token signing without re-hashing)
    public static final byte[] SHA1_ASN1_PREFIX = new byte[]{
            0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e,
            0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14
    };

    private final KeyPair keyPair;

    private AdbCrypto(KeyPair keyPair) {
        this.keyPair = keyPair;
    }

    public static AdbCrypto loadOrCreate(File storageDir) throws IOException, GeneralSecurityException {
        if (!storageDir.exists() && !storageDir.mkdirs()) {
            throw new IOException("Cannot create key directory: " + storageDir);
        }
        File privFile = new File(storageDir, "adbkey.pk8");
        File pubFile = new File(storageDir, "adbkey.pub.x509");

        if (privFile.exists() && pubFile.exists()) {
            try {
                byte[] privBytes = readAll(privFile);
                byte[] pubBytes = readAll(pubFile);
                KeyFactory kf = KeyFactory.getInstance("RSA");
                PrivateKey priv = kf.generatePrivate(new PKCS8EncodedKeySpec(privBytes));
                PublicKey pub = kf.generatePublic(new X509EncodedKeySpec(pubBytes));
                if (pub instanceof RSAPublicKey) {
                    return new AdbCrypto(new KeyPair(pub, priv));
                }
            } catch (Throwable ignored) {
                // Regenerate cleanly if corrupted
            }
        }

        KeyPairGenerator kpg = KeyPairGenerator.getInstance("RSA");
        kpg.initialize(2048);
        KeyPair kp = kpg.generateKeyPair();
        writeAll(privFile, kp.getPrivate().getEncoded());
        writeAll(pubFile, kp.getPublic().getEncoded());
        return new AdbCrypto(kp);
    }

    public static AdbCrypto generateEphemeral() throws GeneralSecurityException {
        KeyPairGenerator kpg = KeyPairGenerator.getInstance("RSA");
        kpg.initialize(2048);
        return new AdbCrypto(kpg.generateKeyPair());
    }

    public KeyPair getKeyPair() {
        return keyPair;
    }

    public RSAPublicKey getPublicKey() {
        return (RSAPublicKey) keyPair.getPublic();
    }

    public byte[] signToken(byte[] token) throws GeneralSecurityException {
        byte[] digestInfo = new byte[SHA1_ASN1_PREFIX.length + token.length];
        System.arraycopy(SHA1_ASN1_PREFIX, 0, digestInfo, 0, SHA1_ASN1_PREFIX.length);
        System.arraycopy(token, 0, digestInfo, SHA1_ASN1_PREFIX.length, token.length);

        Cipher cipher = Cipher.getInstance("RSA/ECB/PKCS1Padding");
        cipher.init(Cipher.ENCRYPT_MODE, keyPair.getPrivate());
        return cipher.doFinal(digestInfo);
    }

    public byte[] encodeAdbPublicKeyPayload(String label) {
        String safeLabel = (label == null || label.isEmpty()) ? "pixel3-controller" : label.trim();
        byte[] struct524 = encodeAdbPublicKeyStruct(getPublicKey());
        String b64 = Base64.getEncoder().encodeToString(struct524);
        String line = b64 + " " + safeLabel + "\0";
        return line.getBytes(StandardCharsets.US_ASCII);
    }

    public static byte[] encodeAdbPublicKeyStruct(RSAPublicKey pub) {
        BigInteger r32 = BigInteger.ONE.shiftLeft(32);
        BigInteger n = pub.getModulus();
        BigInteger rr = BigInteger.ONE.shiftLeft(KEY_BYTES * 16).mod(n); // 2^(2048*2) mod N = R^2 mod N
        BigInteger n0inv = r32.subtract(n.mod(r32).modInverse(r32));

        byte[] out = new byte[4 + 4 + (KEY_WORDS * 4) + (KEY_WORDS * 4) + 4]; // 524 bytes
        int pos = 0;

        putIntLE(out, pos, KEY_WORDS);
        pos += 4;
        putIntLE(out, pos, n0inv.intValue());
        pos += 4;

        BigInteger remN = n;
        for (int i = 0; i < KEY_WORDS; i++) {
            putIntLE(out, pos, remN.and(r32.subtract(BigInteger.ONE)).intValue());
            pos += 4;
            remN = remN.shiftRight(32);
        }

        BigInteger remRR = rr;
        for (int i = 0; i < KEY_WORDS; i++) {
            putIntLE(out, pos, remRR.and(r32.subtract(BigInteger.ONE)).intValue());
            pos += 4;
            remRR = remRR.shiftRight(32);
        }

        putIntLE(out, pos, pub.getPublicExponent().intValue());
        return out;
    }

    private static void putIntLE(byte[] buf, int off, int val) {
        buf[off] = (byte) (val & 0xFF);
        buf[off + 1] = (byte) ((val >>> 8) & 0xFF);
        buf[off + 2] = (byte) ((val >>> 16) & 0xFF);
        buf[off + 3] = (byte) ((val >>> 24) & 0xFF);
    }

    private static byte[] readAll(File f) throws IOException {
        try (FileInputStream in = new FileInputStream(f);
             ByteArrayOutputStream bos = new ByteArrayOutputStream()) {
            byte[] buf = new byte[4096];
            int n;
            while ((n = in.read(buf)) != -1) {
                bos.write(buf, 0, n);
            }
            return bos.toByteArray();
        }
    }

    private static void writeAll(File f, byte[] data) throws IOException {
        try (FileOutputStream out = new FileOutputStream(f)) {
            out.write(data);
        }
    }
}
