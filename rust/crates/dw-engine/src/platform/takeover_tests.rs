use std::sync::Mutex;

use dpp::identity::KeyType;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeySettersV0;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::v0::IdentityV0;
use platform_wallet::wallet::identity::network::DpnsDomainState;

use super::*;

const NET: Network = Network::Testnet;
const OLD: Identifier = Identifier::new([1; 32]);
const OTHER: Identifier = Identifier::new([3; 32]);
const SECRET: [u8; 32] = [7; 32];
const FEE: u64 = 500;

fn raw() -> RawKey {
    RawKey::parse(&hex::encode(SECRET), NET).unwrap()
}

fn text() -> BearerSecret {
    BearerSecret::new(hex::encode(SECRET))
}

fn key(id: KeyID, purpose: Purpose, level: SecurityLevel, hash: [u8; 20]) -> IdentityPublicKeyV0 {
    IdentityPublicKeyV0 {
        id,
        purpose,
        security_level: level,
        contract_bounds: None,
        key_type: KeyType::ECDSA_HASH160,
        read_only: false,
        data: hash.to_vec().into(),
        disabled_at: None,
    }
}

/// The keys Dash Evo Tool gives an identity, the first [`raw`]'s.
fn evo_tool_keys() -> Vec<IdentityPublicKeyV0> {
    let auth = Purpose::AUTHENTICATION;
    vec![
        key(0, auth, SecurityLevel::MASTER, raw().hash),
        key(1, auth, SecurityLevel::HIGH, [11; 20]),
        key(2, Purpose::TRANSFER, SecurityLevel::CRITICAL, [12; 20]),
    ]
}

fn identity(id: Identifier, keys: Vec<IdentityPublicKeyV0>) -> Identity {
    Identity::V0(IdentityV0 {
        id,
        public_keys: keys.into_iter().map(|k| (k.id, k.into())).collect(),
        balance: 9_000,
        revision: 4,
    })
}

fn name(label: &str, owner: Identifier) -> DpnsDomainState {
    DpnsDomainState {
        document_id: Identifier::new([9; 32]),
        label: label.into(),
        normalized_label: label.to_lowercase(),
        normalized_parent_domain_name: "dash".into(),
        owner_id: owner,
        records_identity_id: Some(owner),
        price: None,
        created_at_ms: None,
        updated_at_ms: None,
        transferred_at_ms: None,
    }
}

/// The wallet's signer: which of the added keys it was asked to prove.
#[derive(Debug)]
struct Mine;

#[async_trait]
impl Signer<IdentityPublicKey> for Mine {
    async fn sign(&self, _: &IdentityPublicKey, _: &[u8]) -> Result<BinaryData, ProtocolError> {
        Ok(vec![1; 65].into())
    }

    async fn sign_create_witness(
        &self,
        _: &IdentityPublicKey,
        _: &[u8],
    ) -> Result<AddressWitness, ProtocolError> {
        unreachable!("no address input")
    }

    fn can_sign_with(&self, key: &IdentityPublicKey) -> bool {
        key.data().as_slice()[0] == 99
    }
}

/// Platform and the wallet at once.
struct Script {
    on_chain: Mutex<Vec<Identity>>,
    names: Vec<DpnsDomainState>,
    contacts: bool,
    fails: Option<PlatformError>,
    /// The identity cannot be read once the update was sent.
    unread: bool,
    executes: bool,
    /// Searches after the update that do not find the identity yet.
    behind: Mutex<u32>,
    updates: Mutex<Vec<Plan>>,
    held: Mutex<Vec<Identifier>>,
    /// What a search finds by keys disabled since.
    finds: Vec<Identifier>,
    keys_made: Mutex<u32>,
}

impl Script {
    fn new(keys: Vec<IdentityPublicKeyV0>) -> Self {
        Self {
            on_chain: Mutex::new(vec![identity(OLD, keys)]),
            names: vec![name("Nora", OLD), name("sold", OTHER)],
            contacts: false,
            fails: None,
            unread: false,
            executes: true,
            behind: Mutex::new(0),
            updates: Mutex::default(),
            held: Mutex::default(),
            finds: Vec::new(),
            keys_made: Mutex::new(0),
        }
    }

    fn disable_all(&self, id: Identifier) {
        for identity in &mut *self.on_chain.lock().unwrap() {
            if identity.id() == id {
                for key in identity.public_keys_mut().values_mut() {
                    key.set_disabled_at(1);
                }
            }
        }
    }

    fn updates(&self) -> Vec<Plan> {
        self.updates.lock().unwrap().clone()
    }

    async fn check(&self) -> TakeoverCheck {
        check(self, self, NET, &text()).await.unwrap()
    }

    async fn take(&self) -> Result<(), PlatformError> {
        take_over(self, self, NET, OLD, &text()).await
    }

    fn has_mine(identity: &Identity) -> bool {
        (identity.public_keys().values()).any(|k| !k.is_disabled() && Mine.can_sign_with(k))
    }
}

impl OldIdentityNet for Script {
    async fn holders(&self, hash: [u8; 20]) -> Result<Vec<Identity>, PlatformError> {
        assert_eq!(hash, raw().hash);
        Ok(self.on_chain.lock().unwrap().clone())
    }

    async fn names(&self, _: Identifier) -> Result<Vec<DpnsDomainState>, PlatformError> {
        Ok(self.names.clone())
    }

    async fn domain(&self, _: &str) -> Result<Option<DpnsDomainState>, PlatformError> {
        unreachable!("a takeover moves no name")
    }

    async fn transfer(
        &self,
        _: Identifier,
        _: (Identifier, Identifier),
        _: &IdentityPublicKey,
        _: &RawKey,
    ) -> Result<(), PlatformError> {
        unreachable!("a takeover moves no name")
    }
}

impl TakeoverNet for Script {
    async fn identity(&self, id: Identifier) -> Result<Option<Identity>, PlatformError> {
        if self.unread {
            return Err(PlatformError::Unavailable);
        }
        let all = self.on_chain.lock().unwrap();
        Ok(all.iter().find(|i| i.id() == id).cloned())
    }

    async fn has_contacts(&self, _: Identifier) -> Result<bool, PlatformError> {
        Ok(self.contacts)
    }

    fn max_fee(&self) -> u64 {
        FEE
    }

    async fn update<S: Signer<IdentityPublicKey>>(
        &self,
        old: &Identity,
        plan: &Plan,
        keys: Vec<IdentityPublicKey>,
        signer: &TakeoverSigner<'_, S>,
    ) -> Result<(), PlatformError> {
        assert!(signer.can_sign_with(&old.public_keys()[&plan.master]));
        assert!(keys.iter().all(|k| signer.can_sign_with(k)));
        self.updates.lock().unwrap().push(plan.clone());
        if self.executes {
            let mut all = self.on_chain.lock().unwrap();
            let now = all.iter_mut().find(|i| i.id() == old.id()).unwrap();
            let mut after = now.public_keys().clone();
            for id in &plan.disable {
                after.get_mut(id).unwrap().set_disabled_at(1);
            }
            after.extend(keys.into_iter().map(|k| (k.id(), k)));
            now.set_public_keys(after);
        }
        self.fails.clone().map_or(Ok(()), Err)
    }
}

impl TakeoverWallet for Script {
    type Signer = Mine;

    async fn master_of(&self, id: Identifier) -> Result<Option<[u8; 20]>, PlatformError> {
        let held = self.held.lock().unwrap().contains(&id);
        Ok(held.then_some([99; 20]))
    }

    async fn search(&self) -> Result<(), PlatformError> {
        let found: Vec<_> = (self.on_chain.lock().unwrap().iter())
            .filter(|i| Self::has_mine(i))
            .map(Identity::id)
            .chain(self.finds.iter().copied())
            .collect();
        let mut behind = self.behind.lock().unwrap();
        if !found.is_empty() && *behind > 0 {
            *behind -= 1;
            return Err(PlatformError::Unavailable);
        }
        *self.held.lock().unwrap() = found;
        Ok(())
    }

    async fn keys(&self, first: KeyID) -> Result<(Vec<IdentityPublicKey>, Mine), PlatformError> {
        *self.keys_made.lock().unwrap() += 1;
        let keys = (keys_policy::takeover_specs(first).into_iter())
            .map(|s| key(s.id, s.purpose, s.security_level, [99; 20]).into())
            .collect();
        Ok((keys, Mine))
    }

    async fn send<F: Future<Output = Result<(), PlatformError>> + Send>(
        &self,
        call: F,
    ) -> Result<(), PlatformError> {
        call.await
    }
}

fn shown_old() -> String {
    shown(OLD)
}

#[test]
fn every_enabled_key_goes_and_the_new_ones_follow_the_last() {
    assert_eq!(
        plan(&identity(OLD, evo_tool_keys()), &raw()),
        Ok(Plan {
            master: 0,
            disable: vec![0, 1, 2],
            first: 3,
        })
    );
    let mut keys = evo_tool_keys();
    keys[1].disabled_at = Some(5);
    keys[2].id = 7;
    assert_eq!(
        plan(&identity(OLD, keys), &raw()),
        Ok(Plan {
            master: 0,
            disable: vec![0, 7],
            first: 8,
        }),
        "a key off already is not disabled again, and its id is not used again"
    );
}

#[test]
fn only_an_enabled_master_key_plans() {
    let with = |change: fn(&mut Vec<IdentityPublicKeyV0>)| {
        let mut keys = evo_tool_keys();
        change(&mut keys);
        plan(&identity(OLD, keys), &raw())
    };
    let high = with(|keys| keys[0].security_level = SecurityLevel::HIGH);
    assert_eq!(high, Err(Unfit::NotMaster));
    assert_eq!(
        with(|keys| keys[0].disabled_at = Some(1)),
        Err(Unfit::KeyOff)
    );
    let add = |keys: &mut Vec<IdentityPublicKeyV0>, up_to: u32| {
        for id in 3..up_to {
            let hash = [u8::try_from(id).unwrap(); 20];
            keys.push(key(id, Purpose::AUTHENTICATION, SecurityLevel::HIGH, hash));
        }
    };
    let mut most = evo_tool_keys();
    add(&mut most, 10);
    assert_eq!(
        plan(&identity(OLD, most), &raw()).unwrap().disable.len(),
        10
    );
    let mut over = evo_tool_keys();
    add(&mut over, 11);
    assert_eq!(plan(&identity(OLD, over), &raw()), Err(Unfit::TooManyKeys));
}

#[test]
fn the_most_an_update_disables_is_platforms() {
    use dpp::version::PlatformVersion;
    let network = PlatformVersion::latest();
    let adds = (network.dpp.state_transitions.identities).max_public_keys_in_creation;
    assert!(keys_policy::takeover_specs(3).len() <= usize::from(adds));
}

#[tokio::test]
async fn a_master_key_shows_the_names_the_balance_and_the_most_it_costs() {
    let net = Script {
        contacts: true,
        ..Script::new(evo_tool_keys())
    };
    assert_eq!(
        net.check().await,
        TakeoverCheck::Ready {
            identity: shown_old(),
            names: vec!["Nora".into()],
            balance: 9_000,
            max_fee: FEE,
            has_contacts: true,
        }
    );
    assert!(net.updates().is_empty());
    assert_eq!(*net.keys_made.lock().unwrap(), 0, "a check signs nothing");
}

#[tokio::test]
async fn a_key_that_cannot_take_over_says_why_and_signs_nothing() {
    let mut high = evo_tool_keys();
    high[0].security_level = SecurityLevel::HIGH;
    let mut off = evo_tool_keys();
    off[0].disabled_at = Some(1);
    let identity = shown_old();
    for (keys, want) in [
        (
            high,
            TakeoverCheck::NotMaster {
                identity: identity.clone(),
            },
        ),
        (off, TakeoverCheck::KeyOff { identity }),
    ] {
        let net = Script::new(keys);
        assert_eq!(net.check().await, want);
        assert_eq!(net.take().await.unwrap_err().code(), "invalid_argument");
        assert!(net.updates().is_empty());
    }
    let nobody = Script::new(evo_tool_keys());
    nobody.on_chain.lock().unwrap().clear();
    assert_eq!(nobody.check().await, TakeoverCheck::NoIdentity);
    let bad = check(&nobody, &nobody, NET, &BearerSecret::new("reza".into())).await;
    assert_eq!(bad, Ok(TakeoverCheck::NotAKey));
}

#[tokio::test]
async fn a_shared_key_shows_the_identity_with_a_name() {
    let net = Script::new(evo_tool_keys());
    (net.on_chain.lock().unwrap()).insert(0, identity(Identifier::new([5; 32]), evo_tool_keys()));
    let TakeoverCheck::Ready { identity, .. } = net.check().await else {
        panic!("a MASTER key of both");
    };
    assert_eq!(identity, shown_old());
    net.take().await.unwrap();
    assert_eq!(net.held.lock().unwrap().as_slice(), [OLD]);
}

/// The wallet's own identity with the key hides no other one.
#[tokio::test]
async fn a_key_shared_with_an_identity_here_shows_the_one_to_take() {
    let net = Script::new(evo_tool_keys());
    let here = Identifier::new([5; 32]);
    (net.on_chain.lock().unwrap()).insert(0, identity(here, evo_tool_keys()));
    net.held.lock().unwrap().push(here);
    let TakeoverCheck::Ready { identity, .. } = net.check().await else {
        panic!("one of them is not here yet");
    };
    assert_eq!(identity, shown_old());
    net.disable_all(OLD);
    let left = TakeoverCheck::LeftWallet {
        identity: shown(here),
    };
    assert_eq!(net.check().await, left, "none is left to take");
}

#[tokio::test]
async fn a_takeover_sends_one_update_and_a_second_try_none() {
    let net = Script::new(evo_tool_keys());
    net.take().await.unwrap();
    assert_eq!(net.held.lock().unwrap().as_slice(), [OLD]);
    let already = TakeoverCheck::AlreadyHere {
        identity: shown_old(),
    };
    assert_eq!(net.check().await, already);
    net.held.lock().unwrap().clear();
    assert_eq!(
        net.check().await,
        already,
        "searched for, with a key now off"
    );
    net.take().await.unwrap();
    assert_eq!(net.updates().len(), 1);
    assert_eq!(*net.keys_made.lock().unwrap(), 1);
}

#[tokio::test]
async fn an_identity_that_left_the_wallet_does_not_come_back() {
    let net = Script::new(evo_tool_keys());
    net.held.lock().unwrap().push(OLD);
    let left = TakeoverCheck::LeftWallet {
        identity: shown_old(),
    };
    assert_eq!(net.check().await, left);
    let stays = Script {
        finds: vec![OLD],
        ..net
    };
    // Also when only the search finds that the wallet had it.
    stays.held.lock().unwrap().clear();
    stays.disable_all(OLD);
    assert_eq!(stays.check().await, left);
    assert_eq!(stays.take().await.unwrap_err().code(), "invalid_argument");
    assert!(stays.updates().is_empty());
}

#[tokio::test]
async fn a_lost_answer_is_settled_by_the_identitys_keys() {
    let lost = unknown();
    for executes in [true, false] {
        let net = Script {
            fails: Some(lost.clone()),
            executes,
            ..Script::new(evo_tool_keys())
        };
        let taken = net.take().await;
        assert_eq!(taken, if executes { Ok(()) } else { Err(lost.clone()) });
        assert_eq!(net.updates().len(), 1, "sent once");
    }
}

#[tokio::test]
async fn a_refusal_is_one_only_when_the_keys_were_read_after_it() {
    let internal = PlatformError::Internal { detail: "x".into() };
    let credits = PlatformError::InsufficientCredits {
        needed: 2,
        available: 1,
    };
    for (fails, unread, code) in [
        (&internal, false, "internal"),
        (&internal, true, "platform.broadcast_unknown"),
        (&credits, true, "platform.insufficient_credits"),
    ] {
        let net = Script {
            fails: Some(fails.clone()),
            unread,
            executes: false,
            ..Script::new(evo_tool_keys())
        };
        assert_eq!(net.take().await.unwrap_err().code(), code);
    }
}

#[tokio::test(start_paused = true)]
async fn a_node_a_block_behind_is_asked_again() {
    let after = |searches| async move {
        let net = Script::new(evo_tool_keys());
        *net.behind.lock().unwrap() = searches;
        (net.take().await, net.updates().len())
    };
    assert_eq!(after(ADOPT_TRIES - 1).await, (Ok(()), 1));
    assert_eq!(after(ADOPT_TRIES).await, (Err(unknown()), 1));
}

#[tokio::test]
async fn the_old_key_signs_only_as_itself() {
    let (old, data) = (raw(), b"transition");
    let signer = TakeoverSigner {
        old: &old,
        new: &Mine,
    };
    let master: IdentityPublicKey = evo_tool_keys().remove(0).into();
    let signature = signer.sign(&master, data).await.unwrap();
    let digest = dashcore::signer::double_sha(data);
    dashcore::signer::verify_hash_signature(&digest, signature.as_slice(), &old.hash).unwrap();
    let added: IdentityPublicKey =
        key(3, Purpose::AUTHENTICATION, SecurityLevel::MASTER, [99; 20]).into();
    assert_eq!(signer.sign(&added, data).await.unwrap().to_vec(), [1; 65]);
    let foreign: IdentityPublicKey = evo_tool_keys().remove(1).into();
    assert!(!signer.can_sign_with(&foreign));
}

#[test]
fn an_index_past_a_restores_search_is_refused() {
    assert!(restorable(4, [].into_iter()));
    assert!(!restorable(5, [].into_iter()));
    assert!(restorable(7, [0, 2].into_iter()));
    assert!(!restorable(8, [0, 2].into_iter()));
    assert!(!restorable(6, [5].into_iter()), "it never gets to 5");
    assert!(restorable(6, [0, 5].into_iter()));
    assert!(restorable(6, [5, 1].into_iter()), "in any order");
    assert!(!restorable(7, [0, 6].into_iter()));
}
