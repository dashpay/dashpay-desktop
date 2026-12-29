//! The stable update manifest (#1929). The owner signs it offline with
//! `gpg --detach-sign`; the app checks it against the OpenPGP key pinned at
//! build time before it downloads anything, and checks the download against
//! it before it installs anything. Nothing CI or GitHub holds can sign it.
//!
//! The manifest names the channel, the version, when it was released and
//! when it expires, and for each platform the file's URL, SHA-256 and size
//! (docs/release/STABLE-UPDATES.md).

use std::collections::BTreeMap;
use std::io::Cursor;

use pgp::composed::{Deserializable, DetachedSignature, SignedPublicKey};
use pgp::crypto::hash::HashAlgorithm;
use pgp::packet::{Signature, SignatureType};
use pgp::types::{KeyDetails, Timestamp};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub const PRODUCT: &str = "dashpay-desktop";
pub const CHANNEL: &str = "stable";
pub const SCHEMA: u32 = 1;
/// Every download is a file of the release it names, on this repository.
pub const RELEASE_DOWNLOADS: &str = "https://github.com/dashpay/dashpay-desktop/releases/download/";
/// The largest file a manifest may name. Stable downloads are held in memory,
/// so keep the cap aligned with the candidate updater's memory bound.
pub const MAX_PAYLOAD: u64 = 512 * 1024 * 1024;
pub const MAX_MANIFEST: usize = 64 * 1024;
pub const MAX_SIGNATURE: usize = 16 * 1024;
/// How far ahead of this machine's clock a release time may be.
const CLOCK_SKEW: time::Duration = time::Duration::hours(1);
/// The longest a manifest may be valid.
const MAX_VALIDITY: time::Duration = time::Duration::days(366);

/// Why a manifest, its signature or a download is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Rejection {
    #[error("no owner key is pinned: {0}")]
    Unpinned(String),
    #[error("the manifest signature is refused: {0}")]
    Signature(String),
    #[error("the manifest is malformed: {0}")]
    Malformed(String),
    #[error("the manifest is for {0:?}, not {PRODUCT}")]
    Product(String),
    #[error("the manifest is for the {0:?} channel, not {CHANNEL}")]
    Channel(String),
    #[error("the manifest expired at {0}")]
    Expired(String),
    #[error("the manifest's release time {0} is in the future")]
    NotYetValid(String),
    #[error("the manifest's validity is out of bounds: {0} to {1}")]
    Validity(String, String),
    #[error("{0:?} is not a stable version")]
    Version(String),
    #[error("the manifest has no entry for {0}")]
    Platform(String),
    #[error("{0:?} is not a file of this release")]
    Url(String),
    #[error("{0} bytes is not a valid size")]
    Size(u64),
    #[error("{0:?} is not a SHA-256 hash")]
    Hash(String),
    #[error("the download is larger than the signed {0} bytes")]
    TooLarge(u64),
    #[error("the download has {got} bytes, the manifest {want}")]
    SizeMismatch { got: u64, want: u64 },
    #[error("the download's SHA-256 is not the manifest's")]
    HashMismatch,
}

/// The owner's public key, as pinned in the build.
pub struct OwnerKey {
    fingerprint: String,
    /// The primary key, when it may sign, and each signing subkey that is
    /// bound to it and not revoked, with when it expires.
    signers: Vec<Signer>,
}

struct Signer {
    key: SignerKey,
    fingerprint: String,
    expires: Option<u64>,
}

enum SignerKey {
    Primary(pgp::packet::PublicKey),
    Subkey(pgp::packet::PublicSubkey),
}

impl SignerKey {
    fn verifies(&self, sig: &Signature, content: &[u8]) -> bool {
        match self {
            SignerKey::Primary(k) => sig.verify(k, Cursor::new(content)).is_ok(),
            SignerKey::Subkey(k) => sig.verify(k, Cursor::new(content)).is_ok(),
        }
    }
}

impl std::fmt::Debug for OwnerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnerKey")
            .field("fingerprint", &self.fingerprint)
            .field("signers", &self.signers.len())
            .finish()
    }
}

fn unpinned(why: impl Into<String>) -> Rejection {
    Rejection::Unpinned(why.into())
}

/// When a key made at `created` expires, after its newest self-signature.
fn expiry<'a>(created: Timestamp, sigs: impl Iterator<Item = &'a Signature>) -> Option<u64> {
    let newest = sigs.max_by_key(|s| s.created().map(Timestamp::as_secs))?;
    newest
        .key_expiration_time()
        .filter(|d| d.as_secs() != 0)
        .map(|d| u64::from(created.as_secs()) + u64::from(d.as_secs()))
}

impl OwnerKey {
    /// The key in `armored` whose primary fingerprint is `fingerprint` (40
    /// or 64 hex digits). A placeholder in either, a key that is not exactly
    /// one public key with that fingerprint and valid bindings, a revoked
    /// key, or any key or subkey in `refused` (CI's key) is
    /// [`Rejection::Unpinned`]: stable updates stay off.
    pub fn pinned(armored: &str, fingerprint: &str, refused: &[&str]) -> Result<Self, Rejection> {
        let fingerprint = fingerprint.trim().to_ascii_uppercase();
        if !matches!(fingerprint.len(), 40 | 64)
            || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(unpinned("no fingerprint is pinned"));
        }
        let refused: Vec<String> = refused
            .iter()
            .map(|f| f.trim().to_ascii_uppercase())
            .collect();
        if refused.contains(&fingerprint) {
            return Err(unpinned(format!("{fingerprint} is a refused key")));
        }
        if !armored.contains("-----BEGIN PGP PUBLIC KEY BLOCK-----") {
            return Err(unpinned("no public key is pinned"));
        }
        let keys: Vec<SignedPublicKey> = SignedPublicKey::from_string_many(armored)
            .map_err(|e| unpinned(format!("the pinned key does not parse: {e}")))?
            .0
            .collect::<Result<_, _>>()
            .map_err(|e| unpinned(format!("the pinned key does not parse: {e}")))?;
        let [key] = <[SignedPublicKey; 1]>::try_from(keys)
            .map_err(|k| unpinned(format!("{} keys are pinned, not one", k.len())))?;
        let primary = hex::encode_upper(key.primary_key.fingerprint().as_bytes());
        if primary != fingerprint {
            return Err(unpinned(format!(
                "the pinned key is {primary}, not {fingerprint}"
            )));
        }
        key.verify_bindings()
            .map_err(|e| unpinned(format!("the pinned key's bindings do not verify: {e}")))?;
        if !key.details.revocation_signatures.is_empty() {
            return Err(unpinned("the pinned key is revoked"));
        }
        let mut signers = Vec::new();
        let self_sigs: Vec<&Signature> = key
            .details
            .users
            .iter()
            .flat_map(|u| &u.signatures)
            .chain(&key.details.direct_signatures)
            .collect();
        let primary_expires = expiry(key.primary_key.created_at(), self_sigs.iter().copied());
        let mut signing_subkey = false;
        for sub in &key.public_subkeys {
            let sub_fpr = hex::encode_upper(sub.key.fingerprint().as_bytes());
            if refused.contains(&sub_fpr) {
                return Err(unpinned(format!("the pinned key carries {sub_fpr}")));
            }
            let revoked = sub
                .signatures
                .iter()
                .any(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
            let bindings = sub
                .signatures
                .iter()
                .filter(|s| s.typ() == Some(SignatureType::SubkeyBinding));
            let newest = bindings
                .clone()
                .max_by_key(|s| s.created().map(Timestamp::as_secs));
            if !newest.is_some_and(|s| s.key_flags().sign()) {
                continue;
            }
            signing_subkey = true;
            if revoked {
                continue;
            }
            // A subkey expires with its primary key at the latest.
            let expires = [expiry(sub.key.created_at(), bindings), primary_expires]
                .into_iter()
                .flatten()
                .min();
            signers.push(Signer {
                expires,
                fingerprint: sub_fpr,
                key: SignerKey::Subkey(sub.key.clone()),
            });
        }
        // The primary key signs only for a key with no signing subkey, revoked
        // or expired ones included: a key with one signs with its subkeys.
        let newest_self = self_sigs
            .iter()
            .max_by_key(|s| s.created().map(Timestamp::as_secs));
        if !signing_subkey && newest_self.is_some_and(|s| s.key_flags().sign()) {
            signers.push(Signer {
                expires: primary_expires,
                fingerprint: primary.clone(),
                key: SignerKey::Primary(key.primary_key.clone()),
            });
        }
        if signers.is_empty() {
            return Err(unpinned("the pinned key has no key that may sign"));
        }
        Ok(OwnerKey {
            fingerprint,
            signers,
        })
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The primary key and subkeys that may sign at `now` (Unix seconds):
    /// bound, not revoked, not expired.
    pub fn signers(&self, now: u64) -> Vec<&str> {
        self.signers
            .iter()
            .filter(|s| s.expires.is_none_or(|e| now < e))
            .map(|s| s.fingerprint.as_str())
            .collect()
    }
}

/// `signature` is exactly one OpenPGP signature over the bytes of
/// `content` (`gpg --detach-sign`, armored or not), with SHA-256 or
/// stronger, made by one of `keys` with a primary key or signing subkey
/// that had not expired when it signed and has not expired at `now`.
pub fn verify(
    keys: &[OwnerKey],
    content: &[u8],
    signature: &[u8],
    now: OffsetDateTime,
) -> Result<(), Rejection> {
    let refused = |why: &str| Rejection::Signature(why.into());
    if signature.is_empty() {
        return Err(refused("there is no signature"));
    }
    if signature.len() > MAX_SIGNATURE {
        return Err(refused("the signature is too large"));
    }
    let text = std::str::from_utf8(signature).ok().map(str::trim_start);
    let parsed: Vec<DetachedSignature> = match text {
        Some(t) if t.starts_with("-----BEGIN PGP SIGNATURE-----") => {
            DetachedSignature::from_string_many(t)
                .map_err(|e| Rejection::Signature(e.to_string()))?
                .0
                .collect::<Result<_, _>>()
        }
        Some(t) if t.starts_with("-----") => {
            return Err(refused("not a detached signature"));
        }
        _ => DetachedSignature::from_bytes_many(Cursor::new(signature))
            .map_err(|e| Rejection::Signature(e.to_string()))?
            .collect::<Result<_, _>>(),
    }
    .map_err(|e| Rejection::Signature(e.to_string()))?;
    let [sig] = <[DetachedSignature; 1]>::try_from(parsed)
        .map_err(|s| Rejection::Signature(format!("{} signatures, not one", s.len())))?;
    let sig = sig.signature;
    if sig.typ() != Some(SignatureType::Binary) {
        return Err(refused("not a signature over binary data"));
    }
    if !matches!(
        sig.hash_alg(),
        Some(
            HashAlgorithm::Sha256
                | HashAlgorithm::Sha384
                | HashAlgorithm::Sha512
                | HashAlgorithm::Sha3_256
                | HashAlgorithm::Sha3_512
        )
    ) {
        return Err(refused("a weak or unknown hash"));
    }
    let created = sig
        .created()
        .map(|t| u64::from(t.as_secs()))
        .ok_or_else(|| refused("no creation time"))?;
    let now = u64::try_from(now.unix_timestamp()).unwrap_or(0);
    for signer in keys.iter().flat_map(|k| &k.signers) {
        if signer.key.verifies(&sig, content) {
            return match signer.expires {
                Some(expires) if created >= expires => {
                    Err(refused("made after the signing key expired"))
                }
                Some(expires) if now >= expires => Err(refused("the signing key has expired")),
                _ => Ok(()),
            };
        }
    }
    Err(refused("not made by a pinned owner key"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    product: String,
    channel: String,
    version: String,
    released: String,
    expires: String,
    platforms: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    url: String,
    sha256: String,
    size: u64,
}

/// A newer stable release, from a manifest that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    version: Version,
    /// The manifest's platform key this copy installs.
    platform: String,
    url: String,
    sha256: [u8; 32],
    size: u64,
    expires: OffsetDateTime,
}

/// `YYYY-MM-DDTHH:MM:SSZ`, nothing else.
fn utc(field: &str) -> Result<OffsetDateTime, Rejection> {
    let malformed = || Rejection::Malformed(format!("{field:?} is not YYYY-MM-DDTHH:MM:SSZ"));
    if field.len() != 20 || !field.ends_with('Z') {
        return Err(malformed());
    }
    OffsetDateTime::parse(field, &Rfc3339).map_err(|_| malformed())
}

fn file_name_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Entry {
    fn check(&self, version: &Version) -> Result<[u8; 32], Rejection> {
        let name = self
            .url
            .strip_prefix(RELEASE_DOWNLOADS)
            .and_then(|rest| rest.strip_prefix(&format!("v{version}/")))
            .filter(|name| file_name_ok(name));
        if name.is_none() {
            return Err(Rejection::Url(self.url.clone()));
        }
        if self.size == 0 || self.size > MAX_PAYLOAD {
            return Err(Rejection::Size(self.size));
        }
        let hash = Some(&self.sha256)
            .filter(|h| h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .and_then(|h| hex::decode(h).ok())
            .and_then(|h| <[u8; 32]>::try_from(h).ok());
        hash.ok_or_else(|| Rejection::Hash(self.sha256.clone()))
    }
}

/// Checks a stable manifest and its detached signature at `now`, for a copy
/// running `running` that installs the first of `platforms` the manifest
/// has. In order: the signature (made by one of `keys`), the format, the product,
/// the channel, the release and expiry times, the version, and every
/// platform's URL, size and hash. A manifest that passes but whose version
/// is not newer than `running` is `None`: there is nothing to offer.
pub fn check(
    keys: &[OwnerKey],
    manifest: &[u8],
    signature: &[u8],
    now: OffsetDateTime,
    running: &Version,
    platforms: &[&str],
) -> Result<Option<Offer>, Rejection> {
    if manifest.len() > MAX_MANIFEST {
        return Err(Rejection::Malformed("the manifest is too large".into()));
    }
    verify(keys, manifest, signature, now)?;
    let m: Manifest =
        serde_json::from_slice(manifest).map_err(|e| Rejection::Malformed(e.to_string()))?;
    if m.schema != SCHEMA {
        return Err(Rejection::Malformed(format!("schema {}", m.schema)));
    }
    if m.product != PRODUCT {
        return Err(Rejection::Product(m.product));
    }
    if m.channel != CHANNEL {
        return Err(Rejection::Channel(m.channel));
    }
    let (released, expires) = (utc(&m.released)?, utc(&m.expires)?);
    if expires <= released || expires - released > MAX_VALIDITY {
        return Err(Rejection::Validity(m.released, m.expires));
    }
    if released > now + CLOCK_SKEW {
        return Err(Rejection::NotYetValid(m.released));
    }
    if now >= expires {
        return Err(Rejection::Expired(m.expires));
    }
    let version = Version::parse(&m.version)
        .ok()
        .filter(|v| v.pre.is_empty() && v.build.is_empty() && v.to_string() == m.version)
        .ok_or_else(|| Rejection::Version(m.version.clone()))?;
    let mut hashes = BTreeMap::new();
    for (name, entry) in &m.platforms {
        hashes.insert(name.as_str(), entry.check(&version)?);
    }
    if version <= *running {
        return Ok(None);
    }
    let (platform, entry) = platforms
        .iter()
        .find_map(|p| m.platforms.get_key_value(*p))
        .ok_or_else(|| Rejection::Platform(platforms.join(" or ")))?;
    Ok(Some(Offer {
        sha256: hashes[platform.as_str()],
        version,
        platform: platform.clone(),
        url: entry.url.clone(),
        size: entry.size,
        expires,
    }))
}

/// The bytes of an [`Offer`] as they arrive: never more than its size.
pub struct Download<'a> {
    offer: &'a Offer,
    bytes: Vec<u8>,
}

impl Download<'_> {
    pub fn push(&mut self, chunk: &[u8]) -> Result<(), Rejection> {
        if self.bytes.len() as u64 + chunk.len() as u64 > self.offer.size {
            return Err(Rejection::TooLarge(self.offer.size));
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    pub fn received(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// The whole file, once its size and SHA-256 are the manifest's.
    pub fn finish(self) -> Result<Vec<u8>, Rejection> {
        self.offer.check_bytes(&self.bytes)?;
        Ok(self.bytes)
    }
}

/// What the updater plugin's installer needs: a minisign signature over the
/// checked bytes that names the version, and its public key, both made for
/// this one install with a key that exists only in memory. The plugin
/// installs only minisign-signed bytes; the trust comes from the manifest.
#[derive(Debug, Clone)]
pub struct Handoff {
    /// The public key, as `plugins.updater.pubkey` holds one.
    pub pubkey: String,
    /// The signature, as a feed entry's `signature` holds one.
    pub signature: String,
}

impl Offer {
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The manifest's platform key this copy installs.
    pub fn platform(&self) -> &str {
        &self.platform
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn expires(&self) -> OffsetDateTime {
        self.expires
    }

    pub fn download(&self) -> Download<'_> {
        Download {
            offer: self,
            bytes: Vec::with_capacity(self.size.min(64 << 20) as usize),
        }
    }

    /// `bytes` are this offer's file: its size, then its SHA-256.
    pub fn check_bytes(&self, bytes: &[u8]) -> Result<(), Rejection> {
        if bytes.len() as u64 != self.size {
            return Err(Rejection::SizeMismatch {
                got: bytes.len() as u64,
                want: self.size,
            });
        }
        if Sha256::digest(bytes).as_slice() != self.sha256 {
            return Err(Rejection::HashMismatch);
        }
        Ok(())
    }

    /// A [`Handoff`] for `bytes`, which must be this offer's file.
    pub fn handoff(&self, bytes: &[u8]) -> Result<Handoff, Rejection> {
        use base64::Engine as _;
        self.check_bytes(bytes)?;
        let fail = |e: minisign::PError| Rejection::Signature(format!("install hand-off: {e}"));
        let pair = minisign::KeyPair::generate_unencrypted_keypair().map_err(fail)?;
        let comment = format!("file:{}\tversion:{}", self.platform, self.version);
        let sig = minisign::sign(
            Some(&pair.pk),
            &pair.sk,
            Cursor::new(bytes),
            Some(&comment),
            None,
        )
        .map_err(fail)?;
        let b64 = base64::engine::general_purpose::STANDARD;
        Ok(Handoff {
            pubkey: b64.encode(pair.pk.to_box().map_err(fail)?.to_string()),
            signature: b64.encode(sig.to_string()),
        })
    }
}

#[cfg(test)]
mod tests;
