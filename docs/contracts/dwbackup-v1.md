# `.dwbackup` format, versions 1 and 2

Status: **contract**, 2026-10-06 (R2, M2). Writer and reader: `rust/crates/dw-engine/src/backup.rs`
(container) and `rust/crates/dw-vault/src/vault/compat.rs` (key material). Calls:
[`m2-engine.md`](m2-engine.md) §2.7 (`backup_wallet`, `restore_backup`, `automatic_backups`,
`backup_policy`, `set_backup_policy`).

A `.dwbackup` holds one wallet of one network: what is needed to rebuild it on another machine
or in another vault, protected so that the file alone reveals nothing.

## 1. Container

Three lines, UTF-8, `\n` line ends:

```text
DWBACKUP 1\n
<header JSON>\n
<body JSON>\n
```

The first line is the magic `DWBACKUP ` and the decimal format version, which the header's
`format_version` repeats. A writer writes version 2 only for a payload holding a `{"tb": …}`
value (§2.3) and version 1 otherwise, so a backup without one stays readable by apps that read
version 1 only. A reader refuses versions other than 1 and 2 with
`backup.unsupported_version{version}`, before any bundle is opened. (Apps up to 0.3.0 read version
1 only: their restore refuses a version 2 file as `backup.unsupported_version{version: 2}`, their
file inspection reports it as an unknown file, and their automatic backup list skips it.)

### 1.1 Header (plain, authenticated)

```json
{"format":"dwbackup","format_version":1,"network":"regtest","created_at":1791263000,
 "wallet_ids":["<64 hex>"],"automatic":false,"app_version":"0.1.0"}
```

| Field | Meaning |
|---|---|
| `network` | The network directory name: `mainnet`, `testnet`, `regtest`, `devnet-<name>`. Restoring into another network fails with `backup.network_mismatch`. |
| `created_at` | UNIX seconds. |
| `wallet_ids` | One id per bundle, in body order. v1 writers write one. |
| `automatic` | Written by the rotation (QT-116), not by the user (QT-110). |

`inspect_wallet_file` reads only this line (`WalletFileKind::DwBackup`). The exact bytes of the
header line are the AAD of every payload (§2.3), so editing the header breaks the backup.

### 1.2 Body

`{"bundles": [<bundle>, …]}`, one bundle per wallet (§2). The container stays version 1; bundles
are version 2 (§2), and version 1 bundles are still read (§5).

## 2. Bundle (`WalletBackupBundle`, dw-vault)

```json
{"version":2, "vault_id":"<hex>", "network":"regtest", "wallet_id":"<hex>",
 "slot": {...}, "vault_wrapped_key": {"nonce":"<hex>","ct":"<hex>"},
 "records": {"mnemonic": {...}, "mnemonic_passphrase": {...}, "seed": {...}},
 "payload_salt":"<hex>", "payload": {"nonce":"<hex>","ct":"<hex>"}}
```

Every bundle has a **backup key** of its own: 32 random bytes drawn when the bundle is written.
It seals the records and the payload; the slot wraps only it. Nothing in a bundle unwraps the
source vault's data key (DEK) (review H2): a backup's passphrase opens that backup only — not
`vault.dwv`, not the vault's other wallets, not wallets added later.

A file the user saved keeps the passphrase it was written under. The app's automatic backups follow
the vault's when it is changed to one the user types: once the wallets' backups under it are written, the
slot of each older automatic one this vault wrote is rewritten for it (`reseal_backup_bundle`); the records,
payload and header line stay byte for byte. Nothing is deleted. Rewritten is only a regular file, in a
`backups` folder that is not a link, that is on the bytes read a whole backup with `automatic: true` of the
wallet its name names and of this network. The new file is synced, read back and its folder synced before it
takes the old one's place, and only while that still holds the bytes read, so a failure or a stop at any step
leaves the one or the other, whole. What can't be told stays as it is; what could not be read or written is
tried again after the next start. A version 1 bundle, which has no key of its own, stays as it is.

After a recovery with a recovery phrase the replaced vault's automatic backups and its file
(`vault.dwv.replaced-*`) stay and open with its passphrase. Rotation (QT-116) counts and deletes the backups
like any other; the file has no count and stays.

The vault says that copies are to follow in the write that sets the passphrase (`slot_p.copies_follow`);
`backup.copies_followed` in `settings_kv` holds the slot's salt once they have. While the vault counts as
opened by a device's secret (`set_device_bound`: a phone that has not yet forgotten its old one) no backup is
written, so nothing follows until it has. A slot an earlier version wrote does not say; it counts as marked
where the host knows that no device secret opens the vault, so copies left from before the update follow at
the first unlock after it that brings the backup key: with the passphrase, or with Touch ID or Windows Hello on a
computer. A phone's biometric unlock brings none, and the passphrase given later goes on. A secret nobody types
(a PIN's or the device lock's) never has the mark, so a move to one, or a move away from one that did not finish,
leaves the older copies as they are.

The DEK is not rotated on `encrypt` or `change_passphrase`: slot B (quick unlock) wraps it under a
key only the OS biometric store holds, automatic `vault_key` bundles and version 1 bundles are
opened through it, and Dash Core's `walletpassphrasechange` keeps its master key too. With
per-backup keys a backup no longer extends the DEK's exposure; an old copy of `vault.dwv` itself
still opens with the passphrase it was written under, as any copy of an encrypted file does.

### 2.1 Records

The wallet's record payloads, each XChaCha20-Poly1305 under the backup key with AAD
`dw-vault/backup-record/v2 ‖ vault_id ‖ network ‖ wallet_id ‖ kind` (each field length-prefixed).
`seed` is always present; `mnemonic` and `mnemonic_passphrase` are absent for wallets imported from
a raw seed (`SeedDerivation::RawSeed`). The seed record carries the derivation (BIP39, Dash Core
quirks, raw seed).

### 2.2 Slot

How the backup key is recovered:

| `kind` | When | Unwrap |
|---|---|---|
| `vault_passphrase` | the source vault is encrypted | `kdf` and `salt` are the vault's slot P parameters at backup time: Argon2id(passphrase, salt, kdf) → KEK; `SHA-256("dw-vault/backup-kek/v2" ‖ KEK)` opens `wrapped_key` with AAD `dw-vault/backup-vault-slot/v2 ‖ vault_id ‖ network ‖ kdf ‖ salt`. The vault passphrase at backup time opens it. The writer holds that hash in memory while the vault is unlocked (derived whenever the passphrase is checked or set) and never stores it; without it the backup is refused as `backup.vault_locked`. |
| `backup_passphrase` | unencrypted vault, user backup | a new Argon2id slot (the vault's KDF policy, ≥ 256 MiB, t ≥ 3, ≥ 0.5 s) over the backup passphrase; the KEK opens `wrapped_key` with AAD `dw-vault/backup-slot/v2 ‖ vault_id ‖ network ‖ kdf ‖ salt`. |
| `vault_key` | unencrypted vault, automatic backup | none: only the source vault (same `vault_id`, DEK available) opens it, through `vault_wrapped_key`. An unencrypted vault has no passphrase to wrap with. |

`vault_wrapped_key` is the backup key sealed under `SHA-256("dw-vault/backup-vault-wrap/v2" ‖ DEK)`
with AAD `dw-vault/backup-vault-wrap/v2 ‖ vault_id ‖ network ‖ wallet_id`: the vault that wrote a
bundle opens it with its own DEK, whatever the slot, also after `encrypt` and `change_passphrase`,
but only under a `RevealSecret` grant for the bundle's wallet (review DW-E0-03 r3), so on an
encrypted vault only with its passphrase. Passphrase attempts on a bundle's slot do not count
toward the vault's throttle: a mistyped one must not lock the unlock out. `restore_backup` counts
those for bundles this vault wrote, and for any file in the network's own backup folder, by
itself while the session is open, with the same waits (`vault.throttled`). Today's passphrase,
on a backup whose slot takes it, starts that count anew, an earlier one leaves it as it is;
where a secret only the device keeps opens the vault, any right one does. Another vault's file
from elsewhere is the user's, and not throttled.

A reader refuses passphrase-slot KDF parameters above m = 4 GiB, t = 64 or p = 16 as
`backup.corrupt` (§5).

### 2.3 Payload

`payload_key = SHA-256("dw-vault/backup-payload/v1" ‖ backup key ‖ payload_salt)` (the key is
uniformly random, so a hash is a sufficient KDF); XChaCha20-Poly1305 with AAD
`dw-vault/backup-payload/v1 ‖ wallet_id ‖ vault_id ‖ header line`, each field length-prefixed.
The payload authenticates the whole file: records, slot and header are bound to it through the
key and the AAD.

Payload plaintext (JSON):

| Field | Meaning |
|---|---|
| `name` | Display name, or `null`. |
| `birth_height` | The wallet's birth height; a restore scans from it (0 when `null`). |
| `created_at` | When the wallet was added on the source device. |
| `app_rows` | The wallet's `app.sqlite` rows: `[{table, columns, rows}]`, every table with a `wallet_id` column (but `dp_contact_info`, §3.1, and `removed_wallets`, DEC-210: which wallets were removed, until an open with no other instance of the database forgets them) plus `settings_kv` rows scoped to the wallet; the DashPay `dp_*` rows of the wallet are among them (§3.1). Values are `null` or `{"i": int}`, `{"r": real}`, `{"t": text}`, `{"b": base64}`, or `{"tb": base64}` (version 2): a TEXT value whose bytes are not valid UTF-8, stored back as TEXT with the same bytes. Rowid aliases are left out. |

The payload holds this wallet's data only and is built in memory (no temporary file). Backups
written before review M4 also carry `wallet_sqlite`, a base64 online backup of the whole network's
`wallet.sqlite` (every wallet's xpubs and history); it was never read back, readers ignore it, and
it is no longer written.

## 3. Restore

`restore_backup(path, passphrase)`:

1. Read the file (≤ 1 GiB), check magic, version and network.
2. Open every bundle (DEK, records, payload) before anything is stored. Wrong passphrase:
   `backup.wrong_passphrase`; a passphrase slot and no passphrase: `backup.passphrase_required`;
   any authentication failure: `backup.corrupt`. A bundle this vault wrote also opens through
   `vault_wrapped_key`, but only under a `RevealSecret` grant (review DW-E0-03 r3): with no
   passphrase on an unencrypted vault. On an encrypted one, the vault passphrase, and only for a
   bundle whose slot does not take the current one (`vault_key`, or a `vault_passphrase` slot made
   under an earlier passphrase); the passphrase is then checked as the vault's and counts toward
   its throttle. Not where a secret only the device keeps opens the vault (`set_device_bound`): no
   passphrase can be it. Every other bundle opens through its slot alone. Without a passphrase:
   `backup.passphrase_required`.
3. Check that the seed derives `wallet_id` on this network.
4. Store the secret under this vault's DEK and register the wallet (seed-safety order, as
   `import_wallet`), with the payload's name and birth height. A wallet registered with keys
   already: `backup.already_exists`.
5. Insert the `app_rows` (`INSERT OR IGNORE`): a row whose primary key or unique index matches
   an existing row is skipped and the existing row is kept (for `dp_registration_lock`, a restored
   registration whose asset-lock outpoint is already held by a flow adds no second flow; the
   existing flow stays). So labels, address book, receive requests, UTXO locks, wallet settings and
   the wallet's DashPay `dp_*` rows return (§3.1).

Wallet state is rebuilt by the compact-filter scan from the birth height. A restore that fails
after a wallet was registered (its app rows, or a later bundle of the file) removes the wallets it
registered, so a failed restore leaves the vault and the wallet list as they were.

### 3.1 DashPay rows (`dp_*`)

The wallet-scoped DashPay tables of `app.sqlite` (`DASHPAY.md` §3.4: `dp_main_identity`,
`dp_registration`, `dp_contest_watch`, `dp_events`, `dp_payment_lock`, `dp_trust_unverified`,
`dp_prefs`) have a `wallet_id` column, so they travel in `app_rows` with no change to this format.
Rowid aliases (`dp_registration.id`, `dp_events.id`) are renumbered on import, in export order, so event
order and read state survive. `dp_avatar` (the network-wide thumbnail cache index) has no wallet and is
not exported. Restoring an unverified-entity flag (`dp_trust_unverified`) is the conservative choice.
`dp_contact_info` (DP2-04: per contact, the digest of the private details Platform holds) has a
`wallet_id` column but is **not carried**, neither exported nor imported: it is derivable, and a restore
rebuilds it from its first read of the identity's `contactInfo` documents (`m4-dashpay-engine.md` §7
item 42). Carrying it could only make a restored wallet claim `Published` for details Platform no
longer holds.

**Manager decision: `dp_registration` rows ARE restored on another machine**, so a registration whose
asset lock is already funded resumes there and the locked funds are not stranded. The wallet scan
rebuilds the asset-lock records, and the signing key is rederived from the seed, not read from the row.
A row can be behind reality, because automatic backups (§4) are not written on a registration
transition. The registration engine (DP1-02) therefore holds these conditions (`DASHPAY.md` §3.4,
"Registration rows"):

1. no funding of a restored row until SPV has synced and identities have been rediscovered;
2. an existing identity or recovered asset lock is adopted before anything is funded;
3. the outpoint is written when the lock is built, before it is broadcast;
4. an automatic backup runs when the flow reaches `FundingSent`.

An **invitation-funded** row does not resume on another machine: its link is a vault record
(`invitation/<id>`) that a bundle does not carry (§2.1), so the row fails there with a typed error
(`invitation.invalid`) and does not block a new registration. No funds of the user are involved, because
the asset lock is the inviter's.

## 4. Automatic backups (QT-116)

- File: `<network dir>/backups/<wallet id>.YYYY-MM-DD-HH-MM.dwbackup` (UTC), mode 0600; another one of
  the same minute is `<wallet id>.YYYY-MM-DD-HH-MM-<n>.dwbackup`, `<n>` from 2 to 99. Versions up to 1.0.3
  neither list nor rotate nor re-key a file with a number; they never delete it.
- Written when a wallet is added (create, import, restore, keys attached), and for every wallet
  once per session: when it opens, or for an encrypted vault that is locked then, in the background
  after its first unlock. A wallet that finds the vault locked again ends that run, and the next
  unlock starts it over. A phone's biometric unlock ends it too, as it does not bring the key a backup
  is sealed with: the next unlock with the passphrase makes the backups, also one of the open vault. A call that changes the vault's credential (encrypt, recover, passphrase
  change) starts it again, now or at the next unlock: the backups before it are sealed under the
  credential it replaced. Written only if the policy keeps any and the DEK is available (vault
  unlocked or unencrypted); otherwise skipped silently, as dash-qt backs up only what it can. A
  DashPay registration that reaches `FundingSent` also triggers one (§3.1), so the newest backup
  carries its asset-lock outpoint: that one is written also where the minute already has a backup. A user backup that succeeds triggers one for a wallet whose
  latest automatic backup failed, before it returns. None is written while the vault opens with a
  secret only the device keeps (a phone's PIN, biometric or lock,
  `NetworkSession::set_device_bound`): it would open nowhere else. That is asked again once the file's
  bytes are sealed, so a vault that gets such a secret meanwhile leaves none either.
- Every backup, automatic or user, and every Dash Core export is written to a temporary file
  beside its name (`.<tag>.tmp-<pid>-<16 hex digits>`, mode 0600; the tag is the wallet id for an
  automatic backup, `dash-wallet-backup` for a user backup, `dash-wallet-export` for an export,
  so the name stays short whatever the chosen name), synced, and only then given its name by a
  hard link that fails if the name exists, after which the temporary file is removed and, on Unix,
  the folder synced. Where the file system has no hard links (FAT, exFAT) the temporary file is
  renamed with a rename that never replaces a file (`renameat2(RENAME_NOREPLACE)`,
  `renamex_np(RENAME_EXCL)`, `MoveFileExW` without replace); where there is none the write fails.
  A stop mid-write leaves nothing at the name. The write fails if the folder cannot be synced (the
  name is there but not durable: an automatic backup then deletes no older one and keeps its
  failure recorded) or if the temporary file cannot be removed (the error names it).
- An export's temporary file holds keys in the clear, so its path is recorded durably in the app
  database (global settings `compat.export_staging.<file name>`) before it exists, and the record
  cleared once it is gone. At each session's open, a recorded file still there is deleted
  (`Notice{ExportStagingDeleted}` with its path) or, if it cannot be, named
  (`Notice{ExportStagingNotDeleted}`, again at each open until it is deleted); a record of a file
  that is gone, or of no export temporary file, is cleared silently.
- An automatic backup file counts only if it is complete, which is checked without its passphrase
  by reading the body as a stream (its one bundle parsed as restore parses it, every field
  restore needs present and well formed, the sealed ones unopened; reading stops at a second
  bundle): the magic line, a header line of the same version naming just the wallet of the file's
  name and the session's network, then a body that is one whole JSON object (`{"bundles": [...]}`;
  no cut of the file leaves one, and only the final newline may be missing) holding one bundle of
  that wallet and network, of a version this build reads, the file at most 1 GiB. Backups written
  by 0.3.0 meet it. Listing, rotation and the same-minute check count only complete backups.
  All three also skip one whose header doesn't say automatic, a file the user saved.
  Anything but a regular file (a FIFO, a directory; a symlink is followed, and one whose target is
  missing is there, not complete) is not complete and is never opened. A file that cannot be read (other than missing) is not taken for incomplete: at
  this minute's name it fails the backup.
- A complete backup is never written over. One of the same minute counts as this minute's backup, whether
  it was there before or appears while the backup is built, only if it opens as one written now would, by
  what the file says of itself: with the passphrase slot the vault has today, or, with an unencrypted vault,
  with that vault's own key. Without one (the vault was encrypted, its passphrase changed or its vault
  replaced in that minute), where the latest automatic backup failed, and after `FundingSent`, the new one is
  written beside it, under the number after the highest one there: a name that rotation freed is not
  used again in that minute. A failure record is deleted only by a backup written after it.
  A file at a name of this minute that is not a complete backup is renamed
  `<name>.incomplete` (or `<name>.incomplete-<n>`) and the backup is written; if it cannot be
  renamed, the backup fails.
- A backup is read back before it gets its name: one that holds something else is deleted,
  and the backup fails; the next one tries again, at the next start or change at the latest. None is deleted at rotation unless the one just written opens with what opens
  the vault then: a passphrase changed while it was written leaves every older one until the next.
  A written backup, and a failure record deleted, send `EngineEvent::Backups`.
- Files that are not complete backups, and `.incomplete` files, are never deleted. A temporary
  file in the automatic backups folder is deleted at rotation once it is over an hour old and a
  complete backup of its wallet is newer than it; every other is kept, so with `keep` 0 (no
  complete backups left) none is. Temporary files of user backups and exports, in the folder the
  user chose, are never deleted.
- Each automatic backup runs under the wallet lifecycle lock, after checking that the wallet is
  still registered with its keys: none is written for a wallet removed, or a restore rolled back,
  before it. `set_backup_policy` waits for one being written, and deletes no backup.
- Encrypted vault: slot `vault_passphrase`; unencrypted: `vault_key`. A user backup and an
  automatic backup of the same wallet can run at the same time: neither writes anything but its
  own temporary file and the name it links it to.
- The newest `keep` per wallet are kept (`backup_policy`, 0..=10, default 10, dw-appdb setting
  `backup.keep`); lowering `keep` deletes nothing at once: a wallet's oldest go when its next
  automatic backup is written, and with `keep` 0 none is. Newest is by header time, then by number, except that
  the backup just written always ranks first, and one whose header time is later than now
  (written while the clock was ahead) ranks after every other.
- A failure sends `Notice{BackupFailed}` with the wallet id and cause, and records its time in the
  wallet's `local:` settings scope (`backup.auto_failed_at`, never exported); a later automatic
  backup of the wallet that succeeds deletes it, and so do `keep` 0 (in the transaction that writes
  it) and removing the wallet. The time is recorded durably before the backup is written, so a
  stop mid-write (a crash, a kill, a power cut) leaves it for the next start to show; if it cannot
  be recorded the backup does not start, and sends `Notice{BackupFailed}`; while the backup
  is being written it is not listed, nor taken by a user backup for a failed one. A vault locked
  meanwhile puts back the record that was there before.
  `automatic_backup_failures` lists them, skipping a record that is not UTF-8 text.
- Watch-only wallets have no vault records and are not backed up (`backup_wallet` returns
  `NotImplemented{call: "backup_wallet.watch_only"}`).

## 5. Version 1 bundles and limits

Bundles with `"version":1` (written by the M2 build before review H2) are still read: their
records are the vault records as stored (under the source DEK, AAD
`dw-vault/record/v1 ‖ vault_id ‖ network ‖ schema_ver ‖ record_id`), the slot wraps the DEK
itself (`wrapped_dek`; `vault_passphrase` is a copy of slot P, `backup_passphrase` uses AAD
`dw-vault/backup-slot/v1 ‖ …`), there is no `vault_wrapped_key`, and the payload key is derived from
the DEK. They are never written again. Such a file hands out its vault's DEK to whoever knows its
passphrase; delete old ones once a new backup exists. The fixture
`testdata/dwbackup/v1_bundles_wrapped_dek.json` holds such bundles as written (field `wrapped_dek`).

A bundle `version` other than 1 or 2 is refused with `backup.unsupported_version{version}`. The
reader checks it on the raw JSON before parsing the bundle, so a newer bundle whose fields changed
is still reported as a newer version, not as corrupt; a bundle without a `version` is
`backup.corrupt`. (The M2 build from before review H2 reads version 1 only and reports a version 2
bundle as `backup.corrupt`.)

File-supplied Argon2id parameters above m = 4 GiB (4 194 304 KiB), t = 64 or p = 16 are refused
as corrupt before any memory is reserved: the production floor and calibration stay far below
them (256 MiB, t ≤ 24, p = 1), and a crafted file must not make the reader allocate or spin.
