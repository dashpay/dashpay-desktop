# DP6-02 Platform P2PQKH addresses at protocol 16

Status: design for the 1.1 Platform 5.2 lane

Issue: [dashpay/dashpay-desktop#3282](https://github.com/dashpay/dashpay-desktop/issues/3282)

## Decision

Protocol version 15 keeps the current P2PKH receive address. Protocol version 16 uses stored P2PQKH addresses. The decision uses a version proved by Platform after the SDK refresh, never the SDK's starting value. A wallet never falls back to a P2PKH address on protocol 16.

Existing P2PKH credits remain spendable. P2PQKH credits are shown only after a proof has spoken for the address. They remain outside movable credit, Max and withdrawal plans until the app's journalled P2PQKH signer path is complete.

## Derivation boundary

The current library pin has these public calls.

- `PlatformAddressWallet::p2pqkh_receive_address`, `p2pqkh_addresses`, `p2pqkh_balance` and `refresh_p2pqkh_addresses(addresses)` operate on stored addresses.
- `PlatformAddressSyncManager::discover_p2pqkh_addresses` requires a `P2pqkhSeedResolver`. Its discovery loop calls `derive_p2pqkh_addresses(seed, key_type)`.
- `rs-sdk::derive_p2pqkh_address_key` and `derive_p2pqkh_address_keys` take the raw 64-byte seed.

The pin has no public function that derives a P2PQKH address from a vault-held key without returning the seed, and no discovery entry point that consumes a host-supplied public address batch. The required upstream-neutral API is a vault-side call such as `platform_addresses(wallet, token, account, range)` that returns only address index, hash and optional public key. It is wallet-bound to the existing `IdentityScan` grant, bounded to at most 200 addresses, and erases all private material before returning. Discovery then consumes public address batches while network search and balance sync stay able to run locked.

`ScanKey::seed()` remains the identity discovery path and gets no new caller. P2PQKH spending uses a separate payment lease and a vault-contained signer.

## Stored search state

The library's V025 table stores derived P2PQKH addresses and their proven state. The desktop adds a search state per wallet and key branch.

- `NotStarted` means the wallet has not completed a post-upgrade or restore search.
- `Searching` records the next derivation range and the sync cursor. A restart resumes from that range.
- `GapSatisfied` records the last used index and a complete empty gap. It is the only state that claims the search is complete.
- `NeedsUnlock` means the stored address set needs another public derivation batch. Balance remains visible with an incomplete marker. Receive asks the user to unlock.

At the first prompt-free unlock after upgrade or restore, derive public addresses in batches. Repeat only when fewer than the gap limit plus a reserve remain unused. A locked or mixing-only wallet uses every stored address and can continue searching the network. It never derives a new address, shows a plain zero, or hands out a used address.

The lock epoch is checked before and after each bounded vault batch. A lock during derivation returns `Locked` and stores either no batch or one complete batch. No library search owns a raw seed after this API returns.

## Balance and Activity

The library's unified sync pass presents P2PKH and stored P2PQKH addresses together and stores their rows and cursor in one changeset. The engine merges P2PKH rows with P2PQKH records whose `funds` is `Some`.

`funds = None` is omitted from the displayed snapshot. A baseline flag `includes_p2pqkh` suppresses only the first-read P2PQKH rows after an old wallet gains the new address book. P2PKH rises and falls in that same read retain their normal Activity rows. A P2PQKH address absent from a snapshot remains held like an old baseline address until a proof resolves it.

A restart after a library persistence failure or an app baseline write failure reads the persisted rows and cursor, then reconciles once. Tests cover both failure boundaries, an old baseline with existing P2PQKH credits, a later rise, and a first proof arriving after the flag flips.

## Funding and receive safety

Add-from-Core selects the protocol-appropriate receive address before creating or reserving an asset lock. Finish and Recover refuse before a payout that would target an address type protocol 16 no longer credits. Profile publication refuses a legacy Platform payment field before paying a fee. The receive PR remains last in the order after refusals, derivation/storage/search, balance/activity and spending.

## Timing estimate

The pin has no phone-class benchmark for P2PQKH derivation. The design therefore budgets 100 addresses as one bounded batch with a visible progress state and a 10-second UI operation budget. The estimate is based on the library's existing discovery pass limit, the 200-address API bound, and synchronous post-quantum key derivation. A release benchmark must measure 100 and 200 addresses on the slowest supported phone-class CPU before enabling a larger batch. Network search time is excluded because it is asynchronous and can continue while locked.
