package local.mike.pixel3controller.core;

import javax.net.ssl.KeyManager;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLEngine;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509ExtendedKeyManager;
import javax.net.ssl.X509TrustManager;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.math.BigInteger;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyPair;
import java.security.Principal;
import java.security.PrivateKey;
import java.security.SecureRandom;
import java.security.Signature;
import java.security.cert.CertificateException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.TimeZone;

/**
 * Pure-Java ASN.1 DER X.509v3 self-signed certificate generator wrapping {@link AdbCrypto}'s
 * RSA-2048 keypair (SHA256withRSA), plus TLS 1.3 {@link SSLContext} builders for ADB Wireless
 * Debugging pairing and {@code A_STLS} connections.
 *
 * <p>Contains zero {@code android.*} imports so it runs identically on host JVM 11 and Android API 26+.
 */
public final class AdbX509Cert {
    // OID 1.2.840.113549.1.1.11 (sha256WithRSAEncryption)
    private static final byte[] OID_SHA256_WITH_RSA = new byte[]{
            0x06, 0x09,
            0x2A, (byte) 0x86, 0x48, (byte) 0x86, (byte) 0xF7, 0x0D, 0x01, 0x01, 0x0B
    };
    // OID 2.5.4.3 (commonName)
    private static final byte[] OID_CN = new byte[]{0x06, 0x03, 0x55, 0x04, 0x03};
    // OID 2.5.4.10 (organizationName)
    private static final byte[] OID_O = new byte[]{0x06, 0x03, 0x55, 0x04, 0x0A};
    // OID 2.5.29.19 (basicConstraints)
    private static final byte[] OID_BASIC_CONSTRAINTS = new byte[]{0x06, 0x03, 0x55, 0x1D, 0x13};
    // OID 2.5.29.15 (keyUsage)
    private static final byte[] OID_KEY_USAGE = new byte[]{0x06, 0x03, 0x55, 0x1D, 0x0F};

    private static final byte[] ASN1_NULL = new byte[]{0x05, 0x00};
    private static final byte[] ASN1_BOOL_TRUE = new byte[]{0x01, 0x01, (byte) 0xFF};

    private static final long ONE_DAY_MS = 24L * 60L * 60L * 1000L;
    private static final long TEN_YEARS_MS = 10L * 365L * ONE_DAY_MS;
    private static final String DEFAULT_CN = "Omni-Cute ADB";
    private static final String DEFAULT_ORG = "Omni-Cute";
    private static final String KEY_ALIAS = "adb-rsa";

    private AdbX509Cert() {}

    /**
     * Generates a DER-encoded self-signed X.509v3 certificate for the given {@link AdbCrypto} keypair.
     */
    public static byte[] generateSelfSignedDer(AdbCrypto crypto) throws GeneralSecurityException {
        if (crypto == null) {
            throw new IllegalArgumentException("crypto must not be null");
        }
        return generateSelfSignedDer(crypto.getKeyPair(), DEFAULT_CN, DEFAULT_ORG);
    }

    /**
     * Generates a DER-encoded self-signed X.509v3 certificate signed with {@code SHA256withRSA}.
     */
    public static byte[] generateSelfSignedDer(
            KeyPair keyPair,
            String commonName,
            String organization
    ) throws GeneralSecurityException {
        if (keyPair == null || keyPair.getPrivate() == null || keyPair.getPublic() == null) {
            throw new IllegalArgumentException("KeyPair must contain both public and private keys");
        }
        String cn = (commonName == null || commonName.trim().isEmpty()) ? DEFAULT_CN : commonName.trim();
        String org = (organization == null || organization.trim().isEmpty()) ? DEFAULT_ORG : organization.trim();

        long nowMs = System.currentTimeMillis();
        long notBeforeMs = nowMs - ONE_DAY_MS;
        long notAfterMs = nowMs + TEN_YEARS_MS;

        byte[] sigAlgId = derSequence(concat(OID_SHA256_WITH_RSA, ASN1_NULL));
        byte[] serialDer = derPositiveInteger(generatePositiveSerial());
        byte[] nameDer = buildDistinguishedName(cn, org);
        byte[] validityDer = derSequence(concat(derTime(notBeforeMs), derTime(notAfterMs)));
        byte[] spkiDer = keyPair.getPublic().getEncoded();
        if (spkiDer == null || spkiDer.length == 0) {
            throw new GeneralSecurityException("Public key does not provide X.509 SPKI encoding");
        }

        // [0] EXPLICIT INTEGER 2 (X.509 v3)
        byte[] versionField = derExplicitTag(0, derPositiveInteger(BigInteger.valueOf(2)));

        // Extensions: BasicConstraints (CA=TRUE, critical) + KeyUsage (digitalSignature | keyEncipherment | keyCertSign, critical)
        byte[] basicConstraintsVal = derSequence(ASN1_BOOL_TRUE);
        byte[] basicConstraintsExt = derSequence(concat(
                OID_BASIC_CONSTRAINTS,
                ASN1_BOOL_TRUE,
                derOctetString(basicConstraintsVal)
        ));

        // KeyUsage bit string: bit 0 (digitalSignature=0x80) | bit 2 (keyEncipherment=0x20) | bit 5 (keyCertSign=0x04) = 0xA4, 2 unused trailing bits
        byte[] keyUsageBits = new byte[]{0x03, 0x02, 0x02, (byte) 0xA4};
        byte[] keyUsageExt = derSequence(concat(
                OID_KEY_USAGE,
                ASN1_BOOL_TRUE,
                derOctetString(keyUsageBits)
        ));

        byte[] extensionsField = derExplicitTag(3, derSequence(concat(basicConstraintsExt, keyUsageExt)));

        byte[] tbsCert = derSequence(concat(
                versionField,
                serialDer,
                sigAlgId,
                nameDer,
                validityDer,
                nameDer,
                spkiDer,
                extensionsField
        ));

        Signature signer = Signature.getInstance("SHA256withRSA");
        signer.initSign(keyPair.getPrivate());
        signer.update(tbsCert);
        byte[] sigBytes = signer.sign();

        byte[] sigBitString = derBitString(sigBytes, 0);
        return derSequence(concat(tbsCert, sigAlgId, sigBitString));
    }

    /**
     * Generates, parses via {@link CertificateFactory}, and cryptographically verifies a self-signed
     * X.509v3 certificate wrapping {@code crypto}'s RSA-2048 keypair.
     */
    public static X509Certificate generateAndVerify(AdbCrypto crypto) throws GeneralSecurityException {
        if (crypto == null) {
            throw new IllegalArgumentException("crypto must not be null");
        }
        return generateAndVerify(crypto.getKeyPair(), DEFAULT_CN, DEFAULT_ORG);
    }

    public static X509Certificate generateAndVerify(
            KeyPair keyPair,
            String commonName,
            String organization
    ) throws GeneralSecurityException {
        byte[] der = generateSelfSignedDer(keyPair, commonName, organization);
        CertificateFactory cf = CertificateFactory.getInstance("X.509");
        X509Certificate cert = (X509Certificate) cf.generateCertificate(new ByteArrayInputStream(der));
        cert.verify(keyPair.getPublic());
        return cert;
    }

    /**
     * Creates a TLS 1.3 {@link SSLContext} initialized with {@code crypto}'s self-signed X.509v3
     * certificate/key and a self-signed peer trust manager suitable for ADB Wireless Debugging
     * (where peer authentication is enforced by SPAKE2 + TLS exporter during pairing and by
     * {@code adbd} RSA key authorization during {@code A_STLS}, while TLS 1.3 always verifies the
     * peer handshake signature).
     */
    public static SSLContext createAdbTls13Context(AdbCrypto crypto) throws GeneralSecurityException {
        X509Certificate cert = generateAndVerify(crypto);
        X509Certificate[] chain = new X509Certificate[]{cert};
        PrivateKey privateKey = crypto.getKeyPair().getPrivate();

        KeyManager km = new SingleCertKeyManager(KEY_ALIAS, chain, privateKey);
        TrustManager tm = new AdbSelfSignedTrustManager();

        SSLContext ctx;
        try {
            ctx = SSLContext.getInstance("TLSv1.3");
        } catch (GeneralSecurityException fallback) {
            ctx = SSLContext.getInstance("TLS");
        }
        ctx.init(new KeyManager[]{km}, new TrustManager[]{tm}, new SecureRandom());
        return ctx;
    }

    /**
     * Checks whether the current runtime supports TLS 1.3 (host JDK 11+ or Android API 29+).
     */
    public static boolean isTls13Available() {
        try {
            SSLContext ctx = SSLContext.getInstance("TLSv1.3");
            ctx.init(null, null, null);
            String[] supported = ctx.getSupportedSSLParameters().getProtocols();
            if (supported != null) {
                for (String proto : supported) {
                    if ("TLSv1.3".equals(proto)) {
                        return true;
                    }
                }
            }
            return false;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static BigInteger generatePositiveSerial() {
        byte[] raw = new byte[16];
        new SecureRandom().nextBytes(raw);
        raw[0] = (byte) ((raw[0] & 0x7F) | 0x40); // strictly positive, non-zero high byte
        return new BigInteger(1, raw);
    }

    private static byte[] buildDistinguishedName(String cn, String org) {
        byte[] cnRdn = derSet(derSequence(concat(OID_CN, derUtf8String(cn))));
        byte[] orgRdn = derSet(derSequence(concat(OID_O, derUtf8String(org))));
        return derSequence(concat(cnRdn, orgRdn));
    }

    private static byte[] derTime(long epochMs) {
        Date d = new Date(epochMs);
        SimpleDateFormat yearFmt = new SimpleDateFormat("yyyy", Locale.US);
        yearFmt.setTimeZone(TimeZone.getTimeZone("UTC"));
        int year = Integer.parseInt(yearFmt.format(d));
        if (year >= 1950 && year < 2050) {
            SimpleDateFormat utcFmt = new SimpleDateFormat("yyMMddHHmmss'Z'", Locale.US);
            utcFmt.setTimeZone(TimeZone.getTimeZone("UTC"));
            byte[] ascii = utcFmt.format(d).getBytes(StandardCharsets.US_ASCII);
            return derTag(0x17, ascii); // UTCTime
        } else {
            SimpleDateFormat genFmt = new SimpleDateFormat("yyyyMMddHHmmss'Z'", Locale.US);
            genFmt.setTimeZone(TimeZone.getTimeZone("UTC"));
            byte[] ascii = genFmt.format(d).getBytes(StandardCharsets.US_ASCII);
            return derTag(0x18, ascii); // GeneralizedTime
        }
    }

    private static byte[] derPositiveInteger(BigInteger val) {
        byte[] raw = val.toByteArray(); // BigInteger.toByteArray() already prepends 0x00 if MSB is 1
        return derTag(0x02, raw);
    }

    private static byte[] derUtf8String(String s) {
        return derTag(0x0C, s.getBytes(StandardCharsets.UTF_8));
    }

    private static byte[] derOctetString(byte[] data) {
        return derTag(0x04, data);
    }

    private static byte[] derBitString(byte[] data, int unusedBits) {
        byte[] content = new byte[1 + data.length];
        content[0] = (byte) (unusedBits & 0x07);
        System.arraycopy(data, 0, content, 1, data.length);
        return derTag(0x03, content);
    }

    private static byte[] derSequence(byte[] content) {
        return derTag(0x30, content);
    }

    private static byte[] derSet(byte[] content) {
        return derTag(0x31, content);
    }

    private static byte[] derExplicitTag(int tagNum, byte[] content) {
        return derTag(0xA0 | (tagNum & 0x1F), content);
    }

    private static byte[] derTag(int tag, byte[] content) {
        int len = content.length;
        ByteArrayOutputStream bos = new ByteArrayOutputStream(len + 6);
        bos.write(tag);
        if (len < 0x80) {
            bos.write(len);
        } else if (len <= 0xFF) {
            bos.write(0x81);
            bos.write(len);
        } else if (len <= 0xFFFF) {
            bos.write(0x82);
            bos.write((len >>> 8) & 0xFF);
            bos.write(len & 0xFF);
        } else if (len <= 0xFFFFFF) {
            bos.write(0x83);
            bos.write((len >>> 16) & 0xFF);
            bos.write((len >>> 8) & 0xFF);
            bos.write(len & 0xFF);
        } else {
            bos.write(0x84);
            bos.write((len >>> 24) & 0xFF);
            bos.write((len >>> 16) & 0xFF);
            bos.write((len >>> 8) & 0xFF);
            bos.write(len & 0xFF);
        }
        try {
            bos.write(content);
        } catch (IOException impossible) {
            throw new IllegalStateException(impossible);
        }
        return bos.toByteArray();
    }

    private static byte[] concat(byte[]... parts) {
        int total = 0;
        for (byte[] p : parts) total += p.length;
        byte[] out = new byte[total];
        int off = 0;
        for (byte[] p : parts) {
            System.arraycopy(p, 0, out, off, p.length);
            off += p.length;
        }
        return out;
    }

    private static final class SingleCertKeyManager extends X509ExtendedKeyManager {
        private final String alias;
        private final X509Certificate[] chain;
        private final PrivateKey privateKey;

        SingleCertKeyManager(String alias, X509Certificate[] chain, PrivateKey privateKey) {
            this.alias = alias;
            this.chain = chain;
            this.privateKey = privateKey;
        }

        @Override
        public String[] getClientAliases(String keyType, Principal[] issuers) {
            return new String[]{alias};
        }

        @Override
        public String chooseClientAlias(String[] keyType, Principal[] issuers, Socket socket) {
            return alias;
        }

        @Override
        public String chooseEngineClientAlias(String[] keyType, Principal[] issuers, SSLEngine engine) {
            return alias;
        }

        @Override
        public String[] getServerAliases(String keyType, Principal[] issuers) {
            return new String[]{alias};
        }

        @Override
        public String chooseServerAlias(String keyType, Principal[] issuers, Socket socket) {
            return alias;
        }

        @Override
        public String chooseEngineServerAlias(String keyType, Principal[] issuers, SSLEngine engine) {
            return alias;
        }

        @Override
        public X509Certificate[] getCertificateChain(String alias) {
            return this.alias.equals(alias) ? chain.clone() : null;
        }

        @Override
        public PrivateKey getPrivateKey(String alias) {
            return this.alias.equals(alias) ? privateKey : null;
        }
    }

    /**
     * Accepts ADB peer self-signed X.509 certificates while still validating basic certificate
     * structure. TLS 1.3 handshake signature verification ({@code CertificateVerify}) is always
     * enforced independently by the JDK/Conscrypt TLS 1.3 engine.
     */
    private static final class AdbSelfSignedTrustManager implements X509TrustManager {
        @Override
        public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
            if (chain == null || chain.length == 0 || chain[0] == null || chain[0].getPublicKey() == null) {
                throw new CertificateException("Empty ADB client certificate chain");
            }
        }

        @Override
        public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
            if (chain == null || chain.length == 0 || chain[0] == null || chain[0].getPublicKey() == null) {
                throw new CertificateException("Empty ADB server certificate chain");
            }
        }

        @Override
        public X509Certificate[] getAcceptedIssuers() {
            return new X509Certificate[0];
        }
    }
}
