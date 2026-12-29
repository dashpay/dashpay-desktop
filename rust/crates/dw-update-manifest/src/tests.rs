//! Fixtures: testdata/gen.sh, made with GnuPG as the owner's script makes
//! them. Checked at 2026-12-05T18:00:00Z by a copy running 1.0.0.

use std::path::PathBuf;

use super::*;

const PLATFORMS: &[&str] = &["linux-x86_64-appimage", "linux-x86_64"];

fn now() -> OffsetDateTime {
    utc("2026-12-05T18:00:00Z").unwrap()
}

fn running() -> Version {
    Version::new(1, 0, 0)
}

fn path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(path(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn text(rel: &str) -> String {
    String::from_utf8(read(rel)).unwrap()
}

fn fpr(name: &str) -> String {
    text(&format!("keys/{name}.fpr")).trim().to_owned()
}

fn key(name: &str) -> OwnerKey {
    OwnerKey::pinned(&text(&format!("keys/{name}.asc")), &fpr(name), &[]).unwrap()
}

/// `manifests/<name>.json` with its armored signature by the owner.
fn check_named(name: &str) -> Result<Option<Offer>, Rejection> {
    check_signed(&key("owner"), name, &format!("{name}.json.asc"))
}

fn check_signed(key: &OwnerKey, manifest: &str, sig: &str) -> Result<Option<Offer>, Rejection> {
    check(
        std::slice::from_ref(key),
        &read(&format!("manifests/{manifest}.json")),
        &read(&format!("manifests/{sig}")),
        now(),
        &running(),
        PLATFORMS,
    )
}

fn sig_refused(r: Result<Option<Offer>, Rejection>) -> String {
    match r {
        Err(Rejection::Signature(why)) => why,
        other => panic!("expected a refused signature, got {other:?}"),
    }
}

#[test]
fn a_payload_of_512_mib_is_allowed_but_one_byte_more_is_refused() {
    let mut manifest: Manifest = serde_json::from_slice(&read("manifests/good.json")).unwrap();
    let version = Version::parse(&manifest.version).unwrap();
    let entry = manifest.platforms.get_mut(PLATFORMS[0]).unwrap();
    entry.size = 512 * 1024 * 1024;
    entry.check(&version).unwrap();
    entry.size += 1;
    assert_eq!(entry.check(&version), Err(Rejection::Size(entry.size)));
}

#[test]
fn a_good_manifest_offers_the_platforms_file() {
    let offer = check_named("good").unwrap().unwrap();
    assert_eq!(*offer.version(), Version::new(1, 0, 1));
    assert_eq!(offer.platform(), "linux-x86_64-appimage");
    assert_eq!(
        offer.url(),
        "https://github.com/dashpay/dashpay-desktop/releases/download/v1.0.1/dashpay-desktop-1.0.1-linux-x86_64.AppImage"
    );
    assert_eq!(offer.size(), 3);
    assert_eq!(offer.sha256().as_slice(), Sha256::digest(b"foo").as_slice());
    assert_eq!(offer.expires(), utc("2027-06-03T17:00:00Z").unwrap());
}

#[test]
fn each_platform_gets_its_own_entry() {
    let m = read("manifests/good.json");
    let s = read("manifests/good.json.asc");
    let owner = [key("owner")];
    let pick = |p: &[&str]| check(&owner, &m, &s, now(), &running(), p);
    assert_eq!(
        pick(&["windows-x86_64-nsis", "windows-x86_64"])
            .unwrap()
            .unwrap()
            .platform()
            .to_owned(),
        "windows-x86_64-nsis"
    );
    assert_eq!(
        pick(&["darwin-aarch64-app", "darwin-aarch64"])
            .unwrap()
            .unwrap()
            .platform()
            .to_owned(),
        "darwin-aarch64-app"
    );
    assert_eq!(
        pick(&["linux-aarch64-appimage", "linux-aarch64"]),
        Err(Rejection::Platform(
            "linux-aarch64-appimage or linux-aarch64".into()
        ))
    );
    assert_eq!(
        pick(&[]),
        Err(Rejection::Platform(String::new())),
        "a copy with no platform key installs nothing"
    );
}

#[test]
fn a_binary_signature_and_an_rsa_key_verify_too() {
    assert!(check_signed(&key("owner"), "good", "good.json.bin.sig").is_ok_and(|o| o.is_some()));
    assert!(check_signed(&key("rsa"), "good", "good.json.rsa.asc").is_ok_and(|o| o.is_some()));
}

#[test]
fn a_missing_signature_is_refused() {
    let r = check(
        &[key("owner")],
        &read("manifests/good.json"),
        b"",
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(sig_refused(r), "there is no signature");
}

#[test]
fn a_signature_by_another_key_is_refused() {
    let why = sig_refused(check_signed(&key("owner"), "good", "good.json.other.asc"));
    assert_eq!(why, "not made by a pinned owner key");
    // The owner's real signature, with another key pinned.
    let why = sig_refused(check_signed(&key("other"), "good", "good.json.asc"));
    assert_eq!(why, "not made by a pinned owner key");
    let why = sig_refused(check_signed(&key("rsa"), "good", "good.json.asc"));
    assert_eq!(why, "not made by a pinned owner key");
}

#[test]
fn a_changed_manifest_is_refused() {
    let mut m = read("manifests/good.json");
    let at = m.windows(5).position(|w| w == b"1.0.1").unwrap();
    m[at + 4] = b'9';
    let r = check(
        &[key("owner")],
        &m,
        &read("manifests/good.json.asc"),
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(sig_refused(r), "not made by a pinned owner key");
    // A signature of another manifest.
    let r = check(
        &[key("owner")],
        &read("manifests/good.json"),
        &read("manifests/expired.json.asc"),
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(sig_refused(r), "not made by a pinned owner key");
}

#[test]
fn malformed_or_weak_signatures_are_refused() {
    for (sig, why) in [
        ("good.json.sha1.asc", "a weak or unknown hash"),
        ("good.json.text.asc", "not a signature over binary data"),
        ("good.json.two.asc", "2 signatures, not one"),
        ("good.json.clearsigned.asc", "not a detached signature"),
    ] {
        assert_eq!(
            sig_refused(check_signed(&key("owner"), "good", sig)),
            why,
            "{sig}"
        );
    }
    let m = read("manifests/good.json");
    for garbage in [
        &b"not a signature"[..],
        b"-----BEGIN PGP SIGNATURE-----\n\nAAAA\n-----END PGP SIGNATURE-----\n",
        &[0u8; 64][..],
        &vec![b'a'; MAX_SIGNATURE + 1][..],
    ] {
        let r = check(&[key("owner")], &m, garbage, now(), &running(), PLATFORMS);
        assert!(matches!(r, Err(Rejection::Signature(_))), "{r:?}");
    }
}

#[test]
fn a_revoked_or_expired_signing_subkey_is_refused() {
    // Its only signing subkey is revoked: it pins nothing.
    let revoked = text("keys/revoked.asc");
    assert_eq!(
        pin_refusal(&revoked, &fpr("revoked"), &[]),
        "the pinned key has no key that may sign"
    );
    let why = sig_refused(check_signed(
        &key("expired"),
        "good",
        "good.json.expired-key.asc",
    ));
    assert_eq!(why, "made after the signing key expired");
    // Made while it was valid, but it has expired since.
    let why = sig_refused(check_signed(
        &key("expired"),
        "good",
        "good.json.before-expiry.asc",
    ));
    assert_eq!(why, "the signing key has expired");
    // It could sign for its 100 s.
    let made = {
        let k = SignedPublicKey::from_string(&text("keys/expired.asc"))
            .unwrap()
            .0;
        u64::from(k.public_subkeys[0].key.created_at().as_secs())
    };
    let expired = key("expired");
    assert_eq!(expired.signers(made + 99).len(), 1);
    assert!(expired.signers(made + 100).is_empty());
}

#[test]
fn every_content_rule_is_enforced() {
    use Rejection as R;
    type Expected = fn(&Rejection) -> bool;
    // Keep this aligned with the signed size-huge fixture. It remains over the cap
    // when MAX_PAYLOAD is lowered, so the test checks the actual refused size.
    const SIZE_HUGE: u64 = 1 << 30 | 1;
    let cases: &[(&str, Expected)] = &[
        ("channel-candidate", |r| {
            *r == R::Channel("candidate".into())
        }),
        ("product-other", |r| *r == R::Product("other-app".into())),
        ("schema-2", |r| *r == R::Malformed("schema 2".into())),
        (
            "unknown-field",
            |r| matches!(r, R::Malformed(m) if m.contains("unknown field")),
        ),
        (
            "platform-unknown-field",
            |r| matches!(r, R::Malformed(m) if m.contains("unknown field")),
        ),
        ("version-prerelease", |r| {
            *r == R::Version("1.0.1-rc.1".into())
        }),
        ("version-build", |r| {
            *r == R::Version("1.0.1+build.5".into())
        }),
        ("expired", |r| {
            *r == R::Expired("2026-12-05T17:59:59Z".into())
        }),
        ("not-yet-released", |r| {
            *r == R::NotYetValid("2026-12-05T19:00:01Z".into())
        }),
        ("validity-too-long", |r| matches!(r, R::Validity(..))),
        ("expires-before-released", |r| matches!(r, R::Validity(..))),
        (
            "time-not-utc",
            |r| matches!(r, R::Malformed(m) if m.contains("YYYY")),
        ),
        (
            "time-fraction",
            |r| matches!(r, R::Malformed(m) if m.contains("YYYY")),
        ),
        (
            "url-other-host",
            |r| matches!(r, R::Url(u) if u.starts_with("https://example.com/")),
        ),
        (
            "url-other-tag",
            |r| matches!(r, R::Url(u) if u.contains("/v1.0.0/")),
        ),
        ("url-subpath", |r| matches!(r, R::Url(_))),
        ("url-query", |r| matches!(r, R::Url(_))),
        ("url-http", |r| matches!(r, R::Url(_))),
        ("platform-missing", |r| matches!(r, R::Platform(_))),
        ("size-zero", |r| *r == R::Size(0)),
        ("size-huge", |r| {
            *r == R::Size(SIZE_HUGE) && SIZE_HUGE > MAX_PAYLOAD
        }),
        ("sha-uppercase", |r| matches!(r, R::Hash(_))),
        ("sha-short", |r| *r == R::Hash("2c26b46b".into())),
    ];
    for (name, expected) in cases {
        match check_named(name) {
            Err(r) if expected(&r) => {}
            other => panic!("{name}: {other:?}"),
        }
    }
}

#[test]
fn a_same_or_older_version_is_never_offered() {
    assert_eq!(check_named("version-same"), Ok(None));
    assert_eq!(check_named("version-older"), Ok(None));
    // Nor the good one, to a copy that already runs it or something newer.
    for v in [Version::new(1, 0, 1), Version::new(1, 1, 0)] {
        let r = check(
            &[key("owner")],
            &read("manifests/good.json"),
            &read("manifests/good.json.asc"),
            now(),
            &v,
            PLATFORMS,
        );
        assert_eq!(r, Ok(None), "{v}");
    }
}

#[test]
fn the_validity_window_is_checked_at_its_edges() {
    let m = read("manifests/good.json");
    let s = read("manifests/good.json.asc");
    let at = |t: &str| {
        check(
            &[key("owner")],
            &m,
            &s,
            utc(t).unwrap(),
            &running(),
            PLATFORMS,
        )
    };
    assert!(
        at("2026-12-05T16:00:00Z").is_ok_and(|o| o.is_some()),
        "within the clock skew"
    );
    assert_eq!(
        at("2026-12-05T15:59:59Z"),
        Err(Rejection::NotYetValid("2026-12-05T17:00:00Z".into()))
    );
    assert!(at("2027-06-03T16:59:59Z").is_ok_and(|o| o.is_some()));
    assert_eq!(
        at("2027-06-03T17:00:00Z"),
        Err(Rejection::Expired("2027-06-03T17:00:00Z".into()))
    );
}

#[test]
fn an_oversized_manifest_is_refused_before_its_signature() {
    let r = check(
        &[key("owner")],
        &vec![b' '; MAX_MANIFEST + 1],
        b"",
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(
        r,
        Err(Rejection::Malformed("the manifest is too large".into()))
    );
}

fn pin_refusal(armored: &str, fingerprint: &str, refused: &[&str]) -> String {
    match OwnerKey::pinned(armored, fingerprint, refused) {
        Err(Rejection::Unpinned(why)) => why,
        other => panic!("expected no pin, got {other:?}"),
    }
}

/// The keys this repository pins (docs/release): the stable release key
/// signs with itself and never expires; the owner's key, the offline backup,
/// signs with its signing subkey until 2028-08-16. Its expired signing
/// subkeys are not pinned.
#[test]
fn the_repositorys_owner_keys_pin_their_signers() {
    let root = path("../../../..");
    let ids: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("docs/release/signing-identities.json")).unwrap(),
    )
    .unwrap();
    let ci = ids["ci_pgp_fingerprint"].as_str().unwrap();
    let pin = |file: &str, field: &str| {
        let asc = std::fs::read_to_string(root.join("docs/release").join(file)).unwrap();
        OwnerKey::pinned(&asc, ids[field].as_str().unwrap(), &[ci]).unwrap()
    };
    let primary = pin("release-key.asc", "pgp_fingerprint");
    let backup = pin("release-backup-key.asc", "pgp_backup_fingerprint");
    assert_eq!(
        primary.fingerprint(),
        "ECD49C103E7D3D731285265B0A6C10C8E8E3EF6E"
    );
    assert_eq!(
        backup.fingerprint(),
        "29590362EC878A81FD3C202B52527BEDABE87984"
    );
    let at = |t: &str| utc(t).unwrap().unix_timestamp() as u64;
    for t in ["2026-12-22T18:00:00Z", "2036-12-22T18:00:00Z"] {
        assert_eq!(
            primary.signers(at(t)),
            ["ECD49C103E7D3D731285265B0A6C10C8E8E3EF6E"]
        );
    }
    // The backup key signs only with its signing subkey.
    assert_eq!(
        backup.signers(at("2026-12-22T18:00:00Z")),
        ["D7E6BFBF42F2156438576D82B5675DB01F917CFA"]
    );
    assert!(backup.signers(at("2028-08-17T00:00:00Z")).is_empty());
    // The owner's real signature does not stand in for a test key's, nor
    // the other way round.
    let r = check(
        &[primary, backup],
        &read("manifests/good.json"),
        &read("manifests/good.json.asc"),
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(sig_refused(r), "not made by a pinned owner key");
}

/// A key with a signing subkey signs with it, never with its primary key,
/// even when the primary key may sign.
#[test]
fn a_key_with_a_signing_subkey_never_signs_with_its_primary() {
    let both = key("both");
    assert_eq!(both.signers(0).len(), 1);
    assert_ne!(both.signers(0)[0], fpr("both"));
    assert!(check_signed(&both, "good", "good.json.both-subkey.asc").is_ok_and(|o| o.is_some()));
    let why = sig_refused(check_signed(&both, "good", "good.json.both-primary.asc"));
    assert_eq!(why, "not made by a pinned owner key");
    // A key without one signs with its primary key.
    assert_eq!(key("rsa").signers(0), [fpr("rsa")]);
}

#[test]
fn any_pinned_key_may_sign() {
    let keys = [key("other"), key("owner")];
    for sig in ["good.json.asc", "good.json.other.asc"] {
        let r = check(
            &keys,
            &read("manifests/good.json"),
            &read(&format!("manifests/{sig}")),
            now(),
            &running(),
            PLATFORMS,
        );
        assert!(r.is_ok_and(|o| o.is_some()), "{sig}");
    }
    let r = check(
        &[] as &[OwnerKey],
        &read("manifests/good.json"),
        &read("manifests/good.json.asc"),
        now(),
        &running(),
        PLATFORMS,
    );
    assert_eq!(sig_refused(r), "not made by a pinned owner key");
}

#[test]
fn a_pin_must_be_one_key_with_that_fingerprint() {
    let owner = text("keys/owner.asc");
    assert_eq!(key("owner").fingerprint(), fpr("owner"));
    assert!(OwnerKey::pinned(&owner, &fpr("owner").to_lowercase(), &[]).is_ok());
    assert!(pin_refusal(&owner, &fpr("other"), &[]).starts_with("the pinned key is "));
    assert_eq!(
        pin_refusal(&text("keys/owner-and-other.asc"), &fpr("owner"), &[]),
        "2 keys are pinned, not one"
    );
    assert_eq!(pin_refusal(&owner, "", &[]), "no fingerprint is pinned");
    assert_eq!(
        pin_refusal(&owner, &fpr("owner")[..39], &[]),
        "no fingerprint is pinned"
    );
    let broken = owner.replace(&owner[200..220], "AAAAAAAAAAAAAAAAAAAA");
    assert!(pin_refusal(&broken, &fpr("owner"), &[]).starts_with("the pinned key"));
}

#[test]
fn cis_key_is_never_the_owner_key() {
    let owner = text("keys/owner.asc");
    let ci = fpr("owner");
    assert!(pin_refusal(&owner, &ci, &[&ci.to_lowercase()]).ends_with("is a refused key"));
    // CI's key as a subkey of the pinned one.
    let subkey = {
        let k = SignedPublicKey::from_string(&owner).unwrap().0;
        hex::encode_upper(k.public_subkeys[0].key.fingerprint().as_bytes())
    };
    assert!(pin_refusal(&owner, &ci, &[&subkey]).starts_with("the pinned key carries "));
}

fn offer() -> Offer {
    check_named("good").unwrap().unwrap()
}

#[test]
fn a_download_never_exceeds_the_signed_size() {
    let offer = offer();
    let mut d = offer.download();
    d.push(b"fo").unwrap();
    assert_eq!(d.received(), 2);
    assert_eq!(d.push(b"oo"), Err(Rejection::TooLarge(3)));
    d.push(b"o").unwrap();
    assert_eq!(d.finish(), Ok(b"foo".to_vec()));
}

#[test]
fn a_download_must_match_the_signed_size_and_hash() {
    let offer = offer();
    let mut d = offer.download();
    d.push(b"fo").unwrap();
    assert_eq!(d.finish(), Err(Rejection::SizeMismatch { got: 2, want: 3 }));
    let mut d = offer.download();
    d.push(b"bar").unwrap();
    assert_eq!(d.finish(), Err(Rejection::HashMismatch));
    assert_eq!(offer.check_bytes(b"bar"), Err(Rejection::HashMismatch));
    assert_eq!(
        offer.check_bytes(b"food"),
        Err(Rejection::SizeMismatch { got: 4, want: 3 })
    );
    assert_eq!(offer.check_bytes(b"foo"), Ok(()));
}

#[test]
fn the_install_handoff_signs_only_the_checked_bytes() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    let offer = offer();
    assert_eq!(offer.handoff(b"bar").unwrap_err(), Rejection::HashMismatch);
    let h = offer.handoff(b"foo").unwrap();
    let pk = minisign::PublicKeyBox::from_string(
        &String::from_utf8(b64.decode(&h.pubkey).unwrap()).unwrap(),
    )
    .unwrap()
    .into_public_key()
    .unwrap();
    let sig = minisign::SignatureBox::from_string(
        &String::from_utf8(b64.decode(&h.signature).unwrap()).unwrap(),
    )
    .unwrap();
    minisign::verify(&pk, &sig, Cursor::new(b"foo"), true, false, false).unwrap();
    assert!(minisign::verify(&pk, &sig, Cursor::new(b"bar"), true, false, false).is_err());
    // The plugin reads the signed version from the `version:` field.
    let comment = sig.trusted_comment().unwrap();
    assert_eq!(
        comment.split('\t').find_map(|f| f.strip_prefix("version:")),
        Some("1.0.1")
    );
    // Every install gets a key of its own.
    assert_ne!(offer.handoff(b"foo").unwrap().pubkey, h.pubkey);
}
