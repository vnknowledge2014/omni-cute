use base64::Engine;
use num_bigint_dig::{BigUint, ModInverse};
use rand::rngs::OsRng;
use ring::rand::SystemRandom;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Sign, RsaPrivateKey, RsaPublicKey};
use sha1::{Digest, Sha1};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub const ADB_RSA_MODULUS_BYTES: usize = 256;
pub const ADB_RSA_MODULUS_WORDS: usize = 64;
pub const ADB_PUBKEY_STRUCT_BYTES: usize = 524;

#[derive(Clone)]
pub struct AdbCrypto {
    private_key: RsaPrivateKey,
    public_key: RsaPublicKey,
}

impl AdbCrypto {
    pub fn generate_ephemeral() -> Result<Self, String> {
        let priv_key =
            RsaPrivateKey::new(&mut OsRng, 2048).map_err(|e| format!("RSA keygen failed: {e}"))?;
        let pub_key = RsaPublicKey::from(&priv_key);
        Ok(Self {
            private_key: priv_key,
            public_key: pub_key,
        })
    }

    pub fn load_default_or_create() -> Result<(Self, PathBuf), String> {
        if let Some(home) = dirs::home_dir() {
            let mac_adbkey = home.join(".android").join("adbkey");
            if mac_adbkey.exists() {
                if let Ok(crypto) = Self::load_from_pem_file(&mac_adbkey) {
                    return Ok((crypto, mac_adbkey));
                }
            }
        }

        let cfg_dir = dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
            .join("pixel-mirror");
        let _ = fs::create_dir_all(&cfg_dir);
        let key_path = cfg_dir.join("adbkey");
        if key_path.exists() {
            if let Ok(crypto) = Self::load_from_pem_file(&key_path) {
                return Ok((crypto, key_path));
            }
        }
        let crypto = Self::generate_ephemeral()?;
        crypto.save_to_pem_file(&key_path)?;
        Ok((crypto, key_path))
    }

    pub fn load_or_create_in_dir(dir: &Path) -> Result<Self, String> {
        let _ = fs::create_dir_all(dir);
        let path = dir.join("adbkey");
        if path.exists() {
            return Self::load_from_pem_file(&path);
        }
        let crypto = Self::generate_ephemeral()?;
        crypto.save_to_pem_file(&path)?;
        Ok(crypto)
    }

    pub fn load_from_pem_file(path: &Path) -> Result<Self, String> {
        let pem = fs::read_to_string(path).map_err(|e| format!("Read adbkey {}: {e}", path.display()))?;
        let priv_key = RsaPrivateKey::from_pkcs8_pem(&pem)
            .or_else(|_| RsaPrivateKey::from_pkcs1_pem(&pem))
            .map_err(|e| format!("Parse adbkey PEM {}: {e}", path.display()))?;
        let pub_key = RsaPublicKey::from(&priv_key);
        Ok(Self {
            private_key: priv_key,
            public_key: pub_key,
        })
    }

    pub fn save_to_pem_file(&self, path: &Path) -> Result<(), String> {
        let doc = self
            .private_key
            .to_pkcs8_pem(LineEnding::LF)
            .or_else(|_| self.private_key.to_pkcs1_pem(LineEnding::LF))
            .map_err(|e| format!("Encode adbkey PEM failed: {e}"))?;
        fs::write(path, doc.as_bytes()).map_err(|e| format!("Write {}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn public_key(&self) -> &RsaPublicKey {
        &self.public_key
    }

    /// Sign the 20-byte ADB AUTH_TOKEN directly with PKCS#1 v1.5 + SHA-1 DigestInfo.
    pub fn sign_token(&self, token_digest: &[u8]) -> Result<Vec<u8>, String> {
        self.private_key
            .sign(Pkcs1v15Sign::new::<Sha1>(), token_digest)
            .map_err(|e| format!("RSA token sign failed: {e}"))
    }

    /// Encodes the 524-byte AOSP RSAPublicKey struct (little-endian Montgomery form).
    pub fn encode_adb_public_key_struct(&self) -> Result<[u8; ADB_PUBKEY_STRUCT_BYTES], io::Error> {
        let n_bytes = self.public_key.n().to_bytes_be();
        let e_bytes = self.public_key.e().to_bytes_be();
        let n = BigUint::from_bytes_be(&n_bytes);
        let r32 = BigUint::from(1u64) << 32;
        let n0 = &n % &r32;
        let n0_inv_mod = n0
            .clone()
            .mod_inverse(&r32)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "RSA modulus not invertible mod 2^32"))?;
        let n0_inv_pos = n0_inv_mod.to_biguint().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Negative mod_inverse")
        })?;
        // We need n0 * n0inv === -1 (mod 2^32) -> n0inv = (2^32 - n0_inv_pos) mod 2^32
        let n0inv_big = (&r32 - (n0_inv_pos % &r32)) % &r32;
        let n0inv = to_le_limbs_64(&n0inv_big)[0];

        // R^2 mod N where R = 2^2048
        let r_sq = (BigUint::from(1u64) << 4096) % &n;

        let n_limbs = to_le_limbs_64(&n);
        let rr_limbs = to_le_limbs_64(&r_sq);

        let e_big = BigUint::from_bytes_be(&e_bytes);
        let e_u32 = to_le_limbs_64(&e_big)[0];

        let mut out = [0u8; ADB_PUBKEY_STRUCT_BYTES];
        out[0..4].copy_from_slice(&(ADB_RSA_MODULUS_WORDS as u32).to_le_bytes());
        out[4..8].copy_from_slice(&n0inv.to_le_bytes());
        for i in 0..ADB_RSA_MODULUS_WORDS {
            let off = 8 + i * 4;
            out[off..off + 4].copy_from_slice(&n_limbs[i].to_le_bytes());
        }
        for i in 0..ADB_RSA_MODULUS_WORDS {
            let off = 8 + ADB_RSA_MODULUS_BYTES + i * 4;
            out[off..off + 4].copy_from_slice(&rr_limbs[i].to_le_bytes());
        }
        out[520..524].copy_from_slice(&e_u32.to_le_bytes());
        Ok(out)
    }

    pub fn encode_adb_public_key_payload(&self, user_host: &str) -> Result<Vec<u8>, io::Error> {
        let raw = self.encode_adb_public_key_struct()?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        let label = if user_host.is_empty() {
            "pixel-mirror"
        } else {
            user_host
        };
        let s = format!("{b64} {label}\0");
        Ok(s.as_bytes().to_vec())
    }

    /// Exports the RSA private key in unencrypted PKCS#8 DER format.
    pub fn export_pkcs8_der(&self) -> Result<Zeroizing<Vec<u8>>, String> {
        let doc = self
            .private_key
            .to_pkcs8_der()
            .map_err(|e| format!("Encode PKCS#8 DER failed: {e}"))?;
        Ok(Zeroizing::new(doc.as_bytes().to_vec()))
    }

    /// Generates a self-signed X.509v3 certificate (DER) wrapping this RSA-2048 key and
    /// signed with RSASSA-PKCS1-v1_5 + SHA-256, matching AOSP `adbd` (`x509_generator.cpp`),
    /// returning `(cert_der, Zeroizing<pkcs8_der>)` for `rustls` mutual TLS 1.3.
    pub fn generate_self_signed_x509_der(
        &self,
    ) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_700_000_000);
        self.generate_self_signed_x509_der_at(now)
    }

    /// Generates a self-signed X.509v3 certificate anchored at a specific UNIX timestamp (UTC).
    pub fn generate_self_signed_x509_der_at(
        &self,
        now_unix_secs: u64,
    ) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), String> {
        const CERT_LIFETIME_SECS: u64 = 10 * 365 * 24 * 60 * 60;
        const CLOCK_SKEW_MARGIN_SECS: u64 = 300;

        let pkcs8_der = self.export_pkcs8_der()?;
        let signing_key = RsaKeyPair::from_pkcs8(&pkcs8_der)
            .map_err(|e| format!("Load PKCS#8 key into ring failed: {e}"))?;

        // Build SubjectPublicKeyInfo (RSAPublicKey DER + SHA-1 SKI).
        let n_be = self.public_key.n().to_bytes_be();
        let e_be = self.public_key.e().to_bytes_be();
        let mut rsa_pub_body = Vec::with_capacity(n_be.len() + e_be.len() + 16);
        der_push_unsigned_int(&mut rsa_pub_body, &n_be);
        der_push_unsigned_int(&mut rsa_pub_body, &e_be);
        let rsa_pub_der = der_tlv(0x30, &rsa_pub_body);

        let ski_digest = Sha1::digest(&rsa_pub_der);

        // AlgorithmIdentifier: rsaEncryption (1.2.840.113549.1.1.1) + NULL
        let rsa_alg_id = der_alg_id(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01]);
        // AlgorithmIdentifier: sha256WithRSAEncryption (1.2.840.113549.1.1.11) + NULL
        let sha256_rsa_alg_id =
            der_alg_id(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b]);

        let mut spki_body = Vec::with_capacity(rsa_alg_id.len() + rsa_pub_der.len() + 8);
        spki_body.extend_from_slice(&rsa_alg_id);
        der_push_bit_string(&mut spki_body, 0, &rsa_pub_der);
        let spki = der_tlv(0x30, &spki_body);

        // Subject / Issuer DN matching AOSP x509_generator.cpp: C=US, O=Android, CN=Adb
        let dn = der_build_adb_dn();

        // Validity: [now - 5m, now + 10y]
        let not_before = der_encode_utc_or_generalized_time(
            now_unix_secs.saturating_sub(CLOCK_SKEW_MARGIN_SECS),
        );
        let not_after = der_encode_utc_or_generalized_time(
            now_unix_secs.saturating_add(CERT_LIFETIME_SECS),
        );
        let mut validity_body = Vec::with_capacity(not_before.len() + not_after.len());
        validity_body.extend_from_slice(&not_before);
        validity_body.extend_from_slice(&not_after);
        let validity = der_tlv(0x30, &validity_body);

        // Extensions matching AOSP x509_generator.cpp:
        //   1. basicConstraints: critical, CA:TRUE
        //   2. keyUsage: critical, keyCertSign, cRLSign, digitalSignature
        //   3. subjectKeyIdentifier: hash (SHA-1 of RSAPublicKey BIT STRING content)
        let ext_basic_constraints = {
            let bc_val = der_tlv(0x30, &[0x01, 0x01, 0xff]); // SEQUENCE { BOOLEAN TRUE }
            der_extension(&[0x55, 0x1d, 0x13], true, &bc_val)
        };
        let ext_key_usage = {
            // RFC 5280 KeyUsage bits:
            // bit 0 = digitalSignature (0x80), bit 5 = keyCertSign (0x04), bit 6 = cRLSign (0x02)
            // => 0x86 with 1 unused trailing bit
            let ku_val = der_tlv(0x03, &[0x01, 0x86]);
            der_extension(&[0x55, 0x1d, 0x0f], true, &ku_val)
        };
        let ext_ski = {
            let ski_val = der_tlv(0x04, &ski_digest);
            der_extension(&[0x55, 0x1d, 0x0e], false, &ski_val)
        };
        let mut exts_seq_body = Vec::with_capacity(
            ext_basic_constraints.len() + ext_key_usage.len() + ext_ski.len(),
        );
        exts_seq_body.extend_from_slice(&ext_basic_constraints);
        exts_seq_body.extend_from_slice(&ext_key_usage);
        exts_seq_body.extend_from_slice(&ext_ski);
        let exts_seq = der_tlv(0x30, &exts_seq_body);
        let exts_tagged = der_tlv(0xa3, &exts_seq); // [3] EXPLICIT

        // TBSCertificate
        let mut tbs_body = Vec::with_capacity(spki.len() + 256);
        // version: [0] EXPLICIT INTEGER 2 (X.509 v3)
        tbs_body.extend_from_slice(&der_tlv(0xa0, &der_tlv(0x02, &[0x02])));
        // serialNumber: INTEGER 1 (matches AOSP x509_generator.cpp)
        tbs_body.extend_from_slice(&der_tlv(0x02, &[0x01]));
        // signature: sha256WithRSAEncryption
        tbs_body.extend_from_slice(&sha256_rsa_alg_id);
        // issuer
        tbs_body.extend_from_slice(&dn);
        // validity
        tbs_body.extend_from_slice(&validity);
        // subject
        tbs_body.extend_from_slice(&dn);
        // subjectPublicKeyInfo
        tbs_body.extend_from_slice(&spki);
        // extensions [3]
        tbs_body.extend_from_slice(&exts_tagged);
        let tbs_der = der_tlv(0x30, &tbs_body);

        // Sign TBSCertificate with RSASSA-PKCS1-v1_5 + SHA-256
        let rng = SystemRandom::new();
        let mut sig = vec![0u8; signing_key.public().modulus_len()];
        signing_key
            .sign(&RSA_PKCS1_SHA256, &rng, &tbs_der, &mut sig)
            .map_err(|_| "RSA-SHA256 X.509 signing failed".to_string())?;

        // Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue }
        let mut cert_body =
            Vec::with_capacity(tbs_der.len() + sha256_rsa_alg_id.len() + sig.len() + 16);
        cert_body.extend_from_slice(&tbs_der);
        cert_body.extend_from_slice(&sha256_rsa_alg_id);
        der_push_bit_string(&mut cert_body, 0, &sig);
        let cert_der = der_tlv(0x30, &cert_body);

        Ok((cert_der, pkcs8_der))
    }
}

fn der_push_len(out: &mut Vec<u8>, len: usize) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xff {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xffff {
        out.push(0x82);
        out.push((len >> 8) as u8);
        out.push((len & 0xff) as u8);
    } else if len <= 0xff_ffff {
        out.push(0x83);
        out.push((len >> 16) as u8);
        out.push(((len >> 8) & 0xff) as u8);
        out.push((len & 0xff) as u8);
    } else {
        out.push(0x84);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 5 + content.len());
    out.push(tag);
    der_push_len(&mut out, content.len());
    out.extend_from_slice(content);
    out
}

fn der_push_unsigned_int(out: &mut Vec<u8>, be_bytes: &[u8]) {
    let first_nonzero = be_bytes.iter().position(|&b| b != 0);
    let trimmed = match first_nonzero {
        Some(idx) => &be_bytes[idx..],
        None => &[0u8],
    };
    let needs_pad = (trimmed[0] & 0x80) != 0;
    let total_len = trimmed.len() + usize::from(needs_pad);
    out.push(0x02);
    der_push_len(out, total_len);
    if needs_pad {
        out.push(0x00);
    }
    out.extend_from_slice(trimmed);
}

fn der_push_bit_string(out: &mut Vec<u8>, unused_bits: u8, data: &[u8]) {
    out.push(0x03);
    der_push_len(out, 1 + data.len());
    out.push(unused_bits);
    out.extend_from_slice(data);
}

fn der_alg_id(oid_body: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(oid_body.len() + 4);
    body.extend_from_slice(&der_tlv(0x06, oid_body));
    body.extend_from_slice(&[0x05, 0x00]); // ASN.1 NULL
    der_tlv(0x30, &body)
}

fn der_rdn(oid_body: &[u8], value: &str) -> Vec<u8> {
    let mut atv_body = Vec::with_capacity(oid_body.len() + value.len() + 6);
    atv_body.extend_from_slice(&der_tlv(0x06, oid_body));
    atv_body.extend_from_slice(&der_tlv(0x13, value.as_bytes())); // PrintableString
    let atv = der_tlv(0x30, &atv_body);
    der_tlv(0x31, &atv) // SET
}

fn der_build_adb_dn() -> Vec<u8> {
    let c = der_rdn(&[0x55, 0x04, 0x06], "US");
    let o = der_rdn(&[0x55, 0x04, 0x0a], "Android");
    let cn = der_rdn(&[0x55, 0x04, 0x03], "Adb");
    let mut body = Vec::with_capacity(c.len() + o.len() + cn.len());
    body.extend_from_slice(&c);
    body.extend_from_slice(&o);
    body.extend_from_slice(&cn);
    der_tlv(0x30, &body)
}

fn der_extension(oid_body: &[u8], critical: bool, extn_value: &[u8]) -> Vec<u8> {
    let oid = der_tlv(0x06, oid_body);
    let val = der_tlv(0x04, extn_value); // OCTET STRING
    let mut body = Vec::with_capacity(oid.len() + val.len() + 3);
    body.extend_from_slice(&oid);
    if critical {
        body.extend_from_slice(&[0x01, 0x01, 0xff]); // BOOLEAN TRUE
    }
    body.extend_from_slice(&val);
    der_tlv(0x30, &body)
}

/// Howard Hinnant's exact civil-from-days algorithm (UTC, proleptic Gregorian calendar).
fn unix_secs_to_utc(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = (secs % 86_400) as u32;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32, hour, minute, second)
}

fn der_encode_utc_or_generalized_time(unix_secs: u64) -> Vec<u8> {
    let (year, month, day, hour, minute, second) = unix_secs_to_utc(unix_secs);
    if (1950..=2049).contains(&year) {
        let s = format!(
            "{:02}{:02}{:02}{:02}{:02}{:02}Z",
            year % 100,
            month,
            day,
            hour,
            minute,
            second
        );
        der_tlv(0x17, s.as_bytes()) // UTCTime
    } else {
        let s = format!(
            "{:04}{:02}{:02}{:02}{:02}{:02}Z",
            year, month, day, hour, minute, second
        );
        der_tlv(0x18, s.as_bytes()) // GeneralizedTime
    }
}

fn to_le_limbs_64(val: &BigUint) -> [u32; ADB_RSA_MODULUS_WORDS] {
    let mut limbs = [0u32; ADB_RSA_MODULUS_WORDS];
    let bytes = val.to_bytes_le();
    for (i, chunk) in bytes.chunks(4).enumerate().take(ADB_RSA_MODULUS_WORDS) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        limbs[i] = u32::from_le_bytes(word);
    }
    limbs
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs1v15::VerifyingKey;
    use rsa::signature::hazmat::PrehashVerifier;

    #[test]
    fn adb_crypto_persistence_struct_and_signature() {
        let tmp = std::env::temp_dir().join(format!("pixel-crypto-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let c1 = AdbCrypto::load_or_create_in_dir(&tmp).unwrap();
        let c2 = AdbCrypto::load_or_create_in_dir(&tmp).unwrap();
        assert_eq!(c1.public_key().n(), c2.public_key().n());

        let st = c1.encode_adb_public_key_struct().unwrap();
        assert_eq!(st.len(), 524);
        assert_eq!(u32::from_le_bytes(st[0..4].try_into().unwrap()), 64);

        let n0inv = u32::from_le_bytes(st[4..8].try_into().unwrap()) as u64;
        let n0 = u32::from_le_bytes(st[8..12].try_into().unwrap()) as u64;
        assert_eq!((n0 * n0inv) & 0xFFFF_FFFF, 0xFFFF_FFFF);
        assert_eq!(u32::from_le_bytes(st[520..524].try_into().unwrap()), 65537);

        let payload = c1.encode_adb_public_key_payload("pixel-mirror").unwrap();
        assert!(payload.ends_with(b" pixel-mirror\0"));

        let mut token = [0u8; 20];
        for (i, b) in token.iter_mut().enumerate() {
            *b = ((i * 7 + 3) & 0xFF) as u8;
        }
        let sig_bytes = c1.sign_token(&token).unwrap();
        assert_eq!(sig_bytes.len(), 256);

        let vk = VerifyingKey::<Sha1>::new(c1.public_key().clone());
        let sig = rsa::pkcs1v15::Signature::try_from(sig_bytes.as_slice()).unwrap();
        vk.verify_prehash(&token, &sig).unwrap();

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn utc_conversion_known_dates_and_leap_year() {
        assert_eq!(unix_secs_to_utc(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(unix_secs_to_utc(1_700_000_000), (2023, 11, 14, 22, 13, 20));
        // 2024-02-29 12:34:56 UTC
        assert_eq!(unix_secs_to_utc(1_709_210_096), (2024, 2, 29, 12, 34, 56));
        // 2055-01-01 00:00:00 UTC -> GeneralizedTime
        let gt = der_encode_utc_or_generalized_time(2_682_374_400);
        assert_eq!(gt[0], 0x18);
        assert_eq!(&gt[2..], b"20550101000000Z");
    }

    #[test]
    fn self_signed_x509_der_parses_and_verifies() {
        use ring::signature::{UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
        use x509_parser::extensions::ParsedExtension;
        use x509_parser::prelude::*;

        let crypto = AdbCrypto::generate_ephemeral().unwrap();
        let (cert_der, pkcs8_der) = crypto.generate_self_signed_x509_der().unwrap();
        assert!(!cert_der.is_empty());
        assert!(!pkcs8_der.is_empty());

        // Verify ring accepts the PKCS#8 private key (same check rustls performs).
        let kp = RsaKeyPair::from_pkcs8(&pkcs8_der).unwrap();
        assert_eq!(kp.public().modulus_len(), 256);

        // Parse DER certificate with x509-parser.
        let (rem, cert) = parse_x509_certificate(&cert_der).unwrap();
        assert!(rem.is_empty(), "Trailing DER bytes: {}", rem.len());
        assert_eq!(cert.version(), X509Version::V3);
        assert_eq!(cert.raw_serial(), &[1u8]);
        assert_eq!(cert.subject(), cert.issuer());
        assert!(cert.subject().to_string().contains("C=US"));
        assert!(cert.subject().to_string().contains("O=Android"));
        assert!(cert.subject().to_string().contains("CN=Adb"));
        assert!(cert.validity().is_valid());

        // Verify extensions match AOSP x509_generator.cpp.
        let mut saw_bc = false;
        let mut saw_ku = false;
        let mut saw_ski = false;
        for ext in cert.extensions() {
            match ext.parsed_extension() {
                ParsedExtension::BasicConstraints(bc) => {
                    assert!(ext.critical);
                    assert!(bc.ca);
                    saw_bc = true;
                }
                ParsedExtension::KeyUsage(ku) => {
                    assert!(ext.critical);
                    assert!(ku.digital_signature());
                    assert!(ku.key_cert_sign());
                    assert!(ku.crl_sign());
                    saw_ku = true;
                }
                ParsedExtension::SubjectKeyIdentifier(ski) => {
                    assert!(!ext.critical);
                    assert_eq!(ski.0.len(), 20);
                    saw_ski = true;
                }
                _ => {}
            }
        }
        assert!(saw_bc && saw_ku && saw_ski);

        // Cryptographically verify the self-signature over tbsCertificate with ring!
        let pub_key_der = cert.public_key().subject_public_key.data.as_ref();
        let verifier = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, pub_key_der);
        verifier
            .verify(
                cert.tbs_certificate.as_ref(),
                cert.signature_value.data.as_ref(),
            )
            .expect("X.509 self-signature must verify cleanly");
    }
}
