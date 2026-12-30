use std::io::{Read as _, Write as _};
use std::sync::atomic::AtomicUsize;

use base64::Engine as _;
use serde_json::json;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tauri_plugin_updater::UpdaterExt;

use super::*;

const STABLE: UpdateChannel = UpdateChannel::Stable;
const CANDIDATE: UpdateChannel = UpdateChannel::Candidate;

fn conf(value: &serde_json::Value) -> tauri::Config {
    serde_json::from_value(value.clone()).unwrap()
}

fn shipped() -> serde_json::Value {
    serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
}

fn overlay() -> serde_json::Value {
    serde_json::from_str(include_str!("../tauri.updater.conf.json")).unwrap()
}

fn candidate_overlay() -> serde_json::Value {
    serde_json::from_str(include_str!("../tauri.candidate.conf.json")).unwrap()
}

/// The shipped config as a release candidate is built: the candidate
/// overlay merged.
fn candidate_build() -> serde_json::Value {
    let mut merged = shipped();
    merge(&mut merged, &candidate_overlay());
    merged
}

/// The minisign key ID of a public key as Tauri stores it.
fn key_id(pubkey: &str) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let text = String::from_utf8(b64.decode(pubkey).unwrap()).unwrap();
    let key = b64.decode(text.lines().nth(1).unwrap()).unwrap();
    assert_eq!((key.len(), &key[..2]), (42, &b"Ed"[..]));
    key[2..10]
        .iter()
        .rev()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// JSON merge patch (RFC 7396), as `tauri build --config` merges a file.
fn merge(base: &mut serde_json::Value, patch: &serde_json::Value) {
    match (base, patch) {
        (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge(b.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// The shipped config as a stable tag is built: the overlay merged.
fn stable_build() -> serde_json::Value {
    let mut merged = shipped();
    merge(&mut merged, &overlay());
    merged
}

fn with_pubkey(mut config: serde_json::Value, pubkey: &str) -> serde_json::Value {
    config["plugins"]["updater"]["pubkey"] = json!(pubkey);
    config
}

/// The feeds of `config` in a build that pins an owner key.
fn pinned(config: &serde_json::Value) -> Channels {
    channels_for(&conf(config), true)
}

fn installed(bundle: Option<BundleType>) -> Install {
    Install {
        flatpak: false,
        bundle,
        appimage: true,
        read_only: false,
    }
}

const EVERY_BUNDLE: [Option<BundleType>; 8] = [
    None,
    Some(BundleType::Deb),
    Some(BundleType::Rpm),
    Some(BundleType::AppImage),
    Some(BundleType::Msi),
    Some(BundleType::Nsis),
    Some(BundleType::App),
    Some(BundleType::Dmg),
];

/// A throwaway key pair, made for this run and never written anywhere.
struct TestKey(minisign::KeyPair);

impl TestKey {
    fn new() -> Self {
        TestKey(minisign::KeyPair::generate_unencrypted_keypair().unwrap())
    }

    /// `plugins.updater.pubkey`: the public key file, base64, as
    /// `tauri signer generate` prints it.
    fn pubkey(&self) -> String {
        let text = self.0.pk.to_box().unwrap().to_string();
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    /// A feed entry's `signature`: the .sig file, base64, with the trusted
    /// comment the Tauri CLI writes (`version` `None`: an older CLI's, which
    /// names no version).
    fn sign_as(&self, bytes: &[u8], version: Option<&str>) -> String {
        let comment = match version {
            Some(v) => format!("timestamp:1790000000\tfile:payload\tversion:{v}"),
            None => "timestamp:1790000000\tfile:payload".into(),
        };
        let sig = minisign::sign(
            Some(&self.0.pk),
            &self.0.sk,
            std::io::Cursor::new(bytes),
            Some(&comment),
            None,
        )
        .unwrap();
        base64::engine::general_purpose::STANDARD.encode(sig.to_string())
    }

    fn sign(&self, bytes: &[u8], version: &str) -> String {
        self.sign_as(bytes, Some(version))
    }
}

/// The stable minisign key copies of 0.3.0 trust. Nothing trusts it again.
const RETIRED_KEY_ID: &str = "ED322B963B527B21";

/// The shipped config has no feed and no minisign key: a build without the
/// overlay (main, pull requests, dev) has no updater, pinned key or not.
#[test]
fn the_shipped_build_has_no_updater_and_no_minisign_key() {
    let shipped = shipped();
    assert_eq!(shipped["plugins"]["updater"]["pubkey"], json!(""));
    assert_eq!(shipped["plugins"]["updater"]["endpoints"], json!([]));
    assert!(shipped["bundle"].get("createUpdaterArtifacts").is_none());
    assert_eq!(pinned(&shipped), Channels::default());
    let config = conf(&shipped);
    assert!(!build_has_updater(&config));
    for bundle in EVERY_BUNDLE {
        assert_eq!(
            availability(&config, &installed(bundle), STABLE),
            UpdateAvailability::NotInThisBuild
        );
    }
}

#[test]
fn the_stable_overlay_adds_the_owner_signed_feed() {
    let overlay = overlay();
    assert_eq!(
        overlay["plugins"]["updater"]["endpoints"],
        json!([FEED_URL])
    );
    assert!(overlay["plugins"]["updater"].get("pubkey").is_none());
    assert_eq!(
        FEED_URL,
        "https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json"
    );
    assert_eq!(STABLE_SIGNATURE_URL, format!("{FEED_URL}.asc"));
    assert_eq!(
        pinned(&stable_build()),
        Channels {
            stable: true,
            candidate: false
        }
    );
}

/// Until the owner key is pinned, a stable build reads no feed: Settings
/// says it does not update itself and links to the releases page.
#[test]
fn until_a_key_is_pinned_stable_updates_are_off() {
    let config = conf(&stable_build());
    assert_eq!(channels_for(&config, false), Channels::default());
    assert_eq!(build_channels(&config).stable, owner_keys().is_ok());
    if owner_keys().is_err() {
        assert!(!build_has_updater(&config));
        for bundle in EVERY_BUNDLE {
            assert_eq!(
                availability(&config, &installed(bundle), STABLE),
                UpdateAvailability::NotInThisBuild
            );
        }
    }
}

const OWNER_ASC: &str = include_str!("../../dw-update-manifest/testdata/keys/owner.asc");
const OWNER_FPR: &str = include_str!("../../dw-update-manifest/testdata/keys/owner.fpr");

fn identities(owner: &str, ci: &str) -> String {
    json!({ "schema": 1, "pgp_fingerprint": owner, "ci_pgp_fingerprint": ci }).to_string()
}

fn owner() -> Vec<OwnerKey> {
    pin_owner_keys(
        OWNER_ASC,
        "",
        &identities(OWNER_FPR.trim(), &"0".repeat(40)),
    )
    .unwrap()
}

/// 1.0 ships with stable updates on: the build pins the stable release key
/// and the owner's key as the offline backup.
#[test]
fn the_build_pins_the_owner_keys() {
    let keys = owner_keys().expect("the owner keys are pinned");
    let fingerprints: Vec<&str> = keys.iter().map(OwnerKey::fingerprint).collect();
    assert_eq!(
        fingerprints,
        [
            "ECD49C103E7D3D731285265B0A6C10C8E8E3EF6E",
            "29590362EC878A81FD3C202B52527BEDABE87984"
        ]
    );
    assert_eq!(
        build_channels(&conf(&stable_build())),
        Channels {
            stable: true,
            candidate: false
        }
    );
}

#[test]
fn the_owner_key_is_pinned_from_the_release_key_files() {
    assert_eq!(owner()[0].fingerprint(), OWNER_FPR.trim());
    let refused = |ids: &str| match pin_owner_keys(OWNER_ASC, "", ids) {
        Err(Rejection::Unpinned(why)) => why,
        other => panic!("{other:?}"),
    };
    // CI's key is never the owner key.
    let fpr = OWNER_FPR.trim();
    assert!(refused(&identities(fpr, fpr)).ends_with("is a refused key"));
    assert_eq!(
        refused(&identities(
            "REPLACE_WITH_40_HEX_PRIMARY_PGP_FINGERPRINT",
            ""
        )),
        "no fingerprint is pinned"
    );
    assert!(refused("{").starts_with("signing-identities.json"));
    assert!(refused(&identities(&"A".repeat(40), "")).starts_with("the pinned key is "));
    // A backup that is named must pin too, and must be another key.
    let mut ids: serde_json::Value =
        serde_json::from_str(&identities(OWNER_FPR.trim(), "")).unwrap();
    ids["pgp_backup_fingerprint"] = json!("B".repeat(40));
    assert_eq!(refused(&ids.to_string()), "no public key is pinned");
    ids["pgp_backup_fingerprint"] = json!(OWNER_FPR.trim());
    let same = pin_owner_keys(OWNER_ASC, OWNER_ASC, &ids.to_string());
    assert!(matches!(same, Err(Rejection::Unpinned(w)) if w.ends_with("is a refused key")));
}

/// The stable track trusts only the owner key, and the candidate track
/// sets its own: any minisign key in the config is a stable key coming
/// back, and turns every feed off.
#[test]
fn a_minisign_key_in_the_config_turns_every_feed_off() {
    for key in [
        TestKey::new().pubkey(),
        candidate_pubkey().to_owned(),
        " ".to_owned(),
    ] {
        for config in [stable_build(), candidate_build()] {
            let config = with_pubkey(config, &key);
            assert_eq!(pinned(&config), Channels::default());
            for bundle in EVERY_BUNDLE {
                for preferred in [STABLE, CANDIDATE] {
                    assert!(matches!(
                        availability(&conf(&config), &installed(bundle.clone()), preferred),
                        UpdateAvailability::NotInThisBuild
                    ));
                }
            }
        }
    }
}

/// The flag the plugin itself reads from the shipped config with the
/// overlay: signatures must name the version the feed announces.
#[test]
fn a_stable_build_requires_signed_versions() {
    let config: tauri_plugin_updater::Config =
        serde_json::from_value(stable_build()["plugins"]["updater"].clone()).unwrap();
    assert!(config.require_signed_version);
    assert!(!config.dangerous_insecure_transport_protocol);
    assert_eq!(config.endpoints.len(), 1);
    assert_eq!(config.endpoints[0].as_str(), FEED_URL);
    assert_eq!(config.pubkey, "");
}

#[test]
fn only_the_official_feed_with_signed_versions_counts() {
    let merged = stable_build();
    let with = |path: &str, value: serde_json::Value| {
        let mut c = merged.clone();
        c["plugins"]["updater"][path] = value;
        pinned(&c).any()
    };
    assert!(with("endpoints", json!([FEED_URL])));
    assert!(!with(
        "endpoints",
        json!(["https://example.com/latest.json"])
    ));
    assert!(!with(
        "endpoints",
        json!([FEED_URL, "https://example.com/latest.json"])
    ));
    assert!(!with(
        "endpoints",
        json!(["https://github.com/dashpay/dashpay-desktop/releases/latest/download/latest.json"])
    ));
    assert!(!with("requireSignedVersion", json!(false)));
    let mut dropped = merged.clone();
    dropped["plugins"]["updater"]
        .as_object_mut()
        .unwrap()
        .remove("requireSignedVersion");
    assert!(!pinned(&dropped).any());
    let mut no_plugin = merged.clone();
    no_plugin["plugins"]
        .as_object_mut()
        .unwrap()
        .remove("updater");
    assert!(!pinned(&no_plugin).any());
}

#[test]
fn the_install_decides_in_a_build_with_the_updater() {
    let channels = pinned(&stable_build());
    let of = |install: Install| availability_on(channels, &install, STABLE);
    use UpdateAvailability as A;
    assert_eq!(of(installed(Some(BundleType::AppImage))), A::Available);
    assert_eq!(of(installed(Some(BundleType::Nsis))), A::Available);
    assert_eq!(of(installed(Some(BundleType::App))), A::Available);
    assert_eq!(of(installed(Some(BundleType::Deb))), A::PackageManager);
    assert_eq!(of(installed(Some(BundleType::Rpm))), A::PackageManager);
    assert_eq!(of(installed(None)), A::NotInstalled);
    assert_eq!(of(installed(Some(BundleType::Msi))), A::NotInstalled);
    assert_eq!(
        of(Install {
            appimage: false,
            ..installed(Some(BundleType::AppImage))
        }),
        A::NotInstalled
    );
    assert_eq!(
        of(Install {
            read_only: true,
            ..installed(Some(BundleType::App))
        }),
        A::MoveToApplications
    );
}

#[test]
fn a_mac_app_on_the_disk_image_or_translocated_cannot_replace_itself() {
    for exe in [
        "/Volumes/DashPay Desktop/DashPay Desktop.app/Contents/MacOS/dashpay-desktop",
        "/private/var/folders/x1/abc/T/AppTranslocation/0A1B2C/d/DashPay Desktop.app/Contents/MacOS/dashpay-desktop",
    ] {
        assert!(movable_only(Path::new(exe)), "{exe}");
    }
    for exe in [
        "/Applications/DashPay Desktop.app/Contents/MacOS/dashpay-desktop",
        "/Users/me/Applications/DashPay Desktop.app/Contents/MacOS/dashpay-desktop",
    ] {
        assert!(!movable_only(Path::new(exe)), "{exe}");
    }
}

#[test]
fn a_flatpak_never_updates_itself() {
    for channels in [pinned(&stable_build()), pinned(&shipped())] {
        for bundle in EVERY_BUNDLE {
            let install = Install {
                flatpak: true,
                ..installed(bundle)
            };
            assert_eq!(
                availability_on(channels, &install, STABLE),
                UpdateAvailability::Flatpak
            );
        }
    }
}

#[test]
fn only_newer_stable_releases_are_offered() {
    let v = |s: &str| Version::parse(s).unwrap();
    let current = v("0.6.0");
    assert!(is_offered(&current, &v("0.6.1")));
    assert!(is_offered(&current, &v("1.0.0")));
    assert!(!is_offered(&current, &v("0.6.0")));
    assert!(!is_offered(&current, &v("0.5.9")));
    assert!(!is_offered(&current, &v("0.7.0-rc.1")));
    assert!(!is_offered(&current, &v("0.7.0-dev.3")));
    assert!(!is_offered(&current, &v("0.7.0+build.1")));
    assert!(is_offered(&v("0.7.0-rc.1"), &v("0.7.0")));
}

/// The candidate public key is pinned, is CI's candidate key, and is not a
/// retired one.
#[test]
fn the_candidate_key_is_its_own() {
    let raw = include_str!("../dashpay-desktop-rc-updater.pub");
    assert_eq!(raw, raw.trim(), "no whitespace around the pinned key");
    assert_eq!(candidate_pubkey(), raw);
    assert_eq!(key_id(candidate_pubkey()), "204CD5E2247145F9");
    for retired in [RETIRED_KEY_ID, "7A4629E8E5438F3C", "62E35E5FD661FA21"] {
        assert_ne!(key_id(candidate_pubkey()), retired);
    }
}

/// A release candidate's overlay adds the two feeds and nothing else: no
/// key, no signed artifacts (CI signs them in a job that builds nothing).
/// The stable feed counts only while the owner key is pinned.
#[test]
fn the_candidate_overlay_reads_both_feeds() {
    let overlay = candidate_overlay();
    assert_eq!(
        overlay,
        json!({ "plugins": { "updater": { "endpoints": [FEED_URL, CANDIDATE_FEED_URL] } } })
    );
    assert_eq!(feed_url(CANDIDATE), CANDIDATE_FEED_URL);
    assert_eq!(feed_url(STABLE), FEED_URL);
    assert_ne!(CANDIDATE_FEED_URL, FEED_URL);
    let build = conf(&candidate_build());
    assert_eq!(channels_for(&build, true), BOTH);
    assert_eq!(channels_for(&build, false), CANDIDATE_ONLY);
    assert!(build_has_updater(&build));
    let config: tauri_plugin_updater::Config =
        serde_json::from_value(candidate_build()["plugins"]["updater"].clone()).unwrap();
    assert!(config.require_signed_version);
    assert_eq!(
        pinned(&stable_build()),
        Channels {
            stable: true,
            candidate: false
        }
    );
    let mut foreign = candidate_build();
    foreign["plugins"]["updater"]["endpoints"] =
        json!([CANDIDATE_FEED_URL, "https://example.com/latest.json"]);
    assert_eq!(pinned(&foreign), Channels::default());
    let mut unversioned = candidate_build();
    unversioned["plugins"]["updater"]["requireSignedVersion"] = json!(false);
    assert_eq!(pinned(&unversioned), Channels::default());
}

/// A release candidate updates itself on either track; one without the
/// stable feed only on the candidate track; a build that reads only the
/// stable feed ignores the choice.
#[test]
fn availability_follows_the_chosen_track() {
    use UpdateAvailability as A;
    let candidate = pinned(&candidate_build());
    let stable = pinned(&stable_build());
    let of = |c: &Channels, bundle, preferred| availability_on(*c, &installed(bundle), preferred);
    for bundle in [BundleType::AppImage, BundleType::Nsis, BundleType::App] {
        for preferred in [STABLE, CANDIDATE] {
            assert_eq!(
                of(&candidate, Some(bundle.clone()), preferred),
                A::Available
            );
        }
        assert_eq!(
            of(&CANDIDATE_ONLY, Some(bundle.clone()), STABLE),
            A::NoStableFeed
        );
        assert_eq!(
            of(&CANDIDATE_ONLY, Some(bundle.clone()), CANDIDATE),
            A::Available
        );
        assert_eq!(of(&stable, Some(bundle.clone()), STABLE), A::Available);
        assert_eq!(of(&stable, Some(bundle), CANDIDATE), A::Available);
    }
    for preferred in [STABLE, CANDIDATE] {
        assert_eq!(
            of(&candidate, Some(BundleType::Deb), preferred),
            A::PackageManager
        );
        assert_eq!(of(&candidate, None, preferred), A::NotInstalled);
        let flatpak = Install {
            flatpak: true,
            ..installed(Some(BundleType::AppImage))
        };
        assert_eq!(availability_on(candidate, &flatpak, preferred), A::Flatpak);
        assert_eq!(
            of(&pinned(&shipped()), Some(BundleType::AppImage), preferred),
            A::NotInThisBuild
        );
    }
}

#[test]
fn each_feed_offers_only_its_own_kind_of_release() {
    let v = |s: &str| Version::parse(s).unwrap();
    let rc6 = v("1.0.0-rc.6");
    for newer in ["1.0.0-rc.7", "1.0.0-rc.10", "1.0.1-rc.1", "1.1.0-rc.1"] {
        assert!(is_offered_on(CANDIDATE, &rc6, &v(newer)), "{newer}");
    }
    for not in [
        "1.0.0",
        "1.0.1",
        "1.1.0",
        "1.0.0-rc.6",
        "1.0.0-rc.5",
        "0.9.0",
        "1.0.0-rc.7+build.1",
        "1.0.0-dev.9",
        "1.0.0-signcheck.1",
        "1.0.0-rc.x",
        "1.0.0-rc.7.1",
        "1.0.1-beta.1",
    ] {
        assert!(!is_offered_on(CANDIDATE, &rc6, &v(not)), "{not}");
    }
    assert!(is_offered_on(STABLE, &rc6, &v("1.0.0")));
    assert!(!is_offered_on(STABLE, &rc6, &v("1.0.0-rc.7")));
    assert!(!is_offered_on(STABLE, &rc6, &v("1.0.1-rc.1")));
    assert!(!is_offered_on(CANDIDATE, &v("1.0.0"), &v("1.0.0-rc.9")));
    assert!(!is_offered_on(CANDIDATE, &v("1.0.0"), &v("1.0.0")));
    assert!(is_offered_on(CANDIDATE, &v("1.0.0"), &v("1.0.1-rc.1")));
}

/// A candidate's bundles say `X.Y.Z`; the release workflow's stamp says
/// which candidate it is.
#[test]
fn updates_compare_with_the_stamped_version() {
    let v = |s: &str| Version::parse(s).unwrap();
    let package = v("1.0.0");
    assert_eq!(running_version(&package, "1.0.0-rc.6"), v("1.0.0-rc.6"));
    assert_eq!(running_version(&package, "1.0.0"), v("1.0.0"));
    assert_eq!(running_version(&package, "1.0.0-dev"), v("1.0.0-dev"));
    assert_eq!(running_version(&package, "1.0.1-rc.1"), package);
    assert_eq!(running_version(&package, "0.0.0-rel8"), package);
    assert_eq!(running_version(&package, "not a version"), package);
}

/// Through the plugin, as each track configures it: the candidate track
/// verifies with the candidate key only and offers candidates; the stable
/// track keeps the stable key and offers stable releases only. Both
/// compare with the stamped version, not the bundle's.
#[test]
fn each_track_verifies_with_its_own_key() {
    let stable_key = TestKey::new();
    let candidate_key = TestKey::new();
    let app = app_with_updater("");
    assert_eq!(app.package_info().version.to_string(), "0.1.0");
    let running = Version::parse("0.2.0-rc.1").unwrap();
    let track = |channel, trusted: &TestKey| {
        channel_builder(
            app.updater_builder(),
            channel,
            running.clone(),
            &trusted.pubkey(),
        )
        .unwrap()
        .configure_client(|_| panic!("no request in tests"))
        .build()
        .unwrap()
    };
    // The stable track trusts the one-install key of a hand-off.
    let restore = |channel, version: &str, key: &TestKey| {
        let trusted = if channel == CANDIDATE {
            &candidate_key
        } else {
            &stable_key
        };
        track(channel, trusted)
            .restore_update(feed(version, &key.sign(PAYLOAD, version)))
            .unwrap()
    };
    let code = |e| plugin_error(e, AppCode::UpdateDownload).code_str();

    let rc = restore(CANDIDATE, "0.2.0-rc.2", &candidate_key).expect("rc.2 is offered");
    rc.verify(PAYLOAD).expect("the candidate key verifies");
    let forged = restore(CANDIDATE, "0.2.0-rc.2", &stable_key).unwrap();
    assert_eq!(
        code(forged.verify(PAYLOAD).unwrap_err()),
        "app.update_signature"
    );
    assert!(restore(CANDIDATE, "0.2.0-rc.1", &candidate_key).is_none());
    assert!(restore(CANDIDATE, "0.1.5", &candidate_key).is_none());

    assert!(restore(STABLE, "0.2.0-rc.2", &stable_key).is_none());
    let stable = restore(STABLE, "0.2.0", &stable_key).expect("0.2.0 is offered");
    stable.verify(PAYLOAD).expect("the stable key verifies");
    let ci_signed = restore(STABLE, "0.2.0", &candidate_key).unwrap();
    assert_eq!(
        code(ci_signed.verify(PAYLOAD).unwrap_err()),
        "app.update_signature"
    );
}

/// The app with the updater plugin, configured as the stable build with
/// `pubkey` as the key the plugin trusts: how the plugin itself checks the
/// entries the app hands it.
fn app_with_updater(pubkey: &str) -> tauri::App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    context.config_mut().plugins.0.insert(
        "updater".into(),
        with_pubkey(stable_build(), pubkey)["plugins"]["updater"].clone(),
    );
    mock_builder().plugin(plugin()).build(context).expect("app")
}

/// A `latest.json` with one entry for this system, its package at `url`.
fn feed_at(version: &str, signature: &str, url: &str) -> serde_json::Value {
    let target = tauri_plugin_updater::target().expect("an updater target");
    json!({
        "version": version,
        "notes": "See the release page.",
        "pub_date": "2026-11-29T00:00:00Z",
        "platforms": { target: { "url": url, "signature": signature } }
    })
}

fn feed(version: &str, signature: &str) -> serde_json::Value {
    let url =
        format!("https://github.com/dashpay/dashpay-desktop/releases/download/v{version}/payload");
    feed_at(version, signature, &url)
}

/// The feed entry as the plugin reads it, with no request made.
fn offered(
    app: &tauri::App<MockRuntime>,
    feed: serde_json::Value,
) -> Option<tauri_plugin_updater::Update> {
    app.updater_builder()
        .configure_client(|_| panic!("no request in tests"))
        .build()
        .unwrap()
        .restore_update(feed)
        .unwrap()
}

/// A loopback HTTP server that answers each path `files` gives (with the
/// server's base URL) with its body, and anything else with 404: the real
/// check and download, off the network.
fn serve(files: impl FnOnce(&str) -> Vec<(&'static str, Vec<u8>)>) -> String {
    serve_or("404 Not Found", files)
}

/// [`serve`], answering a path it does not have with `missing`.
fn serve_or(
    missing: &'static str,
    files: impl FnOnce(&str) -> Vec<(&'static str, Vec<u8>)>,
) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let files = files(&base);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let line = String::from_utf8_lossy(&request);
            let path = line.split_whitespace().nth(1).unwrap_or_default();
            let (status, body) = match files.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => ("200 OK", body.clone()),
                None => (missing, Vec::new()),
            };
            // Under /stream/ the body runs until the connection closes, with no length;
            // under /lying/ the length announced is a thousand times the body's.
            let length = if path.starts_with("/stream/") {
                String::new()
            } else if path.starts_with("/lying/") {
                format!("Content-Length: {}\r\n", body.len() * 1000)
            } else {
                format!("Content-Length: {}\r\n", body.len())
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n"
            );
            let _ = stream.write_all(&body);
        }
    });
    base
}

/// The app's check of a feed at `base`, as a keyed build makes it, then
/// the download of what it offers.
fn check_and_download(
    app: &tauri::App<MockRuntime>,
    base: &str,
) -> Result<Vec<u8>, tauri_plugin_updater::Error> {
    let endpoint = format!("{base}/latest.json").parse().unwrap();
    let update = run(app
        .updater_builder()
        .endpoints(vec![endpoint])?
        .no_proxy()
        .build()?
        .check())?
    .expect("the feed offers an update");
    run(update.download(|_, _| {}, || {}))
}

const PAYLOAD: &[u8] = b"the 0.2.0 AppImage";

#[test]
fn a_feed_entry_signed_by_the_release_key_verifies() {
    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    assert_eq!(app.package_info().version.to_string(), "0.1.0");
    let update =
        offered(&app, feed("0.2.0", &key.sign(PAYLOAD, "0.2.0"))).expect("0.2.0 is offered");
    assert_eq!(update.version, "0.2.0");
    update.verify(PAYLOAD).expect("the signature verifies");
}

#[test]
fn a_bad_signature_is_refused() {
    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    let code = |e| plugin_error(e, AppCode::UpdateDownload).code_str();
    // Other bytes than the ones signed.
    let update = offered(&app, feed("0.2.0", &key.sign(PAYLOAD, "0.2.0"))).unwrap();
    let e = update.verify(b"a tampered AppImage").unwrap_err();
    assert_eq!(code(e), "app.update_signature");
    // Signed by another key.
    let stranger = TestKey::new();
    let update = offered(&app, feed("0.2.0", &stranger.sign(PAYLOAD, "0.2.0"))).unwrap();
    let e = update.verify(PAYLOAD).unwrap_err();
    assert_eq!(code(e), "app.update_signature");
    // Not a signature at all.
    let update = offered(&app, feed("0.2.0", "bm90IGEgc2lnbmF0dXJl")).unwrap();
    let e = update.verify(PAYLOAD).unwrap_err();
    assert_eq!(code(e), "app.update_signature");
}

/// Through the app's own check and download, configured as shipped: a
/// signature of the announced version installs; an old signed build
/// relabelled as new, or a signature that names no version, does not.
#[test]
fn the_configured_check_binds_the_signed_version() {
    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    let at = |signature: String| {
        let base = serve(|base| {
            let latest = feed_at("0.2.0", &signature, &format!("{base}/payload"));
            vec![
                ("/latest.json", latest.to_string().into_bytes()),
                ("/payload", PAYLOAD.to_vec()),
            ]
        });
        check_and_download(&app, &base)
    };
    assert_eq!(at(key.sign(PAYLOAD, "0.2.0")).unwrap(), PAYLOAD);
    let relabelled = at(key.sign(PAYLOAD, "0.1.0")).unwrap_err();
    assert!(
        matches!(
            relabelled,
            tauri_plugin_updater::Error::SignedVersionMismatch { .. }
        ),
        "{relabelled}"
    );
    let unversioned = at(key.sign_as(PAYLOAD, None)).unwrap_err();
    assert!(
        matches!(
            unversioned,
            tauri_plugin_updater::Error::MissingSignedVersion
        ),
        "{unversioned}"
    );
    for e in [relabelled, unversioned] {
        assert_eq!(
            plugin_error(e, AppCode::UpdateInstall).code_str(),
            "app.update_signature"
        );
    }
}

/// The candidate feed's URLs are not signed: a candidate's package must be
/// a file of its own release on this repository. The stable track is left
/// to its own manifest.
#[test]
fn a_candidate_downloads_only_from_its_own_release() {
    let ok = |channel, version: &str, url: &str| {
        check_download_url(channel, version, &url.parse().unwrap())
            .map_err(|e| e.code_str().to_string())
    };
    let base = "https://github.com/dashpay/dashpay-desktop/releases/download";
    let rc = "1.0.0-rc.14";
    for file in [
        "dashpay-desktop-1.0.0-rc.14-linux-x86_64.AppImage",
        "dashpay-desktop-1.0.0-rc.14-windows-x64-setup.exe",
        "dashpay-desktop-1.0.0-rc.14-macos-universal.app.tar.gz",
    ] {
        assert_eq!(ok(CANDIDATE, rc, &format!("{base}/v{rc}/{file}")), Ok(()));
    }
    for url in [
        format!("{base}/v1.0.0-rc.13/payload"),
        format!("{base}/v{rc}/"),
        format!("{base}/v{rc}/a/payload"),
        format!("{base}/v{rc}/payload?x=1"),
        format!("{base}/v{rc}/payload#x"),
        format!("{base}/v{rc}/pay%2Fload"),
        format!("{base}/v{rc}x/payload"),
        format!("{base}/{rc}/payload"),
        format!("http://github.com/dashpay/dashpay-desktop/releases/download/v{rc}/payload"),
        format!("https://evil.example/dashpay/dashpay-desktop/releases/download/v{rc}/payload"),
        format!(
            "https://github.com.evil.example/dashpay/dashpay-desktop/releases/download/v{rc}/payload"
        ),
        format!("https://user@github.com/dashpay/dashpay-desktop/releases/download/v{rc}/payload"),
        format!("https://github.com:8443/dashpay/dashpay-desktop/releases/download/v{rc}/payload"),
        format!("https://github.com/someone/dashwallet-desktop/releases/download/v{rc}/payload"),
        "https://github.com/dashpay/dashpay-desktop/releases/latest/download/payload".to_string(),
    ] {
        assert_eq!(
            ok(CANDIDATE, rc, &url),
            Err("app.update_check".to_string()),
            "{url}"
        );
    }
    assert_eq!(ok(STABLE, "1.0.1", "https://example.com/x"), Ok(()));
}

/// The package is held in memory: a response that says more than the cap
/// is refused before its body is read, and one that sends more is given up
/// before the chunk past the cap is kept. What is kept is verified as the
/// plugin verifies it.
#[test]
fn a_download_larger_than_the_cap_is_refused() {
    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    let payload = vec![7u8; 4096];
    let signature = key.sign(&payload, "0.2.0");
    let body = payload.clone();
    let base = serve(move |_| {
        vec![
            ("/payload", body.clone()),
            ("/stream/payload", body.clone()),
            ("/lying/payload", body),
        ]
    });
    let get = |path: &str, max: u64| {
        let entry = feed_at("0.2.0", &signature, &format!("{base}{path}"));
        let update = app
            .updater_builder()
            .no_proxy()
            .build()
            .unwrap()
            .restore_update(entry)
            .unwrap()
            .expect("0.2.0 is offered");
        run(download_capped(&update, max, &|_, _| {})).map_err(|e| e.code_str().to_string())
    };
    assert_eq!(get("/payload", 4096).unwrap(), payload);
    assert_eq!(get("/stream/payload", 4096).unwrap(), payload);
    for path in ["/payload", "/stream/payload"] {
        assert_eq!(
            get(path, 4095),
            Err("app.update_download".to_string()),
            "{path}"
        );
    }
    // An announced length over the cap is refused before the (shorter) body is read.
    let entry = feed_at("0.2.0", &signature, &format!("{base}/lying/payload"));
    let update = app
        .updater_builder()
        .no_proxy()
        .build()
        .unwrap()
        .restore_update(entry)
        .unwrap()
        .expect("0.2.0 is offered");
    let e = run(download_capped(&update, 1_000_000, &|_, _| {})).unwrap_err();
    assert_eq!(e.code_str(), "app.update_download");
    assert!(
        e.message.contains("larger than 1000000 bytes"),
        "{}",
        e.message
    );
    assert_eq!(MAX_DOWNLOAD, 512 * 1024 * 1024);

    let signed_as = |signature: String| {
        let entry = feed_at("0.2.0", &signature, &format!("{base}/payload"));
        let update = app
            .updater_builder()
            .no_proxy()
            .build()
            .unwrap()
            .restore_update(entry)
            .unwrap()
            .expect("0.2.0 is offered");
        run(download_capped(&update, 4096, &|_, _| {})).map_err(|e| e.code_str().to_string())
    };
    for signature in [
        key.sign(b"other bytes", "0.2.0"),
        key.sign(&payload, "0.1.0"),
        key.sign_as(&payload, None),
        TestKey::new().sign(&payload, "0.2.0"),
    ] {
        assert_eq!(
            signed_as(signature),
            Err("app.update_signature".to_string())
        );
    }
}

/// A Latest release without `latest.json` answers 404: "not published".
/// Any other failed answer stays "could not reach the update server".
#[test]
fn only_a_feed_that_answers_404_is_not_published() {
    let app = app_with_updater(&TestKey::new().pubkey());
    for (missing, code) in [
        ("404 Not Found", "app.update_not_published"),
        ("500 Internal Server Error", "app.update_check"),
        ("403 Forbidden", "app.update_check"),
    ] {
        let url = format!("{}/latest.json", serve_or(missing, |_| vec![]));
        let updater = app
            .updater_builder()
            .endpoints(vec![url.parse().unwrap()])
            .unwrap()
            .no_proxy()
            .build()
            .unwrap();
        let Err(e) = run(check_feed(&updater, &url)) else {
            panic!("{missing}: the feed offered an update");
        };
        assert_eq!(e.code_str(), code, "{missing}");
    }
}

#[test]
fn a_downgrade_or_a_pre_release_is_not_offered() {
    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    for version in ["0.1.0", "0.0.9", "0.2.0-rc.1", "0.2.0-dev.7"] {
        let entry = feed(version, &key.sign(PAYLOAD, version));
        assert!(offered(&app, entry).is_none(), "{version} was offered");
    }
}

/// A feed that answers from a script and counts what it is asked; with no
/// answer left it never answers.
#[derive(Default)]
struct FakeFeed {
    /// The stable feed's answers.
    answers: Mutex<Vec<Answer>>,
    candidate_answers: Mutex<Vec<Answer>>,
    checks: AtomicUsize,
    /// The track of each check.
    channels: Mutex<Vec<UpdateChannel>>,
    restarts: Arc<AtomicUsize>,
    reveals: AtomicUsize,
}

impl Feed for Arc<FakeFeed> {
    fn check(&self, channel: UpdateChannel) -> BoxFuture<'_, Answer> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        self.channels.lock().unwrap().push(channel);
        let mut answers = match channel {
            STABLE => &self.answers,
            CANDIDATE => &self.candidate_answers,
        }
        .lock()
        .unwrap();
        if answers.is_empty() {
            return Box::pin(std::future::pending());
        }
        let answer = answers.remove(0);
        Box::pin(async move { answer })
    }

    fn restart(&self) {
        self.restarts.fetch_add(1, Ordering::SeqCst);
    }

    fn reveal(&self) {
        self.reveals.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct FakeRelease {
    version: &'static str,
    download: Option<AppCode>,
    stalls: bool,
    install: Option<AppCode>,
    installs: AtomicUsize,
    downloads: AtomicUsize,
    /// Runs once, while the download is under way.
    during_download: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl FakeRelease {
    fn new(version: &'static str) -> Arc<Self> {
        Arc::new(FakeRelease {
            version,
            ..Default::default()
        })
    }
}

impl Release for FakeRelease {
    fn version(&self) -> String {
        self.version.into()
    }

    fn download<'a>(&'a self, progress: Progress<'a>) -> BoxFuture<'a, Result<Vec<u8>, AppError>> {
        Box::pin(async move {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            progress(5, Some(10));
            if let Some(during) = self.during_download.lock().unwrap().take() {
                during();
            }
            if self.stalls {
                std::future::pending::<()>().await;
            }
            progress(10, Some(10));
            match self.download {
                None => Ok(PAYLOAD.to_vec()),
                Some(code) => Err(AppError::app(code, "refused")),
            }
        })
    }

    fn install(&self, bytes: &[u8]) -> Result<(), AppError> {
        assert_eq!(bytes, PAYLOAD);
        self.installs.fetch_add(1, Ordering::SeqCst);
        match self.install {
            None => Ok(()),
            Some(code) => Err(AppError::app(code, "the installer did not start")),
        }
    }
}

fn session(answers: Vec<Answer>) -> (Updates, Arc<FakeFeed>) {
    session_on(
        Channels {
            stable: true,
            candidate: false,
        },
        answers,
        vec![],
    )
}

/// [`session`] for a build that reads `channels`, with each feed's answers.
fn session_on(
    channels: Channels,
    stable: Vec<Answer>,
    candidate: Vec<Answer>,
) -> (Updates, Arc<FakeFeed>) {
    let fake = Arc::new(FakeFeed {
        answers: Mutex::new(stable),
        candidate_answers: Mutex::new(candidate),
        ..Default::default()
    });
    let updates = Updates::new(
        UpdateAvailability::Available,
        "0.1.0".into(),
        Some(Box::new(Arc::clone(&fake))),
    )
    .with_channels(channels)
    .with_timeouts(Duration::from_millis(200), Duration::from_millis(200))
    .closing_engine(false);
    (updates, fake)
}

const BOTH: Channels = Channels {
    stable: true,
    candidate: true,
};

const CANDIDATE_ONLY: Channels = Channels {
    stable: false,
    candidate: true,
};

/// A feed's answer that offers `version`.
fn offers(version: &'static str) -> Answer {
    Ok(Some(FakeRelease::new(version) as Arc<dyn Release>))
}

fn fails(code: AppCode) -> Answer {
    Err(AppError::app(code, "refused"))
}

/// Updates whose next check offers `release`.
fn offering_later(release: &Arc<FakeRelease>) -> (Updates, Arc<FakeFeed>) {
    session(vec![Ok(Some(release.clone() as Arc<dyn Release>))])
}

fn offering(release: &Arc<FakeRelease>) -> (Updates, Arc<FakeFeed>) {
    let (updates, fake) = session(vec![Ok(Some(release.clone() as Arc<dyn Release>))]);
    run(updates.check(STABLE)).unwrap();
    (updates, fake)
}

fn found(version: &str) -> UpdatePhase {
    UpdatePhase::Found {
        version: version.into(),
    }
}

fn run<T>(f: impl Future<Output = T>) -> T {
    tauri::async_runtime::block_on(f)
}

/// An Install whose engine-closing step finds nothing running.
fn ready() -> std::future::Ready<Result<(), AppError>> {
    std::future::ready(Ok(()))
}

#[test]
fn an_unavailable_copy_fetches_nothing() {
    for availability in [
        UpdateAvailability::NotInThisBuild,
        UpdateAvailability::Flatpak,
        UpdateAvailability::PackageManager,
        UpdateAvailability::NotInstalled,
        UpdateAvailability::MoveToApplications,
    ] {
        let fake = Arc::new(FakeFeed::default());
        let updates = Updates::new(
            availability,
            "0.1.0".into(),
            Some(Box::new(Arc::clone(&fake))),
        );
        assert_eq!(updates.status(STABLE).availability, availability);
        assert_eq!(updates.status(STABLE).phase, UpdatePhase::Idle);
        for e in [
            run(updates.check(STABLE)).unwrap_err(),
            run(updates.install("0.2.0", STABLE, ready)).unwrap_err(),
            updates.restart().unwrap_err(),
        ] {
            assert_eq!(e.code_str(), "app.updates_unavailable");
        }
        assert_eq!(fake.checks.load(Ordering::SeqCst), 0);
        assert_eq!(fake.restarts.load(Ordering::SeqCst), 0);
    }
}

/// On Windows, where installing closes the engine, and elsewhere, where it does not.
#[test]
fn a_found_update_waits_for_install_then_for_restart() {
    for closes_engine in [false, true] {
        let release = FakeRelease::new("0.2.0");
        let (updates, fake) = session(vec![Ok(Some(release.clone() as Arc<dyn Release>))]);
        let updates = updates.closing_engine(closes_engine);
        assert_eq!(
            updates.restart().unwrap_err().code_str(),
            "app.update_state"
        );
        assert_eq!(run(updates.check(STABLE)).unwrap().phase, found("0.2.0"));
        assert_eq!(release.installs.load(Ordering::SeqCst), 0);
        assert_eq!(
            updates.restart().unwrap_err().code_str(),
            "app.update_state"
        );
        // Not the version the user saw.
        assert_eq!(
            run(updates.install("0.3.0", STABLE, ready))
                .unwrap_err()
                .code_str(),
            "app.update_state"
        );
        // Asked about what runs, and closed, before the installer starts; elsewhere nothing is asked.
        let asked = AtomicUsize::new(0);
        let before_close = || {
            asked.fetch_add(1, Ordering::SeqCst);
            assert_eq!(release.installs.load(Ordering::SeqCst), 0);
            std::future::ready(Ok(()))
        };
        let status = run(updates.install("0.2.0", STABLE, before_close)).unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), usize::from(closes_engine));
        assert_eq!(
            status.phase,
            UpdatePhase::Installed {
                version: "0.2.0".into()
            }
        );
        assert_eq!(release.installs.load(Ordering::SeqCst), 1);
        assert_eq!(fake.restarts.load(Ordering::SeqCst), 0);
        // Installed: no second check, no second install.
        assert_eq!(run(updates.check(STABLE)).unwrap().phase, status.phase);
        assert_eq!(fake.checks.load(Ordering::SeqCst), 1);
        assert_eq!(
            run(updates.install("0.2.0", STABLE, ready))
                .unwrap_err()
                .code_str(),
            "app.update_state"
        );
        updates.restart().unwrap();
        assert_eq!(fake.restarts.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn a_refused_signature_installs_nothing_and_keeps_the_offer() {
    let release = Arc::new(FakeRelease {
        version: "0.2.0",
        download: Some(AppCode::UpdateSignature),
        ..Default::default()
    });
    let (updates, _) = offering(&release);
    let e = run(updates.install("0.2.0", STABLE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_signature");
    assert_eq!(release.installs.load(Ordering::SeqCst), 0);
    assert_eq!(updates.status(STABLE).phase, found("0.2.0"));
}

#[test]
fn up_to_date_and_a_failed_check_keep_what_was_known() {
    let (updates, _) = session(vec![
        Ok(None),
        Ok(Some(FakeRelease::new("0.2.0") as Arc<dyn Release>)),
        Err(AppError::app(AppCode::UpdateCheck, "offline")),
    ]);
    assert_eq!(
        run(updates.check(STABLE)).unwrap().phase,
        UpdatePhase::UpToDate
    );
    run(updates.check(STABLE)).unwrap();
    let e = run(updates.check(STABLE)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_check");
    assert_eq!(updates.status(STABLE).phase, found("0.2.0"));
    run(updates.install("0.2.0", STABLE, ready)).unwrap();
}

/// A stalled check or download gives up, and the next check and the
/// install button work again.
#[test]
fn a_stalled_check_or_download_gives_up() {
    let stalls = Arc::new(FakeRelease {
        version: "0.2.0",
        stalls: true,
        ..Default::default()
    });
    let (updates, fake) = session(vec![]);
    let e = run(updates.check(STABLE)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_check");
    assert_eq!(updates.status(STABLE).phase, UpdatePhase::Idle);
    fake.answers
        .lock()
        .unwrap()
        .push(Ok(Some(stalls.clone() as Arc<dyn Release>)));
    assert_eq!(run(updates.check(STABLE)).unwrap().phase, found("0.2.0"));
    let e = run(updates.install("0.2.0", STABLE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_download");
    assert_eq!(updates.status(STABLE).phase, found("0.2.0"));
    assert_eq!(stalls.installs.load(Ordering::SeqCst), 0);
}

/// The Windows installer failing after its hook shut the engine down: the
/// update is not offered again, a restart is.
#[test]
fn a_failed_install_after_the_engine_closed_asks_for_a_restart() {
    let fails = || {
        Arc::new(FakeRelease {
            version: "0.2.0",
            install: Some(AppCode::UpdateInstall),
            ..Default::default()
        })
    };
    let (updates, fake) = offering(&fails());
    let e = run(updates.install("0.2.0", STABLE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_install");
    assert_eq!(updates.status(STABLE).phase, found("0.2.0"));
    assert_eq!(fake.reveals.load(Ordering::SeqCst), 0);

    let (updates, fake) = offering(&fails());
    updates.engine_closed();
    let e = run(updates.install("0.2.0", STABLE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_install");
    // The hook hid the window before the installer ran: it is shown again.
    assert_eq!(fake.reveals.load(Ordering::SeqCst), 1);
    let restart = UpdatePhase::RestartRequired {
        version: "0.2.0".into(),
    };
    assert_eq!(updates.status(STABLE).phase, restart);
    assert_eq!(run(updates.check(STABLE)).unwrap().phase, restart);
    assert_eq!(
        run(updates.install("0.2.0", STABLE, ready))
            .unwrap_err()
            .code_str(),
        "app.update_state"
    );
    updates.restart().unwrap();
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 1);
}

/// Where installing closes the engine, what runs is asked again once the
/// download is done; when something does, the download is kept for the
/// next Install.
#[test]
fn a_busy_engine_after_the_download_keeps_it_ready_to_install() {
    let release = FakeRelease::new("0.2.0");
    let (updates, fake) = session(vec![Ok(Some(release.clone() as Arc<dyn Release>))]);
    let updates = updates.closing_engine(true);
    run(updates.check(STABLE)).unwrap();
    let busy = || std::future::ready(Err(AppError::app(AppCode::UpdateBusy, "Payment")));
    let e = run(updates.install("0.2.0", STABLE, busy)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_busy");
    let downloaded = UpdatePhase::Downloaded {
        version: "0.2.0".into(),
    };
    assert_eq!(updates.status(STABLE).phase, downloaded);
    assert_eq!(release.installs.load(Ordering::SeqCst), 0);
    assert_eq!(run(updates.check(STABLE)).unwrap().phase, downloaded);
    assert_eq!(fake.checks.load(Ordering::SeqCst), 1);
    assert_eq!(
        run(updates.install("0.3.0", STABLE, ready))
            .unwrap_err()
            .code_str(),
        "app.update_state"
    );
    run(updates.install("0.2.0", STABLE, ready)).unwrap();
    assert_eq!(release.downloads.load(Ordering::SeqCst), 1);
    assert_eq!(release.installs.load(Ordering::SeqCst), 1);
}

#[test]
fn release_notes_open_the_page_of_the_release_on_offer() {
    let (updates, _) = session(vec![]);
    assert_eq!(
        updates.notes_url().unwrap_err().code_str(),
        "app.update_state"
    );
    let (updates, _) = offering(&FakeRelease::new("0.2.0"));
    assert_eq!(
        updates.notes_url().unwrap(),
        "https://github.com/dashpay/dashpay-desktop/releases/tag/v0.2.0"
    );
}

#[test]
fn the_app_without_the_updater_reports_it_over_ipc() {
    let demo = crate::ipc_tests::Demo::new();
    let status = demo.ok("update_status", json!({}));
    assert_eq!(
        status,
        json!({
            "availability": "notInThisBuild",
            "phase": { "kind": "idle" },
            "channel": "stable",
            "candidates": false,
        })
    );
    demo.err("check_for_update", json!({}), "app.updates_unavailable");
    demo.err(
        "install_update",
        json!({ "version": "9.9.9" }),
        "app.updates_unavailable",
    );
    demo.err("restart_to_update", json!({}), "app.updates_unavailable");
    let settings = demo.ok("ui_settings", json!({}));
    assert_eq!(settings["checkUpdatesAutomatically"], false);
    let launch = demo.ok("launch_info", json!({}));
    let state = demo.handle().state::<crate::state::AppState>();
    assert_eq!(launch["appVersion"], state.updates.current_version());
}

/// A demo app whose updates are `updates` (offering `release`), checked.
fn demo_offering(updates: Updates) -> crate::ipc_tests::Demo {
    crate::state::set_updates(updates);
    let demo = crate::ipc_tests::Demo::new();
    demo.open();
    assert_eq!(
        demo.ok("check_for_update", json!({}))["phase"]["kind"],
        "found"
    );
    demo
}

fn busy_reason(e: &serde_json::Value) -> &serde_json::Value {
    assert_eq!(e["code"], "app.update_busy", "{e}");
    &e["data"]["reason"]
}

/// Where installing closes the engine (Windows), Install waits for a
/// payment before it downloads anything; Restart always does.
#[test]
fn install_and_restart_wait_for_a_payment() {
    let release = FakeRelease::new("0.2.0");
    let (updates, fake) = offering_later(&release);
    let demo = demo_offering(updates.closing_engine(true));
    let state = demo.handle().state::<crate::state::AppState>();
    let install = json!({ "version": "0.2.0" });

    let sending = state.broadcasting();
    let e = demo.err("install_update", install.clone(), "app.update_busy");
    assert_eq!(busy_reason(&e), "payment");
    assert_eq!(release.downloads.load(Ordering::SeqCst), 0);
    drop(sending);
    let status = demo.ok("install_update", install);
    assert_eq!(status["phase"]["kind"], "installed");

    let sending = state.broadcasting();
    let e = demo.err("restart_to_update", json!({}), "app.update_busy");
    assert_eq!(busy_reason(&e), "payment");
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 0);
    drop(sending);
    demo.ok("restart_to_update", json!({}));
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 1);
}

/// A payment sent while the Windows installer downloads: the engine is not
/// closed under it, and the download waits, ready to install.
#[test]
fn a_payment_started_during_the_download_keeps_the_engine_open() {
    let release = FakeRelease::new("0.2.0");
    let (updates, _) = offering_later(&release);
    let demo = demo_offering(updates.closing_engine(true));
    let state = demo.handle().state::<crate::state::AppState>();
    let broadcasts = state.broadcasts();
    let sent = Arc::clone(&broadcasts);
    *release.during_download.lock().unwrap() = Some(Box::new(move || {
        sent.fetch_add(1, Ordering::SeqCst);
    }));
    let install = json!({ "version": "0.2.0" });
    let e = demo.err("install_update", install.clone(), "app.update_busy");
    assert_eq!(busy_reason(&e), "payment");
    assert_eq!(
        demo.ok("update_status", json!({}))["phase"],
        json!({ "kind": "downloaded", "version": "0.2.0" })
    );
    assert_eq!(release.installs.load(Ordering::SeqCst), 0);
    broadcasts.fetch_sub(1, Ordering::SeqCst);
    assert_eq!(
        demo.ok("install_update", install)["phase"]["kind"],
        "installed"
    );
    assert_eq!(release.downloads.load(Ordering::SeqCst), 1);
}

/// On macOS and Linux installing leaves the engine running: it does not
/// wait for a payment or mixing, the restart does.
#[test]
fn where_install_keeps_the_engine_only_restart_waits() {
    let release = FakeRelease::new("0.2.0");
    let (updates, fake) = offering_later(&release);
    let demo = demo_offering(updates);
    let state = demo.handle().state::<crate::state::AppState>();
    let sending = state.broadcasting();
    let status = demo.ok("install_update", json!({ "version": "0.2.0" }));
    assert_eq!(status["phase"]["kind"], "installed");
    demo.err("restart_to_update", json!({}), "app.update_busy");
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 0);
    drop(sending);
}

/// After a failed Windows install the engine is closed already: Restart
/// does not wait for what ran before, which the hook already ended.
#[test]
fn a_restart_after_a_failed_windows_install_does_not_wait() {
    let release = Arc::new(FakeRelease {
        version: "0.2.0",
        install: Some(AppCode::UpdateInstall),
        ..Default::default()
    });
    let (updates, fake) = offering_later(&release);
    let demo = demo_offering(updates.closing_engine(true));
    let state = demo.handle().state::<crate::state::AppState>();
    state.updates.engine_closed();
    demo.err(
        "install_update",
        json!({ "version": "0.2.0" }),
        "app.update_install",
    );
    assert_eq!(
        demo.ok("update_status", json!({}))["phase"]["kind"],
        "restartRequired"
    );
    assert_eq!(fake.reveals.load(Ordering::SeqCst), 1);
    let _sending = state.broadcasting();
    demo.ok("restart_to_update", json!({}));
    assert_eq!(fake.restarts.load(Ordering::SeqCst), 1);
}

/// Install and Restart wait while the engine is still starting.
#[test]
fn install_and_restart_wait_for_the_engine_to_start() {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    crate::state::set_engine_start_hook(move || {
        let _ = wait.recv();
    });
    let demo = crate::ipc_tests::Demo::open_unready(|_, _| {});
    let state = demo.handle().state::<crate::state::AppState>();
    let e = run(crate::api::updates::refuse_while_busy(&state)).unwrap_err();
    assert_eq!(
        serde_json::to_value(&e).unwrap()["data"],
        json!({ "kind": "updateBusy", "reason": "startup" })
    );
    drop(go);
    run(state.engine.wait()).expect("the engine starts");
    run(crate::api::updates::refuse_while_busy(&state)).unwrap();
}

/// A release candidate whose user has not opted in to candidates reads the
/// stable feed alone, and is offered the stable release.
#[test]
fn a_candidate_build_on_the_stable_track_takes_the_stable_release() {
    let (updates, fake) = session_on(BOTH, vec![offers("0.2.0")], vec![offers("0.3.0-rc.1")]);
    let status = run(updates.check(STABLE)).unwrap();
    assert_eq!(status.availability, UpdateAvailability::Available);
    assert_eq!((status.channel, status.candidates), (STABLE, true));
    assert_eq!(status.phase, found("0.2.0"));
    assert_eq!(*fake.channels.lock().unwrap(), vec![STABLE]);
}

/// On the candidate track the newer of the two feeds' releases is offered:
/// the stable one once it replaces its candidates.
#[test]
fn the_candidate_track_offers_the_newer_of_both_feeds() {
    let up_to_date = || Ok(None);
    for (stable, candidate, phase) in [
        (offers("0.2.0"), up_to_date(), found("0.2.0")),
        (offers("0.2.0"), offers("0.2.0-rc.9"), found("0.2.0")),
        (offers("0.2.0"), offers("0.2.1-rc.1"), found("0.2.1-rc.1")),
        (up_to_date(), offers("0.2.0-rc.2"), found("0.2.0-rc.2")),
        (up_to_date(), up_to_date(), UpdatePhase::UpToDate),
    ] {
        let (updates, fake) = session_on(BOTH, vec![stable], vec![candidate]);
        let status = run(updates.check(CANDIDATE)).unwrap();
        assert_eq!((status.phase, status.channel), (phase, CANDIDATE));
        assert_eq!(*fake.channels.lock().unwrap(), vec![STABLE, CANDIDATE]);
    }
}

#[test]
fn a_stable_release_installs_on_the_candidate_track() {
    let release = FakeRelease::new("0.2.0");
    let (updates, _) = session_on(
        BOTH,
        vec![Ok(Some(release.clone() as Arc<dyn Release>))],
        vec![offers("0.2.0-rc.9")],
    );
    run(updates.check(CANDIDATE)).unwrap();
    let status = run(updates.install("0.2.0", CANDIDATE, ready)).unwrap();
    assert_eq!(
        status.phase,
        UpdatePhase::Installed {
            version: "0.2.0".into()
        }
    );
    assert_eq!(release.installs.load(Ordering::SeqCst), 1);
}

/// A feed that fails or stalls doesn't hide the other's offer. Without an
/// offer the check fails: it can't say "up to date".
#[test]
fn one_failed_feed_does_not_hide_the_others_offer() {
    let offline = || fails(AppCode::UpdateCheck);
    for (stable, candidate, phase) in [
        (vec![offline()], vec![offers("0.2.0-rc.2")], "0.2.0-rc.2"),
        (vec![offers("0.2.0")], vec![offline()], "0.2.0"),
        (vec![], vec![offers("0.2.0-rc.2")], "0.2.0-rc.2"),
        (vec![offers("0.2.0")], vec![], "0.2.0"),
    ] {
        let (updates, _) = session_on(BOTH, stable, candidate);
        assert_eq!(run(updates.check(CANDIDATE)).unwrap().phase, found(phase));
    }
    for (stable, candidate, code) in [
        (offline(), Ok(None), "app.update_check"),
        (Ok(None), offline(), "app.update_check"),
        (
            fails(AppCode::UpdateSignature),
            offline(),
            "app.update_signature",
        ),
    ] {
        let (updates, _) = session_on(BOTH, vec![stable], vec![candidate]);
        let e = run(updates.check(CANDIDATE)).unwrap_err();
        assert_eq!(e.code_str(), code);
        assert_eq!(updates.status(CANDIDATE).phase, UpdatePhase::Idle);
    }
}

/// A candidate build without the stable feed reads none on the stable
/// track: it says why and offers the candidate track.
#[test]
fn a_candidate_build_without_the_stable_feed_fetches_nothing_on_it() {
    let (updates, fake) = session_on(CANDIDATE_ONLY, vec![], vec![]);
    let status = updates.status(STABLE);
    assert_eq!(status.availability, UpdateAvailability::NoStableFeed);
    assert_eq!((status.channel, status.candidates), (STABLE, true));
    let e = run(updates.check(STABLE)).unwrap_err();
    assert_eq!(e.code_str(), "app.updates_unavailable");
    assert_eq!(fake.checks.load(Ordering::SeqCst), 0);
    let status = updates.status(CANDIDATE);
    assert_eq!(status.availability, UpdateAvailability::Available);
    assert_eq!((status.channel, status.candidates), (CANDIDATE, true));
}

/// A build that reads only the stable feed stays on it, whatever the
/// settings say, and offers no candidate track.
#[test]
fn a_stable_build_ignores_the_candidate_choice() {
    let (updates, fake) = session(vec![Ok(None)]);
    let status = updates.status(CANDIDATE);
    assert_eq!((status.channel, status.candidates), (STABLE, false));
    assert_eq!(status.availability, UpdateAvailability::Available);
    assert_eq!(
        run(updates.check(CANDIDATE)).unwrap().phase,
        UpdatePhase::UpToDate
    );
    assert_eq!(*fake.channels.lock().unwrap(), vec![STABLE]);
}

/// An install the copy cannot do offers no candidate track either.
#[test]
fn no_candidate_track_where_the_copy_cannot_update_itself() {
    let updates = Updates::new(UpdateAvailability::PackageManager, "0.1.0".into(), None)
        .with_channels(CANDIDATE_ONLY);
    for preferred in [STABLE, CANDIDATE] {
        let status = updates.status(preferred);
        assert_eq!(status.availability, UpdateAvailability::PackageManager);
        assert!(!status.candidates);
    }
}

/// A release found on one track is never offered, nor installed, on the
/// other: turning release candidates off drops a found candidate, and the
/// next check reads the stable feed.
#[test]
fn a_found_update_belongs_to_its_track() {
    let release = FakeRelease::new("0.2.0-rc.1");
    let (updates, fake) = session_on(
        BOTH,
        vec![Ok(None), Ok(None)],
        vec![Ok(Some(release.clone() as Arc<dyn Release>))],
    );
    assert_eq!(
        run(updates.check(CANDIDATE)).unwrap().phase,
        found("0.2.0-rc.1")
    );
    assert_eq!(updates.status(CANDIDATE).phase, found("0.2.0-rc.1"));
    assert_eq!(updates.status(STABLE).phase, UpdatePhase::Idle);
    let e = run(updates.install("0.2.0-rc.1", STABLE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_state");
    assert_eq!(release.downloads.load(Ordering::SeqCst), 0);
    assert_eq!(
        run(updates.check(STABLE)).unwrap().phase,
        UpdatePhase::UpToDate
    );
    assert_eq!(updates.status(CANDIDATE).phase, UpdatePhase::Idle);
    let e = run(updates.install("0.2.0-rc.1", CANDIDATE, ready)).unwrap_err();
    assert_eq!(e.code_str(), "app.update_state");
    assert_eq!(
        *fake.channels.lock().unwrap(),
        vec![STABLE, CANDIDATE, STABLE]
    );
}

#[test]
fn a_found_candidate_installs_on_the_candidate_track() {
    let release = FakeRelease::new("0.2.0-rc.1");
    let (updates, _) = session_on(
        BOTH,
        vec![Ok(None)],
        vec![Ok(Some(release.clone() as Arc<dyn Release>))],
    );
    run(updates.check(CANDIDATE)).unwrap();
    let status = run(updates.install("0.2.0-rc.1", CANDIDATE, ready)).unwrap();
    assert_eq!(
        status.phase,
        UpdatePhase::Installed {
            version: "0.2.0-rc.1".into()
        }
    );
    assert_eq!(updates.status(STABLE).phase, status.phase);
}

/// A failed check on the other track leaves what the first one found.
#[test]
fn a_failed_check_on_the_other_track_keeps_the_found_update() {
    let release = FakeRelease::new("0.2.0-rc.1");
    let (updates, _) = session_on(
        BOTH,
        vec![Ok(None), fails(AppCode::UpdateCheck)],
        vec![Ok(Some(release.clone() as Arc<dyn Release>))],
    );
    run(updates.check(CANDIDATE)).unwrap();
    run(updates.check(STABLE)).unwrap_err();
    assert_eq!(updates.status(CANDIDATE).phase, found("0.2.0-rc.1"));
    run(updates.install("0.2.0-rc.1", CANDIDATE, ready)).unwrap();
}

/// Over IPC the track is the one saved in Settings: the candidate feed is
/// read only once the user turned release candidates on.
#[test]
fn the_saved_choice_picks_the_track_over_ipc() {
    let release = FakeRelease::new("0.2.0-rc.1");
    let (updates, fake) = session_on(
        CANDIDATE_ONLY,
        vec![],
        vec![Ok(Some(release.clone() as Arc<dyn Release>))],
    );
    crate::state::set_updates(updates);
    let demo = crate::ipc_tests::Demo::new();
    demo.open();
    let status = demo.ok("update_status", json!({}));
    assert_eq!(
        (
            &status["availability"],
            &status["channel"],
            &status["candidates"]
        ),
        (&json!("noStableFeed"), &json!("stable"), &json!(true))
    );
    demo.err("check_for_update", json!({}), "app.updates_unavailable");
    assert_eq!(fake.checks.load(Ordering::SeqCst), 0);
    let mut settings = demo.ok("ui_settings", json!({}));
    assert_eq!(settings["updateChannel"], "stable");
    settings["updateChannel"] = json!("candidate");
    demo.ok("set_ui_settings", json!({ "settings": settings }));
    let status = demo.ok("check_for_update", json!({}));
    assert_eq!(
        status["phase"],
        json!({ "kind": "found", "version": "0.2.0-rc.1" })
    );
    assert_eq!(
        (&status["availability"], &status["channel"]),
        (&json!("available"), &json!("candidate"))
    );
    assert_eq!(*fake.channels.lock().unwrap(), vec![CANDIDATE]);
    settings["updateChannel"] = json!("stable");
    demo.ok("set_ui_settings", json!({ "settings": settings }));
    let status = demo.ok("update_status", json!({}));
    assert_eq!(status["phase"], json!({ "kind": "idle" }));
    demo.err(
        "install_update",
        json!({ "version": "0.2.0-rc.1" }),
        "app.update_state",
    );
    assert_eq!(release.downloads.load(Ordering::SeqCst), 0);
}

/// The owner-signed fixtures of dw-update-manifest, checked as at
/// 2026-12-05T18:00:00Z by a copy running 1.0.0.
fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dw-update-manifest/testdata/manifests")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fixture_now() -> time::OffsetDateTime {
    time::OffsetDateTime::parse(
        "2026-12-05T18:00:00Z",
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
}

fn local_client() -> reqwest::Client {
    install_crypto_provider();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// The stable check against a server with `manifest` and `signature` (each
/// absent when `None`), as a copy running `running` makes it.
fn stable_check_of(
    manifest: Option<Vec<u8>>,
    signature: Option<Vec<u8>>,
    running: &str,
) -> Result<Option<Offer>, AppError> {
    let base = serve(|_| {
        let mut files = Vec::new();
        files.extend(manifest.map(|m| ("/stable-update.json", m)));
        files.extend(signature.map(|s| ("/stable-update.json.asc", s)));
        files
    });
    run(check_stable(
        &local_client(),
        &owner(),
        (
            &format!("{base}/stable-update.json"),
            &format!("{base}/stable-update.json.asc"),
        ),
        fixture_now(),
        &Version::parse(running).unwrap(),
        &["linux-x86_64-appimage".to_owned()],
    ))
}

fn signed(name: &str, signature: &str) -> Result<Option<Offer>, AppError> {
    stable_check_of(
        Some(fixture(&format!("{name}.json"))),
        Some(fixture(signature)),
        "1.0.0",
    )
}

fn code_of(r: Result<Option<Offer>, AppError>) -> &'static str {
    match r {
        Err(e) => e.code_str(),
        Ok(o) => panic!("expected a refusal, got {o:?}"),
    }
}

#[test]
fn the_stable_check_offers_what_the_owner_signed() {
    for running in ["1.0.0", "1.0.1-rc.3"] {
        let offer = stable_check_of(
            Some(fixture("good.json")),
            Some(fixture("good.json.asc")),
            running,
        )
        .unwrap()
        .expect("1.0.1");
        assert_eq!(*offer.version(), Version::new(1, 0, 1));
        assert_eq!(offer.platform(), "linux-x86_64-appimage");
        assert!(
            offer
                .url()
                .ends_with("/v1.0.1/dashpay-desktop-1.0.1-linux-x86_64.AppImage")
        );
    }
    for running in ["1.0.1", "1.2.0"] {
        let r = stable_check_of(
            Some(fixture("good.json")),
            Some(fixture("good.json.asc")),
            running,
        );
        assert_eq!(r.unwrap(), None, "{running}");
    }
}

#[test]
fn the_stable_check_refuses_what_the_owner_did_not_sign() {
    assert_eq!(
        code_of(signed("good", "good.json.other.asc")),
        "app.update_signature"
    );
    assert_eq!(
        code_of(signed("good", "expired.json.asc")),
        "app.update_signature"
    );
    let r = stable_check_of(Some(fixture("good.json")), Some(Vec::new()), "1.0.0");
    assert_eq!(code_of(r), "app.update_signature");
    for name in [
        "channel-candidate",
        "url-other-host",
        "size-huge",
        "version-prerelease",
    ] {
        assert_eq!(
            code_of(signed(name, &format!("{name}.json.asc"))),
            "app.update_signature",
            "{name}"
        );
    }
    // An expired or not yet valid manifest, or none for this platform, is
    // no update information.
    for name in ["expired", "not-yet-released", "platform-missing"] {
        assert_eq!(
            code_of(signed(name, &format!("{name}.json.asc"))),
            "app.update_not_published",
            "{name}"
        );
    }
}

#[test]
fn a_missing_or_oversized_stable_manifest_is_refused() {
    let r = stable_check_of(None, Some(fixture("good.json.asc")), "1.0.0");
    assert_eq!(code_of(r), "app.update_not_published");
    let r = stable_check_of(Some(fixture("good.json")), None, "1.0.0");
    assert_eq!(code_of(r), "app.update_not_published");
    let big = vec![b' '; dw_update_manifest::MAX_MANIFEST + 1];
    let r = stable_check_of(Some(big), Some(fixture("good.json.asc")), "1.0.0");
    assert_eq!(code_of(r), "app.update_check");
    let url = format!(
        "{}/stable-update.json",
        serve_or("500 Internal Server Error", |_| vec![])
    );
    let r = run(fetch_small(&local_client(), &url, 10));
    assert_eq!(r.unwrap_err().code_str(), "app.update_check");
}

fn stable_offer() -> Offer {
    signed("good", "good.json.asc").unwrap().unwrap()
}

#[test]
fn a_stable_download_must_be_the_signed_size_and_hash() {
    let offer = stable_offer();
    let base = serve(|_| {
        vec![
            ("/good", b"foo".to_vec()),
            ("/long", b"fooo".to_vec()),
            ("/short", b"fo".to_vec()),
            ("/other", b"bar".to_vec()),
        ]
    });
    let get = |path: &str| {
        let seen = Mutex::new(Vec::new());
        let progress = |received, total| seen.lock().unwrap().push((received, total));
        let r = run(download_offer(
            &local_client(),
            &offer,
            &format!("{base}{path}"),
            &progress,
        ));
        (r, seen.into_inner().unwrap())
    };
    let (bytes, seen) = get("/good");
    assert_eq!(bytes.unwrap(), b"foo");
    assert_eq!(seen.last(), Some(&(3, Some(3))));
    for path in ["/long", "/short", "/other"] {
        assert_eq!(
            get(path).0.unwrap_err().code_str(),
            "app.update_signature",
            "{path}"
        );
    }
    assert_eq!(
        get("/missing").0.unwrap_err().code_str(),
        "app.update_download"
    );
}

/// The plugin installs the checked bytes, verified with the hand-off's
/// one-install key, and nothing else.
#[test]
fn the_install_handoff_verifies_in_the_plugin() {
    let app = app_with_updater("");
    let offer = stable_offer();
    let builder = || {
        channel_builder(app.updater_builder(), STABLE, Version::new(1, 0, 0), "")
            .unwrap()
            .configure_client(|_| panic!("no request in tests"))
    };
    let update = handoff_update(builder(), &offer, b"foo").unwrap();
    assert_eq!(update.version, "1.0.1");
    assert_eq!(update.download_url.as_str(), offer.url());
    update.verify(b"foo").expect("the hand-off verifies");
    assert_eq!(
        plugin_error(update.verify(b"bar").unwrap_err(), AppCode::UpdateInstall).code_str(),
        "app.update_signature"
    );
    let e = handoff_update(builder(), &offer, b"bar").err().unwrap();
    assert_eq!(e.code_str(), "app.update_signature");
    // A candidate of the same version takes it too.
    let candidate = channel_builder(
        app.updater_builder(),
        STABLE,
        Version::parse("1.0.1-rc.3").unwrap(),
        "",
    )
    .unwrap()
    .configure_client(|_| panic!("no request in tests"));
    let update = handoff_update(candidate, &offer, b"foo").unwrap();
    assert_eq!(update.version, "1.0.1");
    // A copy already on 1.0.1 installs nothing.
    let current = channel_builder(app.updater_builder(), STABLE, Version::new(1, 0, 1), "")
        .unwrap()
        .configure_client(|_| panic!("no request in tests"));
    assert_eq!(
        handoff_update(current, &offer, b"foo")
            .err()
            .unwrap()
            .code_str(),
        "app.update_state"
    );
}

/// On either track an AppImage is replaced by the app's own step (#3188),
/// which takes only what the track's key verifies.
#[cfg(target_os = "linux")]
#[test]
fn an_appimage_is_replaced_only_by_verified_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app.AppImage");
    let installed = b"\x7fELF\x02\x01\x01\0AI\x02 the 0.1.0 AppImage";
    let other = b"\x7fELF\x02\x01\x01\0AI\x02 another";
    std::fs::write(&file, installed).unwrap();
    let old = || {
        assert_eq!(std::fs::read(&file).unwrap(), installed);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    };

    let app = app_with_updater("");
    let handle = app.handle().clone();
    let stable = StableRelease {
        updater: Box::new(move || {
            channel_builder(handle.updater_builder(), STABLE, Version::new(1, 0, 0), "")
        }),
        offer: stable_offer(),
        appimage: Some(file.clone()),
    };
    let e = stable.install(other).unwrap_err();
    assert_eq!(e.code_str(), "app.update_signature");
    old();
    // The bytes the owner signed reach the step, which wants an AppImage.
    let e = stable.install(b"foo").unwrap_err();
    assert_eq!(e.code_str(), "app.update_install");
    assert!(
        e.to_string().contains("the update is not an AppImage"),
        "{e}"
    );
    old();

    let key = TestKey::new();
    let app = app_with_updater(&key.pubkey());
    let package = b"\x7fELF\x02\x01\x01\0AI\x02 the 0.2.0 AppImage";
    let candidate = CandidateRelease {
        update: offered(&app, feed("0.2.0", &key.sign(package, "0.2.0"))).unwrap(),
        appimage: Some(file.clone()),
    };
    let e = candidate.install(other).unwrap_err();
    assert_eq!(e.code_str(), "app.update_signature");
    old();
    candidate.install(package).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), package);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

    // A copy that knows no AppImage does not fall back to the plugin's step.
    let nowhere = CandidateRelease {
        appimage: None,
        ..candidate
    };
    let e = nowhere.install(package).unwrap_err();
    assert_eq!(e.code_str(), "app.update_install");
}

#[test]
fn each_installer_reads_its_own_manifest_entry() {
    let target = tauri_plugin_updater::target().unwrap();
    assert_eq!(
        platform_keys(Some(BundleType::AppImage)),
        vec![format!("{target}-appimage")]
    );
    assert_eq!(
        platform_keys(Some(BundleType::Nsis)),
        vec![format!("{target}-nsis")]
    );
    assert_eq!(
        platform_keys(Some(BundleType::App)),
        vec![format!("{target}-app")]
    );
    for other in [
        None,
        Some(BundleType::Deb),
        Some(BundleType::Rpm),
        Some(BundleType::Msi),
    ] {
        assert!(platform_keys(other).is_empty());
    }
}
