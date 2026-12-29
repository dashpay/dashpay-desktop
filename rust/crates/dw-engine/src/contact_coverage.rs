//! What of each contact's payments the filter scan has covered.
//!
//! A contact's receiving addresses are watched only from when its account is
//! added, so platform-wallet rewinds the scan to the contact's request once
//! (`reconcile_dashpay_rescan`). Its record of the contacts it did that for
//! (`DashPayBackfillRecord`) keeps it from doing so again at every launch.
//! The wallet store keeps no such record, so app.sqlite does, in the
//! wallet's local scope: a `.dwbackup` does not carry it, as another
//! install's scan covered nothing here.
//!
//! A record vouches for the checkpoint it is stored with. The wallet store
//! never lowers the one it holds, so the rewind is stored as a replay record
//! in the same write ([`crate::replay_record::ReplayRecords::cover_contacts`]):
//! a quit in between leaves the contact's blocks to the resumed replay.

use dw_appdb::{AppDb, AppDbError};
use platform_wallet::changeset::DashPayBackfillRecord;

use crate::WalletId;

/// Local wallet scope: [`encode`]'s value.
pub(crate) const KEY: &str = "contacts.covered";

/// Raise it to have every wallet with contacts scanned once more from its
/// oldest one: a record of another version covers nobody. Version 1 vouched
/// for scans that could miss a payment when they started over while applied
/// blocks were not reported yet.
const VERSION: &str = "2";

pub(crate) fn encode(record: &DashPayBackfillRecord) -> String {
    let covered = hex::encode(record.covered_bytes());
    format!(
        "{VERSION} {} {} {covered}",
        record.floor, record.rewound_from
    )
}

fn decode(value: &str) -> Option<DashPayBackfillRecord> {
    let parts: Vec<&str> = value.split(' ').collect();
    let [VERSION, floor, rewound_from, covered] = parts[..] else {
        return None;
    };
    let (floor, rewound_from) = (floor.parse().ok()?, rewound_from.parse().ok()?);
    DashPayBackfillRecord::from_parts(floor, rewound_from, &hex::decode(covered).ok()?)
}

/// What is stored for `wallet`. A record that cannot be decoded covers no
/// contact.
pub(crate) fn stored(appdb: &AppDb, wallet: WalletId) -> Result<DashPayBackfillRecord, AppDbError> {
    let scope = dw_appdb::local_scope(&wallet.to_string());
    let value = appdb.setting(&scope, KEY)?;
    let record = value.as_deref().map(|value| {
        decode(value).unwrap_or_else(|| {
            tracing::warn!(%wallet, "unreadable record of the contacts scanned for: they are scanned for again");
            DashPayBackfillRecord::default()
        })
    });
    Ok(record.unwrap_or_default())
}

/// The contacts a scan covered, for a load of `wallet`: none when that
/// cannot be read, or while a cancelled replay leaves blocks out. Their
/// payments are then scanned for again.
pub(crate) fn load(appdb: &AppDb, wallet: WalletId) -> DashPayBackfillRecord {
    let read = || match crate::replay_record::cancelled_in(appdb, wallet)? {
        true => Ok(DashPayBackfillRecord::default()),
        false => stored(appdb, wallet),
    };
    read().unwrap_or_else(|e: AppDbError| {
        tracing::warn!(%wallet, error = %e, "could not read the contacts scanned for: they are scanned for again");
        DashPayBackfillRecord::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_and_one_that_does_not_covers_nobody() {
        use platform_wallet::changeset::DashPayBackfillCoveredContact;
        let covered = |n: u8, account_index, covered_from| DashPayBackfillCoveredContact {
            owner: [1; 32].into(),
            contact: [n; 32].into(),
            account_index,
            covered_from,
        };
        let record = DashPayBackfillRecord::from_entries(
            300,
            1_000,
            vec![covered(2, 0, 300), covered(3, 1, 700)],
        );
        let value = encode(&record);
        assert_eq!(decode(&value), Some(record));
        let empty = DashPayBackfillRecord::default();
        assert_eq!(decode(&encode(&empty)), Some(empty));
        for bad in [
            "",
            "2 300 1000",
            "2 300 x ",
            &value[..value.len() - 1],
            &value[..value.len() - 2],
            &value.replacen('2', "1", 1),
            &format!("{value} "),
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
    }
}
