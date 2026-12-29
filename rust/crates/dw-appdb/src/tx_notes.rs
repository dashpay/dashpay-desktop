//! A transaction's private note and tax category (`tx_notes`): the user's
//! own words and choice, one row per transaction, carried by a `.dwbackup`.
//! A row with neither is deleted. A note is stored trimmed and non-empty.

use rusqlite::{OptionalExtension, params};

use crate::{AppDb, AppDbError, Result, sql_u64, write_transaction};

/// How a transaction counts for taxes, when the user chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaxCategory {
    Income,
    Expense,
    TransferIn,
    TransferOut,
}

impl TaxCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Income => "income",
            Self::Expense => "expense",
            Self::TransferIn => "transferIn",
            Self::TransferOut => "transferOut",
        }
    }

    fn parse(s: &str) -> Result<Self> {
        match s {
            "income" => Ok(Self::Income),
            "expense" => Ok(Self::Expense),
            "transferIn" => Ok(Self::TransferIn),
            "transferOut" => Ok(Self::TransferOut),
            other => Err(AppDbError::Corrupt(format!("tx_notes.category {other:?}"))),
        }
    }
}

/// One `tx_notes` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxNoteRow {
    pub txid: String,
    pub note: Option<String>,
    pub category: Option<TaxCategory>,
    pub updated_at: u64,
}

/// What [`AppDb::import_tx_notes`] did with one note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteImport {
    /// Stored: the transaction had no note.
    Imported,
    /// The transaction already has this note.
    Same,
    /// The transaction has another note, which is kept.
    Kept,
}

fn trimmed(note: Option<&str>) -> Option<&str> {
    note.map(str::trim).filter(|n| !n.is_empty())
}

fn read_row(
    r: &rusqlite::Row<'_>,
) -> rusqlite::Result<(String, Option<String>, Option<String>, i64)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}

fn to_row(
    (txid, note, category, updated_at): (String, Option<String>, Option<String>, i64),
) -> Result<TxNoteRow> {
    Ok(TxNoteRow {
        txid,
        note,
        category: category.as_deref().map(TaxCategory::parse).transpose()?,
        updated_at: u64::try_from(updated_at).unwrap_or(0),
    })
}

/// Writes one column of `txid`'s row, then drops the row if both are empty.
fn write_column(
    conn: &rusqlite::Connection,
    wallet_id: &str,
    txid: &str,
    column: &str,
    value: Option<&str>,
    now: u64,
) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO tx_notes (wallet_id, txid, {column}, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (wallet_id, txid)
             DO UPDATE SET {column} = excluded.{column}, updated_at = excluded.updated_at"
        ),
        params![wallet_id, txid, value, sql_u64(now)],
    )?;
    if conn.changes() == 0 {
        return Err(AppDbError::WalletRemoved(wallet_id.to_owned()));
    }
    conn.execute(
        "DELETE FROM tx_notes WHERE wallet_id = ?1 AND txid = ?2
         AND note IS NULL AND category IS NULL",
        params![wallet_id, txid],
    )?;
    Ok(())
}

impl AppDb {
    /// Every note and category of a wallet.
    pub fn tx_notes(&self, wallet_id: &str) -> Result<Vec<TxNoteRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT txid, note, category, updated_at FROM tx_notes WHERE wallet_id = ?1
             ORDER BY txid",
        )?;
        let rows = stmt
            .query_map([wallet_id], read_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(to_row).collect()
    }

    /// One transaction's row, if it has a note or a category.
    pub fn tx_note(&self, wallet_id: &str, txid: &str) -> Result<Option<TxNoteRow>> {
        let row = self
            .conn()
            .query_row(
                "SELECT txid, note, category, updated_at FROM tx_notes
                 WHERE wallet_id = ?1 AND txid = ?2",
                params![wallet_id, txid],
                read_row,
            )
            .optional()?;
        row.map(to_row).transpose()
    }

    /// Sets (non-empty after trimming) or clears a transaction's note; its
    /// category stays.
    pub fn set_tx_note(
        &self,
        wallet_id: &str,
        txid: &str,
        note: Option<&str>,
        now: u64,
    ) -> Result<()> {
        let conn = self.conn();
        let tx = write_transaction(&conn)?;
        write_column(&tx, wallet_id, txid, "note", trimmed(note), now)?;
        tx.commit()?;
        Ok(())
    }

    /// Sets or clears (`None`: the default applies) a transaction's tax
    /// category; its note stays.
    pub fn set_tx_category(
        &self,
        wallet_id: &str,
        txid: &str,
        category: Option<TaxCategory>,
        now: u64,
    ) -> Result<()> {
        let conn = self.conn();
        let tx = write_transaction(&conn)?;
        write_column(
            &tx,
            wallet_id,
            txid,
            "category",
            category.map(TaxCategory::as_str),
            now,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Stores notes kept elsewhere (the web view's storage), in one
    /// transaction: a note goes in only where the transaction has none, so a
    /// stored note, which is newer, is never overwritten. Returns what
    /// happened to each, in order; an empty note is `Same` (nothing to keep).
    pub fn import_tx_notes(
        &self,
        wallet_id: &str,
        notes: &[(String, String)],
        now: u64,
    ) -> Result<Vec<NoteImport>> {
        let conn = self.conn();
        let tx = write_transaction(&conn)?;
        let mut out = Vec::with_capacity(notes.len());
        for (txid, note) in notes {
            let Some(note) = trimmed(Some(note)) else {
                out.push(NoteImport::Same);
                continue;
            };
            let stored: Option<Option<String>> = tx
                .query_row(
                    "SELECT note FROM tx_notes WHERE wallet_id = ?1 AND txid = ?2",
                    params![wallet_id, txid],
                    |r| r.get(0),
                )
                .optional()?;
            out.push(match stored.flatten() {
                Some(s) if s == note => NoteImport::Same,
                Some(_) => NoteImport::Kept,
                None => {
                    write_column(&tx, wallet_id, txid, "note", Some(note), now)?;
                    NoteImport::Imported
                }
            });
        }
        tx.commit()?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "aa";
    const W2: &str = "bb";

    fn txid(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    #[test]
    fn notes_and_categories_share_a_row_and_an_empty_row_goes() {
        let db = AppDb::open_in_memory().unwrap();
        let t = txid(1);
        db.set_tx_note(W, &t, Some("  dinner with Sam \n"), 5)
            .unwrap();
        db.set_tx_category(W, &t, Some(TaxCategory::Expense), 6)
            .unwrap();
        assert_eq!(
            db.tx_note(W, &t).unwrap(),
            Some(TxNoteRow {
                txid: t.clone(),
                note: Some("dinner with Sam".into()),
                category: Some(TaxCategory::Expense),
                updated_at: 6,
            })
        );
        assert_eq!(db.tx_note(W2, &t).unwrap(), None);
        db.set_tx_note(W, &t, Some("   "), 7).unwrap();
        assert_eq!(db.tx_note(W, &t).unwrap().unwrap().note, None);
        db.set_tx_category(W, &t, None, 8).unwrap();
        assert_eq!(db.tx_note(W, &t).unwrap(), None);
        assert!(db.tx_notes(W).unwrap().is_empty());
    }

    #[test]
    fn a_txid_that_is_not_lowercase_hex_is_refused() {
        let db = AppDb::open_in_memory().unwrap();
        assert!(db.set_tx_note(W, "abc", Some("x"), 1).is_err());
        assert!(db.set_tx_note(W, &"AB".repeat(32), Some("x"), 1).is_err());
        assert!(db.tx_notes(W).unwrap().is_empty());
    }

    #[test]
    fn every_category_round_trips() {
        let db = AppDb::open_in_memory().unwrap();
        let all = [
            TaxCategory::Income,
            TaxCategory::Expense,
            TaxCategory::TransferIn,
            TaxCategory::TransferOut,
        ];
        for (n, c) in all.iter().enumerate() {
            db.set_tx_category(W, &txid(n as u8), Some(*c), 1).unwrap();
        }
        let got: Vec<_> = db
            .tx_notes(W)
            .unwrap()
            .into_iter()
            .map(|r| r.category.unwrap())
            .collect();
        assert_eq!(got, all);
    }

    #[test]
    fn a_stored_category_this_build_does_not_know_reads_as_corrupt() {
        let db = AppDb::open_in_memory().unwrap();
        db.conn()
            .execute_batch(&format!(
                "PRAGMA ignore_check_constraints = ON;
                 INSERT INTO tx_notes (wallet_id, txid, category, updated_at)
                 VALUES ('{W}', '{}', 'gift', 1);",
                txid(1)
            ))
            .unwrap();
        assert!(matches!(db.tx_notes(W), Err(AppDbError::Corrupt(_))));
    }

    #[test]
    fn import_stores_only_where_there_is_no_note() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_tx_note(W, &txid(2), Some("newer, typed in the app"), 9)
            .unwrap();
        db.set_tx_note(W, &txid(3), Some("same"), 9).unwrap();
        db.set_tx_category(W, &txid(4), Some(TaxCategory::Income), 9)
            .unwrap();
        let notes = vec![
            (txid(1), "rent".to_string()),
            (txid(2), "older, from the web view".to_string()),
            (txid(3), " same ".to_string()),
            (txid(4), "salary".to_string()),
            (txid(5), "   ".to_string()),
            (txid(1), "rent again".to_string()),
        ];
        let got = db.import_tx_notes(W, &notes, 10).unwrap();
        use NoteImport::*;
        assert_eq!(got, [Imported, Kept, Same, Imported, Same, Kept]);
        let note = |t: &str| db.tx_note(W, t).unwrap().and_then(|r| r.note);
        assert_eq!(note(&txid(1)).as_deref(), Some("rent"));
        assert_eq!(note(&txid(2)).as_deref(), Some("newer, typed in the app"));
        assert_eq!(note(&txid(3)).as_deref(), Some("same"));
        assert_eq!(note(&txid(4)).as_deref(), Some("salary"));
        assert_eq!(
            db.tx_note(W, &txid(4)).unwrap().unwrap().category,
            Some(TaxCategory::Income)
        );
        assert_eq!(note(&txid(5)), None);
        // Again: nothing changes.
        let again = db.import_tx_notes(W, &notes, 11).unwrap();
        assert_eq!(again, [Same, Kept, Same, Same, Same, Kept]);
        assert!(db.tx_notes(W2).unwrap().is_empty());
    }

    #[test]
    fn import_of_a_bad_txid_writes_nothing() {
        let db = AppDb::open_in_memory().unwrap();
        let notes = vec![
            (txid(1), "kept back".to_string()),
            ("not-a-txid".to_string(), "x".to_string()),
        ];
        assert!(db.import_tx_notes(W, &notes, 1).is_err());
        assert!(db.tx_notes(W).unwrap().is_empty(), "one transaction");
    }

    #[test]
    fn a_removed_wallets_note_is_refused() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_wallet_name(W, "Main", 1).unwrap();
        db.delete_wallet(W).unwrap();
        assert!(matches!(
            db.set_tx_note(W, &txid(1), Some("x"), 1),
            Err(AppDbError::WalletRemoved(w)) if w == W
        ));
        assert!(matches!(
            db.import_tx_notes(W, &[(txid(1), "x".into())], 1),
            Err(AppDbError::WalletRemoved(_))
        ));
    }

    #[test]
    fn notes_travel_in_a_backup_and_never_replace_the_restored_install() {
        let a = AppDb::open_in_memory().unwrap();
        a.set_wallet_name(W, "Main", 1).unwrap();
        a.set_tx_note(W, &txid(1), Some("café ☕"), 2).unwrap();
        a.set_tx_category(W, &txid(1), Some(TaxCategory::Expense), 3)
            .unwrap();
        a.set_tx_category(W, &txid(2), Some(TaxCategory::TransferOut), 3)
            .unwrap();
        let rows = a.export_wallet_rows(W).unwrap();
        assert!(
            rows.iter()
                .any(|t| t.table == "tx_notes" && t.rows.len() == 2)
        );

        let b = AppDb::open_in_memory().unwrap();
        b.set_tx_note(W, &txid(2), Some("already here"), 9).unwrap();
        b.import_wallet_rows(W, &rows).unwrap();
        assert_eq!(
            b.tx_note(W, &txid(1)).unwrap(),
            a.tx_note(W, &txid(1)).unwrap()
        );
        let two = b.tx_note(W, &txid(2)).unwrap().unwrap();
        assert_eq!(two.note.as_deref(), Some("already here"));
        assert_eq!(two.category, None, "the existing row wins as a whole");
        assert!(b.tx_notes(W2).unwrap().is_empty());
    }
}
