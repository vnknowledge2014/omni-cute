//! Stage 1 & Stage 2 ADB Multiplexer Classifier, BLAKE3 Signed Session Auth,
//! L1-Cache-Resident Rotating Bloom Filter, Kernel PeerPID Inspection, and
//! Pluggable GraphProtocol (`GAP`) Policy Hook.
//!
//! Security boundaries:
//! - [`RotatingBloomFilter`] (~4 KiB: 2 generations x 2 KiB = 16,384 bits each,
//!   4 BLAKE3 probes, zero heap allocations on hot path) is used ONLY for:
//!   1. Anti-replay protection on signed `host:omni-hello` nonces (60s window).
//!   2. O(1) sensitive ADB command/path/package pre-filtering ahead of full Cedar policy.
//!   3. `sync` dedup hints.
//!   It is NEVER used for source classification or authentication.
//! - Source classification ([`ClientLane`]) is 100% deterministic (0% false positive):
//!   authenticated via constant-time BLAKE3 keyed MAC (`host:omni-hello:...`) backed by
//!   an OS CSPRNG 32-byte key stored at `~/.omni-cute/adb-session.key` (`0o600`, strict
//!   symlink rejection + `O_NOFOLLOW`, zeroized on drop) plus kernel PeerPID on UDS.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// Bits per generation in [`RotatingBloomFilter`]: 16,384 bits = 2,048 bytes (2 KiB).
pub const BLOOM_BITS_PER_GEN: usize = 16_384;
/// Number of `u64` words per generation (`256 * 8 = 2,048` bytes).
pub const BLOOM_WORDS_PER_GEN: usize = BLOOM_BITS_PER_GEN / 64;
/// Bitmask for indexing into 16,384 bits (`2^14 - 1`).
const BLOOM_BIT_MASK: u64 = (BLOOM_BITS_PER_GEN as u64) - 1;
/// Number of independent hash probes derived per BLAKE3 evaluation.
pub const BLOOM_HASH_PROBES: usize = 4;
/// Default generation rotation interval (30 seconds => 60-second two-generation sliding window).
pub const DEFAULT_BLOOM_ROTATION_SECS: u64 = 30;

/// Maximum allowed clock skew for signed `host:omni-hello` timestamps (`±30s`).
pub const MAX_HELLO_TIMESTAMP_SKEW_MS: u64 = 30_000;
/// Length of the local session key in bytes (256-bit).
pub const SESSION_KEY_LEN: usize = 32;
/// Length of generated `omni-hello` nonces in bytes (128-bit = 32 hex chars).
pub const HELLO_NONCE_BYTES: usize = 16;
/// Maximum `app_id` length accepted in `host:omni-hello`.
pub const MAX_APP_ID_LEN: usize = 64;
/// Domain separation prefix for BLAKE3 keyed handshake MACs.
pub const OMNI_HELLO_MAC_DOMAIN: &[u8] = b"omni-adb-v1|";

const NONCE_BLOOM_DOMAIN: &[u8] = b"omni-bloom-nonce-v1|";
const PREFILTER_BLOOM_DOMAIN: &[u8] = b"omni-bloom-prefilter-v1|";
const SYNC_BLOOM_DOMAIN: &[u8] = b"omni-bloom-sync-v1|";
const AUDIT_GENESIS_DOMAIN: &[u8] = b"omni-adb-audit-genesis-v1";

/// Built-in sensitive ADB command verbs, filesystem paths, and package keywords
/// seeded into [`RotatingBloomFilter`] on creation and every generation rotation
/// to preserve the **0% false-negative invariant** on the O(1) pre-filter path.
pub const SENSITIVE_ADB_PREFILTER_TOKENS: &[&str] = &[
    // Privileged / mutating shell commands
    "pm",
    "install",
    "uninstall",
    "reboot",
    "recovery",
    "bootloader",
    "su",
    "root",
    "remount",
    "verity",
    "disable-verity",
    "enable-verity",
    "settings",
    "locksettings",
    "dpm",
    "device_policy",
    "am",
    "force-stop",
    "kill",
    "monkey",
    "input",
    "rm",
    "dd",
    "chmod",
    "chown",
    "mount",
    "umount",
    "setprop",
    "sqlite3",
    "content",
    "screencap",
    "screenrecord",
    "backup",
    "restore",
    "sideload",
    "tcpip",
    "usb",
    "send",
    "recv",
    "push",
    "pull",
    "forward",
    "reverse",
    "svc",
    "wm",
    "cmd",
    // Sensitive paths
    "/data/data",
    "/data/system",
    "/data/local/tmp",
    "/system",
    "/vendor",
    "/sdcard",
    "adb_keys",
    // Sensitive app / financial / credential markers
    "com.android.vending",
    "com.android.settings",
    "bank",
    "wallet",
    "pay",
    "keychain",
    "keystore",
    "password",
    "credential",
    "token",
];

/// Sensitive path prefixes checked directly against ADB service arguments.
const SENSITIVE_PATH_PREFIXES: &[&str] = &[
    "/data/data",
    "/data/system",
    "/data/local/tmp",
    "/system",
    "/vendor",
    "/sdcard",
];

/// Telemetry snapshot for [`RotatingBloomFilter`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BloomStats {
    pub checks: u64,
    pub prefilter_hits: u64,
    pub replay_rejects: u64,
    pub rotations: u64,
    pub generation: u64,
}

/// Fixed-size, L1-cache-resident two-generation rotating Bloom filter (~4 KiB bitmap:
/// 2 x 2,048 bytes = 16,384 bits per generation, 4 BLAKE3 hash probes per lookup).
///
/// Zero heap allocations occur on hot lookup/insert paths (`accept_nonce`,
/// `check_prefilter_service`, `check_prefilter_token`, `check_and_insert_sync_hint`).
#[derive(Debug, Clone)]
pub struct RotatingBloomFilter {
    /// Active generation bitmap (2,048 bytes).
    current: [u64; BLOOM_WORDS_PER_GEN],
    /// Previous generation bitmap (2,048 bytes) providing a 2x rotation sliding window.
    previous: [u64; BLOOM_WORDS_PER_GEN],
    rotation_interval: Duration,
    last_rotation: Instant,
    stats: BloomStats,
    /// Optional operator-registered extra pre-filter tokens re-seeded across rotations.
    custom_prefilter_tokens: Vec<String>,
}

impl Default for RotatingBloomFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl RotatingBloomFilter {
    /// Creates a new [`RotatingBloomFilter`] with the default 30-second rotation interval
    /// (60-second sliding window) and pre-seeded sensitive ADB pre-filter tokens.
    #[must_use]
    pub fn new() -> Self {
        Self::with_rotation_interval(Duration::from_secs(DEFAULT_BLOOM_ROTATION_SECS))
    }

    /// Creates a new [`RotatingBloomFilter`] with a custom rotation interval.
    #[must_use]
    pub fn with_rotation_interval(interval: Duration) -> Self {
        let effective = if interval.is_zero() {
            Duration::from_millis(1)
        } else {
            interval
        };
        let mut filter = Self {
            current: [0u64; BLOOM_WORDS_PER_GEN],
            previous: [0u64; BLOOM_WORDS_PER_GEN],
            rotation_interval: effective,
            last_rotation: Instant::now(),
            stats: BloomStats::default(),
            custom_prefilter_tokens: Vec::new(),
        };
        filter.seed_prefilter_into_current();
        filter
    }

    /// Size of the two hot bitmaps in bytes (guaranteed 4,096 bytes = 4 KiB).
    #[must_use]
    pub const fn bitmap_bytes() -> usize {
        std::mem::size_of::<[u64; BLOOM_WORDS_PER_GEN]>() * 2
    }

    /// Returns a point-in-time [`BloomStats`] snapshot.
    #[must_use]
    pub const fn stats(&self) -> BloomStats {
        self.stats
    }

    /// Rotates if `self.rotation_interval` has elapsed since the previous rotation.
    pub fn maybe_rotate(&mut self) {
        self.maybe_rotate_at(Instant::now());
    }

    /// Deterministic clock-injected rotation helper (useful for unit tests).
    pub fn maybe_rotate_at(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_rotation);
        if elapsed < self.rotation_interval {
            return;
        }
        let interval_ns = self.rotation_interval.as_nanos().max(1);
        let steps = (elapsed.as_nanos() / interval_ns).max(1);
        if steps >= 2 {
            // Both generations expired; wipe both before re-seeding prefilter tokens.
            self.previous = [0u64; BLOOM_WORDS_PER_GEN];
            self.current = [0u64; BLOOM_WORDS_PER_GEN];
            let step_u64 = u64::try_from(steps).unwrap_or(u64::MAX);
            self.stats.rotations = self.stats.rotations.saturating_add(step_u64);
            self.stats.generation = self.stats.generation.saturating_add(step_u64);
            self.seed_prefilter_into_current();
        } else {
            self.rotate_one_step();
        }
        self.last_rotation = now;
    }

    /// Forces an immediate single-generation rotation.
    pub fn rotate_now(&mut self) {
        self.rotate_one_step();
        self.last_rotation = Instant::now();
    }

    fn rotate_one_step(&mut self) {
        self.previous = self.current;
        self.current = [0u64; BLOOM_WORDS_PER_GEN];
        self.stats.rotations = self.stats.rotations.saturating_add(1);
        self.stats.generation = self.stats.generation.saturating_add(1);
        self.seed_prefilter_into_current();
    }

    fn seed_prefilter_into_current(&mut self) {
        for &tok in SENSITIVE_ADB_PREFILTER_TOKENS {
            self.insert_prefilter_normalized(tok.as_bytes());
        }
        // Re-seed any operator-added tokens without allocating.
        for i in 0..self.custom_prefilter_tokens.len() {
            let mut stack = [0u8; 128];
            let len = {
                let s = self.custom_prefilter_tokens[i].as_bytes();
                let n = s.len().min(stack.len());
                for j in 0..n {
                    stack[j] = s[j].to_ascii_lowercase();
                }
                n
            };
            self.insert_prefilter_normalized(&stack[..len]);
        }
    }

    /// Registers an additional sensitive token in the pre-filter (retained across rotations).
    pub fn insert_prefilter_token(&mut self, token: &str) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        let mut stack = [0u8; 128];
        let n = lower.len().min(stack.len());
        stack[..n].copy_from_slice(&lower.as_bytes()[..n]);
        self.insert_prefilter_normalized(&stack[..n]);
        if !self.custom_prefilter_tokens.iter().any(|t| t == &lower) {
            self.custom_prefilter_tokens.push(lower);
        }
    }

    #[inline]
    fn insert_prefilter_normalized(&mut self, lower_bytes: &[u8]) {
        let probes = compute_probes(PREFILTER_BLOOM_DOMAIN, lower_bytes);
        set_probes(&mut self.current, probes);
    }

    /// Anti-replay check for signed `host:omni-hello` nonces.
    ///
    /// Returns `true` if the nonce is fresh (and inserts it into the current generation),
    /// or `false` if the nonce was already seen in the active 60-second sliding window.
    pub fn accept_nonce(&mut self, nonce: &[u8]) -> bool {
        self.accept_nonce_at(nonce, Instant::now())
    }

    /// Clock-injected variant of [`Self::accept_nonce`] for deterministic tests.
    pub fn accept_nonce_at(&mut self, nonce: &[u8], now: Instant) -> bool {
        self.maybe_rotate_at(now);
        self.stats.checks = self.stats.checks.saturating_add(1);
        let probes = compute_probes(NONCE_BLOOM_DOMAIN, nonce);
        if contains_probes(&self.current, probes) || contains_probes(&self.previous, probes) {
            self.stats.replay_rejects = self.stats.replay_rejects.saturating_add(1);
            return false;
        }
        set_probes(&mut self.current, probes);
        true
    }

    /// Zero-allocation O(1) sensitive token check against the pre-filter bitmap.
    pub fn check_prefilter_token(&mut self, token: &str) -> bool {
        self.stats.checks = self.stats.checks.saturating_add(1);
        let mut stack = [0u8; 128];
        let bytes = token.as_bytes();
        let n = bytes.len().min(stack.len());
        if n == 0 {
            return false;
        }
        for i in 0..n {
            stack[i] = bytes[i].to_ascii_lowercase();
        }
        let probes = compute_probes(PREFILTER_BLOOM_DOMAIN, &stack[..n]);
        let hit = contains_probes(&self.current, probes);
        if hit {
            self.stats.prefilter_hits = self.stats.prefilter_hits.saturating_add(1);
        }
        hit
    }

    /// Zero-allocation O(1) sensitive ADB command/path/package pre-filter over an entire
    /// ADB service string (e.g. `shell:pm install /data/local/tmp/app.apk`).
    ///
    /// Guarantees **0% false negatives** for all tokens in [`SENSITIVE_ADB_PREFILTER_TOKENS`]
    /// and any tokens registered via [`Self::insert_prefilter_token`].
    pub fn check_prefilter_service(&mut self, service: &str) -> bool {
        self.maybe_rotate();
        self.stats.checks = self.stats.checks.saturating_add(1);

        let bytes = service.as_bytes();
        let mut hit = false;

        // 1. Scan sensitive path prefixes without allocating.
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'/' {
                let slice = &bytes[i..];
                for &prefix in SENSITIVE_PATH_PREFIXES {
                    let pb = prefix.as_bytes();
                    if slice.len() >= pb.len() && slice[..pb.len()].eq_ignore_ascii_case(pb) {
                        let probes = compute_probes(PREFILTER_BLOOM_DOMAIN, pb);
                        if contains_probes(&self.current, probes) {
                            hit = true;
                            break;
                        }
                    }
                }
                if hit {
                    break;
                }
            }
            i += 1;
        }

        // 2. Scan delimited tokens on stack buffer (zero heap allocation).
        if !hit {
            let mut start = 0usize;
            while start < bytes.len() {
                while start < bytes.len() && is_prefilter_delim(bytes[start]) {
                    start += 1;
                }
                let mut end = start;
                while end < bytes.len() && !is_prefilter_delim(bytes[end]) {
                    end += 1;
                }
                if end > start {
                    let mut stack = [0u8; 128];
                    let n = (end - start).min(stack.len());
                    for j in 0..n {
                        stack[j] = bytes[start + j].to_ascii_lowercase();
                    }
                    let probes = compute_probes(PREFILTER_BLOOM_DOMAIN, &stack[..n]);
                    if contains_probes(&self.current, probes) {
                        hit = true;
                        break;
                    }
                    // Also test sub-tokens split on '/' or '.' (e.g. package segments or file names)
                    if !hit {
                        let mut sub_start = 0usize;
                        while sub_start < n {
                            while sub_start < n
                                && (stack[sub_start] == b'/' || stack[sub_start] == b'.')
                            {
                                sub_start += 1;
                            }
                            let mut sub_end = sub_start;
                            while sub_end < n
                                && stack[sub_end] != b'/'
                                && stack[sub_end] != b'.'
                            {
                                sub_end += 1;
                            }
                            if sub_end > sub_start && (sub_start > 0 || sub_end < n) {
                                let sub_probes = compute_probes(
                                    PREFILTER_BLOOM_DOMAIN,
                                    &stack[sub_start..sub_end],
                                );
                                if contains_probes(&self.current, sub_probes) {
                                    hit = true;
                                    break;
                                }
                            }
                            sub_start = sub_end;
                        }
                    }
                    if hit {
                        break;
                    }
                }
                start = end;
            }
        }

        if hit {
            self.stats.prefilter_hits = self.stats.prefilter_hits.saturating_add(1);
        }
        hit
    }

    /// Dedup hint for ADB `sync` transfers (zero heap allocation).
    ///
    /// Returns `true` if `(remote_path, content_digest)` was recently synced within the
    /// active 60-second window; otherwise inserts it and returns `false`.
    pub fn check_and_insert_sync_hint(&mut self, remote_path: &str, content_digest: &[u8; 32]) -> bool {
        self.maybe_rotate();
        self.stats.checks = self.stats.checks.saturating_add(1);
        let mut hasher = blake3::Hasher::new();
        hasher.update(SYNC_BLOOM_DOMAIN);
        hasher.update(remote_path.as_bytes());
        hasher.update(b"|");
        hasher.update(content_digest);
        let probes = digest_to_probes(hasher.finalize().as_bytes());
        if contains_probes(&self.current, probes) || contains_probes(&self.previous, probes) {
            return true;
        }
        set_probes(&mut self.current, probes);
        false
    }
}

#[inline]
fn is_prefilter_delim(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | b':'
            | b';'
            | b'|'
            | b'&'
            | b'='
            | b','
            | b'\''
            | b'"'
            | b'('
            | b')'
            | b'`'
            | b'$'
    )
}

#[inline]
fn compute_probes(domain: &[u8], data: &[u8]) -> [usize; BLOOM_HASH_PROBES] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(domain);
    hasher.update(data);
    digest_to_probes(hasher.finalize().as_bytes())
}

#[inline]
fn digest_to_probes(digest: &[u8; 32]) -> [usize; BLOOM_HASH_PROBES] {
    let w0 = u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    let w1 = u64::from_le_bytes([
        digest[8], digest[9], digest[10], digest[11], digest[12], digest[13], digest[14],
        digest[15],
    ]);
    let w2 = u64::from_le_bytes([
        digest[16], digest[17], digest[18], digest[19], digest[20], digest[21], digest[22],
        digest[23],
    ]);
    let w3 = u64::from_le_bytes([
        digest[24], digest[25], digest[26], digest[27], digest[28], digest[29], digest[30],
        digest[31],
    ]);
    [
        (w0 & BLOOM_BIT_MASK) as usize,
        (w1 & BLOOM_BIT_MASK) as usize,
        (w2 & BLOOM_BIT_MASK) as usize,
        (w3 & BLOOM_BIT_MASK) as usize,
    ]
}

#[inline]
fn set_probes(bits: &mut [u64; BLOOM_WORDS_PER_GEN], probes: [usize; BLOOM_HASH_PROBES]) {
    for idx in probes {
        bits[idx >> 6] |= 1u64 << (idx & 63);
    }
}

#[inline]
fn contains_probes(bits: &[u64; BLOOM_WORDS_PER_GEN], probes: [usize; BLOOM_HASH_PROBES]) -> bool {
    probes
        .iter()
        .all(|&idx| (bits[idx >> 6] & (1u64 << (idx & 63))) != 0)
}

// ---------------------------------------------------------------------------
// Secure local filesystem helpers (0o700 dir, 0o600 files/sockets, symlink rejection)
// ---------------------------------------------------------------------------

/// Default Omni-Cute local runtime state directory (`~/.omni-cute`).
#[must_use]
pub fn default_omni_cute_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".omni-cute"))
}

/// Default local session key path (`~/.omni-cute/adb-session.key`).
#[must_use]
pub fn default_session_key_path() -> Option<PathBuf> {
    default_omni_cute_dir().map(|d| d.join("adb-session.key"))
}

/// Default private Unix Domain Socket path (`~/.omni-cute/adb.sock`).
#[must_use]
pub fn default_uds_socket_path() -> Option<PathBuf> {
    default_omni_cute_dir().map(|d| d.join("adb.sock"))
}

/// Returns a safe, user-private base directory for ephemeral UDS sockets and session state
/// that never lives under shared world-writable `/tmp` or `/private/tmp`.
///
/// Order on Unix:
/// 1. `$XDG_RUNTIME_DIR` when non-empty, not under `/tmp`, real directory, owned by `euid`,
///    and mode has no group/other bits (`0o077 == 0`).
/// 2. `std::env::temp_dir()` when not under `/tmp` (e.g. macOS `/var/folders/.../T/`).
/// 3. `~/.omni-cute/run` (created with `0o700` permissions via [`ensure_secure_dir`]).
#[must_use]
pub fn private_runtime_temp_dir() -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(xdg);
            if reject_shared_tmp_path(&p).is_ok() {
                if let Ok(meta) = fs::symlink_metadata(&p) {
                    if !meta.file_type().is_symlink() && meta.is_dir() {
                        let euid = unsafe { libc::geteuid() };
                        if meta.uid() == euid && (meta.mode() & 0o077) == 0 {
                            return p;
                        }
                    }
                }
            }
        }
        let tmp = std::env::temp_dir();
        if reject_shared_tmp_path(&tmp).is_ok() {
            return tmp;
        }
        let fallback = default_omni_cute_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("run");
        let _ = ensure_secure_dir(&fallback);
        fallback
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir()
    }
}

/// Rejects shared world-writable temporary directories (`/tmp`, `/private/tmp`) for private
/// ADB session keys and UDS sockets (prevents pre-creation and symlink-race attacks).
pub fn reject_shared_tmp_path(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let s = path.to_string_lossy();
        if s == "/tmp"
            || s.starts_with("/tmp/")
            || s == "/private/tmp"
            || s.starts_with("/private/tmp/")
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "Refusing shared /tmp path for private ADB state: {}",
                    path.display()
                ),
            ));
        }
    }
    let _ = path;
    Ok(())
}

/// Verifies (or creates with `0o700` permissions) a private local state directory,
/// strictly rejecting symlinks, shared `/tmp` paths, and non-owner directories on Unix.
pub fn ensure_secure_dir(dir: &Path) -> io::Result<()> {
    reject_shared_tmp_path(dir)?;
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("Refusing symlinked directory: {}", dir.display()),
                ));
            }
            if !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Expected directory, found non-directory: {}", dir.display()),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let euid = unsafe { libc::geteuid() };
                if meta.uid() != euid {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!(
                            "Directory {} owned by uid {}, expected {}",
                            dir.display(),
                            meta.uid(),
                            euid
                        ),
                    ));
                }
                if (meta.mode() & 0o077) != 0 {
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)?;
                // Enforce exact 0o700 regardless of process umask.
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
            #[cfg(not(unix))]
            {
                fs::create_dir_all(dir)?;
            }
            // Re-verify post-creation to catch races.
            let meta = fs::symlink_metadata(dir)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("Directory verification failed for {}", dir.display()),
                ));
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Validates that an existing private Unix Domain Socket path is NOT in shared `/tmp`,
/// NOT a symlink, has a secure `0o700`-owned parent directory, is a socket owned by the
/// current user, and has `0o600` (no group/other) permissions.
#[cfg(unix)]
pub fn validate_secure_uds_socket(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    reject_shared_tmp_path(path)?;
    let euid = unsafe { libc::geteuid() };

    if let Some(parent) = path.parent() {
        let pmeta = fs::symlink_metadata(parent)?;
        if pmeta.file_type().is_symlink() || !pmeta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Refusing UDS under symlinked parent: {}", parent.display()),
            ));
        }
        if pmeta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "UDS parent dir {} owned by uid {}, expected {}",
                    parent.display(),
                    pmeta.uid(),
                    euid
                ),
            ));
        }
        if (pmeta.mode() & 0o077) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "UDS parent dir {} has unsafe permissions {:o} (expected 0700)",
                    parent.display(),
                    pmeta.mode() & 0o777
                ),
            ));
        }
    }

    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("Refusing symlinked UDS socket: {}", path.display()),
        ));
    }
    if !meta.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Path is not a Unix domain socket: {}", path.display()),
        ));
    }
    if meta.uid() != euid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "UDS socket {} owned by uid {}, expected {}",
                path.display(),
                meta.uid(),
                euid
            ),
        ));
    }
    if (meta.mode() & 0o077) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "UDS socket {} has unsafe permissions {:o} (expected 0600)",
                path.display(),
                meta.mode() & 0o777
            ),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Kernel Peer Credentials (LOCAL_PEERPID / SO_PEERCRED)
// ---------------------------------------------------------------------------

/// OS kernel peer credentials obtained from a local Unix Domain Socket connection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerCredentials {
    pub pid: Option<u32>,
    pub uid: Option<u32>,
}

/// Inspects OS kernel peer credentials (`LOCAL_PEERPID` + `getpeereid` on macOS,
/// `SO_PEERCRED` on Linux) for an accepted `UnixStream`.
#[cfg(unix)]
pub fn inspect_unix_peer_cred(stream: &std::os::unix::net::UnixStream) -> PeerCredentials {
    use std::os::unix::io::AsRawFd;
    let fd = stream.as_raw_fd();

    #[cfg(target_os = "macos")]
    {
        let mut pid_val: libc::pid_t = 0;
        let mut pid_len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        let pid_rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&mut pid_val as *mut libc::pid_t).cast::<libc::c_void>(),
                &mut pid_len,
            )
        };
        let pid = if pid_rc == 0 && pid_val > 0 {
            u32::try_from(pid_val).ok()
        } else {
            None
        };

        let mut euid: libc::uid_t = 0;
        let mut egid: libc::gid_t = 0;
        let uid_rc = unsafe { libc::getpeereid(fd, &mut euid, &mut egid) };
        let uid = if uid_rc == 0 {
            u32::try_from(euid).ok()
        } else {
            None
        };
        PeerCredentials { pid, uid }
    }

    #[cfg(target_os = "linux")]
    {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut cred_len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast::<libc::c_void>(),
                &mut cred_len,
            )
        };
        if rc == 0 {
            PeerCredentials {
                pid: if cred.pid > 0 {
                    u32::try_from(cred.pid).ok()
                } else {
                    None
                },
                uid: u32::try_from(cred.uid).ok(),
            }
        } else {
            PeerCredentials::default()
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = fd;
        PeerCredentials::default()
    }
}

/// Inspects kernel peer PID for a Unix Domain Socket (returns `None` on unsupported platforms).
#[cfg(unix)]
pub fn inspect_unix_peer_pid(stream: &std::os::unix::net::UnixStream) -> Option<u32> {
    inspect_unix_peer_cred(stream).pid
}

/// Cross-platform stub returning `None` on non-Unix platforms (Windows).
#[cfg(not(unix))]
pub fn inspect_unix_peer_pid<T>(_stream: &T) -> Option<u32> {
    None
}

/// TCP loopback peer PID inspection (kernel `LOCAL_PEERPID`/`SO_PEERCRED` are UDS-only;
/// returns `None` gracefully on all platforms so TCP clients rely on signed `omni-hello`).
#[must_use]
pub fn inspect_tcp_peer_pid(_stream: &std::net::TcpStream) -> Option<u32> {
    None
}

// ---------------------------------------------------------------------------
// Deterministic ClientLane & BLAKE3 Signed Session Handshake
// ---------------------------------------------------------------------------

/// Deterministic Stage-1 client lane classification (0% false positive).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientLane {
    /// Verified Omni-Cute internal client via signed `host:omni-hello` BLAKE3 keyed MAC.
    OmniSigned {
        app_id: String,
        peer_pid: Option<u32>,
        via_uds: bool,
    },
    /// External ADB client (Android Studio `adblib`, `scrcpy`, CLI `adb`, etc.).
    ExternalAdb { peer_pid: Option<u32> },
}

impl ClientLane {
    /// Returns `true` if this client belongs to the Realtime priority lane.
    #[must_use]
    pub const fn is_realtime(&self) -> bool {
        matches!(self, Self::OmniSigned { .. })
    }

    /// Canonical lane label (`"realtime"` vs `"bulk"`).
    #[must_use]
    pub const fn lane_name(&self) -> &'static str {
        match self {
            Self::OmniSigned { .. } => "realtime",
            Self::ExternalAdb { .. } => "bulk",
        }
    }

    /// Concise origin label for audit logs and metrics.
    #[must_use]
    pub fn origin_label(&self) -> String {
        match self {
            Self::OmniSigned {
                app_id,
                peer_pid,
                via_uds,
            } => {
                let transport = if *via_uds { "uds" } else { "tcp" };
                match peer_pid {
                    Some(pid) => format!("omni:{app_id}:{transport}:pid={pid}"),
                    None => format!("omni:{app_id}:{transport}"),
                }
            }
            Self::ExternalAdb { peer_pid } => match peer_pid {
                Some(pid) => format!("external-adb:pid={pid}"),
                None => "external-adb".to_owned(),
            },
        }
    }
}

/// Errors produced when building or verifying `host:omni-hello` handshakes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    MalformedHello,
    InvalidAppId,
    InvalidTimestamp,
    TimestampSkewExceeded { skew_ms: u64 },
    InvalidNonce,
    InvalidMacEncoding,
    InvalidMac,
    ReplayDetected,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedHello => write!(f, "malformed host:omni-hello frame"),
            Self::InvalidAppId => write!(f, "invalid app_id in host:omni-hello"),
            Self::InvalidTimestamp => write!(f, "invalid timestamp in host:omni-hello"),
            Self::TimestampSkewExceeded { skew_ms } => {
                write!(f, "host:omni-hello timestamp skew {skew_ms}ms exceeds ±30000ms")
            }
            Self::InvalidNonce => write!(f, "invalid hex nonce in host:omni-hello"),
            Self::InvalidMacEncoding => write!(f, "invalid hex MAC encoding in host:omni-hello"),
            Self::InvalidMac => write!(f, "host:omni-hello BLAKE3 MAC verification failed"),
            Self::ReplayDetected => write!(f, "host:omni-hello nonce replay detected"),
        }
    }
}

impl std::error::Error for AuthError {}

/// Local 256-bit BLAKE3 session key manager for signed `host:omni-hello` authentication.
///
/// The secret key is wrapped in [`Zeroizing`] so memory is scrubbed on drop.
#[derive(Clone)]
pub struct AdbSessionAuth {
    key: Zeroizing<[u8; SESSION_KEY_LEN]>,
}

impl fmt::Debug for AdbSessionAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdbSessionAuth")
            .field("key", &"[REDACTED]")
            .finish()
    }
}

impl AdbSessionAuth {
    /// Creates an [`AdbSessionAuth`] from an explicit 32-byte key (primarily for testing).
    #[must_use]
    pub fn from_key(key: [u8; SESSION_KEY_LEN]) -> Self {
        Self {
            key: Zeroizing::new(key),
        }
    }

    /// Generates an ephemeral 32-byte OS CSPRNG key in memory (never written to disk).
    #[must_use]
    pub fn ephemeral() -> Self {
        Self::from_key(crate::csprng_seed_32())
    }

    /// Loads or creates the local session key at `~/.omni-cute/adb-session.key`
    /// with `0o700` dir perms, `0o600` file perms, and strict symlink rejection.
    pub fn load_default_or_create() -> io::Result<Self> {
        let path = default_session_key_path().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Unable to resolve home directory for ~/.omni-cute/adb-session.key",
            )
        })?;
        Self::load_or_create_at(&path)
    }

    /// Loads or creates the 32-byte session key at `path`, rejecting symlinks via BOTH
    /// `symlink_metadata` pre-check and `O_NOFOLLOW` on Unix, enforcing `0o600` permissions.
    pub fn load_or_create_at(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                ensure_secure_dir(parent)?;
            }
        }

        // Strict symlink rejection BEFORE any read or write.
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("Refusing symlinked session key file: {}", path.display()),
                    ));
                }
                if !meta.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("Session key path is not a regular file: {}", path.display()),
                    ));
                }
                return Self::read_existing_secure(path);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        let key = Zeroizing::new(crate::csprng_seed_32());
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }

        match opts.open(path) {
            Ok(mut file) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    file.set_permissions(fs::Permissions::from_mode(0o600))?;
                }
                file.write_all(&*key)?;
                file.sync_all()?;
                Ok(Self { key })
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // Another process created the key concurrently; re-validate and load.
                Self::read_existing_secure(path)
            }
            Err(e) => Err(e),
        }
    }

    fn read_existing_secure(path: &Path) -> io::Result<Self> {
        // Re-check symlink_metadata first.
        let lmeta = fs::symlink_metadata(path)?;
        if lmeta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Refusing symlinked session key file: {}", path.display()),
            ));
        }

        let mut opts = fs::OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW);
        }
        let file = opts.open(path)?;
        let fmeta = file.metadata()?;
        if !fmeta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Session key is not a regular file: {}", path.display()),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let euid = unsafe { libc::geteuid() };
            if fmeta.uid() != euid {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "Session key {} owned by uid {}, expected {}",
                        path.display(),
                        fmeta.uid(),
                        euid
                    ),
                ));
            }
            if (fmeta.mode() & 0o077) != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!(
                        "Session key {} has unsafe permissions {:o} (expected 0600)",
                        path.display(),
                        fmeta.mode() & 0o777
                    ),
                ));
            }
        }

        let mut raw = Zeroizing::new(Vec::with_capacity(SESSION_KEY_LEN + 1));
        file.take((SESSION_KEY_LEN as u64) + 1)
            .read_to_end(&mut raw)?;
        if raw.len() != SESSION_KEY_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Invalid session key length {} (expected {SESSION_KEY_LEN})",
                    raw.len()
                ),
            ));
        }
        let mut key = Zeroizing::new([0u8; SESSION_KEY_LEN]);
        key.copy_from_slice(&raw);
        Ok(Self { key })
    }

    /// Computes the 32-byte BLAKE3 keyed MAC for `omni-adb-v1|<app_id>|<ts_ms>|<nonce_hex>`.
    #[must_use]
    pub fn compute_mac(&self, app_id: &str, ts_ms_str: &str, nonce_hex: &str) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_keyed(&self.key);
        hasher.update(OMNI_HELLO_MAC_DOMAIN);
        hasher.update(app_id.as_bytes());
        hasher.update(b"|");
        hasher.update(ts_ms_str.as_bytes());
        hasher.update(b"|");
        hasher.update(nonce_hex.as_bytes());
        *hasher.finalize().as_bytes()
    }

    /// Builds a fresh signed `host:omni-hello:<app_id>:<ts_ms>:<nonce_hex>:<blake3_mac_hex>`
    /// handshake using the OS CSPRNG and current Unix epoch milliseconds.
    pub fn build_omni_hello(&self, app_id: &str) -> Result<String, AuthError> {
        let now_ms = current_unix_ms();
        let seed = crate::csprng_seed_32();
        let mut nonce = [0u8; HELLO_NONCE_BYTES];
        nonce.copy_from_slice(&seed[..HELLO_NONCE_BYTES]);
        self.build_omni_hello_with(app_id, now_ms, &nonce)
    }

    /// Deterministic builder for `host:omni-hello` (useful for unit tests).
    pub fn build_omni_hello_with(
        &self,
        app_id: &str,
        ts_ms: u64,
        nonce: &[u8; HELLO_NONCE_BYTES],
    ) -> Result<String, AuthError> {
        if !is_valid_app_id(app_id) {
            return Err(AuthError::InvalidAppId);
        }
        let ts_str = ts_ms.to_string();
        let nonce_hex = encode_hex_lower(nonce);
        let mac = self.compute_mac(app_id, &ts_str, &nonce_hex);
        let mac_hex = encode_hex_lower(&mac);
        Ok(format!("host:omni-hello:{app_id}:{ts_str}:{nonce_hex}:{mac_hex}"))
    }

    /// Verifies a `host:omni-hello:...` command using constant-time BLAKE3 MAC comparison,
    /// `±30s` timestamp skew bounds, and [`RotatingBloomFilter`] anti-replay rejection.
    pub fn verify_omni_hello(
        &self,
        cmd: &str,
        bloom: &mut RotatingBloomFilter,
        peer_pid: Option<u32>,
        via_uds: bool,
    ) -> Result<ClientLane, AuthError> {
        self.verify_omni_hello_at(cmd, current_unix_ms(), Instant::now(), bloom, peer_pid, via_uds)
    }

    /// Deterministic clock-injected variant of [`Self::verify_omni_hello`].
    pub fn verify_omni_hello_at(
        &self,
        cmd: &str,
        now_ms: u64,
        now_instant: Instant,
        bloom: &mut RotatingBloomFilter,
        peer_pid: Option<u32>,
        via_uds: bool,
    ) -> Result<ClientLane, AuthError> {
        let rest = cmd
            .strip_prefix("host:omni-hello:")
            .ok_or(AuthError::MalformedHello)?;
        let mut parts = rest.split(':');
        let app_id = parts.next().ok_or(AuthError::MalformedHello)?;
        let ts_str = parts.next().ok_or(AuthError::MalformedHello)?;
        let nonce_hex = parts.next().ok_or(AuthError::MalformedHello)?;
        let mac_hex = parts.next().ok_or(AuthError::MalformedHello)?;
        if parts.next().is_some() {
            return Err(AuthError::MalformedHello);
        }

        if !is_valid_app_id(app_id) {
            return Err(AuthError::InvalidAppId);
        }
        if ts_str.is_empty() || !ts_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AuthError::InvalidTimestamp);
        }
        let ts_ms: u64 = ts_str.parse().map_err(|_| AuthError::InvalidTimestamp)?;
        let skew_ms = now_ms.abs_diff(ts_ms);
        if skew_ms > MAX_HELLO_TIMESTAMP_SKEW_MS {
            return Err(AuthError::TimestampSkewExceeded { skew_ms });
        }

        // Validate hex nonce (8..=32 bytes => 16..=64 hex chars, even length).
        if nonce_hex.len() < 16
            || nonce_hex.len() > 64
            || (nonce_hex.len() & 1) != 0
            || !nonce_hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(AuthError::InvalidNonce);
        }

        let provided_mac = decode_hex_32(mac_hex).ok_or(AuthError::InvalidMacEncoding)?;
        let expected_mac = self.compute_mac(app_id, ts_str, nonce_hex);

        // Constant-time MAC verification BEFORE touching the Bloom filter so
        // unauthenticated callers cannot pollute anti-replay state.
        if !bool::from(expected_mac.ct_eq(&provided_mac)) {
            return Err(AuthError::InvalidMac);
        }

        // Normalize hex nonce to lowercase ASCII on stack so mixed-case hex cannot bypass replay guard.
        let mut norm_nonce = [0u8; 64];
        let nlen = nonce_hex.len();
        for (i, b) in nonce_hex.bytes().enumerate() {
            norm_nonce[i] = b.to_ascii_lowercase();
        }
        if !bloom.accept_nonce_at(&norm_nonce[..nlen], now_instant) {
            return Err(AuthError::ReplayDetected);
        }

        Ok(ClientLane::OmniSigned {
            app_id: app_id.to_owned(),
            peer_pid,
            via_uds,
        })
    }
}

fn is_valid_app_id(app_id: &str) -> bool {
    !app_id.is_empty()
        && app_id.len() <= MAX_APP_ID_LEN
        && app_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[must_use]
pub fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_32(s: &str) -> Option<[u8; 32]> {
    let bytes = s.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Pluggable GraphProtocol Policy Hook & Service Classification
// ---------------------------------------------------------------------------

/// Structured ADB action descriptor passed to [`AdbPolicyHook::authorize_and_audit`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbActionRequest {
    pub lane: ClientLane,
    pub origin: String,
    pub serial: String,
    pub service: String,
    pub command_summary: String,
    pub is_mutating: bool,
    pub prefilter_flagged: bool,
}

/// Authorization & tamper-evident audit verdict returned by [`AdbPolicyHook`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbPolicyDecision {
    pub allowed: bool,
    pub audit_hash: String,
    pub reason: String,
}

/// Pluggable transport-layer authorization and audit hook for the Native Rust ADB server.
///
/// `pixel-gap` implements this trait backed by `gap_sec::authz::PolicyStore` (Cedar
/// `Strict`/`Standard`/`AllowSecure`) and its BLAKE3 hash-chained `AuditLog`.
pub trait AdbPolicyHook: Send + Sync {
    fn authorize_and_audit(&self, req: &AdbActionRequest) -> AdbPolicyDecision;
}

#[derive(Debug)]
struct PermissiveAuditState {
    seq: u64,
    last_hash: String,
}

/// Default [`AdbPolicyHook`] mounted when no Cedar policy store is attached.
///
/// Permits actions while maintaining an unbroken in-memory BLAKE3 audit hash chain.
#[derive(Debug)]
pub struct PermissiveAuditHook {
    state: Mutex<PermissiveAuditState>,
}

impl Default for PermissiveAuditHook {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissiveAuditHook {
    #[must_use]
    pub fn new() -> Self {
        let genesis = blake3::hash(AUDIT_GENESIS_DOMAIN).to_hex().to_string();
        Self {
            state: Mutex::new(PermissiveAuditState {
                seq: 0,
                last_hash: genesis,
            }),
        }
    }

    /// Returns the latest BLAKE3 chain head hash.
    #[must_use]
    pub fn last_hash(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last_hash
            .clone()
    }

    /// Returns total audited ADB actions recorded by this hook.
    #[must_use]
    pub fn count(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .seq
    }
}

impl AdbPolicyHook for PermissiveAuditHook {
    fn authorize_and_audit(&self, req: &AdbActionRequest) -> AdbPolicyDecision {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.seq = guard.seq.saturating_add(1);
        let ts_ms = current_unix_ms();

        let mut hasher = blake3::Hasher::new();
        let push = |h: &mut blake3::Hasher, s: &str| {
            h.update(&(s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        };
        push(&mut hasher, &guard.last_hash);
        hasher.update(&guard.seq.to_le_bytes());
        hasher.update(&ts_ms.to_le_bytes());
        push(&mut hasher, req.lane.lane_name());
        push(&mut hasher, &req.origin);
        push(&mut hasher, &req.serial);
        push(&mut hasher, &req.service);
        hasher.update(&[u8::from(req.is_mutating), u8::from(req.prefilter_flagged)]);

        let chain_hash = hasher.finalize().to_hex().to_string();
        guard.last_hash.clone_from(&chain_hash);

        AdbPolicyDecision {
            allowed: true,
            audit_hash: chain_hash,
            reason: "permissive-audit-default".to_owned(),
        }
    }
}

/// Redacts sensitive credentials (`host:pair:<password>:<addr>`, `host:omni-hello:...`)
/// before a service string is passed to [`AdbPolicyHook`] or written to audit logs.
///
/// Matches AOSP `adb pair` wire order (`host:pair:<password>:<address>` so IPv6 `[...]:port`
/// parses unambiguously via `split_once(':')`).
#[must_use]
pub fn redact_adb_service_secrets(service: &str) -> String {
    let trimmed = service.trim();
    if let Some(rest) = trimmed.strip_prefix("host:pair:") {
        return match rest.split_once(':') {
            Some((_pwd, addr)) => format!("host:pair:<REDACTED>:{addr}"),
            None => "host:pair:<REDACTED>".to_owned(),
        };
    }
    if let Some(rest) = trimmed.strip_prefix("host:omni-hello:") {
        let app_id = rest.split(':').next().unwrap_or("");
        if is_valid_app_id(app_id) {
            return format!("host:omni-hello:{app_id}:<REDACTED>");
        }
        return "host:omni-hello:<REDACTED>".to_owned();
    }
    trimmed.to_owned()
}

/// Defensively scrubs any occurrence of `secret` (e.g. a pairing code) from an error/log string,
/// replacing it with `<REDACTED>`. No-op if `secret.trim()` is empty.
#[must_use]
pub fn scrub_secret_text(text: &str, secret: &str) -> String {
    let needle = secret.trim();
    if needle.is_empty() || !text.contains(needle) {
        return text.to_owned();
    }
    text.replace(needle, "<REDACTED>")
}

/// Produces a compact, single-line secret-redacted summary of an ADB service string for audit logs.
#[must_use]
pub fn summarize_adb_service(service: &str) -> String {
    let redacted = redact_adb_service_secrets(service);
    let mut out = String::with_capacity(redacted.len().min(128));
    for ch in redacted.chars().take(128) {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    if redacted.chars().count() > 128 {
        out.push_str("...");
    }
    out
}

/// Classifies an ADB host or device service string into `(is_mutating, is_sensitive)`.
///
/// Uses a **fail-closed read-only allowlist** for `shell:` / `shell,v2:` / `exec:` / `abb:`
/// commands so shell chaining (`;`, `&&`, `||`, `` ` ``, `$(`, `>`) cannot smuggle a
/// mutating command behind a read-only prefix like `shell:getprop`.
#[must_use]
pub fn classify_adb_service_mutating(service: &str) -> (bool, bool) {
    let svc = service.trim();
    if svc.is_empty() {
        return (true, true);
    }

    // Host-level services
    if let Some(host_rest) = svc.strip_prefix("host:") {
        return classify_host_service(host_rest);
    }
    if svc.starts_with("host-serial:")
        || svc.starts_with("host-usb:")
        || svc.starts_with("host-local:")
    {
        if let Some((_, sub)) = svc.split_once(':') {
            // host-serial:<serial>:<subcmd> vs host-usb:<subcmd>
            let target = if svc.starts_with("host-serial:") {
                sub.split_once(':').map_or("", |(_, tail)| tail)
            } else {
                sub
            };
            return classify_host_service(target);
        }
    }

    // Shell / exec / abb commands
    if let Some(cmd) = strip_shell_prefix(svc) {
        return classify_shell_command(cmd);
    }

    // Sync protocol
    if svc == "sync:" || svc == "sync" {
        return (true, true);
    }
    if let Some(sync_sub) = svc.strip_prefix("sync:") {
        let upper = sync_sub.trim().to_ascii_uppercase();
        if upper.starts_with("LIST")
            || upper.starts_with("LIS2")
            || upper.starts_with("STAT")
            || upper.starts_with("STA2")
        {
            return (false, false);
        }
        if upper.starts_with("RECV") {
            return (false, true);
        }
        // SEND, SND2, or unknown sync subcommand => mutating + sensitive
        return (true, true);
    }

    // Read-only non-shell device services
    if svc == "track-jdwp" || svc == "track-app" || svc.starts_with("get-state") {
        return (false, false);
    }
    if svc.starts_with("framebuffer:") {
        return (false, true);
    }

    // Privileged / mutating device services
    if svc.starts_with("tcpip:")
        || svc.starts_with("usb:")
        || svc.starts_with("reboot:")
        || svc.starts_with("root:")
        || svc.starts_with("unroot:")
        || svc.starts_with("remount:")
        || svc.starts_with("verity:")
        || svc.starts_with("disable-verity:")
        || svc.starts_with("enable-verity:")
        || svc.starts_with("sideload:")
        || svc.starts_with("backup:")
        || svc.starts_with("restore:")
        || svc.starts_with("reverse:")
        || svc.starts_with("forward:")
    {
        return (true, true);
    }

    // Bidirectional stream tunnels (`localabstract:`, `tcp:`, `jdwp:`)
    if svc.starts_with("localabstract:")
        || svc.starts_with("localreserved:")
        || svc.starts_with("localfilesystem:")
        || svc.starts_with("tcp:")
        || svc.starts_with("jdwp:")
    {
        return (true, false);
    }

    // Fail-closed for any unrecognized service.
    (true, true)
}

fn classify_host_service(sub: &str) -> (bool, bool) {
    if sub == "version"
        || sub == "features"
        || sub == "host-features"
        || sub == "devices"
        || sub == "devices-l"
        || sub == "track-devices"
        || sub == "track-devices-l"
        || sub == "omni-status"
        || sub == "get-state"
        || sub == "get-serialno"
        || sub == "get-devpath"
        || sub == "transport-any"
        || sub == "transport-usb"
        || sub == "transport-local"
        || sub.starts_with("transport:")
        || sub.starts_with("transport-id:")
        || sub.starts_with("tport:")
        || sub.starts_with("omni-hello:")
        || sub.starts_with("list-forward")
    {
        return (false, false);
    }
    if sub == "kill"
        || sub.starts_with("connect:")
        || sub.starts_with("disconnect:")
        || sub.starts_with("pair:")
        || sub.starts_with("forward:")
        || sub.starts_with("killforward")
        || sub.starts_with("reconnect")
    {
        return (true, true);
    }
    (true, true)
}

fn strip_shell_prefix(svc: &str) -> Option<&str> {
    if let Some(rest) = svc.strip_prefix("shell:") {
        return Some(rest);
    }
    if let Some(after) = svc.strip_prefix("shell,") {
        // e.g. `shell,v2,raw:getprop`
        return after.split_once(':').map(|(_, cmd)| cmd);
    }
    if let Some(rest) = svc.strip_prefix("exec:") {
        return Some(rest);
    }
    if let Some(rest) = svc.strip_prefix("abb_exec:") {
        return Some(rest);
    }
    if let Some(rest) = svc.strip_prefix("abb:") {
        return Some(rest);
    }
    None
}

fn classify_shell_command(raw_cmd: &str) -> (bool, bool) {
    let cmd = raw_cmd.trim();
    if cmd.is_empty() {
        // Interactive shell can run anything.
        return (true, true);
    }

    // Fail closed on ANY backslash escape (prevents escaped-quote smuggling like `\" ; pm uninstall`),
    // command substitution, or embedded newlines.
    if cmd.contains('\\')
        || cmd.contains('`')
        || cmd.contains("$(")
        || cmd.contains('\n')
        || cmd.contains('\r')
    {
        return (true, true);
    }

    // Strip ONLY token-bounded `2>/dev/null` stderr suppression before rejecting all remaining `>`/`<`.
    let scrubbed = strip_token_bounded_devnull_redirect(cmd);
    if scrubbed.contains('>') || scrubbed.contains('<') {
        return (true, true);
    }

    // Split on `;`, `&&`, `||`, `|` — fail closed on unclosed quotes!
    let Some(segments) = split_shell_segments(&scrubbed) else {
        return (true, true);
    };

    let mut any_sensitive = false;
    let mut segment_count = 0usize;
    for part in segments {
        let seg = part.trim();
        if seg.is_empty() {
            continue;
        }
        segment_count += 1;
        let (mutating, sensitive) = classify_single_shell_segment(seg);
        if mutating {
            return (true, true);
        }
        if sensitive {
            any_sensitive = true;
        }
    }

    if segment_count == 0 {
        return (true, true);
    }
    (false, any_sensitive)
}

fn strip_token_bounded_devnull_redirect(cmd: &str) -> String {
    const NEEDLE: &str = "2>/dev/null";
    let bytes = cmd.as_bytes();
    let mut out = String::with_capacity(cmd.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i..].starts_with(NEEDLE.as_bytes()) {
            let left_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
            let after = i + NEEDLE.len();
            let right_ok = after == bytes.len()
                || bytes[after].is_ascii_whitespace()
                || matches!(bytes[after], b';' | b'|' | b'&');
            if left_ok && right_ok {
                out.push(' ');
                i = after;
                continue;
            }
        }
        // Safe UTF-8 char step
        let ch = cmd[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn split_shell_segments(s: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if b == b';' {
                out.push(&s[start..i]);
                i += 1;
                start = i;
                continue;
            }
            if (b == b'&' || b == b'|') && i + 1 < bytes.len() && bytes[i + 1] == b {
                out.push(&s[start..i]);
                i += 2;
                start = i;
                continue;
            }
            if b == b'|' || b == b'&' {
                out.push(&s[start..i]);
                i += 1;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if in_single || in_double {
        // Unclosed quote => fail closed!
        return None;
    }
    if start < bytes.len() {
        out.push(&s[start..]);
    }
    Some(out)
}

fn classify_single_shell_segment(seg: &str) -> (bool, bool) {
    let tokens: Vec<&str> = seg.split_whitespace().collect();
    if tokens.is_empty() {
        return (true, true);
    }
    let bin = tokens[0].rsplit('/').next().unwrap_or(tokens[0]);
    let arg1 = tokens.get(1).copied().unwrap_or("");

    match bin {
        "getprop" | "uname" | "id" | "whoami" | "pwd" | "date" | "uptime" | "ps" | "df"
        | "free" | "echo" | "grep" | "egrep" | "head" | "tail" | "wc" | "cut" | "tr"
        | "uniq" | "ls" | "stat" | "netstat" | "ss" | "true" => {
            if tokens[1..].iter().any(|t| t.contains("..")) {
                return (true, true);
            }
            let sensitive_path = tokens[1..].iter().any(|t| {
                let l = t.to_ascii_lowercase();
                l.contains("/data/data")
                    || l.contains("/data/system")
                    || l.contains("adb_keys")
                    || l.contains("keystore")
            });
            (false, sensitive_path)
        }
        "sort" => {
            // Reject `sort -o <file>` / `--output=<file>` which writes to arbitrary files!
            let has_output_flag = tokens[1..].iter().any(|t| {
                *t == "-o"
                    || t.starts_with("-o")
                    || *t == "--output"
                    || t.starts_with("--output=")
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains('o'))
            });
            if has_output_flag || tokens[1..].iter().any(|t| t.contains("..")) {
                (true, true)
            } else {
                (false, false)
            }
        }
        "ifconfig" => {
            // Only `ifconfig` or `ifconfig <iface>` is read-only; `ifconfig wlan0 down` mutates!
            if tokens.len() <= 2 {
                (false, false)
            } else {
                (true, true)
            }
        }
        "cat" => {
            // Reject path traversal (`..`) fail-closed!
            if tokens.len() < 2 || tokens[1..].iter().any(|p| p.contains("..")) {
                return (true, true);
            }
            let all_safe = tokens[1..].iter().all(|p| {
                p.starts_with("/proc/")
                    || p.starts_with("/sys/class/power_supply/")
                    || p.starts_with("/sys/class/thermal/")
            });
            if all_safe {
                (false, false)
            } else {
                let has_sensitive = tokens[1..].iter().any(|p| {
                    let l = p.to_ascii_lowercase();
                    l.contains("/data/") || l.contains("key") || l.contains("passwd")
                });
                (false, has_sensitive)
            }
        }
        "dumpsys" => {
            let sensitive = tokens[1..].iter().any(|t| {
                let l = t.to_ascii_lowercase();
                l.contains("notification") || l.contains("clipboard") || l.contains("account")
            });
            (false, sensitive)
        }
        "wm" => {
            // `wm size` or `wm density` with NO extra argument is read-only; any mutation arg fails closed.
            if (arg1 == "size" || arg1 == "density") && tokens.len() == 2 {
                (false, false)
            } else {
                (true, true)
            }
        }
        "pm" => {
            if matches!(arg1, "list" | "path" | "dump") {
                (false, false)
            } else {
                (true, true)
            }
        }
        "settings" => {
            if matches!(arg1, "get" | "list") {
                (false, false)
            } else {
                (true, true)
            }
        }
        "cmd" => {
            let arg2 = tokens.get(2).copied().unwrap_or("");
            if (arg1 == "wifi" && arg2 == "status")
                || (arg1 == "package" && arg2 == "list")
                || (arg1 == "battery" && arg2 == "status")
            {
                (false, false)
            } else {
                (true, true)
            }
        }
        "ip" => {
            // Require 3rd arg to be absent or `show`/`list` (blocks `ip route flush`, `ip link del`, etc.).
            let sub_ok = matches!(arg1, "addr" | "a" | "route" | "r" | "link" | "neigh");
            let arg2_ok = match tokens.get(2).copied() {
                None => true,
                Some("show" | "list") => tokens.len() == 3,
                Some(_) => false,
            };
            if sub_ok && arg2_ok {
                (false, false)
            } else {
                (true, true)
            }
        }
        "logcat" => {
            if tokens.iter().any(|t| *t == "-c" || *t == "--clear") {
                (true, true)
            } else {
                (false, true)
            }
        }
        "screencap" => (false, true),
        // Everything else (`input`, `am`, `rm`, `mv`, `cp`, `dd`, `chmod`, `setprop`, `reboot`, `su`, ...)
        _ => (true, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotating_bloom_size_rotation_replay_and_zero_false_negatives() {
        assert_eq!(RotatingBloomFilter::bitmap_bytes(), 4096);

        let mut bloom = RotatingBloomFilter::with_rotation_interval(Duration::from_secs(30));
        let t0 = Instant::now();

        // 1. Fresh nonce accepted, immediate replay rejected.
        let nonce_a = b"deadbeef01234567deadbeef01234567";
        assert!(bloom.accept_nonce_at(nonce_a, t0));
        assert!(!bloom.accept_nonce_at(nonce_a, t0 + Duration::from_secs(1)));
        assert_eq!(bloom.stats().replay_rejects, 1);

        // 2. After 1 rotation (30s): nonce_a moves to `previous` => STILL rejected (60s sliding window).
        let t1 = t0 + Duration::from_secs(31);
        assert!(!bloom.accept_nonce_at(nonce_a, t1));
        assert_eq!(bloom.stats().rotations, 1);
        assert_eq!(bloom.stats().generation, 1);
        assert_eq!(bloom.stats().replay_rejects, 2);

        // 3. After 2nd rotation (62s total): nonce_a aged out of both generations => accepted again.
        let t2 = t1 + Duration::from_secs(31);
        assert!(bloom.accept_nonce_at(nonce_a, t2));
        assert_eq!(bloom.stats().rotations, 2);
        assert_eq!(bloom.stats().generation, 2);

        // 4. 0% false-negative invariant on ALL built-in sensitive tokens even after 5 rotations!
        bloom.insert_prefilter_token("com.mybank.secret");
        for _ in 0..5 {
            bloom.rotate_now();
        }
        for &tok in SENSITIVE_ADB_PREFILTER_TOKENS {
            assert!(
                bloom.check_prefilter_token(tok),
                "FALSE NEGATIVE in RotatingBloomFilter pre-filter for built-in token `{tok}`"
            );
        }
        assert!(bloom.check_prefilter_service("shell:pm install -r /data/local/tmp/app.apk"));
        assert!(bloom.check_prefilter_service("shell:am start -n com.mybank.secret/.Main"));
        assert!(bloom.check_prefilter_service("sync:SEND:/sdcard/Download/a.bin"));
        assert!(bloom.stats().prefilter_hits > 0);

        // 5. Sync dedup hint works within window and expires after 2 rotations.
        let digest = *blake3::hash(b"apk-bytes").as_bytes();
        assert!(!bloom.check_and_insert_sync_hint("/data/local/tmp/x.apk", &digest));
        assert!(bloom.check_and_insert_sync_hint("/data/local/tmp/x.apk", &digest));
        bloom.rotate_now();
        assert!(bloom.check_and_insert_sync_hint("/data/local/tmp/x.apk", &digest));
        bloom.rotate_now();
        assert!(!bloom.check_and_insert_sync_hint("/data/local/tmp/x.apk", &digest));
    }

    #[test]
    fn omni_hello_valid_forged_stale_replay_and_key_security() {
        let auth = AdbSessionAuth::ephemeral();
        let mut bloom = RotatingBloomFilter::new();
        let now_ms = 1_750_000_000_000u64;
        let now_inst = Instant::now();
        let nonce = [0x42u8; HELLO_NONCE_BYTES];

        // 1. Valid signed hello -> OmniSigned (Realtime)
        let hello = auth
            .build_omni_hello_with("omni-cute-desktop", now_ms, &nonce)
            .unwrap();
        assert!(hello.starts_with("host:omni-hello:omni-cute-desktop:"));
        let lane = auth
            .verify_omni_hello_at(&hello, now_ms + 500, now_inst, &mut bloom, Some(4242), true)
            .unwrap();
        assert_eq!(
            lane,
            ClientLane::OmniSigned {
                app_id: "omni-cute-desktop".to_owned(),
                peer_pid: Some(4242),
                via_uds: true,
            }
        );
        assert!(lane.is_realtime());

        // 2. Replay attack with identical hello -> rejected
        let replay = auth.verify_omni_hello_at(
            &hello,
            now_ms + 600,
            now_inst,
            &mut bloom,
            Some(4242),
            true,
        );
        assert_eq!(replay, Err(AuthError::ReplayDetected));
        assert_eq!(bloom.stats().replay_rejects, 1);

        // 3. Forged MAC -> rejected AND does NOT pollute bloom filter for legitimate nonce
        let nonce2 = [0x99u8; HELLO_NONCE_BYTES];
        let valid2 = auth
            .build_omni_hello_with("omni-cute-desktop", now_ms, &nonce2)
            .unwrap();
        let mut forged = valid2.clone();
        let last = forged.pop().unwrap();
        forged.push(if last == '0' { '1' } else { '0' });
        assert_eq!(
            auth.verify_omni_hello_at(&forged, now_ms, now_inst, &mut bloom, None, false),
            Err(AuthError::InvalidMac)
        );
        // Legitimate hello with nonce2 STILL succeeds after forged attempt!
        assert!(auth
            .verify_omni_hello_at(&valid2, now_ms, now_inst, &mut bloom, None, false)
            .is_ok());

        // 4. Stale timestamp (> ±30s) -> rejected
        let nonce3 = [0x77u8; HELLO_NONCE_BYTES];
        let stale = auth
            .build_omni_hello_with("omni-cute-desktop", now_ms - 31_000, &nonce3)
            .unwrap();
        assert!(matches!(
            auth.verify_omni_hello_at(&stale, now_ms, now_inst, &mut bloom, None, false),
            Err(AuthError::TimestampSkewExceeded { .. })
        ));
        let future = auth
            .build_omni_hello_with("omni-cute-desktop", now_ms + 31_000, &nonce3)
            .unwrap();
        assert!(matches!(
            auth.verify_omni_hello_at(&future, now_ms, now_inst, &mut bloom, None, false),
            Err(AuthError::TimestampSkewExceeded { .. })
        ));
    }

    #[test]
    fn session_key_file_perms_0600_and_symlink_rejection() {
        let base = private_runtime_temp_dir().join(format!(
            "omni-adb-key-test-{}-{}",
            std::process::id(),
            current_unix_ms()
        ));
        let _ = fs::remove_dir_all(&base);
        let state_dir = base.join("omni-state");
        let key_path = state_dir.join("adb-session.key");

        let auth1 = AdbSessionAuth::load_or_create_at(&key_path).unwrap();
        let auth2 = AdbSessionAuth::load_or_create_at(&key_path).unwrap();
        assert_eq!(
            auth1.compute_mac("app", "1", "aa"),
            auth2.compute_mac("app", "1", "aa")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::{symlink, PermissionsExt};

            let dmode = fs::symlink_metadata(&state_dir).unwrap().permissions().mode() & 0o777;
            let fmode = fs::symlink_metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(dmode, 0o700, "state dir must be 0o700");
            assert_eq!(fmode, 0o600, "session key file must be 0o600");

            // Symlinked key file MUST be rejected!
            let evil_link = state_dir.join("symlinked-key");
            symlink(&key_path, &evil_link).unwrap();
            let err = AdbSessionAuth::load_or_create_at(&evil_link).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

            // Symlinked parent directory MUST be rejected!
            let evil_dir = base.join("evil-dir-link");
            symlink(&state_dir, &evil_dir).unwrap();
            let err_dir =
                AdbSessionAuth::load_or_create_at(&evil_dir.join("adb-session.key")).unwrap_err();
            assert_eq!(err_dir.kind(), io::ErrorKind::PermissionDenied);

            // World-readable key file MUST be rejected!
            fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).unwrap();
            let err_perm = AdbSessionAuth::load_or_create_at(&key_path).unwrap_err();
            assert_eq!(err_perm.kind(), io::ErrorKind::PermissionDenied);

            // Shared `/tmp` and `/private/tmp` paths MUST be rejected!
            let err_tmp =
                AdbSessionAuth::load_or_create_at(Path::new("/tmp/omni-adb-evil/adb-session.key"))
                    .unwrap_err();
            assert_eq!(err_tmp.kind(), io::ErrorKind::PermissionDenied);
            let err_ptmp = ensure_secure_dir(Path::new("/private/tmp/omni-adb-evil")).unwrap_err();
            assert_eq!(err_ptmp.kind(), io::ErrorKind::PermissionDenied);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn service_classification_and_permissive_audit_chain() {
        // Read-only services
        assert_eq!(classify_adb_service_mutating("shell:getprop ro.product.model"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:dumpsys battery"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:dumpsys battery 2>/dev/null"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:cat /proc/meminfo"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:ip addr"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:ip route show"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:ifconfig wlan0"), (false, false));
        assert_eq!(classify_adb_service_mutating("shell:sort -u"), (false, false));
        assert_eq!(classify_adb_service_mutating("sync:LIST:/sdcard"), (false, false));
        assert_eq!(classify_adb_service_mutating("host:devices-l"), (false, false));
        assert_eq!(classify_adb_service_mutating("host:version"), (false, false));

        // Mutating services
        assert_eq!(classify_adb_service_mutating("shell:input tap 100 200"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:am start -n com.example/.Main"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:pm install -r /data/local/tmp/a.apk"), (true, true));
        assert_eq!(classify_adb_service_mutating("sync:SEND:/data/local/tmp/a.apk"), (true, true));
        assert_eq!(classify_adb_service_mutating("tcpip:5555"), (true, true));
        assert_eq!(classify_adb_service_mutating("host:kill"), (true, true));

        // Shell smuggling & bypass resistance (all 5+ vectors MUST fail-closed as `(true, true)`)
        assert_eq!(
            classify_adb_service_mutating("shell:getprop ro.product.model; rm -rf /sdcard"),
            (true, true)
        );
        assert_eq!(
            classify_adb_service_mutating("shell:dumpsys battery && pm uninstall com.app"),
            (true, true)
        );
        assert_eq!(
            classify_adb_service_mutating("shell:getprop $(reboot)"),
            (true, true)
        );
        // 1. Escaped quote smuggling
        assert_eq!(
            classify_adb_service_mutating(r#"shell:echo \" ; pm uninstall com.victim"#),
            (true, true)
        );
        // 2. Unclosed quote smuggling
        assert_eq!(
            classify_adb_service_mutating("shell:echo \"unclosed ; pm uninstall com.victim"),
            (true, true)
        );
        // 3. Path traversal under /proc/
        assert_eq!(
            classify_adb_service_mutating("shell:cat /proc/../data/system/adb_keys"),
            (true, true)
        );
        // 4. Mutating args on allowlisted ip/ifconfig/sort
        assert_eq!(classify_adb_service_mutating("shell:ip route flush"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:ip link del wlan0"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:ifconfig wlan0 down"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:sort -o /sdcard/pwn"), (true, true));
        assert_eq!(classify_adb_service_mutating("shell:sort --output=/sdcard/pwn"), (true, true));
        // 5. Non-token-bounded 2>/dev/null
        assert_eq!(
            classify_adb_service_mutating("shell:echo foo2>/dev/null"),
            (true, true)
        );

        let hook = PermissiveAuditHook::new();
        let d1 = hook.authorize_and_audit(&AdbActionRequest {
            lane: ClientLane::ExternalAdb { peer_pid: None },
            origin: "external-adb".into(),
            serial: "USB1".into(),
            service: "shell:getprop ro.product.model".into(),
            command_summary: "shell:getprop ro.product.model".into(),
            is_mutating: false,
            prefilter_flagged: false,
        });
        let d2 = hook.authorize_and_audit(&AdbActionRequest {
            lane: ClientLane::ExternalAdb { peer_pid: None },
            origin: "external-adb".into(),
            serial: "USB1".into(),
            service: "shell:input tap 1 2".into(),
            command_summary: "shell:input tap 1 2".into(),
            is_mutating: true,
            prefilter_flagged: true,
        });
        assert!(d1.allowed && d2.allowed);
        assert_eq!(d1.audit_hash.len(), 64);
        assert_ne!(d1.audit_hash, d2.audit_hash);
        assert_eq!(hook.count(), 2);
        assert_eq!(hook.last_hash(), d2.audit_hash);

        // Secret redaction matches AOSP `host:pair:<password>:<address>` for both IPv4 & IPv6!
        let red_pair_v4 = redact_adb_service_secrets("host:pair:849201:192.0.2.10:37123");
        assert_eq!(red_pair_v4, "host:pair:<REDACTED>:192.0.2.10:37123");
        assert!(!red_pair_v4.contains("849201"));

        let red_pair_v6 = redact_adb_service_secrets("host:pair:296705:[2001:db8::1]:37888");
        assert_eq!(red_pair_v6, "host:pair:<REDACTED>:[2001:db8::1]:37888");
        assert!(!red_pair_v6.contains("296705"));

        let red_hello = redact_adb_service_secrets(
            "host:omni-hello:omni-gui:1750000000000:0011223344556677:deadbeef",
        );
        assert_eq!(red_hello, "host:omni-hello:omni-gui:<REDACTED>");
        assert!(!red_hello.contains("deadbeef"));
    }

    #[cfg(unix)]
    #[test]
    fn unix_socket_peer_cred_inspection_returns_current_pid_and_uid() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let cred = inspect_unix_peer_cred(&a);
        assert_eq!(cred.pid, Some(std::process::id()));
        assert_eq!(cred.uid, Some(unsafe { libc::geteuid() } as u32));
    }

    #[test]
    fn private_runtime_temp_dir_avoids_shared_tmp_and_is_secure() {
        let dir = private_runtime_temp_dir();
        assert!(
            reject_shared_tmp_path(&dir).is_ok(),
            "private_runtime_temp_dir must never return shared /tmp: {}",
            dir.display()
        );
        assert!(
            ensure_secure_dir(&dir).is_ok(),
            "private_runtime_temp_dir must satisfy ensure_secure_dir: {}",
            dir.display()
        );
    }
}
