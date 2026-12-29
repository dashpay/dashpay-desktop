# E0-10b: the layered quorum provider (`platform/trust.rs`)

Status: design notes for ROADMAP row E0-10b (DASHPAY §2.2 rules 1–4 and 6). It shipped in the degraded mode of §2.2
(DEC-168), since E0-10a failed R7 at platform's pin. Since 2026-12-12 sessions open in `Enforcing` with no trusted
fallback at all (owner's ruling): the pin carries chain anchoring (#1200, fixing #1117) and #1150, and the re-run
measurements are in `docs/research/dashpay/trust-spike.md` §9.

Counterpart (ROADMAP §0, second-agent review): iOS builds its SDK with `TrustedHttpContextProvider`
(`rs-sdk-ffi/src/sdk.rs`, `dash_sdk_create_trusted`) or a host callback provider (`rs-sdk-ffi/src/context_provider.rs`,
`CallbackContextProvider`). Neither consults SPV. The SPV lookup is platform-wallet's
`SpvRuntime::get_quorum_public_key_with_status` (platform#5366, on the fork pin), which E0-10b is the first to call.

## 1. Where it sits

The SDK calls `ContextProvider::get_quorum_public_key(type, hash, core_chain_locked_height)` synchronously from a
tokio worker, once per proof it verifies, for reads and for the result proofs of writes. An `Err` makes the proof
fail verification (`drive_proof_verifier::Error::ContextProviderError`). The fetch is never accepted unproven.

```
SdkBuilder::with_context_provider(SharedContext)
  SharedContext ── quorum keys ──▶ TrustProvider (trust.rs)
                │                    ├─ SpvQuorums: SpvRuntime::get_quorum_public_key_with_status (+ cache)
                │                    ├─ TrustedQuorums: LazyTrustedContext (context.rs; trusted-only and degraded only)
                │                    ├─ Provenance (E0-06): fallback latch, dp_trust_verified
                │                    └─ masternode sync flag (SessionHub progress)
                └─ contracts, token configs, activation height ──▶ LocalContextResolver, a constant (rule 6)
```

The SDK is built before the wallet manager, so `SpvRuntime` and `Provenance` are attached right after the manager
exists (`TrustProvider::attach`). A lookup before that serves no fallback: the latch cannot be set yet, so it fails
closed.

## 2. Modes

| Mode | When | Quorum key source | `QuorumSource` |
|---|---|---|---|
| `Enforcing` | **default** (strict mode, 2026-12-12) | SPV `Verified` only; the trusted service is never asked | `Spv` |
| `Degraded` | DEC-168's 1.0 default; tests only now | the trusted service; when SPV holds the quorum, its key is compared, and a mismatch refuses. A `Verified` SPV key is served when the service is unreachable | `Trusted` |
| trusted-only toggle | developer setting `trust.trusted_only` (global, app.sqlite; read when a session opens, applied at once to the session that sets it) | the trusted service only; SPV is not consulted | `Trusted` |

The toggle wins over the mode. It exists to compare behaviour with iOS and to work around a broken SPV state during
development. It is not offered as a user setting.

## 3. One lookup

`SpvQuorums::lookup` answers one of: `Verified(key)`, `Held(key, status)` (any other status), `Absent` (not found,
or SPV not started). The status mapping, from the E0-10c doc (§5 step 4, §5.1):

| dash-spv status | Treated as | Why |
|---|---|---|
| `Verified` | `Verified` | the only status where dash-spv checked the commitment against the members it derives (§5 step 4) |
| `Skipped(MissedList)` | `Held` | transient during initial sync; #1150 makes the first quorum after a start `Verified` on arrival |
| `Skipped(NotMarkedForVerification)` | `Held` | a quorum that rotated out before the client's start height (§5.1). Errs strict: never `Verified` without verification |
| `Unknown` | `Held` | not verified yet |
| `Invalid` | refusal | the lookup never returns it (platform-wallet skips invalid entries); if it ever does, SPV has judged the quorum invalid |

A `Held` key is compared with the trusted key (rule 4 does not depend on the status), but it never counts as
SPV-verified. So a lying peer can make Platform reads refuse (availability), and can never make data count as
verified.

**Degraded** (tests only):

1. `t` = trusted key (may fail: offline, DNS).
2. `Verified(k)`: if `t` is known and `t != k`, refuse (mismatch). Otherwise serve `k`, SPV-verified.
3. `Held(k, _)`: `t` is required; `k != t` refuses; otherwise serve `t` behind the latch, unverified.
4. `Absent`: `t` is required; serve `t` behind the latch, unverified.

**Enforcing** (default): the trusted service is never consulted, before masternode sync or after it.

1. `Verified(k)`: serve `k`.
2. Anything else while SPV runs (rule 3, before masternode sync too): wait up to `unknown_quorum_wait` (default 2
   minutes), polling SPV once a second for `Verified`; serve it if it comes, otherwise fail closed. A quorum that
   failed closed fails at once for `FAILED_CLOSED_FOR` (30 s), so the SDK's retries on other DAPI nodes (which cite
   the same quorum) do not each wait another 2 minutes. Each waiting lookup polls on its own; a poll is a local
   storage read. A wait ends early when SPV stops, or when SPV's run loop has ended on its own
   (`SpvRuntime::is_running` false at two polls in a row; one reading can fall on a start or stop holding the
   client), or, as unavailable, when SPV's synced list has reached the proof's height and still lacks the quorum
   (what a lookup made then is told at once, below).
3. Anything else while SPV does not run: fail at once. The DashPay bring-up runs before SPV starts (DASHPAY §3.2), so
   its reads fail there; the supervisor runs it again at masternode sync for each wallet it left unanswered
   (`bringup.rs` `supervise`), and until then `dashpay_startup` reports an unanswered outcome as
   `WaitingForNetwork`, so the banner, Sync progress and Tools ▸ Information say what DashPay waits for rather than
   that the look failed.

Since nothing is compared in this mode, rule 4 (mismatch) cannot fire in it: a compromised trusted service can no
longer be detected by the app, which no longer depends on it for keys. `QuorumSource::TrustedFallback` is no longer
reported; it stays in the bindings.

Every SPV lookup is bounded (5 s, or what is left of the rule-3 wait); one that takes longer counts as `Absent`.

In every mode a proof citing a quorum type other than the network's Platform type is refused before either source is
asked: SPV verifies the other LLMQ types too, and a smaller share of masternodes signs for some of them (LLMQ_50_60).
A strict refusal (not verified, SPV not running, the wait ended) is `ContextProviderError::QuorumSourceUnavailable`:
the SDK bans no node for it and does not count it as retryable, but its retry loop briefly steps over it to ask
another node, which may cite a quorum SPV holds (`rs-sdk` `sync.rs` `attempt_has_quorum_source_failure`); it maps
to `platform.context_unavailable`. A refusal that is the node's fault stays `InvalidQuorum`, which the SDK retries on
another node and bans: `Invalid` and a mismatch. After masternode sync, a quorum SPV does not hold at all although its
synced list reaches the proof's height is refused at once as unavailable, not waited for: an evonode behind the chain
or on another one cites one (the stale evonodes of `docs/research/dashpay/trust-spike.md` §2; the re-run in §9 met one
8 434 blocks behind on mainnet), and waiting would not help. It is not blamed on the node: dash-spv at our pin also
misses a quorum mined between the masternode lists it kept (rust-dashcore#1557, fixed upstream after our pin; #1558
would type the coverage), so the engine cannot tell an honest node from a stale one there. Stopping SPV or closing
the session clears the running flag before draining, so a waiting lookup ends instead of holding the drain.

**Trusted-only**: serve `t` behind the latch, unverified.

"Masternode sync" is the headers and masternode phases of `SyncTracker` both done (`Synced`, or `WaitForEvents` with
the target reached), fed by `SessionHub::on_progress`. Headers too: after time offline the masternode phase can report
done against a stale tip. It counts for one SPV run: starting or stopping SPV clears it (the sync tracker's
readings reset at a start too), so after a restart in the session (Repair's reset, Change peers) writes wait and the
supervisor's post-sync rerun waits for the new run's sync.

**Behind the latch** means `Provenance::fallback_in_use()` returned `Ok` first: the latch is committed and a full WAL
checkpoint made it power-loss durable (DEC-135, DEC-139, DEC-143). On `Err` (a writer holds app.sqlite, a reader
keeps the checkpoint from completing, no provenance attached yet) the lookup fails: the trusted key is not served.
The latch is blocking SQLite work, done under `block_in_place` on the multi-thread engine runtime.

**Cache (rule 1).** `Verified` SPV keys are cached by `(type, hash)`; the key of a mined quorum commitment does not
change, and a cached key is not re-checked within the session. Misses drive the async SPV lookup from the synchronous
`ContextProvider` call (`block_in_place` on the engine's multi-thread runtime, a thread of its own otherwise). The
cache holds at most 256 entries and is cleared when full. Nothing else is cached, except the failed-closed window
above.

**Lifetimes.** The provider holds SPV and provenance weakly: SPV's event handlers reach it through the session hub,
so strong handles would form a cycle that keeps a closed session's storage claimed. Once the session closed, lookups
see SPV as `Absent` and the latch as unavailable, so nothing unverified is served.

**Mismatch (rule 4).** The lookup fails with `ContextProviderError::InvalidQuorum` carrying a fixed marker.
`PlatformError::from(dash_sdk::Error)` maps it to `platform.trust_mismatch` (directly, or wrapped in
`Error::Proof(ContextProviderError)`), and the engine emits `Notice{PlatformTrustMismatch}` once per quorum hash per
session (an engine-side notice code: the frozen bindings do not carry it yet). Other quorum-key failures inside a
proof map to `platform.context_unavailable`, not `proof_invalid`: the proof was not judged.

## 4. Positive provenance: `record_verified`

A fetch counts as SPV-verified when every quorum key its proofs used was `Verified` by SPV (and matched the trusted
key where both were consulted), and it used at least one. The provider cannot see which entity a proof is for, so the
engine runs a fetch it wants to record inside `trust::scoped(fut)`, a tokio task-local that each lookup updates.
A lookup outside a scope (platform-wallet's own sync loops), or in a task the SDK spawned, updates nothing, so a scope
can only ever under-count verification: it fails closed. A nested scope's lookups also count in the enclosing scope.

Errors platform-wallet turns into strings lose the mismatch code: such a refusal surfaces as the library's error,
still a refusal. The mismatch marker is a fixed prefix of `InvalidQuorum` text that only this provider produces.

**Content binding (DEC-183).** A record verifies the content it was written for. `dp_trust_verified.digest` (dw-appdb
migration `trust_digest`) holds the encoding version (`v2:`) and the hex SHA-256 of the entity's canonical bytes
(`reverify::Canon`: a domain tag, the encoding version and the kind, then each field; byte strings length-prefixed, integers u64 LE, options
tagged; identity keys in their platform serialization). Readers (`recovery::summaries` through each identity's
`entities`, DP2-01's contacts model) compute the digest of what the library holds now, and `Provenance::is_unverified`
counts the record only when the digests are equal. So an entity the library replaced after it verified, from any
source, reads as unverified, and a replacement served only through the fallback never reads as verified; the
re-fetch verifies new content and its record replaces the old one. Rows written before the column existed have no
digest and verify nothing. An `IdentitySummary` counts its identity, its profile and the names it shows
(`shown_names`): a contested or pending name it hides does not make it unverified (Opus-high M2). Nothing clears records on change: the comparison is the whole mechanism. A change to the
encoding takes the next version, and records of the old one read as unverified until re-verified. Identity keys are
encoded by dpp (bincode), so a dpp release that changes that layout has the same effect.

A `dpns_label` record is keyed by the homograph-normalized label, and its digest binds the spelling shown and the
owner (`Held::label(spelling, owner)`; Sol r1 R1). It says "this spelling is this identity's name": `Alice` and
`Al1ce` share a key but not a digest, so a spelling the library put in place after verification, or one shown for
another owner, reads as unverified. The re-fetch compares the spelling with the proof-verified domain document's
`label`, and the owner with its `records.identity`. The encoding is `v2` since this change: every `v1` record reads
as unverified until re-verified. Records are per network because app.sqlite lives in the network's directory
(`Engine::network_dir`); a test opens a testnet and a mainnet session on one data root to keep that true.

What a record means: this exact content verified at some time, not that it is current. Content that verified once
and comes back later (a rollback served through the fallback) reads as verified again; DEC-183 accepts that. The
identity's balance is outside provenance (`identity` covers the identity and its keys). Known limit: platform-wallet
stores a sent request without the `autoAcceptProof` its document carries, and does not re-ingest it, so a request
sent from a QR with auto-accept never verifies (fails closed); an upstream fix belongs to platform-wallet (issue draft:
`docs/research/dashpay/platform-wallet-sent-auto-accept-proof.md`).

## 5. Re-fetching unverified entities after sync

Builds before E0-10b served every proof with the trusted service's quorum keys and never set the latch. Under the
strict default no lookup sets it, so a new install is never latched and nothing it fetches reads unverified; an
install that ran the degraded mode keeps its latch, and this task converges it. The
`trust_digest` migration therefore sets it when the database already holds wallets, so their data starts unverified
and this task re-fetches it (Opus-high M1). A fresh database is left alone; the first fallback use latches it.

Once the latch is set and masternode sync completes, a session task re-fetches what the read models show as
unverified (the kinds with consumers today):

| Kind | Fetch | Recorded when |
|---|---|---|
| `identity` | `Identity::fetch` | it verified and its public keys equal the library's |
| `profile` | the DashPay `profile` document of the identity (an owned identity's, or a contact's from the library's `contact_profiles` cache) | it verified and the fields shown equal the library's |
| `dpns_label` | the DPNS `domain` document of the label (an owned identity's names, or a contact's shown label) | it verified, its `label` is the spelling shown and its `records.identity` is the identity holding it, or the contact it is shown for |
| `contact_request` | the DashPay `contactRequest` documents from sender to recipient (`ownerIdUserId` index), the one with the held `$createdAt` | it verified and every field the library holds is equal (as `parse_contact_request_doc` reads it) |

A verified fetch that differs from what the library holds records nothing: the library's own sync replaces the data,
and the next run records it. The task runs at the sync transition and then every 10 minutes while the session is open
(a run with nothing unverified is a read of the library). It enters the session only to read the library and to
record, not across the network fetches, and stops when the session closes. Records are written under the wallet
manager's read lock, and only for entities the library still holds unchanged and unverified at that point. Under the
same lock the run then counts what is still unverified from the library; a write can replace another copy's record
under one key, so the count of writes does not say how much is left.

The DPNS re-fetch queries the `domain` document (`normalizedParentDomainName = "dash"`, `normalizedLabel = label`) and
takes `records.identity`, as the SDK's `resolve_dpns_name` does, without re-normalizing the already normalized label.

A `contact_request` record is keyed `sender:recipient:$createdAt` (Base58 ids, milliseconds;
`provenance::contact_request_key`, m4 §5), the key DP2-01's contacts read model checks. The task covers the sent,
received and established requests the library holds.

Contacts (DP2-01): the task also re-fetches each contact's cached profile (a confirmed-absent one shows nothing and
needs no record) and each contact label the contacts read model shows. platform-wallet keeps no contact names, so the
read model reports each label it shows, and for which contact, with `Provenance::show_label` (in memory; `None`
withdraws it); the re-fetch verifies it with that contact as the owner. DP2-01 builds the same entities with
`Held::Profile { id, shown: ShownProfile::of(..) }` and `Held::label(spelling, owner)`. A contact's identity
has no record class: the library holds no keys for a contact, so there is no content to digest. The verified
`contact_request` digest already binds the key indices and the encrypted xpub its channel uses, and its proof
establishes the sender's ownership. Two copies of one record key with different content (two wallets' caches of one
contact's profile) are each re-fetched; at most the one Platform holds verifies. `payment` records are left to DP3-04's gate, which re-fetches
through the same `scoped`.

In strict mode every fetch that succeeds used SPV-verified keys, so a re-fetch of unchanged content records; one
whose quorum SPV has not verified yet fails, records nothing, and is tried again at the next run.

## 6. Writes (rule 2)

In `Enforcing` (the default), writes must wait for masternode sync. In the degraded mode they proceeded (rule 5 was
suspended).
`TrustProvider::writes_wait()` answers that. DP3-04 holds the registration and top-up fundings on it
(`docs/design/DP3-04-trust-gate.md`). The other write flows (profile and name writes, a funded registration's later
steps) are not held on it: the proved reads each makes before it broadcasts wait for SPV as every read does (§3), and a
read that does not verify in time refuses the write as `platform.context_unavailable` before anything is sent. A
dedicated hold for them is a follow-up. A gate at the provider would come too late: the state transition is already
broadcast when its result proof is verified.

## 7. Status

`DashPay::sync_status` is filled from what exists: the bring-up status, the contact-crypto queue, the loops, and
`quorum_source` (§2). `last_pass` stays `None` until a sync-pass report exists. `NetworkSession::quorum_source()` reads
the same value without a wallet.

## 8. Tests (T0, with fake SPV and trusted sources over a real app.sqlite)

| Rule | Test |
|---|---|
| 1 | a `Verified` SPV key is served and cached (one SPV call for two lookups) |
| 2 | Enforcing, before sync with SPV not running: refused at once, the trusted service never called, no latch; with SPV running: waits for the verified key, or fails closed, and ends when SPV stops |
| 2 | after sync the trusted service is never called |
| default | a release-profile provider in the default mode serves no trusted key before SPV runs, while it syncs, after sync or once it stopped, with the toggle stored on; a new install's session is never latched, after a reopen too |
| §5 | a latched install converges: the re-fetch records nothing while SPV holds the quorum unverified, then records it once SPV verifies |
| §3.2 | the bring-up left unanswered before SPV runs reads `WaitingForNetwork`, and masternode sync runs it again, once |
| §3.2 per run | a stop and start of SPV in the session (Repair's reset) reopens the window: the second run's bring-up reads `WaitingForNetwork`, and the second run's sync runs it again and finds the identity; a rerun that left the identity scan incomplete behind `PartialAccountsPending` runs again |
| rule 6 | a default session makes no request to the quorum service (a counting fixture: at open, with SPV running, after it stopped) and reports no `platformContextUnavailable`; the developer toggle does reach it |
| 3 run loop | a wait ends once SPV's run loop has ended (two readings), not on one reading |
| sync per run | masternode sync counts for one SPV run; `wait_synced` (`platform_status`) fails at once without SPV, waits for the run's sync, ends at its bound or when SPV stops |
| 3 | after sync an unknown quorum waits, then fails closed; a retry within the window fails at once; a key that turns `Verified` during the wait is served; the same on a runtime worker |
| 4 | a mismatch refuses in both modes, maps to `platform.trust_mismatch`, and emits one notice per quorum |
| 4 | a forged trusted key with SPV holding the real one refuses every lookup, so every DashPay read refuses |
| latch | a held writer, and a checkpoint a reader blocks, refuse the fallback (nothing served) |
| status map | `Skipped(*)` and `Unknown` count as held (compared, never verified); `Invalid` refuses |
| degraded | SPV `Verified` + equal: served and verified; trusted unreachable + SPV `Verified`: served |
| toggle | trusted-only never consults SPV and reports `Trusted` |
| §4 | a scope records only when every lookup was SPV-verified; no lookup records nothing; nested scopes add up |
| §5 | the post-sync re-fetch records equal, verified entities and skips differing ones |
| §5 | a record needs the entity unchanged at write time; profile documents parse as the library caches them |
| DEC-183 | a replaced entity reads as unverified; a fallback-sourced replacement never verifies; the re-fetch re-verifies new content; every shown field is in the digest; pre-digest rows (migration test) verify nothing |
| §5 | a verified, equal contact request records under DP2-01's key; a differing or absent one records nothing; `contactRequest` documents parse as the library reads them |
| §5 contacts | a contact's cached profile and a shown contact label are re-fetched; a contact profile replaced after verification is unverified until its new content records; a label shown for another owner, or withdrawn, is not verified (`recovery_tests`) |
| §4 labels (Sol r1 R1) | a label record binds its spelling and its owner: a spelling mismatch fails the first re-fetch; a spelling replaced after verification, or during the network wait, and another owner read unverified; Sol's `reviewer_dpns_spelling_replacement_must_be_unverified` |
| §4 encoding | field boundaries, option tags and key order (Sol r1's probe); `v2` |
| §5 (Sol r1 R2) | the record step counts only writes that reached app.sqlite: with it locked, 0 and the entity stays unverified |
| §5 (Sol r2 R3) | what is left after a record step is counted from the library under its lock: two verified revisions of one contact's profile both write, one stays unverified, and the step reports it |
| §5 (Sol r2 N1) | the DPNS `domain` parser returns the document's `label` and `records.identity` (not `normalizedLabel` or `$ownerId`); a missing or malformed field reads as nothing |
| §5 (Opus-high M1) | a database at the `trust_digest` migration with wallets is latched, an empty or fresh one is not (migration test); Opus's Probe B: data from a pre-E0-10b build reads unverified after the upgrade and the re-fetch walks it |
| §4 (Opus-high M2) | Opus's Probe A: a hidden contested name with no record leaves its identity verified; the re-fetch still walks it |
| §5 (Opus-high N1) | SPV progress reaches the provider through the session hub: the masternode phase alone does not mark sync, headers and masternodes done do, and the re-fetch task wakes |
| §5 (Opus-high N2) | the walk covers exactly the sent, incoming and both established requests the library holds |
| networks | a testnet session's record is invisible to a mainnet session on the same data root, and after a reopen |
| lifetimes | after close nothing unverified is served; a closed session reopens (`session_lifecycle`) |
| §7 | `sync_status().quorum_source` per mode |
