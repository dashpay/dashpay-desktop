CREATE TABLE "wallets" (
    wallet_id BLOB NOT NULL PRIMARY KEY,
    network TEXT NOT NULL CHECK (network IN ('mainnet', 'testnet', 'devnet', 'regtest')),
    birth_height INTEGER NOT NULL
);
CREATE TABLE pending_contact_crypto (
    wallet_id BLOB NOT NULL,
    owner_identity_id BLOB NOT NULL,
    contact_id BLOB NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('register_receiving', 'register_external', 'contact_info_decrypt', 'auto_accept')),
    payload BLOB NOT NULL,
    enqueued_at_ms INTEGER NOT NULL,
    PRIMARY KEY (wallet_id, owner_identity_id, contact_id, kind),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE core_utxos (
    wallet_id BLOB NOT NULL,
    outpoint BLOB NOT NULL,
    value INTEGER NOT NULL,
    script BLOB NOT NULL,
    spent INTEGER NOT NULL,
    spent_in_txid BLOB, winner_mined_height INTEGER, is_sweep_placeholder INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (wallet_id, outpoint),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_core_utxos_spent ON core_utxos(wallet_id, spent);
CREATE TABLE core_instant_locks (
    wallet_id BLOB NOT NULL,
    txid BLOB NOT NULL,
    islock_blob BLOB NOT NULL, verified INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),
    PRIMARY KEY (wallet_id, txid),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE core_sync_state (
    wallet_id BLOB NOT NULL PRIMARY KEY,
    last_processed_height INTEGER,
    synced_height INTEGER, chainlock_height INTEGER, last_applied_chain_lock BLOB,
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE identities (
    identity_id BLOB NOT NULL PRIMARY KEY,
    wallet_id BLOB,
    identity_index INTEGER,
    entry_blob BLOB NOT NULL, entry_format INTEGER NOT NULL DEFAULT 1 CHECK(entry_format IN (0, 1)),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_identities_wallet ON identities(wallet_id);
CREATE TABLE contacts (
    wallet_id BLOB NOT NULL,
    owner_id BLOB NOT NULL,
    contact_id BLOB NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('sent', 'received', 'established')),
    outgoing_request BLOB,
    incoming_request BLOB,
    alias TEXT,
    note TEXT,
    is_hidden INTEGER,
    accepted_accounts BLOB,
    -- G1c: set when external-account registration permanently fails for a
    -- contact (so the sync sweep stops retrying a poisoned channel);
    -- cleared on a superseding rotation. Nullable — readers treat NULL as
    -- `false`.
    payment_channel_broken INTEGER,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, owner_id, contact_id),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE ignored_senders (
    wallet_id BLOB NOT NULL,
    owner_id BLOB NOT NULL,
    sender_id BLOB NOT NULL,
    ignored_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, owner_id, sender_id),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE platform_addresses (
    wallet_id BLOB NOT NULL,
    account_index INTEGER NOT NULL,
    address_index INTEGER NOT NULL,
    address BLOB NOT NULL,
    balance INTEGER NOT NULL,
    nonce INTEGER NOT NULL, as_of_height INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (wallet_id, address),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE platform_address_sync (
    wallet_id BLOB NOT NULL PRIMARY KEY,
    sync_height INTEGER NOT NULL,
    sync_timestamp INTEGER NOT NULL,
    last_known_recent_block INTEGER NOT NULL,
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE token_balances (
    identity_id BLOB NOT NULL,
    token_id BLOB NOT NULL,
    balance INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (identity_id, token_id),
    FOREIGN KEY (identity_id) REFERENCES identities(identity_id) ON DELETE CASCADE
);
CREATE TABLE dashpay_profiles (
    identity_id BLOB NOT NULL PRIMARY KEY,
    profile_blob BLOB NOT NULL, profile_format INTEGER NOT NULL DEFAULT 1 CHECK(profile_format IN (0, 1)),
    FOREIGN KEY (identity_id) REFERENCES identities(identity_id) ON DELETE CASCADE
);
CREATE TABLE dashpay_payments_overlay (
    identity_id BLOB NOT NULL,
    payment_id TEXT NOT NULL,
    overlay_blob BLOB NOT NULL,
    PRIMARY KEY (identity_id, payment_id),
    FOREIGN KEY (identity_id) REFERENCES identities(identity_id) ON DELETE CASCADE
);
CREATE TABLE meta_global (
    key        TEXT NOT NULL PRIMARY KEY CHECK (length(key) BETWEEN 1 AND 128),
    value      BLOB NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE meta_wallet (
    wallet_id  BLOB NOT NULL,
    key        TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value      BLOB NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, key)
);
CREATE TABLE meta_identity (
    identity_id BLOB NOT NULL,
    key         TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value       BLOB NOT NULL,
    updated_at  INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (identity_id, key)
);
CREATE TABLE meta_token (
    identity_id BLOB NOT NULL,
    token_id    BLOB NOT NULL,
    key         TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value       BLOB NOT NULL,
    updated_at  INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (identity_id, token_id, key)
);
CREATE TABLE meta_contact (
    wallet_id  BLOB NOT NULL,
    owner_id   BLOB NOT NULL,
    contact_id BLOB NOT NULL,
    key        TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value      BLOB NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, owner_id, contact_id, key)
);
CREATE TABLE meta_platform_address (
    wallet_id  BLOB NOT NULL,
    address    BLOB NOT NULL,
    key        TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 128),
    value      BLOB NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, address, key)
);
CREATE TRIGGER cascade_meta_on_wallet_delete
AFTER DELETE ON "wallets"
FOR EACH ROW
BEGIN
    DELETE FROM meta_wallet           WHERE wallet_id = OLD.wallet_id;
    DELETE FROM meta_contact          WHERE wallet_id = OLD.wallet_id;
    DELETE FROM meta_platform_address WHERE wallet_id = OLD.wallet_id;
END;
CREATE TRIGGER cascade_meta_on_identity_delete
AFTER DELETE ON identities
FOR EACH ROW
BEGIN
    DELETE FROM meta_identity WHERE identity_id = OLD.identity_id;
    DELETE FROM meta_token    WHERE identity_id = OLD.identity_id;
END;
CREATE TRIGGER cascade_meta_token_on_token_balance_delete
AFTER DELETE ON token_balances
FOR EACH ROW
BEGIN
    DELETE FROM meta_token
        WHERE identity_id = OLD.identity_id AND token_id = OLD.token_id;
END;
CREATE TRIGGER cascade_meta_contact_on_contact_delete
AFTER DELETE ON contacts
FOR EACH ROW
BEGIN
    DELETE FROM meta_contact
        WHERE wallet_id = OLD.wallet_id
          AND owner_id = OLD.owner_id
          AND contact_id = OLD.contact_id;
END;
CREATE TRIGGER cascade_meta_platform_address_on_address_delete
AFTER DELETE ON platform_addresses
FOR EACH ROW
BEGIN
    DELETE FROM meta_platform_address
        WHERE wallet_id = OLD.wallet_id AND address = OLD.address;
END;
CREATE TABLE invitations (
        wallet_id BLOB NOT NULL,
        outpoint BLOB NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('created', 'claimed', 'reclaimed')),
        funding_index INTEGER NOT NULL,
        amount_duffs INTEGER NOT NULL,
        expiry_unix INTEGER NOT NULL,
        created_at_secs INTEGER NOT NULL,
        has_inviter INTEGER NOT NULL,
        PRIMARY KEY (wallet_id, outpoint),
        FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
    );
CREATE TABLE "asset_locks" (
    wallet_id BLOB NOT NULL,
    outpoint BLOB NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('built', 'broadcast', 'is_locked', 'chain_locked', 'consumed', 'recovered_from_chain')),
    account_index INTEGER NOT NULL,
    identity_index INTEGER NOT NULL,
    amount_duffs INTEGER NOT NULL,
    lifecycle_blob BLOB NOT NULL, operation_id BLOB CHECK (operation_id IS NULL OR (typeof(operation_id) = 'blob' AND length(operation_id) = 16)), shielded_recipient BLOB CHECK (shielded_recipient IS NULL OR (typeof(shielded_recipient) = 'blob' AND length(shielded_recipient) = 43)),
    PRIMARY KEY (wallet_id, outpoint),
    FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
);
CREATE TABLE dpns_name_states (
        wallet_id BLOB NOT NULL,
        document_id BLOB NOT NULL,
        identity_id BLOB NOT NULL,
        label TEXT NOT NULL,
        normalized_label TEXT NOT NULL,
        normalized_parent_domain TEXT NOT NULL,
        price INTEGER CHECK (price IS NULL OR price >= 0),
        status TEXT NOT NULL CHECK (status IN ('owned', 'sold', 'transferred')),
        counterparty_id BLOB,
        created_at_ms INTEGER,
        updated_at_ms INTEGER,
        transferred_at_ms INTEGER,
        last_synced_at_ms INTEGER NOT NULL,
        PRIMARY KEY (wallet_id, document_id),
        CHECK ((status = 'owned') = (counterparty_id IS NULL)),
        FOREIGN KEY (wallet_id) REFERENCES "wallets"(wallet_id) ON DELETE CASCADE
    );
CREATE TABLE tracked_masternodes (
        network TEXT NOT NULL CHECK (network IN ('mainnet', 'testnet', 'devnet', 'regtest')),
        pro_tx_hash BLOB NOT NULL CHECK (length(pro_tx_hash) = 32),
        label TEXT,
        added_at INTEGER NOT NULL,
        snapshot_json TEXT NOT NULL,
        PRIMARY KEY (network, pro_tx_hash)
    );
CREATE TABLE "account_registrations" (
    wallet_id BLOB NOT NULL,
    account_type TEXT NOT NULL CHECK (account_type IN ('standard', 'standard_bip44', 'standard_bip32', 'coinjoin', 'identity_registration', 'identity_topup', 'identity_topup_unbound', 'identity_invitation', 'asset_lock_address_topup', 'asset_lock_shielded_topup', 'provider_voting', 'provider_owner', 'provider_operator', 'provider_platform', 'dashpay_receiving', 'dashpay_external', 'platform_payment')),
    account_index INTEGER NOT NULL,
    key_class INTEGER NOT NULL DEFAULT 0,
    user_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    friend_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    account_xpub_bytes BLOB NOT NULL,
    PRIMARY KEY (wallet_id, account_type, account_index, key_class, user_identity_id, friend_identity_id),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX idx_identities_wallet_identity ON identities(wallet_id, identity_id);
CREATE TABLE "identity_keys" (
    wallet_id BLOB,
    identity_id BLOB NOT NULL,
    key_id INTEGER NOT NULL,
    public_key_blob BLOB NOT NULL,
    public_key_hash BLOB NOT NULL,
    -- Reserved for a future typed projection; always NULL today.
    -- derivation_indices lives inside public_key_blob (the IdentityKeyWire
    -- blob is the single source of truth).
    derivation_blob BLOB,
    PRIMARY KEY (identity_id, key_id),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE,
    FOREIGN KEY (wallet_id, identity_id)
        REFERENCES identities(wallet_id, identity_id) ON DELETE CASCADE
);
CREATE INDEX idx_identity_keys_wallet_identity ON identity_keys(wallet_id, identity_id);
CREATE TABLE core_address_pool (
    wallet_id BLOB NOT NULL,
    account_type TEXT NOT NULL,
    account_index INTEGER NOT NULL,
    key_class INTEGER NOT NULL DEFAULT 0,
    user_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    friend_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    pool_type INTEGER NOT NULL CHECK (pool_type IN (0, 1, 2, 3)),
    address_index INTEGER NOT NULL,
    script BLOB NOT NULL,
    used INTEGER NOT NULL DEFAULT 0 CHECK (used IN (0, 1)), public_key BLOB NULL, key_type INTEGER NULL CHECK (key_type IS NULL OR key_type IN (0, 1, 2)), reserved_at INTEGER NULL,
    PRIMARY KEY (wallet_id, account_type, account_index, key_class, user_identity_id, friend_identity_id, pool_type, address_index),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_core_address_pool_used
    ON core_address_pool(wallet_id, used);
CREATE INDEX idx_core_address_pool_script
    ON core_address_pool(wallet_id, script);
CREATE TABLE meta_data_versions (
    wallet_id BLOB NOT NULL,
    domain TEXT NOT NULL,
    seq INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (wallet_id, domain)
);
CREATE TRIGGER cascade_meta_data_versions_on_wallet_delete
AFTER DELETE ON wallets
FOR EACH ROW
BEGIN
    DELETE FROM meta_data_versions WHERE wallet_id = OLD.wallet_id;
END;
CREATE TABLE meta_store_generation (
    id INTEGER NOT NULL PRIMARY KEY CHECK (id = 0),
    generation BLOB NOT NULL
);
CREATE TABLE shielded_viewing_keys (
    wallet_id BLOB NOT NULL,
    account_index INTEGER NOT NULL CHECK (account_index BETWEEN 0 AND 4294967295),
    viewing_key BLOB NOT NULL,
    PRIMARY KEY (wallet_id, account_index),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE TABLE "core_transactions" (
    wallet_id BLOB NOT NULL,
    txid BLOB NOT NULL,
    height INTEGER,
    block_hash BLOB,
    block_time INTEGER,
    finalized INTEGER NOT NULL,
    record_blob BLOB,
    PRIMARY KEY (wallet_id, txid),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_core_transactions_height ON core_transactions(wallet_id, height);
CREATE INDEX idx_core_utxos_unmaterialized ON core_utxos(wallet_id, winner_mined_height)
    WHERE is_sweep_placeholder = 1;
CREATE TRIGGER setnull_core_utxos_on_tx_delete AFTER DELETE ON core_transactions
BEGIN
    UPDATE core_utxos SET spent_in_txid = NULL
    WHERE wallet_id = OLD.wallet_id AND spent_in_txid = OLD.txid;
END;
CREATE TRIGGER identity_keys_null_scope_requires_unowned_identity
BEFORE INSERT ON identity_keys
FOR EACH ROW WHEN NEW.wallet_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'identity_keys.wallet_id is NULL but the named identity is missing or wallet-owned')
    WHERE NOT EXISTS (
        SELECT 1 FROM identities i
        WHERE i.identity_id = NEW.identity_id AND i.wallet_id IS NULL
    );
END;
CREATE TRIGGER identity_keys_null_scope_requires_unowned_identity_on_update
BEFORE UPDATE ON identity_keys
FOR EACH ROW WHEN NEW.wallet_id IS NULL
BEGIN
    SELECT RAISE(ABORT, 'identity_keys.wallet_id is NULL but the named identity is missing or wallet-owned')
    WHERE NOT EXISTS (
        SELECT 1 FROM identities i
        WHERE i.identity_id = NEW.identity_id AND i.wallet_id IS NULL
    );
END;
CREATE TABLE identity_scan_states (
    wallet_id BLOB NOT NULL PRIMARY KEY,
    complete INTEGER NOT NULL CHECK (complete IN (0, 1)),
    probed_from INTEGER NOT NULL CHECK (probed_from >= 0),
    probed_through INTEGER NOT NULL CHECK (probed_through >= probed_from),
    unlocated_gap INTEGER NOT NULL CHECK (unlocated_gap IN (0, 1)),
    -- A scan cannot both have answered everything and be sitting on a gap
    -- nobody could name.
    CHECK (complete = 0 OR unlocated_gap = 0),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE TABLE identity_scan_failed_indices (
    wallet_id BLOB NOT NULL,
    failed_index INTEGER NOT NULL CHECK (failed_index >= 0),
    PRIMARY KEY (wallet_id, failed_index),
    FOREIGN KEY (wallet_id) REFERENCES identity_scan_states(wallet_id) ON DELETE CASCADE
);
CREATE TRIGGER cascade_children_on_identity_delete
AFTER DELETE ON identities
FOR EACH ROW
BEGIN
    DELETE FROM identity_keys   WHERE identity_id = OLD.identity_id;
    DELETE FROM contacts        WHERE owner_id    = OLD.identity_id;
    DELETE FROM ignored_senders WHERE owner_id    = OLD.identity_id;
    DELETE FROM pending_contact_crypto WHERE owner_identity_id = OLD.identity_id;
END;
CREATE INDEX idx_contacts_owner ON contacts(owner_id);
CREATE INDEX idx_ignored_senders_owner ON ignored_senders(owner_id);
CREATE INDEX idx_pending_contact_crypto_owner ON pending_contact_crypto(owner_identity_id);
CREATE UNIQUE INDEX asset_locks_wallet_operation_id ON asset_locks(wallet_id, operation_id) WHERE operation_id IS NOT NULL;
CREATE TRIGGER asset_locks_operation_id_immutable BEFORE UPDATE OF operation_id ON asset_locks WHEN OLD.operation_id IS NOT NULL AND NEW.operation_id IS NOT OLD.operation_id BEGIN SELECT RAISE(ABORT, 'asset lock operation ID cannot change'); END;
CREATE TRIGGER asset_locks_shielded_recipient_immutable BEFORE UPDATE OF shielded_recipient ON asset_locks WHEN OLD.shielded_recipient IS NOT NULL AND NEW.shielded_recipient IS NOT OLD.shielded_recipient BEGIN SELECT RAISE(ABORT, 'asset lock shielded recipient cannot change'); END;
CREATE TABLE core_transaction_inputs (
        wallet_id BLOB NOT NULL,
        txid BLOB NOT NULL,
        outpoint BLOB NOT NULL,
        PRIMARY KEY (wallet_id, txid, outpoint),
        FOREIGN KEY (wallet_id, txid) REFERENCES core_transactions(wallet_id, txid) ON DELETE CASCADE
    );
CREATE INDEX idx_core_transaction_inputs_outpoint
        ON core_transaction_inputs(wallet_id, outpoint);
CREATE TABLE core_transaction_record_originals (
        wallet_id BLOB NOT NULL,
        txid BLOB NOT NULL,
        record_blob BLOB NOT NULL,
        PRIMARY KEY (wallet_id, txid),
        FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
    );
CREATE TABLE core_locked_outpoints (
    wallet_id BLOB NOT NULL,
    outpoint BLOB NOT NULL,
    PRIMARY KEY (wallet_id, outpoint),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE TABLE core_address_pool_retired (
    wallet_id BLOB NOT NULL,
    account_type TEXT NOT NULL,
    account_index INTEGER NOT NULL,
    key_class INTEGER NOT NULL DEFAULT 0,
    user_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    friend_identity_id BLOB NOT NULL DEFAULT (zeroblob(32)),
    -- The BIP32 serialization of the xpub these rows were derived from.
    account_xpub BLOB NOT NULL,
    pool_type INTEGER NOT NULL CHECK (pool_type IN (0, 1, 2, 3)),
    address_index INTEGER NOT NULL,
    script BLOB NOT NULL,
    used INTEGER NOT NULL DEFAULT 0 CHECK (used IN (0, 1)),
    public_key BLOB NULL,
    key_type INTEGER NULL CHECK (key_type IS NULL OR key_type IN (0, 1, 2)),
    retired_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (wallet_id, account_type, account_index, key_class, user_identity_id,
                 friend_identity_id, account_xpub, pool_type, address_index),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_core_address_pool_retired_script
    ON core_address_pool_retired(wallet_id, script);
CREATE TABLE core_block_spends (
    wallet_id BLOB NOT NULL,
    outpoint BLOB NOT NULL,
    height INTEGER NOT NULL,
    block_hash BLOB NOT NULL,
    spender_txid BLOB NOT NULL,
    PRIMARY KEY (wallet_id, outpoint),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE INDEX idx_core_block_spends_height
    ON core_block_spends(wallet_id, height);
CREATE TABLE core_block_spends_migrated (
    wallet_id BLOB NOT NULL PRIMARY KEY,
    migrated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
CREATE TABLE core_dismissed_txids (
    id INTEGER PRIMARY KEY,
    wallet_id BLOB NOT NULL,
    txid BLOB NOT NULL,
    abandoned INTEGER NOT NULL DEFAULT 0 CHECK (abandoned IN (0, 1)),
    UNIQUE (wallet_id, txid, abandoned),
    FOREIGN KEY (wallet_id) REFERENCES wallets(wallet_id) ON DELETE CASCADE
);
