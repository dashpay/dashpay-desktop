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
| `settings_kv`, the account's local scope, `account.used` | `1`: it had evidence of use (§4) when it was closed |
| `settings_kv`, the wallet's local scope, `account.birth_edited` | `1`: the user changed its birth height (§4) |

A local scope is never in a backup. **The link is only made by "Add account"**, with the id this device just derived from
the wallet's seed, and it is stored before the account is in the list: a stop in between leaves no account that looks
like a wallet of its own.

An account entered by its own 12 words, or restored from a backup of its own, stays a wallet of its own: its own phrase,
its own backup status, its number taken. Nothing links it to the wallet it derives from, as nobody checked that the
wallet's phrase brings all of it back: its history may not be read yet, it may have older payments, accounts of its own, or
a number that a restore doesn't reach. Removing it and "Add account" nests it.

When a wallet's phrase is entered again, or it is restored, its accounts that are here without their keys get them back. One
that fails, as a closed one does, keeps none of the others from theirs. "Forgot passphrase" with the wallet's phrase keeps
the keys of the accounts that have a row, and of no other wallet.

Otherwise:

- **No row, or the wallet or its phrase isn't here:** the account shows as a wallet of its own, fully usable, its phrase
  sheet shows its own 12 words, and it stays when that wallet is removed.
- **Keys that no list names:** the vault can hold an account's keys without the account in the list, after a wallet store
  was lost or an addition that was stopped. Opened again (`unlisted.rs`) it comes back at its own number, whatever §4
  would say of it, as its keys are here already, and under its wallet, which is opened first if it isn't in the list
  either. Without a row, or without its wallet's phrase, it comes back as a wallet of its own, scanned from the start.
- **1.0.3 and older** ignore the rows: each account is an ordinary wallet beside its wallet. Nothing is lost. Back in
  1.0.4 they nest again.

## 4. Adding an account

- **Which number:** the lowest one that isn't here, or whose account lost its keys. So an account that was removed comes
  back at its number, with its history.
- **How far:** at most three past the highest account with **permanent evidence** of use (`ACCOUNT_GAP`), so that
  adding them one by one after a restore reaches every account. Evidence is only what a restore's own sync finds again,
  whatever happened since:
  - a payment in a ChainLocked block from `ACCOUNTS_FROM` on, to one of the first 1,000 receive or change addresses: the
    restore scans those blocks for those addresses. One that only a raised lookahead or a Dash Core file reached is none;
  - an identity at an index the restore's search reaches from 0 (`takeover.rs`, `restorable`), one taken over included:
    it gets the key of slot 0 that the search asks for. Platform keeps the lookup by a key's hash also once the key is
    disabled.

  It is counted from number 1 up and stops at the first gap of three: what is used past it, as by a wallet entered by its
  own words, a restore would not get to.

  Nothing else is: an unconfirmed payment can vanish, a Platform balance can be spent without a trace we could prove, and
  that a restore's first pass marks a Shielded note that was spent before it isn't shown.
- **What the refusal says:** that none of the last three has a confirmed payment or a username yet, only when each was
  read up to now (Core to the network's tip, and no identity). Otherwise, offline included, that they aren't synced yet.
  Never that they are empty: one can hold a Shielded or Platform balance. It is only a text: nothing is removed, hidden or
  taken for unused on that account.
- **Gaps:** the next account always takes the lowest number that isn't here. A number that a removal left is filled
  first, whatever was used after it, so a gap never keeps a later account out of reach; and two empty accounts don't
  keep the used one after them out of reach.
- It needs the open vault, as adding a wallet does. The phrase is derived in the vault crate, in memory that is wiped,
  and goes to no screen, log or command answer.
- **It is never taken for new.** Another device may have used the number already: its identity, Platform and Shielded
  balances are looked for as for a restored wallet, and its blocks are scanned from
  - `ACCOUNTS_FROM` on mainnet and testnet, the height at which this feature was made (2,598,000 and 1,621,000);
  - genesis elsewhere;
  - the wallet's creation instead, when this device created it, that is later and the user didn't edit its birth
    height. "Created here" includes a phrase generated here and then added (`account_birth`, `made_here`). Such a
    phrase could have been used elsewhere between the two; the wallet's own scan has the same limit, and a rescan
    finds it. Never the birth of a restored wallet, which is the user's guess, and never the time the account is
    added.

  Not always the wallet's birth, as filters aren't kept: a wallet restored without a date would download all of them
  again for each account, gigabytes on a phone. What it gives up: money sent before 2027 to BIP-85 child 1 to 20 of
  this very phrase, made with another tool. A rescan of the account from an earlier block finds it.

## 5. After a restore

The restored wallet is there; its further accounts don't come back by themselves. "Add account" brings them back one by
one, in their order, each with its balance and history once it has synced. Names don't come back: they aren't in the
phrase. The app says so on the last screen of a restore, in Settings ▸ Wallets under a restored wallet without accounts,
and where an account is added to a restored wallet, before the press. It never calls an account new.

The limit of §4 makes that complete: no account was ever added more than three past the last one with permanent evidence
of use, and a restore finds the same evidence. An empty account in between says nothing about the ones after it.

**Not yet: looking by itself.** The next three numbers could sync unseen beside a restored wallet, and show when they
are found used. That needs, for each of them and in the same session, proof that Core scanned to the network's tip, that
Platform knows no identity of its keys, and that a whole Platform address pass and a whole Shielded pass included it.
Today's stored markers don't say that: some are from an earlier session, and an address proven absent is listed like a
used one. It would also make every restored wallet sync three more wallets, for people who never had accounts as well.

Two devices with one phrase derive the same accounts. Names stay on each device. A device doesn't hear of an account
made on another one; "Add account" there brings it, with its history.

## 6. Removing

- **An account:** as a wallet today: its balance named (or that it isn't known yet, never 0), under a `Wipe` grant for
  it. The text says that the wallet's phrase still holds it and that "Add account" brings it back.
- **A wallet with accounts:** one question that names every account with its balance. The caller hands over the accounts
  it named, and the engine refuses (`AccountsChanged`), before anything changes, unless they are exactly the ones it
  finds under the lifecycle lock: nobody's keys go unnamed, not by a screen that doesn't know accounts, nor an account
  that appeared while the question was open. An account whose addition was stopped after its keys were stored isn't in the
  list; it counts as well (`AccountUnfinished`, with its number), as does one whose addition failed while its keys
  couldn't be taken out of the vault again. "Add account" ends the addition, and a caller that
  names it has it removed with the rest. Everything else that can refuse a removal is checked for all of them next,
  a hold on the wallet itself included, once no Shielded call of any of them runs: one under way is waited for, and a
  grant that runs out meanwhile refuses the removal. One `Wipe` grant for the wallet covers its accounts: the vault derives each
  account's id from the wallet's seed before it accepts that. Accounts go first, the wallet last, so that a stop in
  between leaves the wallet, and with it the phrase, in place; removing it again goes on. What the app keeps of an
  account (WalletConnect sessions, the backup record) goes with each one that is gone, also when the rest failed.
- **Delete All** removes a wallet after its accounts, whatever their order in the list. It stops at a wallet with an
  unfinished account.

## 7. Recovery and backups

- **Forgot passphrase, with the phrase:** the new vault keeps the wallet's keys and those of every account added to it
  that the old one held, in the same write. A row is enough, also one this version doesn't read:
  the phrase shows whose account it is. The rows are read under the vault's own lock, so an account that is being added
  isn't missed. While they can't be read, a wallet with the keys of accounts here is refused and the old vault stays; one
  without needs no rows.
- **`.dwbackup`:** one file per account, as per wallet. Nothing in it, sealed or plain, names another account.
- **Show recovery phrase** in an account shows its wallet's phrase and says that it restores every account of the wallet
  in this app.
- **Backed up** is an account when its wallet is, or when its own 12 words were checked, which restore it too. Never the
  other way round: its words say nothing about the wallet. Nothing is stored for the account when it is added, which an
  older build reads as not backed up.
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
