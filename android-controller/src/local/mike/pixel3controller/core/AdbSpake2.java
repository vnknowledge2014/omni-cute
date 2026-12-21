package local.mike.pixel3controller.core;

import javax.crypto.Cipher;
import javax.crypto.Mac;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.math.BigInteger;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Arrays;

/**
 * Pure-Java BoringSSL-compatible Edwards25519 SPAKE2, HKDF-SHA256, AES-128-GCM cipher engine,
 * 6-byte {@link PairingPacketHeader}, and 8192-byte {@link PeerInfo} codec for AOSP Android 11–16
 * Wireless Debugging pairing ({@code packages/modules/adb/pairing_auth} + BoringSSL {@code spake25519.cc}).
 *
 * <p>Zero {@code android.*} imports — runs identically on host JVM 11 and Android API 26+.
 */
public final class AdbSpake2 implements AutoCloseable {
    public static final int ROLE_ALICE = 0;
    public static final int ROLE_BOB = 1;

    public static final int MSG_SIZE = 32;
    public static final int KEY_SIZE = 64;

    // AOSP packages/modules/adb/pairing_auth/pairing_auth.cpp: sizeof("adb pair client") = 16 (incl. NUL)
    public static final byte[] ADB_CLIENT_NAME = "adb pair client\0".getBytes(StandardCharsets.US_ASCII);
    public static final byte[] ADB_SERVER_NAME = "adb pair server\0".getBytes(StandardCharsets.US_ASCII);

    // AOSP packages/modules/adb/pairing_auth/aes_128_gcm.cpp: sizeof(info) - 1 = 32 bytes (no NUL)
    public static final byte[] HKDF_INFO = "adb pairing_auth aes-128-gcm key".getBytes(StandardCharsets.US_ASCII);
    public static final int AES_KEY_LEN = 16;
    public static final int GCM_NONCE_LEN = 12;
    public static final int GCM_TAG_LEN = 16;

    // AOSP packages/modules/adb/pairing_connection/pairing_connection.cpp
    public static final int HEADER_SIZE = 6;
    public static final int HEADER_VERSION = 1;
    public static final int PACKET_TYPE_SPAKE2_MSG = 0;
    public static final int PACKET_TYPE_PEER_INFO = 1;
    public static final int PEER_INFO_SIZE = 8192;
    public static final int MAX_PAYLOAD_SIZE = PEER_INFO_SIZE * 2; // 16384 strict DoS cap

    public static final int PEER_INFO_TYPE_RSA_PUB_KEY = 0;
    public static final int PEER_INFO_TYPE_DEVICE_GUID = 1;

    // Exact BoringSSL crypto/curve25519/spake25519.cc kMBytes & kNBytes
    // Derived from SHA-256("edwards25519 point generation seed (M)") and "(N)"
    public static final byte[] K_M_BYTES = hexToBytes(
            "5ada7e4bf6ddd9adb6626d32131c6b5c51a1e347a3478f53cfcf441b88eed12e");
    public static final byte[] K_N_BYTES = hexToBytes(
            "10e3df0ae37d8e7a99b5fe74b44672103dbddcbd06af680d71329a11693bc778");

    // Edwards25519 field & group constants: -x^2 + y^2 = 1 + d*x^2*y^2 (mod p)
    private static final BigInteger P = BigInteger.ONE.shiftLeft(255).subtract(BigInteger.valueOf(19));
    private static final BigInteger L = BigInteger.ONE.shiftLeft(252)
            .add(new BigInteger("27742317777372353535851937790883648493"));
    private static final BigInteger D = BigInteger.valueOf(-121665)
            .multiply(BigInteger.valueOf(121666).modInverse(P)).mod(P);
    private static final BigInteger TWO_D = D.shiftLeft(1).mod(P);
    private static final BigInteger SQRT_M1 = BigInteger.valueOf(2).modPow(
            P.subtract(BigInteger.ONE).shiftRight(2), P);
    private static final BigInteger EXP_P5_8 = P.subtract(BigInteger.valueOf(5)).shiftRight(3);

    private static final EdPoint IDENTITY = new EdPoint(BigInteger.ZERO, BigInteger.ONE, BigInteger.ONE, BigInteger.ZERO);
    private static final EdPoint BASE_B;
    private static final EdPoint POINT_M;
    private static final EdPoint POINT_N;

    static {
        try {
            // Base point B: y = 4/5 mod p, even (positive) x
            BigInteger by = BigInteger.valueOf(4).multiply(BigInteger.valueOf(5).modInverse(P)).mod(P);
            byte[] bEnc = toLittleEndian32(by);
            BASE_B = decodePoint(bEnc);
            // BoringSSL spake25519.cc adjusts password_scalar by multiples of L until s' == 0 (mod 8)
            // while s' == s (mod L), so s' * P == s * ((8^-1 mod L) * (8 * P)) identically.
            BigInteger inv8 = BigInteger.valueOf(8).modInverse(L);
            POINT_M = scalarMult(inv8, scalarMult(BigInteger.valueOf(8), decodePoint(K_M_BYTES)));
            POINT_N = scalarMult(inv8, scalarMult(BigInteger.valueOf(8), decodePoint(K_N_BYTES)));
        } catch (GeneralSecurityException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static final int STATE_INIT = 0;
    private static final int STATE_MSG_GENERATED = 1;
    private static final int STATE_DONE = 2;

    private final int role;
    private final byte[] myName;
    private final byte[] theirName;
    private final SecureRandom rng;

    private int state = STATE_INIT;
    private BigInteger privateScalar;
    private BigInteger passwordScalar;
    private byte[] passwordHash;
    private byte[] myMsg;

    public AdbSpake2(int role, byte[] myName, byte[] theirName) {
        this(role, myName, theirName, new SecureRandom());
    }

    public AdbSpake2(int role, byte[] myName, byte[] theirName, SecureRandom rng) {
        if (role != ROLE_ALICE && role != ROLE_BOB) {
            throw new IllegalArgumentException("Invalid SPAKE2 role: " + role);
        }
        this.role = role;
        this.myName = (myName == null) ? new byte[0] : myName.clone();
        this.theirName = (theirName == null) ? new byte[0] : theirName.clone();
        this.rng = (rng != null) ? rng : new SecureRandom();
    }

    public static AdbSpake2 forAdbClient() {
        return new AdbSpake2(ROLE_ALICE, ADB_CLIENT_NAME, ADB_SERVER_NAME);
    }

    public static AdbSpake2 forAdbServer() {
        return new AdbSpake2(ROLE_BOB, ADB_SERVER_NAME, ADB_CLIENT_NAME);
    }

    /**
     * Generates the 32-byte SPAKE2 public message matching BoringSSL {@code SPAKE2_generate_msg}.
     * Callable strictly once per instance.
     */
    public byte[] generateMessage(byte[] password) throws GeneralSecurityException {
        byte[] privTmp = new byte[64];
        try {
            BigInteger privReduced;
            do {
                rng.nextBytes(privTmp);
                privReduced = fromLittleEndianUnsigned(privTmp).mod(L);
            } while (privReduced.signum() == 0);
            return generateMessageInternal(password, privReduced);
        } finally {
            wipe(privTmp);
        }
    }

    /**
     * Deterministic message generation using a caller-provided 64-byte wide ephemeral buffer,
     * for verifying exact byte-for-byte interoperability with BoringSSL {@code spake25519.cc} vectors.
     */
    public byte[] generateMessageDeterministicForTest(byte[] password, byte[] ephemeralWide64)
            throws GeneralSecurityException {
        if (ephemeralWide64 == null || ephemeralWide64.length != 64) {
            throw new IllegalArgumentException("ephemeralWide64 must be 64 bytes");
        }
        return generateMessageInternal(password, fromLittleEndianUnsigned(ephemeralWide64).mod(L));
    }

    private byte[] generateMessageInternal(byte[] password, BigInteger privReduced)
            throws GeneralSecurityException {
        if (state != STATE_INIT) {
            throw new IllegalStateException("SPAKE2_generate_msg already called");
        }
        if (password == null) {
            throw new IllegalArgumentException("password must not be null");
        }

        byte[] pwTmp = null;
        try {
            MessageDigest sha512 = MessageDigest.getInstance("SHA-512");
            pwTmp = sha512.digest(password); // 64 bytes
            this.passwordHash = pwTmp.clone();
            // BoringSSL: x25519_sc_reduce(password_tmp) -> unsigned LE integer mod L
            this.passwordScalar = fromLittleEndianUnsigned(pwTmp).mod(L);

            // BoringSSL: left_shift_3(private_tmp) -> 8 * (rand mod L), clears cofactor automatically
            this.privateScalar = privReduced.shiftLeft(3);

            EdPoint p = scalarMult(this.privateScalar, BASE_B);
            EdPoint maskBase = (role == ROLE_ALICE) ? POINT_M : POINT_N;
            EdPoint mask = scalarMult(this.passwordScalar, maskBase);
            EdPoint blinded = add(p, mask);

            this.myMsg = encodePoint(blinded);
            this.state = STATE_MSG_GENERATED;
            return this.myMsg.clone();
        } finally {
            wipe(pwTmp);
        }
    }

    /**
     * Processes the peer's 32-byte SPAKE2 message and derives the 64-byte SHA-512 transcript key
     * matching BoringSSL {@code SPAKE2_process_msg}. Callable strictly once after
     * {@link #generateMessage(byte[])}.
     */
    public byte[] processMessage(byte[] theirMsg) throws GeneralSecurityException {
        if (state != STATE_MSG_GENERATED) {
            throw new IllegalStateException("SPAKE2_process_msg called out of order");
        }
        state = STATE_DONE;

        byte[] dhShared = null;
        try {
            if (theirMsg == null || theirMsg.length != MSG_SIZE) {
                throw new GeneralSecurityException("Invalid SPAKE2 peer message length");
            }
            EdPoint theirPoint = decodePoint(theirMsg);

            EdPoint peerMaskBase = (role == ROLE_ALICE) ? POINT_N : POINT_M;
            EdPoint peerMask = scalarMult(this.passwordScalar, peerMaskBase);
            // ge_sub(&T, &their_msg, &peers_mask)
            EdPoint unblinded = add(theirPoint, negate(peerMask));
            // K = ctx->private_key * T (cofactor 8 already baked into privateScalar)
            EdPoint sharedPoint = scalarMult(this.privateScalar, unblinded);
            dhShared = encodePoint(sharedPoint);
            if (isIdentityBytes(dhShared)) {
                throw new GeneralSecurityException("Degenerate SPAKE2 shared point");
            }

            // BoringSSL SHA-512 transcript:
            // update_with_length_prefix(alice_name, bob_name, alice_msg, bob_msg, dh_shared, password_hash)
            MessageDigest sha512 = MessageDigest.getInstance("SHA-512");
            if (role == ROLE_ALICE) {
                updateWithLengthPrefix(sha512, myName);
                updateWithLengthPrefix(sha512, theirName);
                updateWithLengthPrefix(sha512, myMsg);
                updateWithLengthPrefix(sha512, theirMsg);
            } else {
                updateWithLengthPrefix(sha512, theirName);
                updateWithLengthPrefix(sha512, myName);
                updateWithLengthPrefix(sha512, theirMsg);
                updateWithLengthPrefix(sha512, myMsg);
            }
            updateWithLengthPrefix(sha512, dhShared);
            updateWithLengthPrefix(sha512, passwordHash);

            return sha512.digest();
        } finally {
            wipe(dhShared);
            close();
        }
    }

    @Override
    public void close() {
        wipe(passwordHash);
        wipe(myMsg);
        passwordHash = null;
        myMsg = null;
        privateScalar = null;
        passwordScalar = null;
        state = STATE_DONE;
    }

    /**
     * RFC 5869 HKDF-SHA256 key derivation.
     */
    public static byte[] hkdfSha256(byte[] ikm, byte[] salt, byte[] info, int outLen)
            throws GeneralSecurityException {
        if (ikm == null || outLen <= 0 || outLen > 255 * 32) {
            throw new IllegalArgumentException("Invalid HKDF parameters");
        }
        byte[] effectiveSalt = (salt == null || salt.length == 0) ? new byte[32] : salt;
        byte[] effectiveInfo = (info == null) ? new byte[0] : info;
        byte[] prk = null;
        byte[] prevT = null;
        try {
            Mac extractMac = Mac.getInstance("HmacSHA256");
            extractMac.init(new SecretKeySpec(effectiveSalt, "HmacSHA256"));
            prk = extractMac.doFinal(ikm);

            Mac expandMac = Mac.getInstance("HmacSHA256");
            expandMac.init(new SecretKeySpec(prk, "HmacSHA256"));

            byte[] okm = new byte[outLen];
            prevT = new byte[0];
            int copied = 0;
            int counter = 1;
            while (copied < outLen) {
                expandMac.reset();
                expandMac.update(prevT);
                expandMac.update(effectiveInfo);
                expandMac.update((byte) counter);
                byte[] nextT = expandMac.doFinal();
                wipe(prevT);
                prevT = nextT;
                int take = Math.min(prevT.length, outLen - copied);
                System.arraycopy(prevT, 0, okm, copied, take);
                copied += take;
                counter++;
            }
            return okm;
        } finally {
            wipe(prk);
            wipe(prevT);
        }
    }

    /**
     * AOSP {@code adb_pairing_auth} AES-128-GCM stream cipher using HKDF-SHA256 derived 16-byte key
     * and separate strictly monotonic 64-bit LE TX/RX nonce counters ({@code u64_le(seq) || [0; 4]}).
     */
    public static final class PairingCipher implements AutoCloseable {
        private final byte[] aesKey;
        private long encSeq = 0L;
        private long decSeq = 0L;
        private boolean closed = false;

        public PairingCipher(byte[] spakeKeyMaterial) throws GeneralSecurityException {
            if (spakeKeyMaterial == null || spakeKeyMaterial.length == 0) {
                throw new IllegalArgumentException("Empty SPAKE2 key material");
            }
            this.aesKey = hkdfSha256(spakeKeyMaterial, null, HKDF_INFO, AES_KEY_LEN);
        }

        public synchronized byte[] encrypt(byte[] plaintext) throws GeneralSecurityException {
            if (closed) {
                throw new IllegalStateException("PairingCipher is closed");
            }
            if (encSeq < 0L) {
                throw new GeneralSecurityException("AES-GCM TX nonce sequence exhausted");
            }
            byte[] nonce = makeNonce(encSeq++);
            try {
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(aesKey, "AES"),
                        new GCMParameterSpec(GCM_TAG_LEN * 8, nonce));
                return cipher.doFinal(plaintext);
            } finally {
                wipe(nonce);
            }
        }

        public synchronized byte[] decrypt(byte[] ciphertext) throws GeneralSecurityException {
            if (closed) {
                throw new IllegalStateException("PairingCipher is closed");
            }
            if (ciphertext == null || ciphertext.length < GCM_TAG_LEN) {
                throw new GeneralSecurityException("Ciphertext shorter than GCM tag");
            }
            if (decSeq < 0L) {
                throw new GeneralSecurityException("AES-GCM RX nonce sequence exhausted");
            }
            byte[] nonce = makeNonce(decSeq++);
            try {
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(aesKey, "AES"),
                        new GCMParameterSpec(GCM_TAG_LEN * 8, nonce));
                return cipher.doFinal(ciphertext);
            } finally {
                wipe(nonce);
            }
        }

        @Override
        public synchronized void close() {
            if (!closed) {
                closed = true;
                wipe(aesKey);
            }
        }

        private static byte[] makeNonce(long seq) {
            byte[] nonce = new byte[GCM_NONCE_LEN];
            putLongLE(nonce, 0, seq);
            // bytes 8..11 remain 0x00 per AOSP aes_128_gcm.cpp
            return nonce;
        }
    }

    /**
     * 6-byte big-endian framed packet header matching AOSP {@code PairingPacketHeader}.
     */
    public static final class PairingPacketHeader {
        public final int version;
        public final int type;
        public final int payloadLen;

        public PairingPacketHeader(int version, int type, int payloadLen) {
            this.version = version;
            this.type = type;
            this.payloadLen = payloadLen;
        }

        public byte[] encode() throws IOException {
            if (version != HEADER_VERSION) {
                throw new IOException("Unsupported PairingPacketHeader version: " + version);
            }
            if (type != PACKET_TYPE_SPAKE2_MSG && type != PACKET_TYPE_PEER_INFO) {
                throw new IOException("Unsupported PairingPacketHeader type: " + type);
            }
            if (payloadLen < 0 || payloadLen > MAX_PAYLOAD_SIZE) {
                throw new IOException("PairingPacketHeader payload length exceeds bound: " + payloadLen);
            }
            byte[] out = new byte[HEADER_SIZE];
            out[0] = (byte) (version & 0xFF);
            out[1] = (byte) (type & 0xFF);
            out[2] = (byte) ((payloadLen >>> 24) & 0xFF);
            out[3] = (byte) ((payloadLen >>> 16) & 0xFF);
            out[4] = (byte) ((payloadLen >>> 8) & 0xFF);
            out[5] = (byte) (payloadLen & 0xFF);
            return out;
        }

        public static PairingPacketHeader decode(byte[] hdr) throws IOException {
            if (hdr == null || hdr.length < HEADER_SIZE) {
                throw new IOException("Truncated PairingPacketHeader");
            }
            int version = hdr[0] & 0xFF;
            int type = hdr[1] & 0xFF;
            long rawLen = (((long) (hdr[2] & 0xFF)) << 24)
                    | (((long) (hdr[3] & 0xFF)) << 16)
                    | (((long) (hdr[4] & 0xFF)) << 8)
                    | ((long) (hdr[5] & 0xFF));
            if (version != HEADER_VERSION) {
                throw new IOException("PairingPacketHeader version mismatch: " + version);
            }
            if (type != PACKET_TYPE_SPAKE2_MSG && type != PACKET_TYPE_PEER_INFO) {
                throw new IOException("Unknown PairingPacketHeader type: " + type);
            }
            if (rawLen <= 0L || rawLen > MAX_PAYLOAD_SIZE) {
                throw new IOException("PairingPacketHeader payload size out of bounds (max "
                        + MAX_PAYLOAD_SIZE + "): " + rawLen);
            }
            return new PairingPacketHeader(version, type, (int) rawLen);
        }
    }

    /**
     * 8192-byte packed AOSP {@code PeerInfo} structure.
     */
    public static final class PeerInfo {
        public final int type;
        public final String value;

        public PeerInfo(int type, String value) {
            this.type = type;
            this.value = (value == null) ? "" : value;
        }

        public static byte[] encodeRsaPublicKey(byte[] adbPublicKeyPayload) throws IOException {
            if (adbPublicKeyPayload == null || adbPublicKeyPayload.length == 0
                    || adbPublicKeyPayload.length > PEER_INFO_SIZE - 1) {
                throw new IOException("Invalid ADB RSA public key payload length");
            }
            byte[] buf = new byte[PEER_INFO_SIZE];
            buf[0] = (byte) PEER_INFO_TYPE_RSA_PUB_KEY;
            System.arraycopy(adbPublicKeyPayload, 0, buf, 1, adbPublicKeyPayload.length);
            return buf;
        }

        public static byte[] encodeDeviceGuid(String guid) throws IOException {
            byte[] guidBytes = (guid == null ? "" : guid).getBytes(StandardCharsets.UTF_8);
            if (guidBytes.length > PEER_INFO_SIZE - 2) {
                throw new IOException("Device GUID too long for PeerInfo");
            }
            byte[] buf = new byte[PEER_INFO_SIZE];
            buf[0] = (byte) PEER_INFO_TYPE_DEVICE_GUID;
            System.arraycopy(guidBytes, 0, buf, 1, guidBytes.length);
            // trailing bytes are already 0x00 (NUL-terminated)
            return buf;
        }

        public static PeerInfo decode(byte[] raw) throws IOException {
            if (raw == null || raw.length != PEER_INFO_SIZE) {
                throw new IOException("Invalid PeerInfo size: " + (raw == null ? -1 : raw.length));
            }
            int type = raw[0] & 0xFF;
            int end = 1;
            while (end < raw.length && raw[end] != 0) {
                end++;
            }
            String val = new String(raw, 1, end - 1, StandardCharsets.UTF_8).trim();
            return new PeerInfo(type, val);
        }
    }

    public static void writePacket(OutputStream out, int type, byte[] payload) throws IOException {
        if (payload == null || payload.length == 0 || payload.length > MAX_PAYLOAD_SIZE) {
            throw new IOException("Invalid pairing packet payload length: "
                    + (payload == null ? -1 : payload.length));
        }
        PairingPacketHeader hdr = new PairingPacketHeader(HEADER_VERSION, type, payload.length);
        out.write(hdr.encode());
        out.write(payload);
        out.flush();
    }

    public static PairingPacketHeader readHeader(InputStream in) throws IOException {
        byte[] hdrBuf = new byte[HEADER_SIZE];
        readExact(in, hdrBuf, 0, HEADER_SIZE);
        return PairingPacketHeader.decode(hdrBuf);
    }

    public static byte[] readPayload(InputStream in, PairingPacketHeader hdr) throws IOException {
        if (hdr == null || hdr.payloadLen <= 0 || hdr.payloadLen > MAX_PAYLOAD_SIZE) {
            throw new IOException("Invalid PairingPacketHeader for payload read");
        }
        byte[] buf = new byte[hdr.payloadLen];
        readExact(in, buf, 0, hdr.payloadLen);
        return buf;
    }

    public static void wipe(byte[] buf) {
        if (buf != null) {
            Arrays.fill(buf, (byte) 0);
        }
    }

    // ---- Pure-Java Edwards25519 Extended Projective Arithmetic ----

    private static final class EdPoint {
        final BigInteger x;
        final BigInteger y;
        final BigInteger z;
        final BigInteger t;

        EdPoint(BigInteger x, BigInteger y, BigInteger z, BigInteger t) {
            this.x = x;
            this.y = y;
            this.z = z;
            this.t = t;
        }
    }

    private static EdPoint negate(EdPoint p) {
        return new EdPoint(p.x.negate().mod(P), p.y, p.z, p.t.negate().mod(P));
    }

    // Complete twisted Edwards addition for a = -1 (Hisil-Wong-Carter-Dawson 2008)
    private static EdPoint add(EdPoint p1, EdPoint p2) {
        BigInteger a = p1.y.subtract(p1.x).multiply(p2.y.subtract(p2.x)).mod(P);
        BigInteger b = p1.y.add(p1.x).multiply(p2.y.add(p2.x)).mod(P);
        BigInteger c = p1.t.multiply(TWO_D).mod(P).multiply(p2.t).mod(P);
        BigInteger d = p1.z.multiply(p2.z).shiftLeft(1).mod(P);
        BigInteger e = b.subtract(a).mod(P);
        BigInteger f = d.subtract(c).mod(P);
        BigInteger g = d.add(c).mod(P);
        BigInteger h = b.add(a).mod(P);
        BigInteger x3 = e.multiply(f).mod(P);
        BigInteger y3 = g.multiply(h).mod(P);
        BigInteger t3 = e.multiply(h).mod(P);
        BigInteger z3 = f.multiply(g).mod(P);
        return new EdPoint(x3, y3, z3, t3);
    }

    private static EdPoint scalarMult(BigInteger k, EdPoint base) {
        EdPoint acc = IDENTITY;
        EdPoint cur = base;
        int bitLen = k.bitLength();
        for (int i = 0; i < bitLen; i++) {
            if (k.testBit(i)) {
                acc = add(acc, cur);
            }
            cur = add(cur, cur);
        }
        return acc;
    }

    static byte[] encodePoint(EdPoint pt) {
        BigInteger zInv = pt.z.modInverse(P);
        BigInteger x = pt.x.multiply(zInv).mod(P);
        BigInteger y = pt.y.multiply(zInv).mod(P);
        byte[] out = toLittleEndian32(y);
        if (x.testBit(0)) {
            out[31] |= (byte) 0x80;
        }
        return out;
    }

    static EdPoint decodePoint(byte[] enc) throws GeneralSecurityException {
        if (enc == null || enc.length != MSG_SIZE) {
            throw new GeneralSecurityException("Invalid Edwards25519 point length");
        }
        int sign = (enc[31] >>> 7) & 1;
        byte[] yBytes = enc.clone();
        yBytes[31] &= 0x7F;
        BigInteger y = fromLittleEndianUnsigned(yBytes);
        if (y.compareTo(P) >= 0) {
            throw new GeneralSecurityException("Edwards25519 y coordinate >= p");
        }
        BigInteger y2 = y.multiply(y).mod(P);
        BigInteger u = y2.subtract(BigInteger.ONE).mod(P);
        BigInteger v = D.multiply(y2).add(BigInteger.ONE).mod(P);
        BigInteger v3 = v.multiply(v).mod(P).multiply(v).mod(P);
        BigInteger v7 = v3.multiply(v3).mod(P).multiply(v).mod(P);
        BigInteger uv7 = u.multiply(v7).mod(P);
        BigInteger x = u.multiply(v3).mod(P).multiply(uv7.modPow(EXP_P5_8, P)).mod(P);

        BigInteger vx2 = v.multiply(x).mod(P).multiply(x).mod(P);
        if (!vx2.equals(u)) {
            x = x.multiply(SQRT_M1).mod(P);
            vx2 = v.multiply(x).mod(P).multiply(x).mod(P);
            if (!vx2.equals(u)) {
                throw new GeneralSecurityException("Point is not on Edwards25519 curve");
            }
        }
        if (x.signum() == 0 && sign == 1) {
            throw new GeneralSecurityException("Non-canonical Edwards25519 zero x");
        }
        if ((x.testBit(0) ? 1 : 0) != sign) {
            x = P.subtract(x).mod(P);
        }
        BigInteger t = x.multiply(y).mod(P);
        return new EdPoint(x, y, BigInteger.ONE, t);
    }

    private static boolean isIdentityBytes(byte[] enc) {
        if (enc == null || enc.length != 32) return true;
        if (enc[0] != 1) return false;
        for (int i = 1; i < 32; i++) {
            if (enc[i] != 0) return false;
        }
        return true;
    }

    private static BigInteger fromLittleEndianUnsigned(byte[] le) {
        byte[] be = new byte[le.length];
        for (int i = 0; i < le.length; i++) {
            be[i] = le[le.length - 1 - i];
        }
        try {
            return new BigInteger(1, be);
        } finally {
            wipe(be);
        }
    }

    private static byte[] toLittleEndian32(BigInteger v) {
        byte[] be = v.toByteArray();
        byte[] le = new byte[32];
        int srcEnd = be.length - 1;
        for (int i = 0; i < 32 && (srcEnd - i) >= 0; i++) {
            le[i] = be[srcEnd - i];
        }
        return le;
    }

    private static void updateWithLengthPrefix(MessageDigest md, byte[] data) {
        byte[] lenLe = new byte[8];
        putLongLE(lenLe, 0, data.length & 0xFFFFFFFFL);
        md.update(lenLe);
        md.update(data);
    }

    private static void putLongLE(byte[] buf, int off, long val) {
        buf[off] = (byte) (val & 0xFFL);
        buf[off + 1] = (byte) ((val >>> 8) & 0xFFL);
        buf[off + 2] = (byte) ((val >>> 16) & 0xFFL);
        buf[off + 3] = (byte) ((val >>> 24) & 0xFFL);
        buf[off + 4] = (byte) ((val >>> 32) & 0xFFL);
        buf[off + 5] = (byte) ((val >>> 40) & 0xFFL);
        buf[off + 6] = (byte) ((val >>> 48) & 0xFFL);
        buf[off + 7] = (byte) ((val >>> 56) & 0xFFL);
    }

    private static void readExact(InputStream in, byte[] dst, int off, int len) throws IOException {
        int got = 0;
        while (got < len) {
            int n = in.read(dst, off + got, len - got);
            if (n < 0) {
                throw new EOFException("ADB pairing EOF after " + got + "/" + len + " bytes");
            }
            got += n;
        }
    }

    private static byte[] hexToBytes(String hex) {
        int len = hex.length();
        byte[] out = new byte[len / 2];
        for (int i = 0; i < out.length; i++) {
            int hi = Character.digit(hex.charAt(i * 2), 16);
            int lo = Character.digit(hex.charAt(i * 2 + 1), 16);
            out[i] = (byte) ((hi << 4) | lo);
        }
        return out;
    }
}
