//! Many keys at once (mn-engine §2.2): `import_keys` reads a list of
//! private keys, one a line, finds the masternode and the roles of each,
//! tracks the masternode and stores the key as `attach_key` would. A line
//! is `key` or `key:proTxHash`, the key a compressed WIF or 64 hex; a line
//! that starts with `#` and an empty one are skipped.
//!
//! A key's roles come from what the session can check: `voting` from the
//! synced list's voting key; `owner` and `payout` from the masternode's
//! owner identity on Platform (an enabled OWNER or TRANSFER key on the
//! key's hash160) or a ProTx a loaded wallet holds. A key that is none of
//! them is stored nowhere. Nothing here signs or moves funds, so the
//! Platform reads carry no rule-5 gate: every withdrawal reads the identity
//! again (MG-13 P4, P12).
//!
//! No refusal or result repeats a line, and a value that may be a key never
//! leaves the engine. A line's second value is a ProTx hash only by the
//! user's word, and two keys on one line look the same, so:
//! - a result names a ProTx hash only once it is a masternode's;
//! - an identity is read by id only for a hash the session knows as a
//!   masternode (listed, of a loaded wallet, tracked), or, with `unlisted`,
//!   for the hash beside a WIF, on the caller's word that it is one. Of two
//!   64-hex values nothing tells the key from the hash, so neither is;
//! - any other hash is confirmed only through Platform's key index, which
//!   is asked who holds a public key hash (`resolve`).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use dashcore::{PubkeyHash, ScriptBuf};
use dpp::identity::accessors::IdentityGettersV0;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeyGettersV0;
use dpp::identity::{Identity, Purpose};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::records::{AttachedKeyRole, KeyCheck};
use super::tracking::{Known, parse_secret};
use super::withdrawal::{IdentityReads, identity_key};
use super::{Masternodes, MasternodesError, display_hex, parse_pro_tx_hash};
use crate::EngineError;

/// The most keys one import takes.
pub const MAX_KEY_IMPORT_LINES: usize = 500;

/// Platform reads running at once.
const READS_AT_ONCE: usize = 6;

/// The most masternodes one key without a ProTx hash is stored for.
const MASTERNODES_PER_KEY: usize = 64;

const ROLES: [AttachedKeyRole; 3] = [
    AttachedKeyRole::Owner,
    AttachedKeyRole::Voting,
    AttachedKeyRole::Payout,
];

/// What became of one key for one masternode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyImportResult {
    /// Stored for `roles`.
    Added,
    /// This key was stored for `roles` already.
    AlreadyAdded,
    /// Another key is stored for `roles`; none is replaced.
    KeyExists,
    /// Not `key` or `key:proTxHash` with a key of this network.
    Invalid,
    /// No masternode holds the key of a line with no ProTx hash.
    NotFound,
    /// The line's ProTx hash is no masternode the session knows, and
    /// Platform's key index doesn't name it for the key. The row doesn't
    /// repeat it. With `unlisted`, beside a WIF: Platform has no owner
    /// identity for it.
    UnknownMasternode,
    /// The masternode has no active owner, voting or payout key on it.
    NoRole,
    /// Platform or the list couldn't be read, so the key's role isn't
    /// known yet.
    Unavailable,
    /// The vault or app.sqlite refused the write.
    Failed,
}

/// One key's result for one masternode. A key with no ProTx hash that
/// several masternodes hold has a row for each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyImportLine {
    /// The line in the text, from 1.
    pub line: u32,
    /// The masternode, once it is known to be one; `None` otherwise, so a
    /// key written where the hash goes is never repeated.
    pub pro_tx_hash: Option<String>,
    pub result: KeyImportResult,
    /// The roles `result` speaks of.
    pub roles: Vec<AttachedKeyRole>,
    /// This import started tracking the masternode.
    pub tracked: bool,
}

/// One reading of a line: its key, the key's hash160, and its ProTx hash.
struct Reading {
    secret: Zeroizing<[u8; 32]>,
    id: [u8; 20],
    hash: Option<[u8; 32]>,
}

struct Line {
    line: u32,
    read: Reading,
    /// A line of two 64-hex values read the other way round: its second
    /// value the key, its first the hash.
    swapped: Option<Reading>,
    /// Nothing the session holds says the line's hash is a masternode's:
    /// only Platform's key index may confirm it ([`settle`]).
    unsettled: bool,
}

impl Reading {
    fn of(key: &str, hash: Option<&str>, network: dashcore::Network) -> Option<Self> {
        let (secret, id) = parse_secret(key, network).ok()?;
        let hash = match hash {
            Some(hash) => Some(parse_pro_tx_hash(hash).ok()?),
            None => None,
        };
        Some(Self { secret, id, hash })
    }
}

/// `key` or `key:proTxHash`; the two may also be parted by a comma, a
/// semicolon or blanks, and a hash may come first. Two 64-hex values read
/// as the key, then the hash, with the other order kept beside it.
fn parse_line(raw: &str, network: dashcore::Network) -> Option<(Reading, Option<Reading>)> {
    let mut parts = raw
        .split(|c: char| matches!(c, ':' | ',' | ';') || c.is_whitespace())
        .filter(|part| !part.is_empty());
    let (first, second) = (parts.next()?, parts.next());
    if parts.next().is_some() {
        return None;
    }
    let Some(second) = second else {
        return Some((Reading::of(first, None, network)?, None));
    };
    let as_written = Reading::of(first, Some(second), network);
    let swapped = Reading::of(second, Some(first), network);
    match (as_written, swapped) {
        (Some(read), swapped) => Some((read, swapped)),
        (None, Some(read)) => Some((read, None)),
        (None, None) => None,
    }
}

/// Whether the session knows `hash` as a masternode: of the synced list, of
/// a loaded wallet, or tracked.
fn local(known: &Known, tracked: &BTreeSet<[u8; 32]>, hash: &[u8; 32]) -> bool {
    tracked.contains(hash) || known.list.entry(hash).is_some() || known.owned(hash).is_some()
}

/// Decides how a line's hash is read. A hash the session knows as a
/// masternode is read by id; of a two-hex line, the value it knows is the
/// hash. With `unlisted` the hash beside a WIF is read by id, on the
/// caller's word that it is one: a WIF is the key, so the order is not in
/// doubt. Any other line is `unsettled`: its hash may be a key (two keys
/// on one line, or two 64-hex values, where nothing tells the key from
/// the hash), so it is sent nowhere and only Platform's key index may
/// confirm it ([`resolve`]).
fn settle(line: &mut Line, known: &Known, tracked: &BTreeSet<[u8; 32]>, unlisted: bool) {
    let is_local =
        |reading: &Reading| (reading.hash.as_ref()).is_some_and(|hash| local(known, tracked, hash));
    if line.read.hash.is_none() || is_local(&line.read) {
        line.swapped = None;
    } else if line.swapped.as_ref().is_some_and(is_local) {
        line.read = line.swapped.take().expect("checked above");
    } else if unlisted && line.swapped.is_none() {
        // Nothing left to settle: the line is read as written.
    } else {
        line.unsettled = true;
    }
}

/// The text's keys in line order, and the lines that are none.
fn parse(
    text: &str,
    network: dashcore::Network,
) -> Result<(Vec<Line>, Vec<KeyImportLine>), EngineError> {
    let (mut lines, mut invalid) = (Vec::new(), Vec::new());
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (n, raw) in text.lines().enumerate() {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with('#') {
            continue;
        }
        if lines.len() + invalid.len() == MAX_KEY_IMPORT_LINES {
            return Err(EngineError::InvalidArgument(format!(
                "one import takes at most {MAX_KEY_IMPORT_LINES} keys"
            )));
        }
        let line = u32::try_from(n + 1).unwrap_or(u32::MAX);
        match parse_line(raw, network) {
            Some((read, swapped)) => lines.push(Line {
                line,
                read,
                swapped,
                unsettled: false,
            }),
            None => invalid.push(row(line, None, KeyImportResult::Invalid)),
        }
    }
    if lines.is_empty() && invalid.is_empty() {
        return Err(EngineError::InvalidArgument("no key to import".into()));
    }
    Ok((lines, invalid))
}

fn row(line: u32, hash: Option<&[u8; 32]>, result: KeyImportResult) -> KeyImportLine {
    KeyImportLine {
        line,
        pro_tx_hash: hash.map(display_hex),
        result,
        roles: Vec::new(),
        tracked: false,
    }
}

/// A masternode a key may belong to, with its owner identity as Platform
/// answered: `None` when it wasn't read.
struct Candidate {
    hash: [u8; 32],
    identity: Option<Option<Identity>>,
}

/// An enabled ECDSA_HASH160 key of `purpose` on `id` (MG-13 P2's selector).
fn on_platform(identity: Option<&Identity>, purpose: Purpose, id: &[u8; 20]) -> bool {
    identity.is_some_and(|identity| identity_key(identity, purpose, id).is_ok())
}

/// Only a masternode's owner identity has an OWNER key.
fn is_owner_identity(identity: &Identity) -> bool {
    (identity.public_keys().values()).any(|k| k.purpose() == Purpose::OWNER)
}

fn wire_hash(identity: &Identity) -> [u8; 32] {
    let mut hash = identity.id().to_buffer();
    hash.reverse();
    hash
}

/// What to do with a key for one masternode.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Store(Vec<AttachedKeyRole>),
    /// Nothing is stored. `masternode`: the hash is a masternode's, so the
    /// row may name it.
    Result {
        result: KeyImportResult,
        masternode: bool,
    },
}

/// The roles the key `id` has on `candidate` (module doc). A ProTx a loaded
/// wallet holds overrules Platform on the owner key, which never changes.
fn plan(known: &Known, tracked: bool, id: &[u8; 20], candidate: &Candidate) -> Plan {
    let references = known.references(&candidate.hash);
    let identity = candidate.identity.as_ref().and_then(Option::as_ref);
    let roles: Vec<AttachedKeyRole> = ROLES
        .into_iter()
        .filter(|role| {
            let check = references.check(*role, *id);
            match role {
                AttachedKeyRole::Voting => check == KeyCheck::Matched,
                AttachedKeyRole::Owner => {
                    check == KeyCheck::Matched
                        || (check == KeyCheck::Unchecked
                            && on_platform(identity, Purpose::OWNER, id))
                }
                AttachedKeyRole::Payout => {
                    check == KeyCheck::Matched || on_platform(identity, Purpose::TRANSFER, id)
                }
            }
        })
        .collect();
    let masternode = tracked
        || known.list.entry(&candidate.hash).is_some()
        || known.owned(&candidate.hash).is_some()
        || identity.is_some_and(is_owner_identity);
    if !roles.is_empty() && masternode {
        return Plan::Store(roles);
    }
    let result = match candidate.identity {
        None => KeyImportResult::Unavailable,
        Some(_) if !known.list.synced => KeyImportResult::Unavailable,
        Some(_) if masternode => KeyImportResult::NoRole,
        Some(_) => KeyImportResult::UnknownMasternode,
    };
    Plan::Result { result, masternode }
}

/// What Platform answered for an import: each identity read by id (`None`:
/// unread), and for each key hash asked of the key index the masternode
/// owner identities holding it (`None`: unread).
#[derive(Default)]
struct Answers {
    by_id: HashMap<[u8; 32], Option<Option<Identity>>>,
    holders: HashMap<[u8; 20], Option<Vec<Identity>>>,
}

/// One line's masternodes: `swapped`, the reading they are for; `Err`:
/// none, and why.
struct Found {
    swapped: bool,
    candidates: Result<Vec<Candidate>, KeyImportResult>,
}

/// The hashes an import reads by id (module doc): each settled line's, and
/// for the lines with no hash every masternode the session knows that such
/// a key could belong to: the tracked ones, the loaded wallets', and those
/// whose listed voting key is the line's key.
fn hashes_by_id(lines: &[Line], known: &Known, tracked: &BTreeSet<[u8; 32]>) -> BTreeSet<[u8; 32]> {
    let mut hashes: BTreeSet<[u8; 32]> = (lines.iter())
        .filter(|line| !line.unsettled)
        .filter_map(|line| line.read.hash)
        .collect();
    let alone: BTreeSet<[u8; 20]> = (lines.iter())
        .filter(|line| line.read.hash.is_none())
        .map(|line| line.read.id)
        .collect();
    if !alone.is_empty() {
        hashes.extend(tracked);
        hashes.extend(known.owned.iter().map(|o| o.record.pro_tx_hash));
        hashes.extend(
            (known.list.entries.iter())
                .filter(|e| alone.contains(&e.voting_key_id))
                .map(|e| e.pro_tx_hash),
        );
    }
    hashes
}

/// The key hashes an import asks Platform's key index for: of the lines
/// with no hash, and of both readings of an unsettled one.
fn ids_by_key(lines: &[Line]) -> BTreeSet<[u8; 20]> {
    (lines.iter())
        .filter(|line| line.read.hash.is_none() || line.unsettled)
        .flat_map(|line| {
            let swapped = line.swapped.as_ref().filter(|_| line.unsettled);
            std::iter::once(line.read.id).chain(swapped.map(|s| s.id))
        })
        .collect()
}

/// Reads what the lines need from Platform, each identity and key once.
async fn read(
    reads: Option<&IdentityReads>,
    hashes: BTreeSet<[u8; 32]>,
    ids: BTreeSet<[u8; 20]>,
) -> Answers {
    let by_id = futures_util::stream::iter(hashes)
        .map(|hash| async move {
            let identity = match reads {
                Some(reads) => reads.identity(&hash).await.ok(),
                None => None,
            };
            (hash, identity)
        })
        .buffer_unordered(READS_AT_ONCE)
        .collect()
        .await;
    let holders = futures_util::stream::iter(ids)
        .map(|id| async move {
            let holders = match reads {
                Some(reads) => reads.holding(id).await.ok(),
                None => None,
            };
            let owners = holders.map(|found| {
                (found.into_iter())
                    .filter(is_owner_identity)
                    .collect::<Vec<_>>()
            });
            (id, owners)
        })
        .buffer_unordered(READS_AT_ONCE)
        .collect()
        .await;
    Answers { by_id, holders }
}

/// The masternodes `line`'s key may belong to (module doc), from what the
/// session knows and what Platform answered.
fn resolve(known: &Known, answers: &Answers, line: &Line) -> Found {
    let by_id = |hash: [u8; 32]| Candidate {
        hash,
        identity: answers.by_id.get(&hash).cloned().flatten(),
    };
    let held = |identity: &Identity| Candidate {
        hash: wire_hash(identity),
        identity: Some(Some(identity.clone())),
    };
    let holders = |id: &[u8; 20]| answers.holders.get(id).and_then(Option::as_ref);
    let found = |candidates| Found {
        swapped: false,
        candidates,
    };
    let id = line.read.id;
    if let Some(hash) = line.read.hash {
        if !line.unsettled {
            return found(Ok(vec![by_id(hash)]));
        }
        // The hash is no masternode the session knows, so it is sent
        // nowhere: it counts as one once the key index names it as the
        // identity holding this line's key, in either reading.
        let named = |reading: &Reading| {
            let hash = reading.hash?;
            (holders(&reading.id)?.iter().map(held)).find(|candidate| candidate.hash == hash)
        };
        if let Some(candidate) = named(&line.read) {
            return found(Ok(vec![candidate]));
        }
        if let Some(candidate) = line.swapped.as_ref().and_then(named) {
            return Found {
                swapped: true,
                candidates: Ok(vec![candidate]),
            };
        }
        // The list isn't synced: it may name the hash once it is.
        let unread = holders(&id).is_none()
            || (line.swapped.as_ref()).is_some_and(|swapped| holders(&swapped.id).is_none());
        return found(Err(if unread || !known.list.synced {
            KeyImportResult::Unavailable
        } else {
            KeyImportResult::UnknownMasternode
        }));
    }
    let pays = ScriptBuf::new_p2pkh(&PubkeyHash::from_byte_array(id));
    let mut hashes: BTreeSet<[u8; 32]> = (known.list.entries.iter())
        .filter(|e| e.voting_key_id == id)
        .map(|e| e.pro_tx_hash)
        .chain(
            (known.owned.iter())
                .filter(|o| {
                    o.record.owner_key_hash == Some(id)
                        || o.record.payout_script.as_deref() == Some(pays.as_bytes())
                })
                .map(|o| o.record.pro_tx_hash),
        )
        .collect();
    // A masternode whose identity was read for this import and has the key.
    hashes.extend(
        (answers.by_id.iter())
            .filter(|(_, identity)| {
                let identity = identity.as_ref().and_then(Option::as_ref);
                on_platform(identity, Purpose::OWNER, &id)
                    || on_platform(identity, Purpose::TRANSFER, &id)
            })
            .map(|(hash, _)| *hash),
    );
    let mut candidates: Vec<Candidate> = hashes.into_iter().map(by_id).collect();
    for candidate in holders(&id).into_iter().flatten().map(held) {
        if !candidates.iter().any(|c| c.hash == candidate.hash) {
            candidates.push(candidate);
        }
    }
    candidates.truncate(MASTERNODES_PER_KEY);
    if !candidates.is_empty() {
        return found(Ok(candidates));
    }
    let unread = holders(&id).is_none() || answers.by_id.values().any(Option::is_none);
    found(Err(if unread || !known.list.synced {
        KeyImportResult::Unavailable
    } else {
        KeyImportResult::NotFound
    }))
}

impl Masternodes {
    /// Stores every key of `text` it can place (module doc): one key a
    /// line, `key` or `key:proTxHash`, [`MAX_KEY_IMPORT_LINES`] at most. A
    /// key with a ProTx hash goes to that masternode; one without goes to
    /// every masternode whose listed voting key, held ProTx or Platform
    /// owner identity has it. The masternode is tracked first when it
    /// isn't. A key is never stored over another (`key_exists`), and
    /// storing the same key again changes nothing.
    ///
    /// `unlisted`: what stands beside a WIF is a ProTx hash, on the
    /// caller's word, so one the session doesn't know as a masternode is
    /// read from Platform by id: a masternode that left the list keeps its
    /// owner identity and its credits. Without it such a hash is sent
    /// nowhere, since it may be a key (module doc); a line of two 64-hex
    /// values is sent nowhere either way.
    ///
    /// Needs an unlocked vault; no grant. Returns a row per key and
    /// masternode, in line order.
    pub async fn import_keys(
        &self,
        text: Zeroizing<String>,
        unlisted: bool,
    ) -> Result<Vec<KeyImportLine>, MasternodesError> {
        let (mut lines, mut rows) = parse(&text, self.session.network.core_network())?;
        drop(text);
        self.require_full_vault()?;
        let (known, reads, tracked) = self
            .op(|session| async move {
                let known = Known::read(&session).await?;
                let tracked = session.manager()?.tracked_masternode_hashes();
                Ok((Arc::new(known), session.mn_identity_reads().ok(), tracked))
            })
            .await?;
        for line in &mut lines {
            settle(line, &known, &tracked, unlisted);
        }
        // The reads run outside the guard: a slow DAPI call must not hold a
        // session close back.
        let (hashes, ids) = (hashes_by_id(&lines, &known, &tracked), ids_by_key(&lines));
        let answers = (self.session)
            .on_runtime(async move { Ok(read(reads.as_ref(), hashes, ids).await) })
            .await?;
        let _mutation = self.session.masternodes.mutation().await;
        self.require_full_vault()?;
        // As it is now, so `tracked` in a row is this import's own doing.
        let mut tracked = self.session.manager()?.tracked_masternode_hashes();
        let mut changed = false;
        for line in &lines {
            let found = resolve(&known, &answers, line);
            let reading = match (&line.swapped, found.swapped) {
                (Some(swapped), true) => swapped,
                _ => &line.read,
            };
            let candidates = match found.candidates {
                Ok(candidates) => candidates,
                Err(result) => {
                    rows.push(row(line.line, None, result));
                    continue;
                }
            };
            for candidate in candidates {
                let hash = candidate.hash;
                let roles = match plan(&known, tracked.contains(&hash), &reading.id, &candidate) {
                    Plan::Store(roles) => roles,
                    Plan::Result { result, masternode } => {
                        // A key with no hash found nothing that is a masternode's.
                        let result = match result {
                            KeyImportResult::UnknownMasternode if reading.hash.is_none() => {
                                KeyImportResult::NotFound
                            }
                            result => result,
                        };
                        rows.push(row(line.line, masternode.then_some(&hash), result));
                        continue;
                    }
                };
                let stored = self.store(line.line, reading, hash, roles).await;
                tracked.insert(hash);
                // A failed write may have stored the key all the same (D31):
                // the host reads again.
                changed |= stored.tracked
                    || matches!(
                        stored.result,
                        KeyImportResult::Added | KeyImportResult::Failed
                    );
                rows.push(stored);
            }
        }
        if changed {
            self.session.masternodes.local_change();
        }
        rows.sort_by(|a, b| (a.line, &a.pro_tx_hash).cmp(&(b.line, &b.pro_tx_hash)));
        Ok(rows)
    }

    /// Tracks `hash` if it isn't, then stores `reading`'s key for each of
    /// `roles` no key is stored for. The caller holds the mutation.
    async fn store(
        &self,
        line: u32,
        reading: &Reading,
        hash: [u8; 32],
        roles: Vec<AttachedKeyRole>,
    ) -> KeyImportLine {
        let mut stored = row(line, Some(&hash), KeyImportResult::Failed);
        match self.track_unlisted(hash).await {
            Ok(tracked) => stored.tracked = tracked,
            Err(e) => {
                tracing::warn!(code = e.code(), "a key import could not track a masternode");
                return stored;
            }
        }
        let (mut added, mut already, mut exists, mut failed) = (vec![], vec![], vec![], false);
        for role in roles {
            let held = self
                .session
                .vault_op(move |v| v.masternode_key_id(&hash, role.vault_name()))
                .await;
            match held {
                Ok(Some(held)) if held == reading.id => already.push(role),
                Ok(Some(_)) => exists.push(role),
                Ok(None) => {
                    let secret = Zeroizing::new(*reading.secret);
                    let written = match self.refuse_attached(hash, role).await {
                        Ok(()) => self.write_key(hash, role, secret, reading.id).await,
                        Err(e) => Err(e),
                    };
                    match written {
                        Ok(()) => added.push(role),
                        Err(MasternodesError::KeyExists { .. }) => exists.push(role),
                        Err(e) => {
                            tracing::warn!(code = e.code(), "a key import could not store a key");
                            failed = true;
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "a key import could not read an attached key");
                    failed = true;
                }
            }
        }
        (stored.result, stored.roles) = if !added.is_empty() {
            (KeyImportResult::Added, added)
        } else if failed {
            (KeyImportResult::Failed, Vec::new())
        } else if !exists.is_empty() {
            (KeyImportResult::KeyExists, exists)
        } else {
            (KeyImportResult::AlreadyAdded, already)
        };
        stored
    }
}

#[cfg(test)]
#[path = "key_import_tests.rs"]
mod tests;
