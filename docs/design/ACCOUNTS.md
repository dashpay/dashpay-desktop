# Accounts under a wallet

A wallet can hold several accounts. They share the wallet's recovery phrase and nothing else: each account has its own
addresses, coins, username, contacts, Platform and Shielded balance, and history. No screen adds two accounts together
or shows one inside the other. A wallet with one account looks as it did before accounts existed.

## 1. What an account is

The wallet itself is its first account. Every further account is a whole wallet of its own in the engine: its own seed,
wallet id, store rows, identity and keys. The wallet libraries don't know of accounts.

They can't give what is needed: key-wallet has an account number for the Core, CoinJoin and DIP-17 paths, but an
identity's path (`m/9'/coin'/5'/0'/type'/identity'/key'`) has none, all accounts would share one wallet id and one
master fingerprint, and one search would bring every account's identity into one wallet.

## 2. Derivation (permanent)

Account number `i` (1 and up; the screens call it "Account i + 1") has the recovery phrase BIP-85 gives:

- `m/83696968'/39'/0'/12'/i'` from the master key of the wallet's stored 64-byte seed: the BIP39 application, English,
  12 words;
- HMAC-SHA512 keyed `bip-entropy-from-k` over the 32-byte child key, its first 16 bytes the phrase's entropy;
- the account's seed is standard BIP39 of that phrase, with no BIP39 passphrase.

Rules:

- **From the seed, not the phrase.** A wallet with a BIP39 passphrase, and one with Dash Core's seed derivation, have
  one rule: the passphrase is part of the seed, so restoring the accounts needs it too.
- **The same on every network**, as the wallet's own seed is. Wallet ids differ by network.
- **Index 0 is never used**: it is the one most likely in use with another BIP-85 tool.
- **At most 20** (`MAX_ACCOUNT_INDEX`). It can be raised, never lowered.

The wallet's phrase, its BIP39 passphrase if it has one, and the account's number are always enough to get the account
back, in this app or with a BIP-85 tool and any wallet that takes a 12-word phrase. (A tool that starts from the phrase
of a wallet with Dash Core's seed derivation and a BIP39 passphrase must derive the seed as Dash Core does.) A found-out
account seed gives neither the wallet's nor another account's; the wallet's phrase gives all.

Who can have accounts: a wallet whose recovery phrase is in the vault, and that is not an account itself. Not a
watch-only or Trezor wallet, nor one from a raw seed.

Rejected: an account number in every path (§1); a BIP39 passphrase per account (collides with the user's own, and Dash
Core cuts it at 256 bytes); a derivation of our own (no other software could open an account); a random phrase per
account (not one backup).

## 3. What is stored

| Where | What |
|---|---|
| vault | the account's phrase, empty passphrase and seed, as any wallet's (no new record kind) |
| `settings_kv`, the account's local scope, `account.of` | `1:<wallet id>:<i>`: version, the wallet, the number |
| `settings_kv`, the account's local scope, `account.hidden` | `1` while the account is only being looked at (§5) |
| `settings_kv`, the wallet's local scope, `account.search` | `1:pending:<n>` while accounts up to `n` are looked for at least, then `1:done:<n>` |

A local scope is never in a backup. **The link is only ever derived, never read from a file:** `account.of` is written
when this device has derived the account's id from the wallet's seed and found them equal, and at no other time. A
backup that says "I am account 1 of that wallet" has nowhere to say it.

**Linking** runs whenever a wallet's seed is stored: an import, a restore, "forgot passphrase", adding an account. The
ids of accounts 1 to 20 are derived for the wallet that came, and for each phrase wallet already there, and compared
with the wallets registered:

- a match gets its `account.of`, so an account restored before its wallet nests once the wallet is there, and one added
  by its own 12 words does too. A hidden account whose own 12 words or backup were just added shows;
- **not** one that the wallet's phrase would not bring back whole: one with accounts of its own, or with a transaction
  from before `ACCOUNTS_FROM` (§4). It stays a wallet of its own, with its own phrase, and its number is taken;
- a match without keys gets them, so the accounts of a wallet that lost its keys to another wallet's recovery can pay
  again once the wallet's phrase is entered.

Otherwise:

- **No row, or the wallet or its phrase isn't here:** the account shows as a wallet of its own, fully usable, and its
  phrase sheet shows its own 12 words.
- **1.0.3 and older** ignore the rows: each account is an ordinary wallet beside its wallet. Nothing is lost. Back in
  1.0.4 they nest again. A hidden account shows there as an empty wallet.

## 4. Adding an account

- **Which number:** the lowest hidden account, which then shows; without one, the lowest number not registered here or
  registered without its keys.
  So an account that was removed comes back at its number, with its history, and the app says that it is back.
- **How far:** at most three past the highest account with **permanent evidence** of use (`ACCOUNT_GAP`), so that a
  restore finds every account. Evidence is what any later restore finds again, whatever happened since: a transaction in
  a ChainLocked block from `ACCOUNTS_FROM` on, an identity, a Shielded note, spent ones included. An unconfirmed payment
  isn't, nor is a Platform balance, which can be spent without a trace we could prove. Beyond it: "Use one of your empty
  accounts first."
- It needs the open vault, as adding a wallet does. The phrase is derived in the vault crate, in memory that is wiped,
  and goes to no screen, log or command answer.
- **It is never taken for new.** Another device may have used the number already: its identity, Platform and Shielded
  balances are looked for as for a restored wallet, and its blocks are scanned from
  - `ACCOUNTS_FROM` on mainnet and testnet, the height at which this feature was made (2,598,000 and 1,621,000);
  - genesis elsewhere;
  - the wallet's creation instead, when this device created it, that is later and the user didn't edit its birth height.
    Never the birth of a restored wallet, which is the user's guess.

  Not always the wallet's birth, as filters aren't kept: a wallet restored without a date would download all of them
  again for each account, gigabytes on a phone. What it gives up: money sent before 2027 to BIP-85 child 1 to 20 of
  this very phrase, made with another tool. A rescan of the account from an earlier block finds it.

## 5. After a restore

A wallet added from its phrase, a Dash Core file with a phrase, or a backup has its accounts looked for; not one made
here, and not an account. One restored before 1.0.4 isn't by itself: it has "Look for accounts".

- Accounts 1 to 3 are added as **hidden** wallets, which sync beside the restored one. Hidden: in no list, no total, no
  automatic backup, not on the startup list. `wallet_infos`, `wallet_load_states` and everything built on them leave
  them out.
- An account counts as **used** with permanent evidence (§4), or a Platform address with a balance or a nonce. It then
  shows at once, and the search goes on to three past it. Empty ones below it stay hidden.
- An account counts as **unused** only when all of these were answered for it in one session: Core scanned to the tip;
  Platform proved that its keys have no identity; a Platform address pass and a Shielded pass that included it ended
  without error.
- When every hidden account is proven unused, they are removed and the search is `done`. Anything else, offline
  included, leaves it `pending`: it goes on at the next start, and the wallet says "Still looking for more accounts".
  Adding the next hidden account, and removing one, need the open vault: a locked one waits for the next unlock.
- **Removing a hidden account** needs no grant, as nobody asked for it: a path of its own, under the lifecycle lock,
  that takes a wallet only while `account.hidden` is set, its id is derived again from its wallet's seed, and nothing of
  it was ever used here (no history, no request or address-book entry, which an older build could have made). What
  fails that shows instead.
- **Once it ends**, the wallet's page says that empty accounts aren't shown and that "Add account" brings them back. A
  payment that arrives later at an account nobody added is found by "Look for accounts again". Each time it looks three
  numbers further than the last search did, so it also reaches one that another tool put money on past the gap.

Two devices with one phrase derive the same accounts. Names stay on each device. A device doesn't hear of an account
made on another one; "Add account" or "Look for accounts again" there brings it, with its history.

## 6. Removing

- **An account:** as a wallet today: its balance named (or that it isn't known yet, never 0), under a `Wipe` grant for
  it. The text says that the wallet's phrase still holds it and that "Add account" brings it back.
- **A wallet with accounts:** one question that names every account with its balance, closed ones too; hidden ones go
  silently. While a search is pending it says that there may be more. Everything that can refuse a removal is checked
  for all of them first. One `Wipe` grant for the wallet covers its accounts: the vault derives each account's id from
  the wallet's seed before it accepts that. Accounts go first, the wallet last, so that a stop in between leaves the
  wallet, and with it the phrase, in place; removing it again goes on.

## 7. Recovery and backups

- **Forgot passphrase, with the phrase:** the new vault keeps the wallet's keys and those of every account of it that
  the old one held, in the same write.
- **`.dwbackup`:** one file per account, as per wallet. Nothing in it, sealed or plain, names another account.
- **Show recovery phrase** in an account shows its wallet's phrase and says that it restores every account of the wallet
  in this app.
- **Backed up** is the wallet's: an account with an `account.of` has the state of its wallet. What is stored for the
  account itself doesn't count; it is written as "pending", so that an older build never takes it for backed up.
- **Other wallets** given the phrase, the DashPay phone apps included, show the first account only. The app says so
  where an account is added.

## 8. Privacy

Two accounts share no address, key, identity or fingerprint. What can still link them:

- **Sending Dash from one to the other.** It is an ordinary payment that anyone can see (unless Shielded). Said once,
  where the recipient is one's own other account.
- **The network.** One device syncs all its wallets over the same peers and Platform nodes, from one IP address. A node
  that answers for two accounts can guess that they belong together, as for two wallets today. The app doesn't promise
  otherwise.
- **Backup files given away.** Every backup names its vault (`vault_id`) in plain, so someone who holds the files of two
  wallets or accounts can tell that one app wrote both. That is so today; the format doesn't change for 1.0.4.
