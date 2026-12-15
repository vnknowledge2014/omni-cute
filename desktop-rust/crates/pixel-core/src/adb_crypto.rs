use base64::Engine;
use num_bigint_dig::{BigUint, ModInverse};
use rand::rngs::OsRng;
use rsa::pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey};
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Sign, RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
}
