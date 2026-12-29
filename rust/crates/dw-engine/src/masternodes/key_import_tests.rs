//! `import_keys`' reading of a text and of each key's roles (`key_import.rs`).
//! The call on a real session is `withdrawal/tests/key_import.rs`, beside the
//! scripted Platform it reads.

use dashcore::ecdsa::EcdsaSecretKey;
use dpp::identity::identity_public_key::accessors::v0::IdentityPublicKeySettersV0;
use dpp::identity::identity_public_key::v0::IdentityPublicKeyV0;
use dpp::identity::v0::IdentityV0;
use dpp::identity::{IdentityPublicKey, KeyType, SecurityLevel};
use dpp::prelude::Identifier;
use platform_wallet::masternode::MasternodeListSummary;

use super::*;
use crate::masternodes::follow::ListView;
use std::collections::BTreeSet;

const NET: dashcore::Network = dashcore::Network::Regtest;
const HASH: [u8; 32] = [0x21; 32];
const ID: [u8; 20] = [0x44; 20];

fn hex_key(byte: u8) -> String {
    hex::encode([byte; 32])
}

fn wif(byte: u8) -> String {
    dashcore::PrivateKey::new(EcdsaSecretKey::from_bytes(&[byte; 32]).unwrap(), NET).to_wif()
}

fn key(id: u32, purpose: Purpose, key_type: KeyType, data: &[u8; 20]) -> IdentityPublicKey {
    IdentityPublicKey::V0(IdentityPublicKeyV0 {
        id,
        purpose,
        security_level: SecurityLevel::CRITICAL,
        contract_bounds: None,
        key_type,
        read_only: true,
        data: data.to_vec().into(),
        disabled_at: None,
    })
}

fn identity(hash: &[u8; 32], keys: Vec<IdentityPublicKey>) -> Identity {
    let mut id = *hash;
    id.reverse();
    Identity::V0(IdentityV0 {
        id: Identifier::from(id),
        public_keys: keys.into_iter().map(|k| (k.id(), k)).collect(),
        balance: 0,
        revision: 0,
    })
}

fn listed(hash: [u8; 32], voting: [u8; 20]) -> MasternodeListSummary {
    MasternodeListSummary {
        pro_tx_hash: hash,
        service_address: None,
        platform_http_port: None,
        operator_public_key: [1; 48],
        voting_key_id: voting,
        platform_node_id: None,
        is_valid: true,
        is_evonode: true,
        has_extended_net_info: false,
        service_addresses: Vec::new(),
        operator_key_is_legacy: false,
    }
}

fn synced(entries: Vec<MasternodeListSummary>) -> Known {
    Known::of(ListView {
        synced: true,
        height: Some(1),
        entries,
    })
}

fn read(identity: Option<Identity>) -> Candidate {
    Candidate {
        hash: HASH,
        identity: Some(identity),
    }
}

/// Nothing stored for a masternode, whose row may name it.
fn nothing(result: KeyImportResult) -> Plan {
    Plan::Result {
        result,
        masternode: true,
    }
}

/// Nothing stored, and the row names no hash.
fn unnamed(result: KeyImportResult) -> Plan {
    Plan::Result {
        result,
        masternode: false,
    }
}

fn results(rows: &[KeyImportLine]) -> Vec<(u32, KeyImportResult)> {
    rows.iter().map(|r| (r.line, r.result)).collect()
}

#[test]
fn a_text_is_one_key_a_line_with_comments_and_blank_lines_skipped() {
    let hash = display_hex(&HASH);
    let text = format!(
        "\u{feff}# my evonodes\r\n{}\r\n\r\n  {}:{hash}  \n#{}\nnot a key\n{}:{hash}:extra\n{}",
        hex_key(1),
        wif(2),
        hex_key(3),
        hex_key(4),
        hex_key(5).to_uppercase(),
    );
    let (lines, invalid) = parse(&text, NET).ok().unwrap();
    let read: Vec<_> = (lines.iter())
        .map(|l| (l.line, l.read.secret[0], l.read.hash))
        .collect();
    assert_eq!(read, [(2, 1, None), (4, 2, Some(HASH)), (8, 5, None)]);
    assert_eq!(
        results(&invalid),
        [(6, KeyImportResult::Invalid), (7, KeyImportResult::Invalid)]
    );
    assert!(invalid.iter().all(|r| r.pro_tx_hash.is_none()));
}

#[test]
fn a_line_takes_its_hash_after_or_before_the_key_and_other_separators() {
    let hash = display_hex(&HASH);
    for line in [
        format!("{}:{hash}", wif(2)),
        format!("{hash}:{}", wif(2)),
        format!("{} {hash}", wif(2)),
        format!("{},{hash}", wif(2)),
        format!("{};\t{hash}", wif(2)),
    ] {
        let (read, swapped) = parse_line(&line, NET).unwrap();
        assert_eq!((read.secret[0], read.hash), (2, Some(HASH)), "{line}");
        assert!(swapped.is_none(), "a WIF is the key");
    }
    // Two 64-hex values: the key, then the hash, as the tools that write
    // these files put them, with the other order kept beside it.
    let (read, swapped) = parse_line(&format!("{}:{hash}", hex_key(9)), NET).unwrap();
    assert_eq!((read.secret[0], read.hash), (9, Some(HASH)));
    let swapped = swapped.unwrap();
    assert_eq!(swapped.secret[0], 0x21);
    assert_eq!(display_hex(&swapped.hash.unwrap()), hex_key(9));
    for bad in [
        format!("{}:{}", wif(2), &hash[..62]),
        format!("{}:{}", wif(2), wif(3)),
        "00".repeat(32),
    ] {
        assert!(parse_line(&bad, NET).is_none(), "{bad}");
    }
    let mainnet = dashcore::PrivateKey::new(
        EcdsaSecretKey::from_bytes(&[2; 32]).unwrap(),
        dashcore::Network::Mainnet,
    );
    assert!(parse_line(&mainnet.to_wif(), NET).is_none());
}

#[test]
fn no_key_and_more_than_the_most_keys_are_refused_without_the_text() {
    for empty in ["", "\n\n", "# only a comment\n"] {
        assert_eq!(
            parse(empty, NET).err().unwrap().code(),
            "invalid_argument",
            "{empty:?}"
        );
    }
    let line = format!("{}\n", hex_key(7));
    let most = line.repeat(MAX_KEY_IMPORT_LINES);
    assert_eq!(
        parse(&most, NET).ok().unwrap().0.len(),
        MAX_KEY_IMPORT_LINES
    );
    let refused = parse(&(most + &line), NET).err().unwrap();
    assert_eq!(refused.code(), "invalid_argument");
    assert!(!refused.to_string().contains(&hex_key(7)));
}

#[test]
fn a_key_holds_the_roles_platform_and_the_list_name() {
    let known = synced(vec![listed(HASH, ID)]);
    let owner = key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, &ID);
    let payout = key(0, Purpose::TRANSFER, KeyType::ECDSA_HASH160, &ID);
    use AttachedKeyRole::{Owner, Payout, Voting};
    // One key as the owner, voting and payout key, as many owners set it up.
    let all = read(Some(identity(&HASH, vec![owner.clone(), payout.clone()])));
    assert_eq!(
        plan(&known, false, &ID, &all),
        Plan::Store(vec![Owner, Voting, Payout])
    );
    // Unlisted, and the list still names nothing: Platform's keys alone.
    let unlisted = synced(Vec::new());
    assert_eq!(
        plan(&unlisted, false, &ID, &all),
        Plan::Store(vec![Owner, Payout])
    );
    let owner_only = read(Some(identity(
        &HASH,
        vec![
            owner.clone(),
            key(0, Purpose::TRANSFER, KeyType::ECDSA_HASH160, &[9; 20]),
        ],
    )));
    assert_eq!(
        plan(&unlisted, false, &ID, &owner_only),
        Plan::Store(vec![Owner])
    );
    // The listed voting key needs no Platform read.
    let unread = Candidate {
        hash: HASH,
        identity: None,
    };
    assert_eq!(plan(&known, false, &ID, &unread), Plan::Store(vec![Voting]));
}

#[test]
fn a_disabled_key_a_key_of_another_type_and_another_key_hold_no_role() {
    let known = synced(vec![listed(HASH, [7; 20])]);
    let owner = key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, &[8; 20]);
    let mut old_payout = key(0, Purpose::TRANSFER, KeyType::ECDSA_HASH160, &ID);
    old_payout.set_disabled_at(1);
    for keys in [
        vec![owner.clone()],
        vec![owner.clone(), old_payout],
        vec![
            owner.clone(),
            key(0, Purpose::TRANSFER, KeyType::BIP13_SCRIPT_HASH, &ID),
        ],
        vec![
            owner.clone(),
            key(0, Purpose::VOTING, KeyType::ECDSA_HASH160, &ID),
        ],
    ] {
        let candidate = read(Some(identity(&HASH, keys)));
        assert_eq!(
            plan(&known, false, &ID, &candidate),
            nothing(KeyImportResult::NoRole)
        );
    }
}

#[test]
fn what_could_not_be_read_is_unavailable_never_no_role() {
    let unread = Candidate {
        hash: HASH,
        identity: None,
    };
    let listed_elsewhere = synced(vec![listed(HASH, [7; 20])]);
    assert_eq!(
        plan(&listed_elsewhere, false, &ID, &unread),
        nothing(KeyImportResult::Unavailable)
    );
    // The list isn't synced: the key may be the voting key it would name.
    let unsynced = Known::of(ListView::default());
    let owner = key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, &[8; 20]);
    let other = read(Some(identity(&HASH, vec![owner])));
    assert_eq!(
        plan(&unsynced, false, &ID, &other),
        nothing(KeyImportResult::Unavailable)
    );
    // Nothing says the hash is a masternode's: the row doesn't name it.
    assert_eq!(
        plan(&unsynced, false, &ID, &read(None)),
        unnamed(KeyImportResult::Unavailable)
    );
    assert_eq!(
        plan(&unsynced, false, &ID, &unread),
        unnamed(KeyImportResult::Unavailable)
    );
}

#[test]
fn a_hash_no_list_wallet_or_owner_identity_knows_is_no_masternode_and_is_not_named() {
    let known = synced(Vec::new());
    assert_eq!(
        plan(&known, false, &ID, &read(None)),
        unnamed(KeyImportResult::UnknownMasternode)
    );
    // An identity that is no masternode's: its TRANSFER key on the hash160
    // stores nothing under My masternodes.
    let payout = key(0, Purpose::TRANSFER, KeyType::ECDSA_HASH160, &ID);
    let plain = read(Some(identity(&HASH, vec![payout.clone()])));
    assert_eq!(
        plan(&known, false, &ID, &plain),
        unnamed(KeyImportResult::UnknownMasternode)
    );
    // Tracked already, it is a masternode whatever the list says now.
    assert_eq!(
        plan(&known, true, &ID, &plain),
        Plan::Store(vec![AttachedKeyRole::Payout])
    );
    assert_eq!(
        plan(&known, true, &ID, &read(None)),
        nothing(KeyImportResult::NoRole)
    );
}

fn line_of(text: &str) -> Line {
    let (mut lines, _) = parse(text, NET).ok().unwrap();
    lines.remove(0)
}

/// A line's hash is read from Platform by id only when the session knows it
/// as a masternode. Of two 64-hex values the one it knows is the hash; a
/// hash it doesn't know leaves the line unsettled, for Platform's key index,
/// unless it stands beside a WIF and the caller vouches for it (`unlisted`).
#[test]
fn a_hash_is_settled_only_by_what_the_session_knows_or_the_callers_word() {
    let (key, hash) = (hex_key(9), display_hex(&HASH));
    let known = synced(vec![listed(HASH, [7; 20])]);
    let none = BTreeSet::new();
    for text in [format!("{key}:{hash}"), format!("{hash}:{key}")] {
        let mut line = line_of(&text);
        settle(&mut line, &known, &none, false);
        assert_eq!(
            (line.read.secret[0], line.read.hash),
            (9, Some(HASH)),
            "{text}"
        );
        assert!(!line.unsettled && line.swapped.is_none());
    }
    // Tracked, with no list: the same.
    let unlisted = synced(Vec::new());
    let mut line = line_of(&format!("{hash}:{key}"));
    settle(&mut line, &unlisted, &BTreeSet::from([HASH]), false);
    assert_eq!((line.read.secret[0], line.read.hash), (9, Some(HASH)));
    // Neither value is a known masternode: as written, unsettled, and the
    // other reading kept for the key index.
    for text in [format!("{key}:{hash}"), format!("{hash}:{key}")] {
        let mut line = line_of(&text);
        let written = line.read.secret[0];
        settle(&mut line, &unlisted, &none, false);
        assert!(line.unsettled && line.swapped.is_some(), "{text}");
        assert_eq!(line.read.secret[0], written);
    }
    // A WIF is the key, but what stands beside it may be another key: an
    // unknown hash is unsettled all the same.
    let beside_wif = format!("{}:{hash}", wif(2));
    let mut line = line_of(&beside_wif);
    settle(&mut line, &unlisted, &none, false);
    assert!(line.unsettled && line.swapped.is_none());
    let mut line = line_of(&beside_wif);
    settle(&mut line, &known, &none, false);
    assert!(!line.unsettled);
    // On the caller's word what stands beside a WIF is a hash: as written,
    // whichever comes first.
    for text in [beside_wif, format!("{hash}:{}", wif(2))] {
        let mut line = line_of(&text);
        settle(&mut line, &unlisted, &none, true);
        assert!(!line.unsettled && line.swapped.is_none(), "{text}");
        assert_eq!((line.read.secret[0], line.read.hash), (2, Some(HASH)));
        assert_eq!(
            hashes_by_id(&[line], &unlisted, &none),
            BTreeSet::from([HASH])
        );
    }
    // Two 64-hex values: nothing tells the key from the hash, so the
    // caller's word is not enough and neither value is read by id.
    for text in [format!("{key}:{hash}"), format!("{hash}:{key}")] {
        let mut line = line_of(&text);
        settle(&mut line, &unlisted, &none, true);
        assert!(line.unsettled && line.swapped.is_some(), "{text}");
        assert!(hashes_by_id(&[line], &unlisted, &none).is_empty(), "{text}");
    }
    // A key alone has nothing to settle.
    let mut line = line_of(&key);
    settle(&mut line, &unlisted, &none, false);
    assert!(!line.unsettled);
}

fn answers(
    by_id: Vec<([u8; 32], Option<Option<Identity>>)>,
    holders: Vec<([u8; 20], Option<Vec<Identity>>)>,
) -> Answers {
    Answers {
        by_id: by_id.into_iter().collect(),
        holders: holders.into_iter().collect(),
    }
}

fn hashes(found: &Found) -> Result<Vec<[u8; 32]>, KeyImportResult> {
    match &found.candidates {
        Ok(candidates) => Ok(candidates.iter().map(|c| c.hash).collect()),
        Err(result) => Err(*result),
    }
}

/// A key with no hash is found among the masternodes read for the import
/// (a tracked evonode whose payout key is not its voting key), by its
/// listed voting key, and by Platform's key index.
#[test]
fn a_key_alone_is_found_by_the_identities_read_the_list_and_the_key_index() {
    let line = line_of(&hex_key(9));
    let id = line.read.id;
    let owner = key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, &[8; 20]);
    let payout = key(0, Purpose::TRANSFER, KeyType::ECDSA_HASH160, &id);
    let tracked = identity(&HASH, vec![owner.clone(), payout.clone()]);
    let known = synced(Vec::new());
    let seen = answers(
        vec![(HASH, Some(Some(tracked)))],
        vec![(id, Some(Vec::new()))],
    );
    assert_eq!(hashes(&resolve(&known, &seen, &line)), Ok(vec![HASH]));

    let other = [0x33; 32];
    let listed_voter = synced(vec![listed(other, id)]);
    let none = answers(vec![(other, Some(None))], vec![(id, Some(Vec::new()))]);
    assert_eq!(
        hashes(&resolve(&listed_voter, &none, &line)),
        Ok(vec![other])
    );

    let indexed = identity(&other, vec![owner.clone(), payout]);
    let by_key = answers(Vec::new(), vec![(id, Some(vec![indexed]))]);
    assert_eq!(hashes(&resolve(&known, &by_key, &line)), Ok(vec![other]));

    // Nothing has it: not found once everything answered, unavailable
    // while a read is missing or the list isn't synced.
    let nothing = answers(vec![(HASH, Some(None))], vec![(id, Some(Vec::new()))]);
    assert_eq!(
        hashes(&resolve(&known, &nothing, &line)),
        Err(KeyImportResult::NotFound)
    );
    for missing in [
        answers(vec![(HASH, None)], vec![(id, Some(Vec::new()))]),
        answers(vec![(HASH, Some(None))], vec![(id, None)]),
    ] {
        assert_eq!(
            hashes(&resolve(&known, &missing, &line)),
            Err(KeyImportResult::Unavailable)
        );
    }
    let unsynced = Known::of(ListView::default());
    assert_eq!(
        hashes(&resolve(&unsynced, &nothing, &line)),
        Err(KeyImportResult::Unavailable)
    );
}

/// Platform's key index also holds identities that are no masternode's
/// owner identity (a voting identity has the same voting key): `read`
/// keeps owner identities only, so such a holder makes no row.
#[test]
fn only_owner_identities_count_as_holders() {
    let voting = key(0, Purpose::VOTING, KeyType::ECDSA_HASH160, &ID);
    assert!(!is_owner_identity(&identity(&HASH, vec![voting])));
    let owner = key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, &ID);
    assert!(is_owner_identity(&identity(&HASH, vec![owner])));
}

/// An unsettled hash counts once the key index names it as the identity
/// holding the line's key, in either reading; nothing else confirms it.
#[test]
fn an_unsettled_hash_is_confirmed_only_by_the_key_index() {
    let (key_hex, hash) = (hex_key(9), display_hex(&HASH));
    let known = synced(Vec::new());
    let none = BTreeSet::new();
    let settled = |text: &str| {
        let mut line = line_of(text);
        settle(&mut line, &known, &none, false);
        assert!(line.unsettled);
        line
    };
    let written = settled(&format!("{key_hex}:{hash}"));
    let owner = |id: &[u8; 20]| {
        identity(
            &HASH,
            vec![key(1, Purpose::OWNER, KeyType::ECDSA_HASH160, id)],
        )
    };
    let id = written.read.id;
    let names_it = answers(Vec::new(), vec![(id, Some(vec![owner(&id)]))]);
    let found = resolve(&known, &names_it, &written);
    assert_eq!((hashes(&found), found.swapped), (Ok(vec![HASH]), false));

    // Written the other way round, the swapped reading is the one named.
    let reversed = settled(&format!("{hash}:{key_hex}"));
    let swapped_id = reversed.swapped.as_ref().unwrap().id;
    assert_eq!(swapped_id, id);
    let both = answers(
        Vec::new(),
        vec![
            (reversed.read.id, Some(Vec::new())),
            (id, Some(vec![owner(&id)])),
        ],
    );
    let found = resolve(&known, &both, &reversed);
    assert_eq!((hashes(&found), found.swapped), (Ok(vec![HASH]), true));

    // The key's holder is another masternode: the line's hash is not one.
    let mut elsewhere = owner(&id);
    let Identity::V0(v0) = &mut elsewhere;
    v0.id = Identifier::from([0x77; 32]);
    let other_way = written.swapped.as_ref().unwrap().id;
    let other = answers(
        Vec::new(),
        vec![
            (id, Some(vec![elsewhere.clone()])),
            (other_way, Some(Vec::new())),
        ],
    );
    assert_eq!(
        hashes(&resolve(&known, &other, &written)),
        Err(KeyImportResult::UnknownMasternode)
    );
    // Either reading unanswered: the index may still name the hash.
    for holders in [
        vec![(id, None), (other_way, Some(Vec::new()))],
        vec![(id, Some(vec![elsewhere.clone()])), (other_way, None)],
    ] {
        assert_eq!(
            hashes(&resolve(&known, &answers(Vec::new(), holders), &written)),
            Err(KeyImportResult::Unavailable)
        );
    }
}

/// What goes to Platform: an identity is asked for by id only for a settled
/// hash or a masternode the session knows; an unsettled line's values go
/// nowhere but, hashed, to the key index.
#[test]
fn an_unsettled_lines_values_are_never_read_by_id() {
    let hash = display_hex(&HASH);
    let known = synced(vec![listed([0x33; 32], [7; 20])]);
    let tracked = BTreeSet::from([[0x44; 32]]);
    let text = format!(
        "{}:{hash}\n{}:{hash}\n{}:{}\n",
        hex_key(9),
        wif(2),
        hex_key(5),
        display_hex(&[0x33; 32])
    );
    let (mut lines, _) = parse(&text, NET).ok().unwrap();
    for line in &mut lines {
        settle(line, &known, &tracked, false);
    }
    assert_eq!(
        lines.iter().map(|l| l.unsettled).collect::<Vec<_>>(),
        [true, true, false]
    );
    // Only the listed masternode's hash: no key-alone line, so the tracked
    // one isn't read either.
    assert_eq!(
        hashes_by_id(&lines, &known, &tracked),
        BTreeSet::from([[0x33; 32]])
    );
    let asked = ids_by_key(&lines);
    assert!(asked.contains(&lines[0].read.id) && asked.contains(&lines[1].read.id));
    assert!(asked.contains(&lines[0].swapped.as_ref().unwrap().id));
    assert!(!asked.contains(&lines[2].read.id));
    // A key alone reads every masternode the session knows it could be on.
    let (alone, _) = parse(&hex_key(6), NET).ok().unwrap();
    assert_eq!(
        hashes_by_id(&alone, &known, &tracked),
        BTreeSet::from([[0x44; 32]])
    );
}
