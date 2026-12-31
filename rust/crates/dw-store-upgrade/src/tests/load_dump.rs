//! What platform-wallet-storage loads from a store, as text lines. This file
//! compiles unchanged against the fork the 1.0 releases pin, whose reading of
//! each 1.0 fixture is committed beside it as `loaded.txt`
//! (`testdata/upgrade/README.md`), and against this build's libraries.

use std::path::Path;

use dashcore::Txid;
use platform_wallet::changeset::PlatformWalletPersistence;
use platform_wallet_storage::SqlitePersister;
use rusqlite::Connection;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `Debug` text with the newtype around derivation indices, which only the
/// newer key-wallet has, taken off.
fn plain(value: &impl std::fmt::Debug) -> String {
    let mut text = format!("{value:?}");
    while let Some(at) = text.find("ChildIndex(") {
        let digits = at + "ChildIndex(".len();
        let end = digits + text[digits..].find(')').unwrap();
        text = format!("{}{}{}", &text[..at], &text[digits..end], &text[end + 1..]);
    }
    text
}

/// The `key: value` part of a `Debug` text up to `next`.
fn field<'a>(text: &'a str, key: &str, next: &str) -> &'a str {
    let from = text.find(key).unwrap_or_else(|| panic!("no {key}"));
    let to = from
        + text[from..]
            .find(next)
            .unwrap_or_else(|| panic!("no {next}"));
    &text[from..to]
}

/// Every wallet the open store `persister` at `path` loads: balances, coins,
/// address pools, locked coins, dismissed and abandoned transactions,
/// history, identities, contacts and names, in a fixed order.
pub(crate) fn loaded(persister: &SqlitePersister, path: &Path) -> Vec<String> {
    let state = persister.load().unwrap();
    let conn = Connection::open(path).unwrap();
    let mut out = Vec::new();
    for (id, wallet) in &state.wallets {
        let info = &wallet.wallet_info;
        let w = &hex(id)[..8];
        out.push(format!(
            "{w} balance {} {} {} {} {} birth {} synced {} processed {}",
            info.balance.confirmed(),
            info.balance.unconfirmed(),
            info.balance.immature(),
            info.balance.locked(),
            info.balance.total(),
            info.metadata.birth_height,
            info.metadata.synced_height,
            info.metadata.last_processed_height,
        ));
        for account in info.accounts.all_funding_accounts() {
            for utxo in account.utxos.values() {
                out.push(format!(
                    "{w} coin {} {} {} height {} confirmed {} locked {} change-trusted {}",
                    utxo.outpoint,
                    utxo.value(),
                    utxo.address,
                    utxo.height,
                    utxo.is_confirmed,
                    utxo.is_locked,
                    utxo.is_trusted,
                ));
            }
        }
        for account in info.all_managed_accounts() {
            let of = account.managed_account_type();
            for pool in of.address_pools() {
                out.push(format!(
                    "{w} pool {} {:?} highest used {:?}",
                    plain(&of.to_account_type()),
                    pool.pool_type(),
                    pool.highest_used()
                ));
                for a in pool.addresses().values() {
                    out.push(format!(
                        "{w} address {} {:?} {} {} {:?}",
                        plain(&of.to_account_type()),
                        pool.pool_type(),
                        a.index,
                        a.address,
                        a.state
                    ));
                }
            }
        }
        for coin in info.locked_outpoints() {
            out.push(format!("{w} user-locked {coin}"));
        }
        let debug = format!("{info:?}");
        out.push(format!(
            "{w} {}",
            field(&debug, "dismissed: ", ", locked_outpoints")
        ));
        let txids: Vec<Vec<u8>> = conn
            .prepare("SELECT txid FROM core_transactions WHERE wallet_id = ?1 ORDER BY txid")
            .unwrap()
            .query_map([&id[..]], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for txid in txids {
            let txid = Txid::from_byte_array(txid.try_into().unwrap());
            let r = persister.get_core_tx_record(*id, &txid).unwrap().unwrap();
            out.push(format!(
                "{w} tx {txid} net {} fee {:?} {:?} {:?} {} inputs {:?} outputs {:?} context {:?}",
                r.net_amount,
                r.fee,
                r.direction,
                r.transaction_type,
                plain(&r.account_type),
                r.input_details,
                r.output_details,
                r.context
            ));
        }
        for tx in &wallet.unconfirmed_outgoing_txs {
            out.push(format!("{w} resend {}", tx.txid()));
        }
        out.push(format!(
            "{w} asset locks {}",
            plain(&wallet.unused_asset_locks)
        ));
        out.push(format!(
            "{w} issuance floors {}",
            plain(&wallet.funding_issuance_floors)
        ));
        let identities = &wallet.identity_manager;
        for m in (identities.wallet_identities.values())
            .flat_map(|by_index| by_index.values())
            .chain(identities.out_of_wallet_identities.values())
        {
            out.push(format!(
                "{w} identity {:?} index {:?} {:?} names {:?} contested {:?} {:?}",
                m.identity,
                m.identity_index,
                m.status,
                m.dpns_names,
                m.contested_dpns_names,
                m.wallet_id
            ));
            // A contact's later fields are left out: no 1.0 release has them.
            let text = format!("{m:?}");
            for contact in text.split("EstablishedContact { ").skip(1) {
                let shared = |request: &str| {
                    let from = contact.find(request).unwrap();
                    field(&contact[from..], "ContactRequest {", "created_at: ").to_string()
                };
                out.push(format!(
                    "{w} contact {} | {} | {} | {}",
                    field(contact, "contact_identity_id: ", ", outgoing_request"),
                    shared("outgoing_request"),
                    shared("incoming_request"),
                    field(contact, "alias: ", ", payment_channel_broken"),
                ));
            }
            for (name, key) in [
                ("sent", "sent_contact_requests: "),
                ("incoming", "incoming_contact_requests: "),
            ] {
                let from = &text[text.find(key).unwrap_or_else(|| panic!("no {key}"))..];
                let to = from.find("}, ").unwrap_or(from.len());
                out.push(format!(
                    "{w} {name} requests {}",
                    from[..to].matches("ContactRequest {").count()
                ));
            }
        }
    }
    // The load has no reader for these: the rows as the store holds them.
    for (what, sql) in [
        (
            "name",
            "SELECT hex(wallet_id) || ' ' || hex(document_id) || ' ' || hex(identity_id) || ' ' || label || ' ' \
             || normalized_label || ' ' || quote(price) || ' ' || status || ' ' || quote(counterparty_id) \
             FROM dpns_name_states ORDER BY 1",
        ),
        (
            "block spend",
            "SELECT hex(wallet_id) || ' ' || hex(outpoint) || ' ' || height || ' ' || hex(block_hash) || ' ' \
             || hex(spender_txid) FROM core_block_spends ORDER BY 1",
        ),
        (
            "block spends recovered",
            "SELECT hex(wallet_id) || ' ' || migrated_at FROM core_block_spends_migrated ORDER BY 1",
        ),
        (
            "retired address",
            "SELECT hex(wallet_id) || ' ' || address_index || ' ' || hex(script) || ' ' || used \
             FROM core_address_pool_retired ORDER BY 1",
        ),
    ] {
        out.extend(
            conn.prepare(sql)
                .unwrap()
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|row| format!("{what} {}", row.unwrap())),
        );
    }
    out
}
