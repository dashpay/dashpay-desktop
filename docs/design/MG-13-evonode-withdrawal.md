# MG-13: evonode Platform credit withdrawal (engine)

ROADMAP MG-13 (size M, engine, tier T2, engine review Y / UI N, MG desktop owner, DEC-997). Acceptance: "credits are
withdrawn on dashmate". Status: engine side delivered in seven commits on `dw/mg-13-withdrawal` (base desktop main
`d92405e1`, later merged with main `95aa54ec`), then code-review fix round 2 on top; the sheet and pane are MG-10's. Every Platform fact below is read at
PastaPastaPasta/platform `dc0c946307`, the engine's pin when it was written; paths under `packages/` of that checkout.
Main has since pinned `03200c83fc`, a descendant whose delta touches only platform-wallet's SQLite storage, core
bridge, SPV runtime and asset locks: no path cited here (rs-dpp, rs-drive, rs-sdk, platform-wallet's identity and
masternode withdrawal) changed.

Review: the plan went through four rounds (rev1 to rev4), each read by GPT Sol and by Opus-h (DEC-985 R6: the flow
moves funds); rev4 was approved with nits, which were taken as code-review conditions. The code is reviewed again on
the same terms.

MG-00 binds (`MG-00-masternodes-ux.md`):
- D23: with the owner key the destination is fixed to the payout address; with the payout key held, any address. The
  sheet names the key.
- D42: a fixed destination only from a checked payout.
- D44: a persisted unknown-result state; the signed transition, its ID and nonce are stored **before** broadcast, then
  identical rebroadcast only; Done only on proof of that transition or "an equivalent record uniquely attributable to
  it"; Try again only after a rejection on the merits.
- D47: Couldn't confirm; the user's marks, kept apart from proof; late proof.
- The MG-13 follow-up row.

D-numbers here are MG-13's. They follow the plan's decisions one for one: D*n* is the plan's P*n*, which is how the
code's comments and [`mn-engine.md`](../contracts/mn-engine.md) §2.5 cite them ("MG-13 P4"). Other tasks' rows are
cited as "MG-04 D6" and so on.

Out of scope: the sheet and pane (MG-10); `dwcli gov` and `mn` owner commands beyond what T2 needs (MG-08); the
security review of the MG signing paths (MG-12).

| Part | Where |
|---|---|
| Vault signer: key use, single-use scope, `sign_masternode_withdrawal` | `rust/crates/dw-vault/src/withdrawal.rs`, `signer.rs` (`KeyUse::MasternodeWithdrawal`, `SignerScope::MasternodeWithdrawal`) |
| Records, barriers, schema, fault points | `rust/crates/dw-appdb/migrations/V2026111002__mg_withdrawals.sql`, `src/mn_withdrawals.rs`, `src/payout_barriers.rs`, `src/fault.rs` |
| MG-04's barrier write, discard and backfill | `rust/crates/dw-engine/src/masternodes/protx/barriers.rs` |
| Keys, window mirror, candidates, match | `rust/crates/dw-engine/src/masternodes/withdrawal/drive.rs` |
| Rule 5 per read, barrier clearing, the check, quote, waits | `…/withdrawal/check.rs` |
| Platform seam (`MnWithdrawNet`), proved reads, CheckTx classes | `…/withdrawal/net.rs` |
| Withdraw, retry, nonce, hand-off | `…/withdrawal/sign.rs` |
| Recheck, marks, late proof | `…/withdrawal/recheck.rs` |
| Session seams, entry points, runtime (alarms, background recheck) | `…/withdrawal/{mod,session}.rs` (not facade) |
| Facade calls and records | `rust/crates/dw-engine/src/masternodes/{withdrawals,withdrawal_records}.rs` |
| Contract | `docs/contracts/mn-engine.md` §2.5 (Contract-Version 19, after MG-10 EP-a's 18), `m4-dashpay-engine.md` item 86 (grant purpose) |
| dwcli | `rust/bin/dwcli/src/masternodes.rs`: `mn withdraw-quote`, `withdraw`, `withdraw-retry`, `withdrawals`, `recheck-withdrawal`, `mark-withdrawal` |
| Tests | `…/withdrawal/tests.rs`, `tests/facade.rs`; `dw-appdb/src/mn_withdrawals_tests.rs`; `dw-vault/tests/masternode_withdrawal.rs` |

## 1. Facts at the pin

- **F1. The library can't meet D44.** platform-wallet's `masternode_withdraw` (`wallet/masternode_withdrawal.rs`)
  builds, signs, broadcasts and waits in one call. `MasternodeWithdrawalUnconfirmed` carries no transition ID, nonce or
  bytes.
- **F2. The engine has what it needs one layer down.**
  - Public: dpp `IdentityCreditWithdrawalTransition` (v1, optional `output_script`); dash-sdk `IdentityNonceFetcher`
    (proved), `BroadcastStateTransition::broadcast`, `Document::fetch_with_metadata` (proved); platform-wallet's
    `masternode_withdrawal_keys`, which takes the caller's payout script (`masternode_withdrawal.rs:158-201`).
  - Not reachable: the library's `select_owner_withdrawal_key` and `select_transfer_withdrawal_key` (`pub(crate)`,
    `wallet/identity/network/mod.rs:52-54`). They also ignore the disabled flag.
- **F3. Drive decides an owner-key withdrawal's destination at execution.**
  - Up to protocol version 15, with no `output_script` (`rs-drive/…/identity_credit_withdrawal/v0/transformer.rs:84-175`),
    Drive reads the identity's TRANSFER keys in descending order of the key ids' varint **bytes** (`RecentWithdrawalKeys`,
    `rs-drive/src/drive/identity/key/fetch/mod.rs:1006-1017`): 255 comes before 256.
  - It takes the first key; if that key is disabled, the numerically highest non-disabled key among the next 5. It pays
    P2PKH for an ECDSA_HASH160 key and P2SH for a BIP13_SCRIPT_HASH key.
  - From protocol version 16 (dashpay/platform#7294, `fetch_withdrawal_destination_key` 1; not in the pin) it takes the
    non-disabled key with the numerically highest id, and refuses an identity with more than 256 TRANSFER keys,
    disabled ones included.
  - Refusals: no TRANSFER key → `MissingTransferKeyError`; all it looked at disabled → `IdentityPublicKeyIsDisabledError`;
    another key type (checked on the chosen key only) or too many keys → `NoTransferKeyForCoreWithdrawalAvailableError`.
    From version 16 such a refusal in a block costs a fee and uses the nonce.
  - The document id is `generate_document_id_v0(withdrawals, identity, "withdrawal", nonce_be ‖ script)`; the
    document holds `amount`, `coreFeePerByte`, pooling, `outputScript` and a status. Withdrawal documents are never
    deleted (only amount locks are), and keys are disabled, never deleted.
- **F4. Nothing at the pin proves that a withdrawal transition executed.**
  - `wait_for_response` returns `ExecutionNotProved` for withdrawals (`rs-sdk/.../broadcast.rs:43-53`, `:391-404`).
  - The verifier has no withdrawal case (`rs-drive/src/verify/state_transition/
    verify_state_transition_was_executed_with_proof/v0`: `IdentityCreditWithdrawal(_) => false`). The proof covers only
    the identity's balance.
  - DAPI's lookup by hash is the node's own Tenderdash read, and a refusal it reports carries no proof.
- **F5. DP6-02 has the pieces** (`dw-engine/src/platform/withdrawal.rs`): the proved-read seam, Drive's amount rules
  and `document_id`, `takes()` (Drive's nonce rule), `READ_BACK_TRIES`, and the lease, grant and permit plumbing.
  DP6-02 D21: every CheckTx answer is unknown; a withdrawal counts as executed only from the document, and a later
  one signs at the unconfirmed nonce while Drive would take it, so at most one executes.
- **F6. MG-00 D42's payout watch does not exist.** `payout_checked_height` is always `None` (MG-03 D5,
  `masternodes/reads.rs:526`). The raw ProTx watch is MG-03b's.
- **F7. The vault before MG-13.** Owner keys signed only ProUpRegTx payloads the vault hashes itself (`owner.rs`).
  Generic digest signing is `KeyUse::Sign` through `Signer::sign_ecdsa`. Attachable roles: `owner`, `voting`, `payout`
  (`vault/masternode.rs`). dpp is a normal dependency; its `state-transition-signing` feature is dev-only.
- **F8. Drive applies Core's masternode list in the block that moves its core height.** `update_core_info` →
  `update_masternode_list` → `update_masternode_identities/v1` and `update_owner_withdrawal_address/v1` apply payout
  changes, disabling and re-enabling TRANSFER keys. Under v24 multi-payee every TRANSFER key is disabled unless a sole
  P2PKH recipient remains (`reconcile_owner_payout_keys`). A shared masternode has no owner identity
  (`create_owner_identity/v2`). `ResponseMetadata.core_chain_locked_height` is Drive's `last_committed_core_height()`,
  quorum-signed through `StateId`; the engine's own synced header tip is `dw-engine/src/sync.rs`'s `tip_height()`.
- **F9. Desktop storage and locks.** `identity_locks` is keyed by `(wallet, identity)`. `delete_wallet` clears every
  `WALLET_TABLES` table. `protx_ops` keeps a durable `sent_at` marker and never deletes a sent row (MG-04 D6). DP3-04
  rule 5: money never moves on data verified only through the trusted-quorum fallback (`DP3-04-trust-gate.md`, D6).

## 2. Flow in short

`withdrawal_quote` reads the evonode's identity (proved, rule 5), applies D4's check and returns what the wallet holds,
the claimable credits and the destination per key, or `checking{reason}`. A host asks for consent once the destination
is fixed; the grant is that consent. `withdraw_credits` waits (before the grant) for the check, then under the
app-wide identity lock looks once more, checks the open record, reads the nonce, signs through the vault's single-use
scope, writes the record durably, and only then sends the stored bytes. Every later step (the background recheck, an
explicit `recheck_withdrawal`, marks) works from that record and never re-signs its bytes; Try again signs a new
sibling at the same nonce (D15). The facade is `mn-engine.md` §2.5; this file records why it is shaped so.

## D-rows

| # | Decision | Why |
|---|---|---|
| D1 | **Engine-side, no pin move.** The engine builds and signs with dpp, persists, then broadcasts and reads back with dash-sdk (F2), reusing DP6-02's seam and rules (F5). From platform-wallet it uses only `masternode_withdrawal_keys`. | MG-00's MG-13 row asked for an upstream split of `masternode_withdraw`; F2 shows everything it needs is public one layer down, and the pin stays unchanged. |
| D2 | **Keys.** Owner key: a keychain owner key (`m/9'/coin'/3'/2'/i`, derive-and-compare as `masternode_withdrawal_keys` does) or the `owner` key attached to a tracked masternode. Payout key: a wallet-held key, or the attached `payout` key of a tracked evonode. The search starts from Platform's keys, not from the wallet's possibly stale ProRegTx payout: each enabled TRANSFER key of the proved identity as a P2PKH script. The identity's key is chosen by a local selector (`drive.rs`): purpose OWNER or TRANSFER, ECDSA_HASH160, data equal to the key's hash160, **not disabled**. Typed refusals before signing: `masternodes.withdrawal_key_missing` (no usable key, or the matching key is disabled), `withdrawal_shared` (a shared masternode has no owner identity, F8), `withdrawal_no_payout_key` (Drive's window holds no usable TRANSFER key: multi-payee, all disabled, another key type). | F2 keeps the library's selectors out of reach and they ignore the disabled flag. A stale ProRegTx payout is exactly what D42 warns about (F6); Platform's keys are what Drive will use. |
| D3 | **Vault signer.** A dedicated `KeyUse::MasternodeWithdrawal` under `SignerScope::MasternodeWithdrawal`, which carries the grant's `max_credits` and, for the payout key, the approved destination (as a SHA-256 binding, so the scope stays `Copy`). It is reachable only through `VaultSigner::sign_masternode_withdrawal(key, identity_key, transition, pro_tx_hash) -> [u8; 65]`, and it is **single use**: the first signature consumes it, a second call fails before the secret is read. The scope denies every other use: `KeyUse::Sign` (so `Signer::sign_ecdsa` and message signing fail), `OwnerPayload`, votes, public-key export; `allows_attached` admits `owner` and `payout` only for this use. Before reading the secret the vault checks: the transition is V1 and its identity id is the reversed `pro_tx_hash`; an attached key belongs to that masternode; `identity_key` has the key kind's purpose, is ECDSA_HASH160, its data equals the hash160 of the derived or attached key and its id equals `signature_public_key_id`; `user_fee_increase == 0`, `core_fee_per_byte == MIN_CORE_FEE_PER_BYTE`, `pooling == Never`; `amount ≤ max_credits`; owner key: `output_script = None`; payout key: `output_script` equals the approved destination; the signature is empty. It signs sha256d of `StateTransition::signable_bytes()` with its own compact recoverable signer, so it needs no dpp signing feature. | A scope that signed arbitrary digests at an owner or payout path would let coins sent to those addresses be spent by any digest signer (as MG-04 D50 closes for owner payloads). Binding every field the grant's user consented to makes the signature unusable for anything else. Tests: both key kinds refuse arbitrary digests, messages and owner payloads under this scope; each field check refuses a mismatch; a dpp verification round-trip; a second signature under one scope is refused. |
| D4 | **Destination and the D42 check.** For an owner key, Drive pays per F3's window at execution; the quote mirrors that window exactly (`drive.rs`) over the identity read rule 5 checks, by the rule of the protocol version that read was signed under (up to 15 only a script the rules of 15 and 16 both pay, #2729), and reports `fixed{address, platform_height, core_height, header_tip, lag}`, or `checking{reason}` (Withdraw off) unless **(a)** the identity proof's `core_chain_locked_height` is at or above the wallet's **synced header tip**, not its chain-locked height (a peer claiming a higher tip only holds Withdraw off; with SPV unsynced the quote is `checking`); **(b)** no payout-change barrier of the ProTx hash is pending (D16); **(c)** the read passed rule 5 (D12). Reasons, in the order they are tested: `spv_unsynced`, `unverified`, `payout_change_pending`, `payout_change_unconfirmed` (a payout change in a loaded wallet's history, out of a block), `platform_behind`; then, for an owner key only, `unknown_protocol` (Platform runs, or has decided to run, a version without a rule here) or `owner_payout_p2sh` (the latest payout in the loaded wallets' history is P2SH while Drive's window pays P2PKH, dashpay/platform#5840), which blocks owner-key withdrawals and holds the rebroadcast of an open owner-key record. When the loaded wallets' history doesn't show a P2SH payout, the owner destination stays `fixed` with no extra warning or confirmation (known and accepted edge case; see §4). A payout key's default destination is the address of the signing payout key; any valid address of the network may be given instead (D23); (a)–(c) gate the key match too. **Waits happen before consent.** While only (a) fails, the quote returns at once and starts one background waiter per masternode that looks every 20 s for at most 240 s and sends `withdrawal_ready` (mn-engine §6) when (a)–(c) hold; the host enables Confirm only then. `withdraw_credits` and `retry_withdrawal` wait at most 60 s for (a)–(c) outside the identity lock and **before** redeeming the grant (120 s TTL, `DEFAULT_GRANT_TTL_SECS`), in DP6-02's order. Then, under the identity lock and without waiting, they look once more and re-apply (a)–(c) before signing, and the record's insert transaction checks again that no barrier for the ProTx hash appeared. A miss is `withdrawal_destination_checking{reason}` with the grant unspent. | MG-00 D42 asks for a payout watch that does not exist (F6). Drive applies Core's masternode list when its core height moves (F8), so "Platform has seen the synced Core tip" covers every payout change mined in the chain the wallet knows, other devices' included, and barriers (D16) cover the app's own changes not yet mined. The header tip, not the chain-locked height, is the tip a payout change can already sit under. Waiting after consent would outlive the grant. Named residual: a payout change mined after the header tip the last check saw and applied before execution. |
| D5 | **The record** (dw-appdb `mn_withdrawals`, migration `V2026111002`). App-wide, keyed by identity; the wallet is a `created_by` label, and the table is outside `WALLET_TABLES`. A signed row is never deleted (trigger). Columns: id, transition hash, `created_by`, ProTx hash, identity id, key kind; amount, core fee per byte, pooling, expected duffs, nonce, signed bytes; `script` (payout key) or `expected_script` (owner key); `paid_script` and document status; `sent_at`, signed_at, state, state reason; proof (document id, height, block time); for `not_executed`, the heights of the nonce, identity and document reads that decided it (a check constraint requires all three); `floor_height`; last checked; the user's mark, its time and `late_proof_link`. **`floor_height`** is the highest proved Platform height any SPV-verified read used for this record has reached: at signing, the final look's identity read and the nonce read; then every identity, document and nonce read a recheck round uses, whether or not the round decides; and a final record's recheck (`recheck_withdrawal`): a `done` record's document read, raised before its status is stored, so an older read never replaces a newer status, and a `not_executed` record's identity and document re-reads, matching or not, each under the identity lock. Every read used for the record, the final look's identity read included, is at or above the group's floor (else `withdrawal_pending`). It is persisted and only rises (trigger); **only reads with SPV provenance** (`trust::scoped` tally all SPV-`Verified`) **raise it, in every mode**, so an unverified read under `Probe` or `Off` may be used as that mode allows but never raises it; a read answering below it is ignored (retried). A group's floor is the maximum over its records; a raise writes every sibling in one compare-and-set write, and a sibling inserted with a higher floor (a verified Try again) raises the others to it in its insert's transaction. **Write order:** the row is written in one transaction before any network step; `sent_at` is set durably before each hand-off (and only once); a refusal on an attempt that found `sent_at` set is labelled "after an earlier send"; a sibling's insert and the refused record's move to `superseded` are one transaction under the identity lock (D15). | Platform proves no execution (F4), so the record is the only memory of what was signed: D44 needs the bytes and nonce stored before broadcast, and a deleted row would let a later withdrawal sign at another nonce while this one can still execute. A floor stops a node serving older state from undoing a later read; raising it only from SPV-verified reads keeps an unverified read with a large height from locking out honest ones. |
| D6 | **States, nonce groups, the guard.** A **nonce group** is every record of one identity at one nonce; records are decided per group. States: `signed`, `sent`, `refused`, `superseded`, `couldnt_confirm`, `marked_received`, `marked_not_received`, `done`, `sibling_paid`, `not_executed` (`WithdrawalState`). Moves (every one a compare-and-set, and a trigger allows nothing else): new → `signed`; `signed` → `sent` on any broadcast answer or none; `signed`, `sent`, `refused`, `superseded`, `couldnt_confirm` or `marked_*` → `done` when its document matches (D7), and from the same states → `sibling_paid` when another record of its group is `done`; `signed`/`sent` → `refused{reason}` on a non-nonce CheckTx refusal; `refused` → `superseded` when Try again inserts a sibling; `signed`/`sent`/`refused`/`superseded` → `not_executed` when D8's proof holds for **the whole group**; the group's one open record → `couldnt_confirm` after `READ_BACK_TRIES` counted undecidable rounds (D8 (3)); `couldnt_confirm` → `marked_received`/`marked_not_received` (D9); `couldnt_confirm` and `marked_*` → `not_executed` when D8's proof holds later. **Final:** `done`, `sibling_paid`, `not_executed`; nothing leaves a final state. A late document for a record already `not_executed` is impossible by D8's proof; the code treats it as an invariant violation: logged, state kept, alarm raised. **Open** (Withdraw blocked) = `signed`, `sent`, `refused`, `couldnt_confirm`; **undecided** = every non-final state. At most one record per group is open, and nothing moves a non-open record into the open set (`superseded` stays `superseded` until its group is final). **The guard:** an app-wide async lock keyed by identity alone is held from the open-record check through the nonce read, signing and the durable insert; a partial unique index `mn_withdrawals_open` on `(identity_id)` over the open states backs it across processes, so a racing insert fails closed before any network step (`withdrawal_pending`). | One nonce executes once per identity, so what must hold is "at most one record of a group pays". Deciding per group, with superseded and marked records still read, keeps a late proof reconcilable (D47) and keeps the next withdrawal at a nonce that can't double-pay. The index makes two app sessions on one database safe without trusting the lock. |
| D7 | **Proof and refusals.** **Done** = a proved document read, at or above the record's `floor_height`, at id `f(identity, record nonce, script)` for a candidate script, whose amount, `coreFeePerByte` and pooling equal the record's. Candidates: the payout-key record's script; for an owner-key record, every TRANSFER key of a proved identity read at or above `floor_height`, disabled ones included, each mapped as Drive maps it (P2PKH for ECDSA_HASH160, P2SH for BIP13_SCRIPT_HASH, none for other types). The match sets `paid_script` and the document status (QUEUED … COMPLETE, FAILED, EXPIRED; kept current). The hash lookup (F4) only triggers a read; a proved balance drop, an advanced nonce or a snapshot proves nothing alone. **Refused:** any broadcast's (first or re-) CheckTx consensus refusal that is not a nonce error (40204 `InvalidIdentityNonceError`) and not "tx already in cache"; not definitive, so the record stays open and reports the reason. Every other post-signing answer is `sent`. | This is D44's "equivalent record uniquely attributable to it": the nonce executes once per identity, so the document at it is the one withdrawal at that nonce, with exactly this record's effect; any other transition that could have produced it has the same effect and excludes this one. Inside a group amounts tell siblings apart; equal-amount siblings that both match leave the newest `done` and the others `sibling_paid`. A CheckTx answer is one node's, unproved. |
| D8 | **Recheck** (at session start, on demand, then every 60 s while any record is undecided), each undecided group oldest first. (1) **Documents:** read every record's candidates (D7) at or above the group's floor; a match makes that record `done`, its siblings `sibling_paid`, and every marked record of the group gets its `late_proof_link` in the same transaction. The step's SPV-verified identity and document reads raise the floor to the highest of them (D5) before anything is decided. (2) **No match:** read the proved nonce state at H ≥ that floor and raise the floor to H (SPV-verified reads only; so do (ii)'s and (iv)'s). If n is **takeable** (`takes()`), rebroadcast the open record's stored bytes unchanged (never a `superseded` sibling). If n is **above the stored tip**, decide nothing (DP6-02's future-state guard). If n is **at or below the tip and not takeable** (used, or behind the window; permanent, the stored nonce only advances), the whole group is `not_executed` only when all hold: (i) this nonce read at H with n ≤ tip; (ii) the owner-key candidates come from an identity proved at a height ≥ H; (iii) Drive's exact key-to-script mapping; (iv) for every sibling and every candidate there is **no matching document** at a height ≥ H: proved absent, or proved present with other effect fields (an explicit non-match, such as a rival at this nonce and script with another amount). (3) **Undecidable** (a read below the floor or H, a failed read, a read rule 5 does not pass under `Enforce`): the round repeats. A round **counts** toward `READ_BACK_TRIES` only when Platform answered with reads that passed rule 5 and still decided nothing (a read below the floor or H that passed rule 5 counts); a round **lost** to a failed read or to rule 5 does not. After `READ_BACK_TRIES` counted rounds the open record is `couldnt_confirm`, never `not_executed` and never an empty candidate set; after as many lost rounds the pass ends `Unanswered`: it doesn't change the withdrawal's disposition (the record stays in its open state, MG-00 D44's "sent; checking its result"), though verified floor updates may still be stored. (4) **Rule 5 covers the deciding reads:** under `Enforce`, step 1's positive match and (i), (ii), (iv) must pass the gate (D12) or the group stays undecided. No path re-signs stored bytes; `couldnt_confirm` and marked records keep being read. | Keys and documents are never deleted (F3), so candidates read at ≥ H cover every script Drive could have paid, and a document absent or different at ≥ H at a used nonce is proof that this record did not execute. A stale or future read must not decide anything, which is what the floor, the n ≤ tip term and the identity-height term are for. Rebroadcasting identical bytes is the only retry D44 allows. Counting only answered rounds keeps a DAPI outage, or `Enforce` before SPV holds the quorum keys (the session-open recheck), from turning a withdrawal that is about to be proved `done` into `couldnt_confirm` within seconds (MG-00 D47: Couldn't confirm only for reads that stay undecidable). |
| D9 | **User marks** (MG-00 D47). `mark_withdrawal(id, received \| not_received)` works only from `couldnt_confirm` (else `withdrawal_mark_state`). The mark is stored apart from the proof and is never Done. It closes the record for the open set; the group stays undecided and is still read, and D10 keeps the next withdrawal at its nonce. Late proof (D7) after either mark makes the record `done` and links a later record that may also have paid (`late_proof_link`); the finalize that decides the group writes the link of every marked record in it, a marked losing sibling included, in its own transaction. | D47: the user's memory or an amount at an address isn't attributable to the transition, so only proof is Done, and the manual way out must not hide a withdrawal that may still execute. |
| D10 | **Nonce**, stated over groups. It comes from the proved `nonce_state` at a height ≥ every floor of this identity's records, never the SDK cache. **Same nonce:** while any group is undecided and its nonce n is takeable, a new withdrawal (Try again, or after a mark) signs at **n**. **Tip + 1:** only when **every** group's nonce n, final or not, satisfies n ≤ tip and `takes(n)` is false at a nonce read that passed rule 5 under the session's mode (D12). A final group whose nonce is still takeable is an invariant violation: logged, alarmed, refused as `withdrawal_pending`. **Neither** (for example an undecided group whose n is above a stale tip): refused as `withdrawal_pending`. | Signing at the same nonce means at most one of two transitions executes; moving to tip + 1 is safe only once no earlier transition can still land. A stored `done` alone is never trusted to unlock a second nonce while the first can still execute. |
| D11 | **Amount, fee, claimable** come from DP6-02's `Rules::at` at the proved protocol version, its reserve and `expected_duffs` (DP6-02 §1). `claimable = balance − reserve`, in whole duffs. Refusals: `masternodes.withdrawal_amount_out_of_range{min, max}` (DP6-02's `credits.withdrawal_out_of_range` trigger) and `masternodes.withdrawal_amount_insufficient{needed, available}` (its `platform.insufficient_credits` trigger). Under the lock the amount is taken from the final look's proved balance. The quote's balance read is not rule-5-gated (it decides nothing, and the signing path re-reads under the lock). | One set of Platform amount rules for both withdrawal flows. |
| D12 | **Authorization and rule 5.** A `FlowKind::MasternodeWithdraw` and grant purpose (m4 item 86): the grant carries the ProTx hash the user acted on, `max_credits` (amount plus Drive's fee) and, for a payout key, the destination; the vault scope is bound to all three (a withdrawal of another masternode is refused before the secret is read) and consumed by its first signature (D3); the engine refuses a grant for another masternode before redeeming it (`withdraw_target_mismatch`); the lease is charged `amount + reserve` credits. Rule 5 for an identity the library doesn't hold: a new `Subject::MasternodeIdentity` with no `dp_trust_verified` record and no latch shortcut, so provenance is **per read**: a read is verified iff its proof was checked with SPV-held quorum keys, `trust::scoped` around `fetch_with_metadata` (identity, nonce, documents), verified iff the tally is all SPV-`Verified`. The existing `Refetcher` is not used: it drops the proof metadata D4 (a) and the floors need. The same gate applies to **every read that can finalize a record or lead to a signature**: D8's document reads (match, absence, non-match), the identity read for candidates, and every nonce read (the initial signing's, D10's same-nonce and tip + 1 reads). `Enforce`: an unverified read refuses (`withdrawal_unverified`) or leaves the group undecided; `Probe`: DP3-04 §3's single 10 s round; `Off`: passes. A mismatch is an error in every mode. | DP3-04 rule 5: money never moves on data verified only through the fallback. A masternode's identity has no wallet-held trust record, and a nonce read alone can unlock a second withdrawal, so the gate goes on each deciding read. |
| D13 | **Facade** (`mn-engine.md` §2.5; not copied here): `withdrawal_quote`, `withdraw_credits`, `retry_withdrawal`, `withdrawals`, `recheck_withdrawal`, `mark_withdrawal`, in `masternodes/withdrawals.rs` and `withdrawal_records.rs`, with `withdrawal/` behind them (not facade). Codes: `withdrawal_key_missing`, `withdrawal_shared`, `withdrawal_no_payout_key`, `withdrawal_destination_checking{reason}`, `withdrawal_pending`, `withdrawal_unverified`, `withdrawal_retry_state`, `withdrawal_mark_state`, `withdrawal_not_found`, `withdrawal_amount_*`. Where the code departs from the plan's list: `retry_withdrawal` takes `(wallet, pro_tx_hash, id, key, amount, destination, grant)` since D15 lets those change and the keys and the grant are a wallet's, and `pro_tx_hash` is the masternode the user acted on (a record of another is `withdraw_target_mismatch`, before any read, grant or signature; code review r1 Sol M1); record ids are 32 lower-case hex (`invalid_argument` otherwise); `withdrawal_ready` is the established `EngineEvent::Masternodes{network}` through the runtime's coalescer, so dw-app and dw-ffi forward nothing new. dw-app binds nothing (the `NetworkSession::masternodes` exclusion, "deferred (MG-10)"; E0-13 coverage regenerated). dwcli: `mn withdraw-quote | withdraw | withdraw-retry <hash> <id> | withdrawals | recheck-withdrawal | mark-withdrawal`; `withdraw-retry` resolves `<id>` among `<hash>`'s records first (else `withdrawal_not_found`: the facade has no read by id, so another masternode's record reads as none) and builds the quote, the grant and the retry from that one masternode; `withdraw` refuses `--to` with an owner key before the quote, makes no grant while the destination reads `checking` (including `owner_payout_p2sh`), and binds the grant to the credits plus Platform's fee and to the payout script. | The contract states the calls; this row keeps only what the plan left open. `withdrawal/` can't be a facade entry: the contract test parses facade entries as files. |
| D14 | **For MG-10** (recorded, not built here). `refused` and `couldnt_confirm` can't say "Nothing was withdrawn"; `not_executed` can. `sibling_paid` says "Paid by your later attempt" or "by the earlier attempt". Done shows `paid_script` and the document status. The late-proof notice links the later record. The D4 wait shows "Waiting for Platform to catch up with Core (k blocks)". A host reading records after the background recheck re-reads `withdrawals` itself (D8, residuals). | MG-00 D44 and D47 copy depend on which state is a proof of nothing happening. |
| D15 | **Try again.** From `refused`, while n is takeable (else `withdrawal_retry_state`, and D8 decides). `retry_withdrawal` signs a sibling at the record's nonce; amount, key and destination may change, and D2–D4 apply again. Under the identity lock it reads the refused record again (still `refused`, or `withdrawal_retry_state` before the nonce read, so no grant is redeemed for an insert the supersede would refuse), and in **one transaction** it first moves the refused record to `superseded` (an UPDATE), then inserts the sibling (SQLite checks the partial unique index per statement, so the order matters). Both stay in the group and are decided together (D6, D8); at most one pays. | D44: Try again only after a rejection on the merits, and never at a new nonce while the first can still execute. |
| D16 | **Payout-change barriers** (app-wide, dw-appdb `mn_payout_barriers`, outside `WALLET_TABLES`, never deleted with a wallet). When MG-04's `update_registrar` signs a ProUpRegTx that may change the payout (`PayoutChoice`, not `KeepOr::Keep`; or the wallet can't tell because it holds no payout of the masternode), it writes in the same transaction as the op's row the ProTx hash, txid, new payout script, `created_by` and `created_at`. Updates that touch only the operator or voting key write none. On upgrade, the session's open backfills a barrier for every signed `update_registrar` row once, behind a marker, and only while the signed row is still there (checked in the write transaction); a failed backfill leaves `barriers_ready` false, which every quote reads as `payout_change_pending`, and runs again at the next open. **A barrier clears on any of:** *Platform evidence*: a rule-5-passing identity read at or after the barrier in which Drive's window selects a key paying the new script, **only while no older barrier of the masternode is pending** (barriers are taken oldest first; an incomplete backfill counts as one); *confirmed and covered*: the op is `Confirmed{h}` in a readable wallet history with h ≤ the proof's `core_chain_locked_height`; *conflicted*: the op is `Conflicted` (MG-04's abandon, D49); *discarded unsent*: MG-04's `discard_operation` deletes the barrier in the **same transaction** as the unsent row (`WHERE sent_at IS NULL`, MG-04 D6), and if that delete affects no row the barrier stays. **Order rule** (older is the barrier table's insertion order; §4 names where that isn't the operations' order): once an older barrier of the masternode is pending, a later one clears only when confirmed and covered, or conflicted: in an A→B→A change the window still paying A is no evidence for the second change, which may be applied after the first. **Fail closed:** if the creating wallet is deleted or not loaded, the barrier stays until Platform evidence clears it; this is the one path that needs no wallet, and it has no exit when that evidence never comes (§4, LIST row 84). MG-04's code changes only by this write, the discard's delete and the backfill; mn-engine §2.5 notes all three. | D42 for this app: Platform learns of the app's own payout change only after Core mines it and Drive applies it (F8), and the header tip can't see a transaction the wallet signed but nobody mined. Without barriers a withdrawal after "Change payout" could pay the old address, or a discarded change could block Withdraw for good. |

## 3. Tests and gates

- **Scripted Platform** (`withdrawal/tests.rs`): a `World` (identity, used nonces, heights, documents) with per-read
  deviations (unverified, behind, failing, mismatched, claimed heights), scripted CheckTx answers, an honest CheckTx
  through dpp's nonce validation, and Drive's execution with the window as it is at execution. Tests enumerate D6's
  moves and its compare-and-set conflicts (a mark racing a proof, two rechecks), D7's matches and non-matches per
  candidate kind and script mapping (same nonce and script with another amount is a proved non-match), D8's floor,
  n ≤ tip and identity-height terms and an unverified read with a huge height not raising the floor in any mode, D10's
  group rule (tip + 1 only per D10; a final `done` group whose nonce is still takeable refuses it), D4 (header tip
  above the chain-locked height with an outside ProUpRegTx at the tip reads `checking`; the waits; the re-read before
  signing), D12 under each mode on every gated read, and D16's clearing terms (a deleted or unloaded creating wallet,
  conflicted, confirmed and covered, a discard of a `signed` and a `not_sent` row, a refused discard, the backfill).
- **Concurrency and storage** (`dw-appdb/src/mn_withdrawals_tests.rs`, engine): two sessions on one app database racing
  one identity; the unique index alone with the lock mutated away; wallet deletion keeping both tables; the supersede
  and its sibling insert as one transaction.
- **Vault** (`dw-vault/tests/masternode_withdrawal.rs`): D3's list, and a second signature under one scope refused.
- **Fault sweep (required gate; DEC-998 code-review condition).** A fault point (`DW_FAULT=<point>`, debug fault
  builds) at every durable write and network step: dw-appdb's `mn_withdraw.{insert, sent_at, state, finalize,
  not_executed, supersede, mark, floor, note}` and `mn_barrier.{write, clear, discard, backfill}`, the engine's
  `mn_withdraw.{broadcast, rebroadcast, sign, read_documents, read_nonce, read_proof}`, each with a before and an after
  stage. After each fault the restart asserts: no transition at another nonce while an earlier group is undecided and
  its nonce takeable or above the tip; stored bytes unchanged; no `done` without a matching proved document; no
  `not_executed` without D8's four conditions; no barrier lost, and none left without its row after a discard. They are
  checked right after the restart and after every later step, not only after the settling rechecks; and the scripted
  Platform records each send with Drive's nonce state and the groups undecided then, so no bytes at a nonce m went out
  while a group n < m was undecided and its nonce taken.
- **Mutation (required gate, commit 4).** 42 mutants in a reflink copy, **42 of 42 killed**: the vault's binds, key use
  and single use; D7's match fields, candidate set and script mapping; D8's floor, n ≤ tip term, identity-height term
  and group scope; D6's open set, index, lock key and compare-and-set; D4 (a) against the header tip, and (b); D16's
  clearing terms and fail-closed; D10's group rule and its uniform term; rule 5's subject and each gated read. Four
  survived the first run (D7's owner match and script match, the candidate set's expected script, the nonce floor);
  tests were added and all four were killed in the second.
- **Housekeeping:** contract markers re-blessed (mn-engine v18, m4 v40, the appdb schema; at the merge with main,
  m4 v63 with the grant as item 86 and the migration renumbered `V2026111002`, after main's newest), fmt, clippy
  `-D warnings`, `cargo check --workspace --all-targets` per commit, the dw-* suites, dwcli's, Swift T0 (569 tests).
  Fix round 3: mn-engine v21 (a final record's recheck raises the floor; the retry's two `id` refusals).
  Fix round 2: mn-engine v20 (`withdraw_target_mismatch`, the retry's `pro_tx_hash`), m4 v64 (item 86's
  `pro_tx_hash`).
  Follow-merge of main after MG-10 EP-a (mn-engine v18): MG-13's mn-engine versions renumbered 18-20 -> 19-21.
- **T2 (DEC-1000)** runs on the owner's own dashmate `local` network. Its steps, each asserting the reason the engine
  reports at each stage on the real SDK path: (1) an owner-key withdrawal → `done` on the proved document, then the
  document reaches COMPLETE and Core receives the asset unlock at `paid_script`; (2) a payout change through MG-04
  (barrier pending → mined → Platform applied), then a payout-key withdrawal to a chosen address; (3) a ProUpRegTx
  made outside the app: `checking{platform_behind}` until Platform's core height reaches the header tip; (4) a crash
  after the insert (`DW_FAULT=mn_withdraw.after_insert`): the recheck rebroadcasts identical bytes → `done`; (5) a rival
  transition at the record's nonce executes first → `not_executed`, and the next withdrawal signs at tip + 1; (6) the
  signing key disabled, a rebroadcast refused → `refused`, Try again → one `done`, one `sibling_paid`; (7) a second
  wallet gets `withdrawal_pending`, and deleting the first keeps the record; (8) the nonce advanced past the window
  over an unsent record → `not_executed`.

## 4. Residuals

- **Known and accepted edge case — unseen P2SH payout (D4, dashpay/platform#5840):** `owner_payout_p2sh` checks only
  the loaded wallets' ProTx history (the masternode's `ProRegTx` and decoded `ProUpRegTx` payout changes). If a
  tracked evonode was registered or had its payout changed to a P2SH address outside the loaded wallets' history (or in
  a payload this version doesn't decode) while Drive's window still pays P2PKH, DashPay Desktop cannot tell that the
  registered payout is P2SH and, by explicit owner decision, does not warn or block merely because the payout address
  is unknown. Withdrawing such an evonode with the owner key would cause Platform to send the rewards to a different,
  unspendable P2PKH address built from the P2SH 20-byte hash. Known P2SH payouts remain blocked end-to-end.
- A protocol version above the ones the app knows that starts between signing and execution, when no answer or node
  status the final check read named it (#2729): the version of the next epoch is not provable.
- The first block of protocol version 16 brings the identities' TRANSFER keys in line with Core's list
  (dashpay/platform#7265). A withdrawal signed just before it can pay the payout Core has registered instead of the
  one shown, as any payout change between the final check and execution can.
- A payout change mined after the header tip the final check saw, and applied before execution (D4). MG-00 D42's raw
  ProTx watch (F6, MG-03b) would also close it.
- dw-app and UI binding and copy are MG-10's (D14); dw-app forwards no new call or event.
- rs-sdk has no raw-bytes rebroadcast at the pin: stored bytes are decoded, checked to re-encode to themselves, then
  broadcast (`withdrawal/net.rs`, `broadcast`). Bytes that don't round-trip are not sent, and the answer is unknown.
- A barrier's `created_at` is local wall-clock seconds, compared with Platform's block time (`check.rs`, the Platform
  evidence term): clock skew between the device and Platform moves when that term can clear a barrier.
- Platform evidence for clearing a barrier is "passed rule 5 under the session's mode", so `Probe` and `Off` accept an
  identity read that wasn't SPV-verified.
- The background recheck emits no event: a host re-reads `withdrawals`. Invariant alarms (a final group whose nonce is
  still takeable, a late document for a `not_executed` record) are logged and kept on the runtime, with no facade read
  yet (MG-10).
- The quote's balance read is not rule-5-gated: it decides nothing, and signing re-reads the identity under the lock.
- `couldnt_confirm` after `READ_BACK_TRIES` counted undecidable rounds is a retry state, not a verdict: the group
  stays undecided and is read again on every recheck.
- Rounds lost to failed or unverified reads never reach `couldnt_confirm` (D8 (3)): under `Enforce` with SPV never
  holding the quorum keys, or with DAPI unreachable, an open record stays `sent` (Withdraw blocked) for as long as that
  lasts, and each pass ends `Unanswered`, which doesn't change the withdrawal's disposition; verified floor updates may
  still be stored. The counter is per pass, not persisted.
- A step-1 document read below the floor that passed rule 5 ends its round as counted, before the nonce read (D8 (3)):
  `READ_BACK_TRIES` such rounds make `couldnt_confirm` while Drive may still take the nonce. It is safe: a mark keeps
  the next withdrawal at n (D10), and the record is read again on every recheck.
- A barrier can block an evonode's withdrawals for good (D16's fail-closed path has no exit; LIST row 84 is the
  follow-up). A payout change signed in the app writes barrier B (new script S2). Then its transaction is conflicted,
  or replaced by a ProUpRegTx made outside the app, or the backfill wrote B for a change long since settled and the
  payout moved on; and the creating wallet is deleted before any quote cleared B (re-adding the seed gives the same
  wallet id, but its `masternode_ops` rows went with the deletion, so the operation reads as unknown). Drive's window
  never pays S2, so B never clears, and under D16's order rule no later barrier of that masternode clears on Platform
  evidence either. An escape (a barrier whose transaction SPV sees conflicted, or whose script Platform stopped paying
  after a read covering a later ProTx change, or a logged user override that fails closed) is not built here.
- D16's order rule takes barriers in the table's insertion order. If the backfill fails at one open and succeeds at a
  later one, a payout change signed in between gets the older row id, and the backfilled barriers of operations older
  than it come after it. The live barrier can then clear on Platform evidence while an older backfilled one is
  pending: the A→B→A case the rule closes, though the masternode stays held by that pending barrier. It needs a
  failed backfill and a ProUpRegTx from before the upgrade that never settled. Ordering by when each operation was
  signed is the fix; it is not built here.
- The engine's check of the grant's ProTx hash before redeeming it (D12) reads the grant; a grant that read can't
  name (unknown, expired, or keyless while the vault is mixing-only) goes on and may be spent before the vault
  refuses it. The vault's signer still refuses another masternode's withdrawal before reading the secret.
