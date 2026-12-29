-- A transaction's private note and tax category: the user's own words and
-- choice, kept with the wallet's other local metadata and carried by a
-- `.dwbackup` like every `wallet_id` table (dw-appdb `rows.rs`). Nothing here
-- is sent anywhere.
--   note        the private note, trimmed and non-empty; NULL when there is
--               none.
--   category    the user's tax category: `income`, `expense`, `transferIn`
--               or `transferOut`; NULL follows the transaction's default.
--   updated_at  UNIX seconds of the last change.
-- A row with neither a note nor a category is deleted, not kept.
CREATE TABLE tx_notes (
    wallet_id TEXT NOT NULL,
    txid TEXT NOT NULL CHECK (length(txid) = 64 AND txid NOT GLOB '*[^0-9a-f]*'),
    note TEXT CHECK (note IS NULL OR length(note) > 0),
    category TEXT CHECK (category IS NULL OR category IN ('income', 'expense', 'transferIn', 'transferOut')),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (wallet_id, txid)
) STRICT;

-- DEC-210: a removed wallet's insert is skipped (`V2026101302`).
CREATE TRIGGER tx_notes_after_removal BEFORE INSERT ON tx_notes
WHEN EXISTS (SELECT 1 FROM removed_wallets WHERE wallet_id = NEW.wallet_id)
BEGIN SELECT RAISE(IGNORE); END;
