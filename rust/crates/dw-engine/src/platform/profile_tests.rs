//! Tests of profiles.rs (DP4-01) on requests_tests.rs's fixture: a session
//! with no network and a scripted Platform ([`FakeRequests`]) holding the
//! `profile` documents. The contract's limits, the edit's checks, the
//! document a write creates or replaces (fields cleared, fields it does
//! not own carried), the refusals before a grant is redeemed, a failed
//! write's read-back, the reads of own and contacts' profiles, and the
//! contact-profile expiry the tap drives.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use dpp::data_contract::document_type::DocumentPropertyType;
use dpp::identity::identity_public_key::contract_bounds::ContractBounds;
use dpp::identity::identity_public_key::v1::IdentityPublicKeyV1;
use dpp::identity::{IdentityPublicKey, KeyID};
use dpp::platform_value::Value;
use dpp::prelude::Identifier;
use dpp::system_data_contracts::dashpay_contract;
use platform_wallet::{ContactProfileEntry, DashPayProfile, ManagedIdentity};

use super::errors::{PlatformError, ProfileError};
use super::flows::{DOCUMENT_10K_CREDITS, FlowKind};
use super::journal_tests::id;
use super::private_details_tests::one_test_at_a_time;
use super::profile::{
    AvatarChange, Profile, ProfileBaseline, ProfileEdit, ProfileField, ProfileLimits,
};
use super::profiles::{
    BUILT_IN_LIMITS, PROFILE_EXPIRED_MS, ProfileDocument, ProfileProperties, bundled_schema,
    check_contract, contract_limits, limits, merged, normalized, remember, schema_of, update,
};
use super::registration_flow::b58;
use super::requests::tests::{Fixture, keys, wait_until};
use crate::{EngineEvent, PlatformChange};

const ME: u8 = 1;
/// A contact of ours.
const ERIN: u8 = 5;
/// Unknown to the wallet until a test says otherwise.
const DAVE: u8 = 4;
const OSCAR: u8 = 21;

fn edit(display_name: Option<&str>, public_message: Option<&str>) -> ProfileEdit {
    ProfileEdit {
        display_name: display_name.map(str::to_owned),
        public_message: public_message.map(str::to_owned),
        avatar: AvatarChange::Keep,
        baseline: None,
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

fn properties<const N: usize>(fields: [(&str, Value); N]) -> ProfileProperties {
    fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// A published profile with an avatar and a v2 field the edit does not own.
fn full() -> ProfileProperties {
    properties([
        ("displayName", text("Me")),
        ("publicMessage", text("hello")),
        ("avatarUrl", text("https://example.org/me.png")),
        ("avatarHash", Value::Bytes32([1; 32])),
        ("avatarFingerprint", Value::Bytes(vec![2; 8])),
        ("corePaymentAddress", Value::Bytes(vec![7; 21])),
    ])
}

fn texts(p: &Profile) -> (Option<&str>, Option<&str>) {
    (p.display_name.as_deref(), p.public_message.as_deref())
}

fn fixture() -> Fixture {
    one_test_at_a_time();
    Fixture::new(u64::MAX / 2)
}

/// `edit` made against `seen`, what `profile` showed.
fn against(edit: ProfileEdit, seen: Option<Profile>) -> ProfileEdit {
    ProfileEdit {
        baseline: Some(ProfileBaseline { profile: seen }),
        ..edit
    }
}

/// The V0 key under `key`.
fn v0(key: &IdentityPublicKey) -> dpp::identity::identity_public_key::v0::IdentityPublicKeyV0 {
    match key {
        IdentityPublicKey::V0(k) => k.clone(),
        IdentityPublicKey::V1(_) => unreachable!("the vault derives V0 keys"),
    }
}

fn bound(key: &IdentityPublicKey, bounds: ContractBounds) -> IdentityPublicKey {
    let mut k = v0(key);
    k.contract_bounds = Some(bounds);
    IdentityPublicKey::V0(k)
}

/// `key` with a budget or an expiry (ms).
fn limited(
    key: &IdentityPublicKey,
    budget: Option<u64>,
    expires_at: Option<u64>,
) -> IdentityPublicKey {
    IdentityPublicKey::V1(IdentityPublicKeyV1::from_v0_with_limits(
        v0(key),
        budget,
        expires_at,
    ))
}

fn to_dashpay(document: &str) -> ContractBounds {
    ContractBounds::SingleContractDocumentType {
        id: dashpay_contract::ID,
        document_type_name: document.into(),
    }
}

/// Far past and far future, in ms.
const EXPIRED: Option<u64> = Some(1);
const LATER: Option<u64> = Some(u64::MAX);

impl Fixture {
    fn update(&self, edit: ProfileEdit, grant: &str) -> Result<(), PlatformError> {
        self.update_as(ME, edit, grant)
    }

    fn update_as(&self, n: u8, edit: ProfileEdit, grant: &str) -> Result<(), PlatformError> {
        let (net, wallet_id, grant) = (Arc::clone(&self.net), self.wallet, grant.to_owned());
        let dp = self.s.dashpay(self.wallet);
        self.engine
            .block_on(dp.on_wallet(move |s, _, w| async move {
                update(&*net, &s, &w, (wallet_id, &b58(&id(n))), edit, grant).await
            }))
    }

    fn profile(&self, n: u8) -> Result<Option<Profile>, PlatformError> {
        self.s.dashpay(self.wallet).profile(b58(&id(n)))
    }

    /// Our `profile` document on Platform.
    fn document(&self) -> Option<ProfileDocument> {
        self.net.profiles.lock().unwrap().get(&id(ME)).cloned()
    }

    fn publish(&self, properties: ProfileProperties, revision: u64) {
        let doc = ProfileDocument {
            id: id(9),
            revision,
            properties,
        };
        self.net.profiles.lock().unwrap().insert(id(ME), doc);
    }

    fn profile_lease(&self) -> String {
        self.flow(
            FlowKind::ProfileEdit,
            vec![self.grant(DOCUMENT_10K_CREDITS)],
        )
    }

    fn identities_signals(&self) -> usize {
        (self.events.0.lock().unwrap().iter())
            .filter(|e| {
                matches!(e, EngineEvent::Platform { change, .. } if *change == PlatformChange::Identities)
            })
            .count()
    }

    /// Runs `f` on our identity as the library holds it.
    fn with_me<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut ManagedIdentity, &platform_wallet::WalletPersister) -> T + Send + 'static,
    ) -> T {
        let manager = self.s.manager().unwrap();
        let wallet = self.wallet;
        self.engine.block_on(async move {
            let wallet = manager.get_wallet(&wallet.0).await.unwrap();
            let mut state = wallet.state_mut().await;
            f(
                (state.identity_manager.managed_identity_mut(&id(ME))).unwrap(),
                wallet.persister(),
            )
        })
    }

    fn checked_at(&self, contact: u8) -> u64 {
        self.with_me(move |m, _| m.dashpay().contact_profiles[&id(contact)].checked_at_ms)
    }
}

/// The limits are the bundled DashPay contract's: DIP-15's 25 and 140.
#[test]
fn the_limits_are_the_contracts() {
    let want = ProfileLimits {
        display_name_max: 25,
        public_message_max: 140,
    };
    assert_eq!(contract_limits(), Ok(want));
    assert_eq!((limits(), BUILT_IN_LIMITS), (want, want));
}

/// Texts are trimmed and an empty one cleared; a text past its limit, in
/// characters, is `profile.too_long` with the field, its length and the
/// limit.
#[test]
fn an_edit_is_trimmed_and_held_to_the_limits() {
    let limits = limits();
    let trimmed = normalized(edit(Some("  Al \n"), Some(" ")), limits).unwrap();
    assert_eq!(trimmed, edit(Some("Al"), None));

    let name = "é".repeat(25);
    let message = "ж".repeat(140);
    let at_limit = edit(Some(&name), Some(&message));
    assert_eq!(normalized(at_limit.clone(), limits), Ok(at_limit));

    let long = normalized(edit(Some(&format!("{name}x")), None), limits);
    assert_eq!(
        long,
        Err(ProfileError::TooLong {
            field: ProfileField::DisplayName,
            length: 26,
            max: 25
        })
    );
    let long = normalized(edit(None, Some(&format!(" {message}! "))), limits).unwrap_err();
    assert_eq!(
        (PlatformError::from(long.clone()).code(), long),
        (
            "profile.too_long",
            ProfileError::TooLong {
                field: ProfileField::PublicMessage,
                length: 141,
                max: 140
            }
        )
    );
}

/// The document an edit makes: its texts set or removed, the avatar kept
/// or removed whole, every other field carried.
#[test]
fn an_edit_replaces_only_what_it_owns() {
    let current = full();
    let kept = merged(Some(&current), &edit(None, Some("new")));
    let mut want = full();
    want.remove("displayName");
    want.insert("publicMessage".into(), text("new"));
    assert_eq!(kept, want);

    let removed = merged(
        Some(&current),
        &ProfileEdit {
            avatar: AvatarChange::Remove,
            ..edit(Some("Me"), None)
        },
    );
    assert_eq!(
        removed,
        properties([
            ("displayName", text("Me")),
            ("corePaymentAddress", Value::Bytes(vec![7; 21])),
        ])
    );
    assert_eq!(
        merged(None, &edit(Some("Al"), None)),
        properties([("displayName", text("Al"))])
    );
}

/// A first edit creates the document, signed with one document key under
/// the quote; the identity read shows it at once, with an `Identities`
/// signal. A later edit replaces the document at its next revision.
#[test]
fn an_edit_creates_then_replaces_the_document() {
    let f = fixture();
    assert_eq!(f.profile(ME), Ok(None));
    let lease = f.profile_lease();
    let signals = f.identities_signals();
    f.update(edit(Some(" Alice "), Some("hi")), &lease).unwrap();
    let doc = f.document().unwrap();
    assert_eq!(
        (doc.revision, &doc.properties),
        (
            1,
            &properties([
                ("displayName", text("Alice")),
                ("publicMessage", text("hi"))
            ])
        )
    );
    assert_eq!(f.credits_spent(&lease), DOCUMENT_10K_CREDITS);
    let signed = f.net.profile_keys.lock().unwrap().clone();
    assert!(matches!(signed[..], [1 | 2]), "a document key: {signed:?}");
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(texts(&shown), (Some("Alice"), Some("hi")));
    wait_until("the Identities signal", Duration::from_secs(10), || {
        f.identities_signals() > signals
    });

    f.update(edit(None, Some("bye")), &f.grant(DOCUMENT_10K_CREDITS))
        .unwrap();
    let doc = f.document().unwrap();
    assert_eq!(
        (doc.id, doc.revision, &doc.properties),
        (id(9), 2, &properties([("publicMessage", text("bye"))]))
    );
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(texts(&shown), (None, Some("bye")));
    assert_eq!(f.net.writes(), 2);
}

/// An edit that changes nothing sends nothing and leaves the grant
/// unused; it still brings the cache to Platform's document. An empty
/// edit with no document is nothing too; one that would empty a document
/// is `profile.empty`.
#[test]
fn an_edit_that_changes_nothing_sends_nothing() {
    let f = fixture();
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    f.update(edit(None, Some("  ")), &grant).unwrap();
    assert!(f.unused(&grant));

    f.publish(full(), 3);
    f.update(edit(Some("Me"), Some("hello ")), &grant).unwrap();
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(
        (shown.display_name.as_deref(), shown.avatar_url.as_deref()),
        (Some("Me"), Some("https://example.org/me.png"))
    );
    assert_eq!(shown.avatar_hash, Some(hex::encode([1; 32])));

    f.publish(properties([("displayName", text("Me"))]), 3);
    let emptied = f.update(edit(None, None), &grant);
    assert_eq!(emptied.unwrap_err().code(), "profile.empty");
    assert!(f.unused(&grant));

    // The cache is what the library's own fetch makes of the document: an
    // avatar URL it would not trust dropped, no profile without a field.
    let mut http = full();
    http.insert("avatarUrl".into(), text("http://example.org/me.png"));
    f.publish(http, 3);
    f.update(edit(Some("Me"), Some("hello")), &grant).unwrap();
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(
        (texts(&shown), shown.avatar_url.as_deref()),
        ((Some("Me"), Some("hello")), None)
    );
    let core_only = properties([("corePaymentAddress", Value::Bytes(vec![7; 21]))]);
    f.publish(core_only, 3);
    f.update(edit(None, None), &grant).unwrap();
    assert_eq!(f.profile(ME), Ok(None));
    assert!(f.unused(&grant));
}

/// Each refusal comes before the grant is redeemed: a text too long, an
/// unknown avatar candidate (DP4-02), Platform unreachable, an identity the wallet
/// lacks, a grant below the quote, a lease of another flow, too few
/// credits.
#[test]
fn refusals_come_before_the_grant() {
    let f = fixture();
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    let long = f.update(edit(Some(&"a".repeat(26)), None), &grant);
    assert_eq!(long.unwrap_err().code(), "profile.too_long");
    let set = ProfileEdit {
        avatar: AvatarChange::Set {
            candidate: "c1".into(),
        },
        ..edit(Some("Al"), None)
    };
    assert_eq!(
        f.update(set, &grant).unwrap_err().code(),
        "invalid_argument"
    );
    f.net.down.store(true, Ordering::SeqCst);
    assert_eq!(
        f.update(edit(Some("Al"), None), &grant).unwrap_err().code(),
        "platform.unavailable"
    );
    f.net.down.store(false, Ordering::SeqCst);
    let unknown = f.update_as(DAVE, edit(Some("Al"), None), &grant);
    assert_eq!(unknown.unwrap_err().code(), "identity.not_found");
    let short = f.grant(DOCUMENT_10K_CREDITS - 1);
    let exceeded = f.update(edit(Some("Al"), None), &short);
    assert_eq!(exceeded.unwrap_err().code(), "platform.grant_exceeded");
    let other = f.flow(
        FlowKind::PrivateDetails,
        vec![f.grant(DOCUMENT_10K_CREDITS)],
    );
    let invalid = f.update(edit(Some("Al"), None), &other);
    assert_eq!(invalid.unwrap_err().code(), "platform.grant_invalid");
    assert!(f.unused(&grant) && f.unused(&short));
    assert_eq!(f.net.writes(), 0);

    drop(f);
    let poor = Fixture::new(DOCUMENT_10K_CREDITS - 1);
    let grant = poor.grant(DOCUMENT_10K_CREDITS);
    assert_eq!(
        poor.update(edit(Some("Al"), None), &grant)
            .unwrap_err()
            .code(),
        "platform.insufficient_credits"
    );
    assert!(poor.unused(&grant));
}

/// A `Set` publishes the candidate's URL, hash and fingerprint together
/// (DP4-02), and the profile shows them; a candidate without a URL (a
/// `File` one before its upload) or another wallet's is refused before
/// the grant is redeemed.
#[test]
fn an_avatar_candidate_sets_the_three_fields() {
    use super::avatar::Candidate;
    let candidate = |wallet, url: Option<&str>, sha, dhash| {
        Candidate::new(
            wallet,
            url.map(str::to_owned),
            sha,
            dhash,
            url.is_none().then(Vec::new),
        )
    };
    let f = fixture();
    let avatars = &f.s.platform.avatars;
    let url = "https://example.org/new.png";
    let ok = avatars.insert(candidate(f.wallet, Some(url), [0xab; 32], [0xcd; 8]));
    let no_url = avatars.insert(candidate(f.wallet, None, [1; 32], [1; 8]));
    let theirs = avatars.insert(candidate(
        crate::WalletId([0xee; 32]),
        Some(url),
        [2; 32],
        [2; 8],
    ));
    let set = |candidate: &str| ProfileEdit {
        avatar: AvatarChange::Set {
            candidate: candidate.into(),
        },
        ..edit(Some("Al"), None)
    };
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    for refused in [&no_url, &theirs] {
        assert_eq!(
            f.update(set(refused), &grant).unwrap_err().code(),
            "invalid_argument"
        );
    }
    assert!(f.unused(&grant));
    f.publish(full(), 3);
    f.update(set(&ok), &grant).unwrap();
    let doc = f.document().unwrap();
    let mut want = full();
    want.insert("displayName".into(), text("Al"));
    want.remove("publicMessage");
    want.insert("avatarUrl".into(), text(url));
    want.insert("avatarHash".into(), Value::Bytes32([0xab; 32]));
    want.insert("avatarFingerprint".into(), Value::Bytes(vec![0xcd; 8]));
    assert_eq!((doc.revision, &doc.properties), (4, &want));
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(shown.avatar_url.as_deref(), Some(url));
    assert_eq!(shown.avatar_hash, Some("ab".repeat(32)));
    assert_eq!(shown.avatar_fingerprint, Some("cd".repeat(8)));
}

/// A session with a test pipeline, and Dave publishing an avatar on
/// Platform. The local server speaks plain HTTP to the `https` URL a profile
/// must show, so a fetch of it fails, counted at the listener: the verdicts
/// are the pipeline's (avatar_tests.rs).
struct DavesAvatar {
    server: super::avatar_tests::Server,
    /// The session's pipeline, the URL Dave's profile publishes, and the
    /// picture there.
    pipeline: Arc<super::avatar::Pipeline>,
    url: String,
    picture: Vec<u8>,
    _tmp: tempfile::TempDir,
}

/// [`publish_daves_avatar`], Dave a contact the wallet holds no profile of.
fn with_daves_avatar(f: &Fixture) -> DavesAvatar {
    use super::contacts_tests::established_contact;
    f.with_me(|m, _| m.apply_established_contact(established_contact(DAVE, 1_000, 2_000)));
    publish_daves_avatar(f)
}

fn publish_daves_avatar(f: &Fixture) -> DavesAvatar {
    use super::avatar::Pipeline;
    use super::avatar_cache::ThumbDir;
    use super::avatar_fetch::NameResolver;
    use super::avatar_tests::{LOCAL, Route, Script, Server, png, test_policy};
    use platform_wallet::wallet::identity::{calculate_avatar_hash, calculate_dhash_fingerprint};

    let server = f.engine.block_on(Server::start((LOCAL, 0).into())).unwrap();
    let script = Arc::new(Script::default());
    script.answer("good.test", vec![vec![LOCAL]]);
    let tmp = dw_testutil::private_tempdir();
    let avatars = &f.s.platform.avatars;
    avatars.install(Pipeline::new(
        test_policy(),
        script as Arc<dyn NameResolver>,
        Some(ThumbDir::open(tmp.path()).unwrap()),
        Arc::new(dw_appdb::AppDb::open_in_memory().unwrap()),
    ));
    let theirs = png(30, 30);
    server.route("/dave.png", Route::ok(theirs.clone()));
    let https = server
        .url("good.test", "/dave.png")
        .replacen("http:", "https:", 1);
    let doc = ProfileDocument {
        id: id(19),
        revision: 1,
        properties: properties([
            ("avatarUrl", text(&https)),
            ("avatarHash", Value::Bytes32(calculate_avatar_hash(&theirs))),
            (
                "avatarFingerprint",
                Value::Bytes(calculate_dhash_fingerprint(&theirs).unwrap().to_vec()),
            ),
        ]),
    };
    f.net.profiles.lock().unwrap().insert(id(DAVE), doc);
    DavesAvatar {
        server,
        pipeline: avatars.pipeline().unwrap(),
        url: https,
        picture: theirs,
        _tmp: tmp,
    }
}

impl Fixture {
    async fn read_avatar(
        &self,
        n: u8,
    ) -> Result<Option<super::profile::AvatarImage>, super::errors::AvatarError> {
        let who = b58(&id(n));
        let size = super::profile::AvatarSize::Small;
        let net = Arc::clone(&self.net);
        (self.s.dashpay(self.wallet))
            .avatar_through(move |_| net, who, size)
            .await
    }

    fn profile_reads(&self) -> u32 {
        self.net.profile_reads.load(Ordering::SeqCst)
    }
}

/// "Load contact pictures" where `avatar` enforces it (DP4-02 D17), on the
/// session: off, another user's avatar reads neither Platform nor the
/// avatar host; on, the profile is read from Platform (once, then kept) and
/// its URL fetched, and the fetch's failure is kept.
#[test]
fn the_pictures_toggle_holds_at_the_session() {
    use super::errors::AvatarError;
    let f = fixture();
    let p = with_daves_avatar(&f);
    let before = f.profile_reads();
    let avatar = |n: u8| f.engine.block_on(f.read_avatar(n));
    let toggle = |on: bool| {
        f.engine
            .block_on(f.s.set_load_contact_pictures(on))
            .unwrap()
    };

    toggle(false);
    assert_eq!(f.s.load_contact_pictures(), Ok(false));
    assert_eq!(avatar(DAVE), Ok(None));
    assert_eq!(avatar(ERIN), Ok(None));
    assert_eq!(avatar(ME), Ok(None));
    assert_eq!((f.profile_reads(), p.server.connections()), (before, 0));
    toggle(true);
    assert_eq!(f.s.load_contact_pictures(), Ok(true));
    assert_eq!(avatar(DAVE), Err(AvatarError::FetchFailed));
    let connections = p.server.connections();
    assert!(connections >= 1);
    assert_eq!(avatar(DAVE), Err(AvatarError::FetchFailed));
    assert_eq!(f.profile_reads(), before + 1, "read once, then kept");
    assert_eq!(p.server.connections(), connections, "the failure is kept");
}

impl DavesAvatar {
    /// A profile the library holds, with the picture Dave publishes.
    fn held_profile(&self) -> DashPayProfile {
        use platform_wallet::wallet::identity::{
            calculate_avatar_hash, calculate_dhash_fingerprint,
        };
        DashPayProfile {
            avatar_url: Some(self.url.clone()),
            avatar_hash: Some(calculate_avatar_hash(&self.picture)),
            avatar_fingerprint: Some(calculate_dhash_fingerprint(&self.picture).unwrap()),
            ..Default::default()
        }
    }
}

/// D44: a picture is read for an accepted contact only. A stranger's, a sent
/// request's and a received one's reach neither Platform nor the avatar
/// host, whether or not the wallet holds their profile; once the request is
/// accepted the picture is read.
#[test]
fn a_picture_is_read_once_the_request_is_accepted() {
    use super::contacts_tests::request;
    use super::errors::AvatarError;
    let f = fixture();
    let p = publish_daves_avatar(&f);
    let before = f.profile_reads();
    let avatar = |n: u8| f.engine.block_on(f.read_avatar(n));
    assert_eq!(avatar(DAVE), Ok(None), "a stranger");
    f.with_me(|m, persister| {
        m.add_sent_contact_request(request(ME, DAVE, 1_000_000), persister)
            .unwrap()
    });
    assert_eq!(avatar(DAVE), Ok(None), "a request sent");
    let held = p.held_profile();
    f.with_me(move |m, persister| {
        m.add_incoming_contact_request(request(OSCAR, ME, 2_000_000), persister)
            .unwrap();
        m.restore_dashpay_contact_profile(
            id(OSCAR),
            ContactProfileEntry {
                profile: Some(held),
                checked_at_ms: 0,
            },
        );
    });
    assert_eq!(avatar(OSCAR), Ok(None), "a request received");
    assert_eq!((f.profile_reads(), p.server.connections()), (before, 0));

    f.with_me(|m, persister| {
        m.add_incoming_contact_request(request(DAVE, ME, 3_000_000), persister)
            .unwrap()
    });
    assert_eq!(avatar(DAVE), Err(AvatarError::FetchFailed), "a contact");
    assert_eq!(f.profile_reads(), before + 1);
    assert!(p.server.connections() >= 1);
    f.with_me(|m, persister| {
        m.add_sent_contact_request(request(ME, OSCAR, 4_000_000), persister)
            .unwrap()
    });
    assert_eq!(avatar(OSCAR), Err(AvatarError::FetchFailed), "a contact");
    assert_eq!(f.profile_reads(), before + 1, "the held profile is used");
}

/// D44 for a picture in the cache, too: it is shown while its user is an
/// accepted contact whom no identity of the wallet hides, never fetched
/// again, and not shown to a read that a hiding overtakes.
#[test]
fn a_kept_picture_is_shown_for_a_contact_in_sight_only() {
    use super::contacts_tests::{established_contact, request};
    use super::requests::tests::identity;
    const OTHER: u8 = 22;
    let f = fixture();
    let p = publish_daves_avatar(&f);
    p.pipeline.seed(&p.url, &p.picture);
    let shown = || f.engine.block_on(f.read_avatar(DAVE)).unwrap().is_some();
    let hide = |hidden: bool| {
        f.with_me(move |m, _| m.established_contact_mut(&id(DAVE)).unwrap().is_hidden = hidden);
    };
    let before = f.profile_reads();
    assert!(!shown(), "a stranger");
    assert_eq!(f.profile_reads(), before);
    f.with_me(|m, _| m.apply_established_contact(established_contact(DAVE, 1_000, 2_000)));
    assert!(shown(), "a contact");
    hide(true);
    assert!(!shown(), "a hidden contact");
    hide(false);
    assert!(shown(), "in sight again");

    let toggle = f.s.platform.avatars.toggle();
    let (reached, release) = super::avatar_tests::pause_at(&toggle, "thumbnail");
    std::thread::scope(|scope| {
        let read = scope.spawn(shown);
        f.engine.block_on(reached).unwrap();
        hide(true);
        release.send(()).unwrap();
        assert!(!read.join().unwrap(), "hidden while it was read");
    });

    // Another identity of the wallet has the contact too.
    let (manager, wallet) = (f.s.manager().unwrap(), f.wallet);
    f.engine.block_on(async move {
        let wallet = manager.get_wallet(&wallet.0).await.unwrap();
        let mut state = wallet.state_mut().await;
        let identities = &mut state.identity_manager;
        let other = identity(OTHER, keys(true), 0);
        identities
            .add_identity(other, 1, wallet.wallet_id(), wallet.persister())
            .unwrap();
        (identities.managed_identity_mut(&id(OTHER)).unwrap()).apply_established_contact(
            platform_wallet::EstablishedContact::new(
                id(DAVE),
                request(OTHER, DAVE, 1_000),
                request(DAVE, OTHER, 2_000),
            ),
        );
    });
    assert!(!shown(), "hidden by one identity");
    hide(false);
    assert!(shown(), "hidden by none");
    let (manager, wallet) = (f.s.manager().unwrap(), f.wallet);
    f.engine.block_on(async move {
        let wallet = manager.get_wallet(&wallet.0).await.unwrap();
        let mut state = wallet.state_mut().await;
        let other = (state.identity_manager.managed_identity_mut(&id(OTHER))).unwrap();
        other.established_contact_mut(&id(DAVE)).unwrap().is_hidden = true;
    });
    assert!(!shown(), "hidden by the other identity");

    // The owner's own picture needs no contact.
    let held = p.held_profile();
    f.with_me(move |m, persister| m.set_dashpay_profile(Some(held), persister));
    assert!(f.engine.block_on(f.read_avatar(ME)).unwrap().is_some());
    assert_eq!(p.server.connections(), 0);
}

/// An off while a read is about to read Platform holds for it (D33, D36):
/// paused after its revocation was first polled and before the Platform
/// read was, the read reaches neither Platform nor the avatar host, and
/// answers `None`; paused where it cannot be revoked, the off waits until
/// it has ended.
#[test]
fn an_off_holds_for_a_read_waiting_on_platform() {
    let f = fixture();
    let p = with_daves_avatar(&f);
    let before = f.profile_reads();
    let toggle = f.s.platform.avatars.toggle();
    let (reached, release) = super::avatar_tests::pause_at(&toggle, "platform");
    let off = async {
        reached.await.unwrap();
        f.s.set_load_contact_pictures(false).await.unwrap();
        let _ = release.send(());
    };
    let (read, ()) = f
        .engine
        .block_on(async { tokio::join!(f.read_avatar(DAVE), off) });
    assert_eq!(read, Ok(None));
    assert_eq!((f.profile_reads(), p.server.connections()), (before, 0));
    // Held before it looks for a kept read: the off returns after it.
    f.engine
        .block_on(f.s.set_load_contact_pictures(true))
        .unwrap();
    let (reached, release) = super::avatar_tests::pause_at(&toggle, "remote");
    let off = async {
        reached.await.unwrap();
        let mut off = std::pin::pin!(f.s.set_load_contact_pictures(false));
        let early = tokio::time::timeout(Duration::from_millis(300), &mut off);
        assert!(early.await.is_err(), "off returned while a read ran");
        release.send(()).unwrap();
        off.await.unwrap();
    };
    let (read, ()) = f
        .engine
        .block_on(async { tokio::join!(f.read_avatar(DAVE), off) });
    assert_eq!(read, Ok(None));
    assert_eq!((f.profile_reads(), p.server.connections()), (before, 0));
}

/// Closes `f`'s session while Dave's picture is read `times` over and
/// `reached` has come: what the reads say.
fn close_while_read(
    f: &Fixture,
    times: usize,
    reached: impl FnOnce(),
) -> Vec<Result<Option<super::profile::AvatarImage>, super::errors::AvatarError>> {
    let reads: Vec<_> = (0..times)
        .map(|_| {
            let (dp, net) = (f.s.dashpay(f.wallet), Arc::clone(&f.net));
            let size = super::profile::AvatarSize::Small;
            f.s.rt
                .spawn(async move { dp.avatar_through(move |_| net, b58(&id(DAVE)), size).await })
        })
        .collect();
    reached();
    let s = Arc::clone(&f.s);
    let closing = f.s.rt.spawn(async move { s.close().await });
    f.engine.block_on(async {
        let closed = tokio::time::timeout(Duration::from_secs(60), closing).await;
        closed.expect("the close never ended").unwrap();
        let mut said = Vec::new();
        for read in reads {
            let read = tokio::time::timeout(Duration::from_secs(60), read).await;
            said.push(read.expect("a read outlives the close").unwrap());
        }
        said
    })
}

/// A close ends a picture's read (#3242), whose downloads wait for each other:
/// the picture's server takes the connection and never answers, and a second
/// read waits behind the first. Both say that the session closed, not that the
/// fetch failed, so none waited for its own end; and no failure is recorded,
/// which would hold the next start's fetch back.
#[test]
fn a_close_does_not_wait_for_a_picture_server_that_never_answers() {
    let f = fixture();
    let p = with_daves_avatar(&f);
    let said = close_while_read(&f, 2, || {
        wait_until("the picture's request", Duration::from_secs(60), || {
            p.server.connections() > 0
        });
    });
    for read in said {
        assert_eq!(read.unwrap_err().code(), "network_not_open");
    }
    let key = (super::avatar::Target::parse(&p.url).unwrap()).url_sha;
    let row = (f.engine).block_on(p.pipeline.blocking(move |store| store.row(&key)));
    assert!(row.unwrap().is_none(), "a cut fetch was recorded");
}

/// The same while Platform never answers for the contact's profile.
#[test]
fn a_close_does_not_wait_for_a_contacts_profile_either() {
    let f = fixture();
    let p = with_daves_avatar(&f);
    let toggle = f.s.platform.avatars.toggle();
    let (reached, _never) = super::avatar_tests::pause_at(&toggle, "platform");
    let said = close_while_read(&f, 1, || f.engine.block_on(reached).unwrap());
    assert_eq!(said[0].as_ref().unwrap_err().code(), "network_not_open");
    assert_eq!(p.server.connections(), 0);
}

/// The regtest session opened again (after a close).
fn reopen(engine: &crate::Engine) -> Arc<crate::NetworkSession> {
    engine
        .block_on(engine.open_network(
            crate::DashNetwork::Regtest,
            crate::SessionOptions {
                dapi_addresses: vec!["http://127.0.0.1:1".into()],
                quorum_url: Some("http://127.0.0.1:1".into()),
                spv_peers: vec!["127.0.0.1:1".into()],
                no_platform: true,
                ..Default::default()
            },
        ))
        .unwrap()
}

/// With pictures off, an on whose app.sqlite write is held and whose
/// caller was dropped: the pause (released when the guard drops).
fn a_dropped_on(
    f: &Fixture,
) -> (
    Arc<crate::coins::TestPause>,
    crate::held_writes::ReleaseOnDrop,
) {
    use crate::held_writes::{ReleaseOnDrop, hold_first_job};
    let s = Arc::clone(&f.s);
    f.engine
        .block_on(f.s.set_load_contact_pictures(false))
        .unwrap();
    let (pause, on) = hold_first_job(&f.s, async move {
        let _ = s.set_load_contact_pictures(true).await;
    });
    let release = ReleaseOnDrop(Arc::clone(&pause));
    wait_until("the held write", Duration::from_secs(60), || {
        pause.reached.load(Ordering::SeqCst)
    });
    on.abort();
    assert!(f.engine.block_on(on).unwrap_err().is_cancelled());
    (pause, release)
}

/// A setter dropped once its turn came runs to its end (D37): an on whose
/// write is held, its caller dropped, holds a later off back, which then
/// lands last. The store and memory both say off, and so does the session
/// reopened.
#[test]
fn a_dropped_setter_cannot_undo_a_later_off() {
    let f = fixture();
    let (pause, _release) = a_dropped_on(&f);
    let s = Arc::clone(&f.s);
    let off =
        f.s.rt
            .spawn(async move { s.set_load_contact_pictures(false).await });
    std::thread::sleep(Duration::from_millis(300));
    assert!(!off.is_finished(), "the off waits for the on's turn");
    pause.release.notify_one();
    f.engine.block_on(off).unwrap().unwrap();
    assert!(
        pause.done.load(Ordering::SeqCst),
        "the on's write ran first"
    );
    let stored = (f.s.live().unwrap().appdb)
        .setting(dw_appdb::GLOBAL_SCOPE, super::avatar::LOAD_PICTURES_KEY)
        .unwrap();
    assert_eq!(stored.as_deref(), Some("0"));
    assert_eq!(f.s.load_contact_pictures(), Ok(false));
    let engine = &f.engine;
    engine
        .block_on(engine.close_network(crate::DashNetwork::Regtest))
        .unwrap();
    let reopened = reopen(engine);
    assert_eq!(reopened.load_contact_pictures(), Ok(false));
}

/// A session close waits for a transition whose caller was dropped (D37):
/// the held write lands before the close returns, and the session reopened
/// holds it.
#[test]
fn a_close_waits_for_a_dropped_setter() {
    let f = fixture();
    let (pause, _release) = a_dropped_on(&f);
    let engine = &f.engine;
    std::thread::scope(|scope| {
        let close =
            scope.spawn(|| engine.block_on(engine.close_network(crate::DashNetwork::Regtest)));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!close.is_finished(), "the close waits for the transition");
        pause.release.notify_one();
        close.join().unwrap().unwrap();
    });
    assert!(pause.done.load(Ordering::SeqCst));
    let reopened = reopen(engine);
    assert_eq!(reopened.load_contact_pictures(), Ok(true));
}

/// Another user's picture is delivered only if no off was published since
/// its read began (D40): a read held between its end and its delivery
/// while an off completes answers `None`.
#[test]
fn a_picture_read_before_an_off_is_not_delivered_after_it() {
    let f = fixture();
    let p = with_daves_avatar(&f);
    p.pipeline.seed(&p.url, &p.picture);
    let shown = f.engine.block_on(f.read_avatar(DAVE)).unwrap();
    assert!(shown.is_some(), "read with pictures on");
    let toggle = f.s.platform.avatars.toggle();
    let (reached, release) = super::avatar_tests::pause_at(&toggle, "delivery");
    let off = async {
        reached.await.unwrap();
        f.s.set_load_contact_pictures(false).await.unwrap();
        release.send(()).unwrap();
    };
    let both = async { tokio::join!(f.read_avatar(DAVE), off) };
    let held = async { tokio::time::timeout(Duration::from_secs(60), both).await };
    let (read, ()) = f
        .engine
        .block_on(held)
        .expect("the off did not wait on the caller");
    assert_eq!(read, Ok(None));
}

/// A kept Platform failure answers only in the toggle's epoch it was read
/// in (D38): after an off and an on, Platform is asked again; and a read
/// that began before an off and finds the failure kept answers `None`.
#[test]
fn a_kept_platform_failure_ends_with_its_epoch() {
    use super::errors::AvatarError;
    let f = fixture();
    let _p = with_daves_avatar(&f);
    let before = f.profile_reads();
    let toggle = |on: bool| {
        f.engine
            .block_on(f.s.set_load_contact_pictures(on))
            .unwrap()
    };
    let unavailable = Err(AvatarError::Platform(PlatformError::Unavailable));
    f.net.down.store(true, Ordering::SeqCst);
    assert_eq!(f.engine.block_on(f.read_avatar(DAVE)), unavailable);
    f.net.down.store(false, Ordering::SeqCst);
    assert_eq!(f.engine.block_on(f.read_avatar(DAVE)), unavailable, "kept");
    assert_eq!(f.profile_reads(), before);
    // Kept in this epoch, a read paused before it looks: an off, and it
    // answers `None`, not the failure.
    let pictures = f.s.platform.avatars.toggle();
    let (reached, release) = super::avatar_tests::pause_at(&pictures, "remote");
    let off = async {
        reached.await.unwrap();
        pictures.set(false);
        release.send(()).unwrap();
    };
    let (read, ()) = f
        .engine
        .block_on(async { tokio::join!(f.read_avatar(DAVE), off) });
    assert_eq!(read, Ok(None));
    toggle(false);
    toggle(true);
    assert_eq!(
        f.engine.block_on(f.read_avatar(DAVE)),
        Err(AvatarError::FetchFailed)
    );
    assert_eq!(f.profile_reads(), before + 1, "asked again");
}

/// Reads of one contact held without a profile share one Platform read
/// (D35): eight at once, the first held at Platform while the others queue,
/// make one read.
#[test]
fn reads_of_one_contact_share_one_platform_read() {
    let f = fixture();
    let _p = with_daves_avatar(&f);
    let before = f.profile_reads();
    let toggle = f.s.platform.avatars.toggle();
    let (reached, release) = super::avatar_tests::pause_at(&toggle, "platform");
    let reads = futures_util::future::join_all((0..8).map(|_| f.read_avatar(DAVE)));
    let hold = async {
        reached.await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        release.send(()).unwrap();
    };
    let (reads, ()) = f.engine.block_on(async { tokio::join!(reads, hold) });
    assert_eq!(reads.len(), 8);
    assert_eq!(f.profile_reads(), before + 1);
}

/// A failed Platform read is shared too (D35): with Platform down, eight
/// reads at once of one contact ask it once, and all fail.
#[test]
fn a_failed_platform_read_is_shared_with_the_reads_queued_behind_it() {
    use std::sync::atomic::AtomicU32;
    let f = fixture();
    let _p = with_daves_avatar(&f);
    f.net.down.store(true, Ordering::SeqCst);
    let asked = Arc::new(AtomicU32::new(0));
    let (counted, gate) = (Arc::clone(&asked), Arc::new(tokio::sync::Notify::new()));
    let opened = Arc::clone(&gate);
    f.s.platform
        .avatars
        .toggle()
        .set_hook(Box::new(move |point| {
            if point != "platform" {
                return None;
            }
            // The first read is held until the others queued behind it.
            let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
            let gate = Arc::clone(&opened);
            Some(Box::pin(async move {
                if first {
                    gate.notified().await;
                }
            }))
        }));
    let reads = futures_util::future::join_all((0..8).map(|_| f.read_avatar(DAVE)));
    let hold = async {
        while asked.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        gate.notify_one();
    };
    let (reads, ()) = f.engine.block_on(async { tokio::join!(reads, hold) });
    assert!(reads.iter().all(Result::is_err), "{reads:?}");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// Without the document key in the vault the edit is
/// `identity.keys_missing`, the grant unused.
#[test]
fn a_profile_without_a_held_key_keeps_the_grant() {
    one_test_at_a_time();
    let f = Fixture::foreign(keys(true), u64::MAX / 2);
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    let refused = f.update(edit(Some("Al"), None), &grant);
    assert_eq!(refused.unwrap_err().code(), "identity.keys_missing");
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
}

/// A write that signed nothing spends nothing; one that failed after
/// signing is decided by Platform's document: kept when it landed, the
/// error (the quote spent) when it did not, the cache unchanged.
#[test]
fn a_failed_write_is_read_back() {
    let f = fixture();
    f.publish(full(), 3);
    let lease = f.profile_lease();
    *f.net.fails_unsigned.lock().unwrap() = Some(PlatformError::Unavailable);
    let failed = f.update(edit(Some("Al"), None), &lease);
    assert_eq!(failed.unwrap_err().code(), "platform.unavailable");
    assert_eq!(f.credits_spent(&lease), 0);
    *f.net.fails_unsigned.lock().unwrap() = None;

    *f.net.fails.lock().unwrap() = Some(PlatformError::Timeout);
    let lease = f.profile_lease();
    let failed = f.update(edit(Some("Al"), None), &lease);
    assert_eq!(failed.unwrap_err().code(), "platform.timeout");
    assert_eq!(f.credits_spent(&lease), DOCUMENT_10K_CREDITS);
    assert_eq!(f.document().unwrap().revision, 3);
    assert_eq!(f.profile(ME), Ok(None), "nothing cached");

    f.net.landed.store(true, Ordering::SeqCst);
    f.update(edit(Some("Al"), None), &f.profile_lease())
        .unwrap();
    assert_eq!(f.document().unwrap().revision, 4);
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(shown.display_name.as_deref(), Some("Al"));
}

/// A write whose wait ends unconfirmed (the SDK's
/// `StateTransitionResultUnconfirmed`) and that the read-back does not
/// find is `platform.broadcast_unknown`, not `internal`: it may still
/// land. The quote is spent and nothing is cached.
#[test]
fn an_unconfirmed_write_is_unknown() {
    let f = fixture();
    f.publish(full(), 3);
    *f.net.fails.lock().unwrap() = Some(PlatformError::from(
        platform_wallet::PlatformWalletError::Sdk(
            dash_sdk::Error::StateTransitionResultUnconfirmed(Box::new(
                dash_sdk::Error::TimeoutReached(std::time::Duration::from_secs(1), "wait".into()),
            )),
        ),
    ));
    let lease = f.profile_lease();
    let failed = f.update(edit(Some("Al"), None), &lease);
    assert_eq!(failed.unwrap_err().code(), "platform.broadcast_unknown");
    assert_eq!(f.credits_spent(&lease), DOCUMENT_10K_CREDITS);
    assert_eq!(f.document().unwrap().revision, 3);
    assert_eq!(f.profile(ME), Ok(None), "nothing cached");
}

/// Another user's profile is the contacts model's (the library's cache of
/// it); one the wallet knows nothing of is `None`; an id that is not one
/// is `invalid_argument`.
#[test]
fn a_contacts_profile_is_the_cached_one() {
    let f = fixture();
    assert_eq!(f.profile(ERIN), Ok(None));
    f.with_me(|m, _| {
        let profile = DashPayProfile {
            display_name: Some("Erin".into()),
            public_message: Some("hey".into()),
            ..Default::default()
        };
        m.restore_dashpay_contact_profile(
            id(ERIN),
            ContactProfileEntry {
                profile: Some(profile),
                checked_at_ms: 0,
            },
        );
    });
    let shown = f.profile(ERIN).unwrap().unwrap();
    assert_eq!(texts(&shown), (Some("Erin"), Some("hey")));
    assert_eq!(f.profile(DAVE), Ok(None));
    let bad = f.s.dashpay(f.wallet).profile("not an id".into());
    assert_eq!(bad.unwrap_err().code(), "invalid_argument");
}

/// A store carrying contact profiles the library checked (its pass) has the
/// session expire them, in memory, so the next pass fetches them again.
#[test]
fn a_pass_that_checked_contact_profiles_expires_them() {
    let f = fixture();
    f.with_me(|m, persister| {
        m.restore_dashpay_contact_profile(
            id(ERIN),
            ContactProfileEntry {
                profile: None,
                checked_at_ms: 1_000,
            },
        );
        m.set_dashpay_profile(None, persister);
    });
    wait_until("the expiry", Duration::from_secs(10), || {
        f.checked_at(ERIN) == PROFILE_EXPIRED_MS
    });
}

/// The profile is signed with a key that may sign it now, as the library
/// picks one (D22): a lower-id key bound to another contract or to another
/// DashPay document type, or expired, is passed over; a key with no limits
/// comes before one with a budget or an expiry; a key bound to DashPay or
/// to its profiles may sign.
#[test]
fn a_profile_signs_with_a_key_that_may_sign_it() {
    let elsewhere = ContractBounds::SingleContract {
        id: Identifier::from([0x0E; 32]),
    };
    type Adjust = fn(&IdentityPublicKey, &ContractBounds) -> IdentityPublicKey;
    let cases: [(&str, Adjust, KeyID); 7] = [
        ("bound elsewhere", |k, e| bound(k, e.clone()), 2),
        (
            "bound to contact requests",
            |k, _| bound(k, to_dashpay("contactRequest")),
            2,
        ),
        ("expired", |k, _| limited(k, None, EXPIRED), 2),
        ("expiring later", |k, _| limited(k, None, LATER), 2),
        ("with a budget", |k, _| limited(k, Some(1_000), None), 2),
        (
            "bound to profiles",
            |k, _| bound(k, to_dashpay("profile")),
            1,
        ),
        (
            "bound to DashPay",
            |k, _| {
                bound(
                    k,
                    ContractBounds::SingleContract {
                        id: dashpay_contract::ID,
                    },
                )
            },
            1,
        ),
    ];
    one_test_at_a_time();
    for (case, adjust, signs) in cases {
        let f = Fixture::with_adjusted_keys(u64::MAX / 2, |keys| {
            let first = adjust(&keys[&1], &elsewhere);
            keys.insert(1, first);
        });
        f.update(edit(Some("Al"), None), &f.profile_lease())
            .unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(*f.net.profile_keys.lock().unwrap(), [signs], "{case}");
    }
    // Only a limited key: it signs.
    let f = Fixture::with_adjusted_keys(u64::MAX / 2, |keys| {
        let (first, second) = (limited(&keys[&1], None, LATER), bound(&keys[&2], elsewhere));
        keys.extend([(1, first), (2, second)]);
    });
    f.update(edit(Some("Al"), None), &f.profile_lease())
        .unwrap();
    assert_eq!(*f.net.profile_keys.lock().unwrap(), [1]);
}

/// With no key that may sign the profile the edit is
/// `identity.keys_missing` before the grant is redeemed.
#[test]
fn no_key_that_may_sign_keeps_the_grant() {
    one_test_at_a_time();
    let f = Fixture::with_adjusted_keys(u64::MAX / 2, |keys| {
        let first = bound(&keys[&1], to_dashpay("contactInfo"));
        let second = limited(&keys[&2], None, EXPIRED);
        keys.extend([(1, first), (2, second)]);
    });
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    let refused = f.update(edit(Some("Al"), None), &grant);
    assert_eq!(refused.unwrap_err().code(), "identity.keys_missing");
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
}

/// An edit made against a profile that has changed on Platform since is
/// `profile.conflict` with what `profile` now shows, before the grant is
/// redeemed, and the cache follows Platform (D23); made against the
/// current one, or with no baseline, it is written.
#[test]
fn an_edit_of_a_changed_profile_is_a_conflict() {
    let f = fixture();
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    // Nothing shown, but one published since.
    f.publish(full(), 3);
    let conflict = f.update(against(edit(Some("Al"), None), None), &grant);
    let shown = f.profile(ME).unwrap().unwrap();
    assert_eq!(
        texts(&shown),
        (Some("Me"), Some("hello")),
        "the cache follows"
    );
    assert_eq!(
        conflict,
        Err(ProfileError::Conflict {
            current: Some(Box::new(shown.clone())),
        }
        .into())
    );
    assert_eq!(conflict.unwrap_err().code(), "profile.conflict");
    // A stale one.
    let stale = Profile {
        display_name: Some("Old".into()),
        ..shown.clone()
    };
    let conflict = f.update(against(edit(Some("Al"), None), Some(stale)), &grant);
    assert_eq!(conflict.unwrap_err().code(), "profile.conflict");
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);

    // Against what is shown: written (`updated_at` is never compared).
    let seen = Profile {
        updated_at: Some(5),
        ..shown
    };
    f.update(against(edit(Some("Al"), None), Some(seen)), &grant)
        .unwrap();
    assert_eq!(f.document().unwrap().revision, 4);
    // Removed since: the conflict shows none.
    f.net.profiles.lock().unwrap().clear();
    let seen = f.profile(ME).unwrap();
    let conflict = f.update(
        against(edit(Some("Bo"), None), seen),
        &f.grant(DOCUMENT_10K_CREDITS),
    );
    assert_eq!(
        conflict,
        Err(ProfileError::Conflict { current: None }.into())
    );
    assert_eq!(f.profile(ME), Ok(None));
    // Without a baseline (dwcli's --force): written over whatever is there.
    f.publish(full(), 7);
    f.update(edit(Some("Cy"), None), &f.grant(DOCUMENT_10K_CREDITS))
        .unwrap();
    assert_eq!(f.document().unwrap().revision, 8);
    // An edit that matches Platform already sends nothing, whatever it was
    // made against; so does one that sets nothing where there is nothing.
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    f.update(against(edit(Some("Cy"), None), None), &grant)
        .unwrap();
    let stale = f.profile(ME).unwrap();
    f.net.profiles.lock().unwrap().clear();
    f.update(against(edit(None, None), stale), &grant).unwrap();
    assert_eq!(f.profile(ME), Ok(None), "the cache follows");
    assert!(f.unused(&grant));
    // A baseline's avatar hashes are compared in lower case.
    f.publish(full(), 9);
    f.update(edit(Some("Me"), Some("hello")), &grant).unwrap();
    let shown = f.profile(ME).unwrap().unwrap();
    let upper = |h: Option<String>| h.map(|h| h.to_ascii_uppercase());
    let seen = Profile {
        avatar_hash: upper(shown.avatar_hash.clone()),
        avatar_fingerprint: upper(shown.avatar_fingerprint.clone()),
        ..shown
    };
    f.update(against(edit(Some("Di"), None), Some(seen)), &grant)
        .unwrap();
    assert_eq!(f.document().unwrap().revision, 10);
}

/// Every DashPay contract version the pinned library ships passes the
/// guard: Platform running any of them loses no profile field (D21).
#[test]
fn every_shipped_dashpay_contract_passes_the_guard() {
    use dpp::data_contract::accessors::v0::DataContractV0Getters;
    use dpp::data_contract::document_type::accessors::DocumentTypeV0Getters;
    use dpp::system_data_contracts::{SystemDataContract, load_system_data_contract};
    use dpp::version::PlatformVersion;
    let latest = PlatformVersion::latest().protocol_version;
    let mut dashpay = std::collections::BTreeSet::new();
    for v in 1..=latest {
        let pv = PlatformVersion::get(v).unwrap();
        dashpay.insert(pv.system_data_contracts.dashpay);
        let contract = load_system_data_contract(SystemDataContract::Dashpay, pv).unwrap();
        let profile = contract.document_type_for_name("profile").unwrap();
        let live = schema_of(profile.properties());
        assert_eq!(check_contract(Some(&live)), Ok(()), "protocol {v}");
        assert_eq!(
            super::tips::supported(Some(&live)).is_ok(),
            v >= 14,
            "protocol {v}"
        );
    }
    assert_eq!(
        dashpay.into_iter().collect::<Vec<_>>(),
        [1, 2, 3, 4],
        "every version seen"
    );
}

/// When Platform's contract has a profile property the bundled one lacks
/// or types otherwise, no profile is written (D21):
/// `profile.unsupported_contract` before the grant is redeemed. A property
/// only the bundled contract has is no loss.
#[test]
fn a_profile_platform_would_shape_otherwise_is_not_written() {
    let f = fixture();
    f.publish(full(), 3);
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    let bundled = bundled_schema().clone();
    assert!(bundled.contains_key("displayName") && bundled.contains_key("avatarUrl"));
    let mut added = bundled.clone();
    added.insert("pronouns".into(), DocumentPropertyType::Boolean);
    let mut retyped = bundled.clone();
    retyped.insert("publicMessage".into(), DocumentPropertyType::Boolean);
    for live in [Some(added), Some(retyped), None] {
        *f.net.profile_schema.lock().unwrap() = Some(live);
        let refused = f.update(edit(Some("Al"), None), &grant);
        assert_eq!(refused.unwrap_err().code(), "profile.unsupported_contract");
    }
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);

    let mut fewer = bundled.clone();
    fewer.remove("avatarFingerprint");
    *f.net.profile_schema.lock().unwrap() = Some(Some(fewer));
    f.update(edit(Some("Al"), None), &grant).unwrap();
    assert_eq!(f.document().unwrap().revision, 4);
}

#[test]
fn profile_edits_never_sign_unverified_tip_fields() {
    let f = fixture();
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    f.net.profile_unverified.store(true, Ordering::SeqCst);
    for name in [
        "corePaymentAddress",
        "platformPaymentAddress",
        "shieldedAddress",
    ] {
        f.publish(properties([(name, Value::Bytes(vec![1; 20]))]), 3);
        assert!(matches!(
            f.update(edit(Some("Alice"), None), &grant),
            Err(PlatformError::ProofInvalid)
        ));
        assert!(f.unused(&grant));
        assert_eq!(f.document().unwrap().revision, 3);
    }
    f.publish(properties([("displayName", text("Al"))]), 3);
    f.update(edit(Some("Alice"), None), &grant).unwrap();
    assert_eq!(f.document().unwrap().revision, 4);
}

#[test]
fn tip_edits_check_ownership_and_the_verified_revision_and_keep_other_fields() {
    use super::{TipChange, TipKind};
    let f = Fixture::with_platform_balance(u64::MAX / 2);
    let network = f.s.vault.network();
    let read = || super::tips::addresses(f.document().as_ref(), network);
    let change = |kind, revision: String, address: Option<String>| {
        let (net, wallet_id, grant) = (Arc::clone(&f.net), f.wallet, f.grant(DOCUMENT_10K_CREDITS));
        let dp = f.s.dashpay(f.wallet);
        f.engine.block_on(dp.on_wallet(move |s, _, w| async move {
            update(
                &*net,
                &s,
                &w,
                (wallet_id, &b58(&id(ME))),
                TipChange {
                    revision,
                    kind,
                    address,
                },
                grant,
            )
            .await
        }))
    };
    let dp = f.s.dashpay(f.wallet);
    let preview = |kind| {
        f.engine
            .block_on(dp.preview_tip_address(b58(&id(ME)), kind))
            .unwrap()
    };
    assert!(
        f.engine
            .block_on(dp.preview_tip_address(b58(&id(DAVE)), TipKind::Shielded))
            .is_err()
    );
    let address = preview(TipKind::Core);
    let current = f
        .engine
        .block_on(f.s.current_receive_address(f.wallet))
        .unwrap()
        .address;
    assert_ne!(address, current);
    assert_eq!(preview(TipKind::Core), address);
    f.publish(
        properties([
            ("displayName", text("Alice")),
            ("shieldedAddress", Value::Bytes(vec![1; 2])),
        ]),
        3,
    );
    let initial = read();
    assert!(initial.shielded.is_none());
    f.net.profile_unverified.store(true, Ordering::SeqCst);
    assert!(matches!(
        change(
            TipKind::Core,
            initial.revision.clone(),
            Some(address.clone())
        ),
        Err(PlatformError::ProofInvalid)
    ));
    f.net.profile_unverified.store(false, Ordering::SeqCst);
    assert!(matches!(
        change(
            TipKind::Core,
            initial.revision.clone(),
            Some("not-a-dash-address".into())
        ),
        Err(PlatformError::InvalidArgument { .. })
    ));
    change(
        TipKind::Core,
        initial.revision.clone(),
        Some(address.clone()),
    )
    .unwrap();
    assert_eq!(read().core, Some(address.clone()));
    assert!(change(TipKind::Core, initial.revision, None).is_err());
    assert_eq!(
        f.document().unwrap().properties["displayName"],
        text("Alice")
    );
    assert_ne!(preview(TipKind::Core), address);
    assert_ne!(
        f.engine
            .block_on(f.s.next_receive_address(f.wallet, None))
            .unwrap()
            .address,
        address
    );
    let platform = preview(TipKind::Platform);
    let receive = || {
        f.engine
            .block_on(dp.platform_receive_address())
            .unwrap()
            .address
    };
    assert_ne!(platform, receive());
    f.platform_answers();
    change(TipKind::Platform, read().revision, Some(platform.clone())).unwrap();
    assert_ne!(platform, receive());
    assert_ne!(preview(TipKind::Platform), platform);
    f.engine
        .block_on(super::shielded_pool::on_pool(
            &f.s,
            f.wallet,
            |_, lib| async move {
                use super::shielded_pool::ShieldedLib;
                assert!(lib.bind().await?.is_bound());
                Ok(())
            },
        ))
        .unwrap();
    let shielded = |index| {
        platform_wallet::profile_payment_address_to_string(
            platform_wallet::ProfilePaymentAddressKind::Shielded,
            &f.s.vault
                .shielded_tip_address(&f.wallet.0, index)
                .unwrap()
                .1,
            network,
        )
        .unwrap()
    };
    assert!(matches!(
        change(TipKind::Shielded, read().revision, Some(shielded(1))),
        Err(PlatformError::InvalidArgument { .. })
    ));
    change(TipKind::Shielded, read().revision, Some(shielded(0))).unwrap();
    f.update(edit(Some("Edited"), None), &f.grant(DOCUMENT_10K_CREDITS))
        .unwrap();
    assert_eq!(read().core, Some(address.clone()));
    change(TipKind::Core, read().revision, None).unwrap();
    assert_eq!(read().core, None);
    assert_eq!(read().platform, Some(platform.clone()));
    assert_eq!(read().shielded, Some(shielded(0)));
    change(TipKind::Platform, read().revision, None).unwrap();
    change(TipKind::Shielded, read().revision, None).unwrap();
    assert_eq!(read().platform, None);
    assert_eq!(read().shielded, None);
    assert_ne!(preview(TipKind::Platform), platform);
    assert_ne!(preview(TipKind::Core), address);
    assert_eq!(
        f.document().unwrap().properties["displayName"],
        text("Edited")
    );
}

/// Where Platform credits no P2PKH address, the profile publishes none: it is
/// refused before the approval is used, and taking one off still works.
#[test]
fn a_profile_address_platform_does_not_credit_is_refused_before_the_approval() {
    use super::{TipChange, TipKind};
    let version = super::platform_moves::tests::no_p2pkh_receivers().protocol_version;
    let f = Fixture::with_platform_at(version, u64::MAX / 2);
    let network = f.s.vault.network();
    let read = || super::tips::addresses(f.document().as_ref(), network);
    let old = dpp::address_funds::PlatformAddress::P2pkh([7; 20]).to_bech32m_string(network);
    f.publish(published(&f, None, Some(&old), None), 3);
    assert_eq!(read().platform, Some(old));
    let change = |address: Option<String>, grant: &str| {
        let (net, wallet_id, grant) = (Arc::clone(&f.net), f.wallet, grant.to_owned());
        let revision = read().revision;
        let dp = f.s.dashpay(f.wallet);
        f.engine.block_on(dp.on_wallet(move |s, _, w| async move {
            let change = TipChange {
                revision,
                kind: TipKind::Platform,
                address,
            };
            let who = (wallet_id, b58(&id(ME)));
            update(&*net, &s, &w, (who.0, &who.1), change, grant).await
        }))
    };
    let other = dpp::address_funds::PlatformAddress::P2pkh([8; 20]).to_bech32m_string(network);
    let grant = f.grant(DOCUMENT_10K_CREDITS);
    assert_eq!(
        change(Some(other), &grant).unwrap_err(),
        PlatformError::FeatureOff {
            feature: "platform_addresses".into()
        }
    );
    assert!(f.unused(&grant));
    assert_eq!(f.net.writes(), 0);
    change(None, &grant).unwrap();
    assert_eq!(read().platform, None);
}

/// The version is asked for before a Platform address is published, and looked
/// at once more right before the approval is used: under rules this build does
/// not know none is published, nor is one while Platform does not answer. The
/// approval stays unused, and taking an address off still works.
#[test]
fn a_profile_address_under_rules_this_build_does_not_know_is_refused() {
    use super::protocol::tests::verified_fetch;
    use super::{TipChange, TipKind};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Newer {
        WhenAsked,
        AfterTheAnswer,
        NoAnswer,
    }
    let known = dpp::version::PlatformVersion::latest().protocol_version;
    for newer in [Newer::WhenAsked, Newer::AfterTheAnswer, Newer::NoAnswer] {
        let f = Fixture::with_platform_balance(u64::MAX / 2);
        let dp = f.s.dashpay(f.wallet);
        let address = (f.engine)
            .block_on(dp.preview_tip_address(b58(&id(ME)), TipKind::Platform))
            .unwrap();
        let network = f.s.vault.network();
        let read = || super::tips::addresses(f.document().as_ref(), network);
        let change = |address: Option<String>, grant: &str| {
            let (net, wallet_id, grant) = (Arc::clone(&f.net), f.wallet, grant.to_owned());
            let revision = read().revision;
            f.engine.block_on(dp.on_wallet(move |s, _, w| async move {
                let change = TipChange {
                    revision,
                    kind: TipKind::Platform,
                    address,
                };
                update(&*net, &s, &w, (wallet_id, &b58(&id(ME))), change, grant).await
            }))
        };
        let protocol = Arc::clone(&f.s.platform.protocol);
        *protocol.test_fetch.lock().unwrap() = Some(match newer {
            Newer::WhenAsked => verified_fetch(known + 1),
            Newer::AfterTheAnswer => verified_fetch(f.s.protocol_version().unwrap()),
            Newer::NoAnswer => Arc::new(|| Err(PlatformError::Unavailable)),
        });
        if newer == Newer::AfterTheAnswer {
            let rises = Arc::clone(&protocol);
            *f.net.pricing.lock().unwrap() = Some(Box::new(move || rises.record(known + 1, true)));
        }
        let grant = f.grant(DOCUMENT_10K_CREDITS);
        let refused = match newer {
            Newer::NoAnswer => PlatformError::Unavailable,
            _ => PlatformError::RulesUnsupported,
        };
        assert_eq!(
            change(Some(address), &grant).unwrap_err(),
            refused,
            "{newer:?}"
        );
        assert!(f.unused(&grant), "{newer:?}");
        assert_eq!(f.net.writes(), 0, "{newer:?}");

        let old = dpp::address_funds::PlatformAddress::P2pkh([7; 20]).to_bech32m_string(network);
        f.publish(published(&f, None, Some(&old), None), 3);
        change(None, &grant).unwrap();
        assert_eq!(read().platform, None);
    }
}

const FAR: u32 = 700;

/// The address `FAR` past the wallet's receiving pool, and past its Platform
/// payment pool: what a device with the same phrase may have handed out.
fn far_addresses(f: &Fixture) -> (String, String) {
    use key_wallet::AccountType;
    use key_wallet::account::StandardAccountType;
    use key_wallet::managed_account::managed_account_trait::ManagedAccountTrait;
    use key_wallet::managed_account::managed_account_type::ManagedAccountType;
    let wallet_id = f.wallet;
    let dp = f.s.dashpay(f.wallet);
    let network = f.s.vault.network();
    f.engine
        .block_on(dp.on_wallet(move |_, manager, w| async move {
            let core = {
                let wm = manager.wallet_manager_arc();
                let wm = wm.read().await;
                let (wallet, info) = wm.get_wallet_and_info(&wallet_id.0).unwrap();
                let source = wallet.key_source_for_account(AccountType::Standard {
                    index: key_wallet::ChildIndex::ZERO,
                    standard_account_type: StandardAccountType::BIP44Account,
                });
                let account = &info.core_wallet.accounts.standard_bip44_accounts
                    [&key_wallet::ChildIndex::ZERO];
                let ManagedAccountType::Standard {
                    external_addresses, ..
                } = account.managed_account_type()
                else {
                    panic!("a standard account");
                };
                let mut pool = external_addresses.clone();
                let ahead = pool.generate_addresses(FAR, &source).unwrap();
                ahead.last().unwrap().address.to_string()
            };
            let platform = super::platform_moves::with_payment_pool(&w, |pool, source| {
                let ahead = pool.clone().generate_addresses(FAR, source).unwrap();
                Ok(ahead.last().unwrap().address.clone())
            })
            .await?;
            let platform = dpp::address_funds::PlatformAddress::try_from(platform).unwrap();
            Ok::<_, PlatformError>((core, platform.to_bech32m_string(network)))
        }))
        .unwrap()
}

impl Fixture {
    /// The library's cached own profile, as a sync leaves it.
    fn cache(&self, properties: ProfileProperties) {
        let dp = self.s.dashpay(self.wallet);
        self.engine
            .block_on(dp.on_wallet(move |_, _, w| async move {
                remember(&w, id(ME), &properties).await;
                Ok::<_, PlatformError>(())
            }))
            .unwrap();
    }

    fn unowned(&self) -> Result<super::TipAddresses, PlatformError> {
        let (net, wallet_id) = (Arc::clone(&self.net), self.wallet);
        let dp = self.s.dashpay(self.wallet);
        self.engine
            .block_on(dp.on_wallet(move |s, _, w| async move {
                super::tips::others(&*net, &s, &w, wallet_id, id(ME)).await
            }))
    }

    fn core_synced(&self, synced: bool) {
        *self.s.hub.restore.core_synced.lock().unwrap() = Some(synced);
    }
}

fn published(
    f: &Fixture,
    core: Option<&str>,
    platform: Option<&str>,
    shielded: Option<[u8; 43]>,
) -> ProfileProperties {
    use platform_wallet::{ProfilePaymentAddressKind as Kind, profile_payment_address_from_string};
    let network = f.s.vault.network();
    let bytes = |kind, a: &str| {
        Value::Bytes(profile_payment_address_from_string(kind, a, network).unwrap())
    };
    let mut out = properties([("displayName", text("Alice"))]);
    if let Some(a) = core {
        out.insert("corePaymentAddress".into(), bytes(Kind::Core, a));
    }
    if let Some(a) = platform {
        out.insert("platformPaymentAddress".into(), bytes(Kind::Platform, a));
    }
    if let Some(raw) = shielded {
        out.insert("shieldedAddress".into(), Value::Bytes(raw.to_vec()));
    }
    out
}

fn elsewhere(f: &Fixture) -> (String, String, [u8; 43]) {
    use platform_wallet::{ProfilePaymentAddressKind as Kind, profile_payment_address_to_string};
    let network = f.s.vault.network();
    let mut hash = vec![0];
    hash.extend([9; 20]);
    let show = |kind| profile_payment_address_to_string(kind, &hash, network).unwrap();
    let other = platform_wallet::wallet::shielded::OrchardKeySet::from_seed(&[9; 64], network, 0)
        .unwrap()
        .default_address
        .to_raw_address_bytes();
    (show(Kind::Core), show(Kind::Platform), other)
}

/// Every address the wallet's keys give is its own, one another device with
/// the same phrase handed out included, and none costs a Platform read.
#[test]
fn addresses_of_the_wallets_keys_are_its_own_wherever_they_were_handed_out() {
    use platform_wallet::wallet::shielded::AccountViewingKeys;
    one_test_at_a_time();
    let f = Fixture::with_platform_balance(u64::MAX / 2);
    f.core_synced(true);
    let dp = f.s.dashpay(f.wallet);
    let near = |kind| {
        (f.engine)
            .block_on(dp.preview_tip_address(b58(&id(ME)), kind))
            .unwrap()
    };
    let (core, platform) = far_addresses(&f);
    let tip = f.s.vault.shielded_tip_address(&f.wallet.0, 0).unwrap().1;
    let main =
        AccountViewingKeys::from_fvk_bytes(&f.s.vault.shielded_viewing_key(&f.wallet.0).unwrap())
            .unwrap();
    let another = main.contact_address(&[1; 32], &[2; 32], 3);
    let reads = f.net.profile_reads.load(Ordering::SeqCst);
    let none = published(&f, None, None, None);
    for own in [
        none,
        published(
            &f,
            Some(&near(super::TipKind::Core)),
            Some(&near(super::TipKind::Platform)),
            Some(tip),
        ),
        published(
            &f,
            Some(&core),
            Some(&platform),
            Some(main.default_address.to_raw_address_bytes()),
        ),
        published(&f, None, None, Some(another.to_raw_address_bytes())),
    ] {
        f.cache(own);
        let found = f.unowned().unwrap();
        assert_eq!(
            (found.core, found.platform, found.shielded),
            (None, None, None)
        );
    }
    assert_eq!(f.net.profile_reads.load(Ordering::SeqCst), reads);
}

/// Another wallet's address is named only as Platform proves it now, and a
/// Core one not before the wallet has caught up.
#[test]
fn an_address_of_another_wallet_is_named_once_platform_confirms_it() {
    one_test_at_a_time();
    let f = Fixture::with_platform_balance(u64::MAX / 2);
    let (core, platform, shielded) = elsewhere(&f);
    let theirs = published(&f, Some(&core), Some(&platform), Some(shielded));
    f.cache(theirs.clone());
    f.publish(theirs, 4);

    f.core_synced(false);
    let found = f.unowned().unwrap();
    assert_eq!(found.core, None, "not caught up");
    assert_eq!(found.platform.as_deref(), Some(platform.as_str()));
    assert!(found.shielded.is_some());

    f.core_synced(true);
    let found = f.unowned().unwrap();
    assert_eq!(found.core.as_deref(), Some(core.as_str()));
    assert!(found.revision.ends_with(":4"));
    // A block being fetched takes nothing back.
    f.core_synced(false);
    assert_eq!(f.unowned().unwrap().core, Some(core));

    f.net.profile_unverified.store(true, Ordering::SeqCst);
    assert!(matches!(f.unowned(), Err(PlatformError::ProofInvalid)));
    f.net.profile_unverified.store(false, Ordering::SeqCst);

    // Put right elsewhere since the last sync.
    f.publish(published(&f, None, None, None), 5);
    let found = f.unowned().unwrap();
    assert_eq!(
        (found.core, found.platform, found.shielded),
        (None, None, None)
    );
}

/// Core reads caught up while a wallet's own scan is still behind it: one
/// just added, or rewound since that reading. Its pool may not reach an
/// address of its own yet, so none is called another's.
#[test]
fn a_core_address_waits_for_this_wallets_own_scan() {
    use dash_spv::{BlockHeadersProgress, FiltersProgress, SyncProgress, SyncState};
    one_test_at_a_time();
    let f = Fixture::with_platform_balance(u64::MAX / 2);
    let mut headers = BlockHeadersProgress::default();
    headers.update_target_height(100);
    headers.update_tip_height(100);
    headers.set_state(SyncState::Synced);
    let mut filters = FiltersProgress::default();
    filters.update_target_height(100);
    filters.update_committed_height(100);
    filters.set_state(SyncState::Synced);
    let mut progress = SyncProgress::default();
    progress.update_headers(headers);
    progress.update_filters(filters);
    f.s.hub.tracker().set_running(true);
    f.s.hub.pin_progress(&progress);
    assert!(f.s.hub.tracker().caught_up());

    let (other, _, _) = elsewhere(&f);
    let owns_at = |height: u32| {
        f.engine.block_on(async {
            let wm = f.s.manager().unwrap().wallet_manager_arc();
            let mut wm = wm.write().await;
            let info = wm.get_wallet_info_mut(&f.wallet.0).unwrap();
            crate::events::set_checkpoint(&mut info.core_wallet, height);
            drop(wm);
            f.s.owns_core_address(f.wallet, &other).await.unwrap()
        })
    };
    assert_eq!(owns_at(99), None);
    assert_eq!(owns_at(100), Some(false));
    assert_eq!(owns_at(101), Some(false), "ahead of the last reading");
    assert_eq!(owns_at(40), None, "rewound");
}

/// Several addresses go back in one update, and only the wallet's own.
#[test]
fn own_addresses_replace_others_in_one_update() {
    use super::{TipChange, TipKind};
    one_test_at_a_time();
    let f = Fixture::with_platform_balance(u64::MAX / 2);
    f.core_synced(true);
    let (core, platform, _) = elsewhere(&f);
    let theirs = published(&f, Some(&core), Some(&platform), None);
    f.cache(theirs.clone());
    f.publish(theirs, 4);
    let revision = f.unowned().unwrap().revision;
    let dp = f.s.dashpay(f.wallet);
    let own = |kind| {
        (f.engine)
            .block_on(dp.preview_tip_address(b58(&id(ME)), kind))
            .unwrap()
    };
    let replace = |changes: Vec<TipChange>| {
        let (net, wallet_id, grant) = (Arc::clone(&f.net), f.wallet, f.grant(DOCUMENT_10K_CREDITS));
        let dp = f.s.dashpay(f.wallet);
        f.engine.block_on(dp.on_wallet(move |s, _, w| async move {
            update(&*net, &s, &w, (wallet_id, &b58(&id(ME))), changes, grant).await
        }))
    };
    let change = |kind, address: String| TipChange {
        revision: revision.clone(),
        kind,
        address: Some(address),
    };
    f.platform_answers();
    let refused = replace(vec![
        change(TipKind::Core, own(TipKind::Core)),
        change(TipKind::Platform, platform),
    ]);
    assert!(matches!(
        refused,
        Err(PlatformError::InvalidArgument { .. })
    ));
    assert_eq!(f.net.writes(), 0);

    let (core, platform) = (own(TipKind::Core), own(TipKind::Platform));
    replace(vec![
        change(TipKind::Core, core.clone()),
        change(TipKind::Platform, platform.clone()),
    ])
    .unwrap();
    assert_eq!(f.net.writes(), 1);
    let now = super::tips::addresses(f.document().as_ref(), f.s.vault.network());
    assert_eq!((now.core, now.platform), (Some(core), Some(platform)));
    assert_eq!(
        f.document().unwrap().properties["displayName"],
        text("Alice")
    );
    let found = f.unowned().unwrap();
    assert_eq!((found.core, found.platform), (None, None));
}
