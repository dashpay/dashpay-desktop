# Stores of the 1.0 releases

`src/tests/release_1_0.rs` runs copies of these, and of the stores the release binaries wrote
(`testdata/upgrade/v1.0.*`), through the conversion to upstream's numbering. Fixture data only: the wallets are
public BIP39 vectors on private regtest chains, and the identities, contacts, names and notes are made up.

- `schema.sql`: every schema object of a store a 1.0 release created, in `sqlite_master` order. The four release
  stores have exactly these.
- `extended/`: the v1.0.3-rc.1 release's store with what a release can't make without a Platform network, added
  through the fork's own library (`SqlitePersister::store`, `FileBackedShieldedStore`). In the main wallet: an
  identity with keys, a profile payment and a name, an established contact, a sent and an incoming request, an owned
  and a sold name, a contact whose payment key was replaced, two InstantSend-locked payments, a swept and an abandoned
  transaction, a coin locked in the wallet store, a block's spend, a note tree of five leaves and an unfinished
  shielded spend. In the second wallet (`conv_platform`): asset locks for a registration, a top-up, a Shielded and a
  Platform address funding, each built, broadcast, InstantSend-locked, ChainLocked and consumed, two that a chain scan
  rebuilt, two invitations with their locks, the identity one lock registered with its key and profile, two Platform
  addresses, a token balance and a tracked masternode. The library built and signed each lock's transaction, and its
  wallet manager heard the blocks, payments and InstantSend locks. Two statements are SQL, not the library's: one
  lock's `verified` set to 0, which only a build from before the column left, and one confirmed tip recipient.
- `from-v0.1.0-retired/`, `from-v0.3.0-pending/`: the v0.1.0 and v0.3.0 release stores after two starts, and one
  start, of the 1.0 releases' own upgrade.
- `v1.0.1-killed.sqlite-wal`: the log beside `testdata/upgrade/v1.0.1`'s `wallet.sqlite` after the fork's library
  stored an incoming payment and was not closed, as a killed app leaves it.
- `<store>.loaded.txt`: what the fork's library loads from each store (`src/tests/load_dump.rs`, compiled unchanged
  against it). `<store>.managed.txt`: the coins and asset locks its wallet manager then holds.
- `generator.rs`: how all but the release stores were made. It is a test module of this crate at tag v1.0.2 (its tree
  is the same at v1.0.0, v1.0.1 and v1.0.3-rc.2), added to `src/tests/mod.rs` beside `load_dump.rs`, with `dpp`,
  `dash-sdk`, `dash-spv`, `tokio` and `async-trait` as dev-dependencies and three helpers of `src/adopters.rs` made
  visible to it.
