# DP1-09: DashPay username registration wizard, progress and resume (Tauri)

ROADMAP DP1-09 on the Tauri renderer: [DASHPAY](DASHPAY.md) F2 ("wizard → progress that can be closed; persisted
state machine; 'Funds locked — finishing' rows; Tools ▸ Repair 'Finish transfers'"), F4 ("inline rule checklist,
live availability, contested chip and explainer"), and §4's `RegistrationViewModel` ("name → contested confirmation →
funding → review → progress → done; resume"; IA: "The registration wizard can be closed while it runs; Home and the
chip then show its progress"). Acceptance: register a username from the UI; close the app mid-flow and resume.

The engine is merged: DP1-02's state machine and calls (m4 §2.2), DP1-03's names (§2.3), DP1-06's credits, DP1-04's
contest watch, BL-153's `status`. dw-app already exposes every call (E0-13). This task adds **no engine change and no
dw-app command**: it binds the registration and name calls into the renderer's `Backend`, builds the wizard on the
Join DashPay page (replacing DP1-08's placeholder, D7 there), and gives Tools ▸ Repair its "Finish transfers". Copy
follows the mobile wallets (Android `strings-dashpay.xml` at v11.9.1, iOS as DP1-08 cites it), adapted (D-rows).

| Part | Where |
|---|---|
| View model (pure TypeScript): the name field, the confirm step, the progress and result screens, their copy | `apps/desktop/src/dashpay/registration.ts` |
| The wizard's flow state (step, label, quote, draft; one per wallet, kept across navigation) | `apps/desktop/src/dashpay/wizard.ts` |
| Their tests, by parity ID (IOS-066, IOS-067, IOS-134, IOS-139; AND-024) | `src/dashpay/registration.test.ts`, `src/dashpay/wizard.test.ts` |
| Queries (`check_username`, `name_availability` debounced 400 ms, `registrations`, quote per label) | `src/dashpay/queries.ts` (additive) |
| The wizard's screens | `src/screens/dashpay/Registration.tsx`; `JoinDashPay.tsx` mounts it |
| Repair's Finish transfers | `src/tools/repair.ts`, `src/screens/tools/Repair.tsx` (additive) |
| Shared files (additive): `Backend` and its Tauri binding, the events table (D14), the fixture's handlers, a registration run and scenarios | `api/{backend,tauri,events}.ts`, `fixture/{handlers,dashpay,scenarios,index}.ts`, `fixture/registration.ts` |
| Playwright (flows, resume across a relaunch, axe; light and dark; Chromium and WebKit) | `e2e/registration.spec.ts`; baselines in `e2e/visual.spec.ts` |
| Real app on testnet (GL): wallet E created in the app, funded from A, registers, closed mid-flow, relaunched | `e2e-tauri/registration.ts`, `scripts/e2e-tauri-registration.sh` |

## Receiving a username from another wallet

Create username stays the default. On Join, **Advanced → Create an identity without a username**
opens the normal funding and approval steps for a first, seed-derived identity. An explicit
`identityOnly` request requires an empty label, no temporary name or profile, and wallet funding.
It omits the name budget and all DPNS writes. The persisted empty label takes the existing
identity-only completion path on resume, including after an interrupted payment. Once the
identity is recorded, Continue only finishes the local row and needs no spending grant.

After confirmation, show the raw identity ID and QR, not a payment address or a username link.
The old wallet transfers the name on the same network; no keys, profile, contacts or funds move.
Check for transferred usernames here or in My Profile, even while ownership is unresolved.
Only confirmed absence enables choosing a username. A failed ownership lookup asks the user
to retry rather than reporting an empty result. The normal owned-name selection picks
the first name when there is no preferred name. Choosing a new username later uses the same identity.

### With a private key of the old identity (#2095)

A user who kept a raw key but not the old wallet moves the username from here: **Use a private key**, under the
identity ID on the ready screen and under the usernames in My profile (a phone's Usernames sheet), with or without a
username already. The sheet takes one key (WIF or hex), finds its identity on Platform by the key's hash, lists the
usernames that identity owns, and signs the DPNS transfer to this wallet's identity with that key.

- **One use, never stored.** Importing identity keys was considered in #2095 and declined: identity keys here are
  derived from the phrase for each signature, so kept ones would need vault storage and a second signing path, and the
  phrase would not restore them.
- **Only the name moves.** The old identity keeps its balance, contacts and profile, and pays the fee. The sheet says so
  before the key is asked for and again before the move.
- **Only a wallet with its keys.** A watch-only wallet, or one recovered without its phrase, couldn't manage a username
  that arrived, so it gets no offer and the engine refuses it.
- **No PIN step.** The wallet signs and spends nothing; the pasted key is the authority. The engine takes only an
  identity of this wallet as the recipient.
- **Which key.** Platform takes a username transfer from a High or Critical authentication key. The Master key, a
  transfer key, a disabled or expired one, and one bound to another contract are each refused before anything is signed.
- **A lost answer** is settled by a proved read of the owner, so trying again never moves a name twice.

### With the Master key, from a wallet without an identity

A user whose usernames sit on an identity made in another app (Dash Evo Tool) had to find Advanced, pay for an identity
without a username, then move each username with a High or Critical key. Join DashPay now offers **Already have a
username?** on the page itself, and so does the empty list in Settings ▸ Advanced ▸ Identities. One sheet takes the
identity's Master key, shows its usernames, balance and highest fee, and **Bring it here** makes it this wallet's.

- **The identity moves, not its contents.** One `IdentityUpdate`, signed with the pasted key, adds this wallet's six keys
  and disables every key it had. The usernames, balance, profile, tokens and ID stay with the identity, so there is
  nothing to transfer one by one and no state between "all there" and "all here". The considered alternative, a new
  identity that gets the names and then the credits, takes one paid step for each name and one for the balance, needs
  two other keys (a Master key signs no name or credit transfer), can stop halfway, and can't pay for the new identity
  on mainnet, where registration from Platform funds is off.
- **The identity pays**, so a wallet without any Dash can do it. The sheet shows the most it
  can cost, about 0.0044 DASH (`takeover_metered_bound`, credit_costs.rs). On testnet it cost 0.0010 to 0.0012 DASH
  (2026-12-30, `tests/testnet_takeover.rs`).
- **The other app loses it.** The sheet says so before the move. A key that Platform once saw can't be added again, so an
  identity taken from a wallet of this app never comes back to that wallet (`LeftWallet`).
- **Contacts can't be paid from here.** Their requests stay on Platform, so the list shows them, but they point at the
  old, now disabled keys, and friends go on paying addresses of the old wallet's phrase. An identity with contact
  requests gets a warning to keep that phrase. A new request from the friend makes the contact usable.
- **Only without an identity.** A wallet that has one keeps "Use a private key" above.
- **PIN step, one use, lost answer:** the wallet's keys sign for themselves, so it asks for the PIN or passphrase as any
  Platform write does; the pasted key is never stored; trying again after a lost answer first reads whether the identity
  is here already, and the next start searches for it (`look_again`).

## The engine's states (inventory)

`RegistrationStatus` (m4 §2.2, §3) gives each row's `phase`, `waiting`, `failure`, `fundsCommitted`, `holdsKey`,
`running` (D26), `nameFailure` and `contestEndsAt`. The engine drives a row only while a run holds it: a run starts with
`start_registration` or `resume_registration`, keeps its lease through the network, proof and sync waits, and parks
(ends) only at a step that needs authority it lacks. **Nothing resumes a row at session open or unlock** (P2b's
catch-up is not built; m4 §2.2 "On E0-04.P2b"). A row no run drives reports a wait derived from the row and the world:
`Unlock` while the vault lacks its full key, else `Authorize` ("Confirm to finish"; `registration_flow.rs`
`authority_wait`), `Sync`/`Startup` while the funding hold lasts, `ChainLock` for a lock without its proof,
`FundingUnknown`/`NeedsFinish` for the repair cases. The wizard's screens map them:

| # | Row (input) | Screen | Primary action | Secondary |
|---|---|---|---|---|
| R1 | `running` (D26), any wait but `authorize`, `unlock` and the repair ones; or idle and held for `sync`/`startup` (once the hold lifts it reads `authorize`/`unlock`: R2/R3) | Progress: step 1–3 (DP1-08 D4) + its wait line | "Let me know when it's done" (Home) | — |
| R2 | `waiting: authorize` (a revoked lease, a passphrase change), or `!running` and `chainLock`/`network` (after a relaunch: `chainLock` until a run records the proof; D21, D26) | Progress + "Paused. Confirm to finish creating @x." | Continue (grant, then `resume_registration`) | — |
| R3 | `waiting: unlock` | Progress + "Unlock the wallet to finish creating @x." | Unlock (mixing only: the unlock sheet; locked: the lock screen covers it) | — |
| R4 | `waiting: fundingUnknown` | Progress + "The payment may have been sent" + the recovery copy (D9) | Open Repair | — |
| R5 | `waiting: needsFinish` | Progress + "Funds locked — finishing" + the recovery copy | Finish transfers (D10) | Open Repair |
| R6 | `failure`, retryable | Paused + the failure's reason (DP1-08 D5 `failureText`) + the recovery copy when `fundsCommitted` | Continue (grant, `resume_registration`) | Choose another username (only while `!fundsCommitted`, D7) |
| R7 | `failure`, not retryable, `!fundsCommitted` (before funding, `funding_cancelled`, `funded_elsewhere`) | "Registration failed" + the reason | Choose another username (discards the row, D7) | — |
| R8 | `failure`, not retryable, `fundsCommitted` (`broadcast_unknown` and kin) | "Registration stopped" + the recovery copy | Open Repair | Choose another username (D27) |
| R9 | `done`, `nameFailure` null, not contested | The welcome (PRODUCT #4): "Welcome to DashPay, @x" + "Your username is ready. Friends can now find you and pay you by name." + What's next: Add a photo and name (My Profile with Edit Profile open), Find friends (Contacts ▸ Add contact on Search), Share my username (Add contact's My QR in a sheet); focus starts on the title | Go to wallet (Home) | — |
| R10 | `done` with `nameFailure` (the identity exists, the name step refused for good) | "Your identity is ready, but @x could not be registered" + the code's reason | Choose another username (credits path, D6) | — |
| R11 | `contested` / status `contestPending` | "Voting for your username has begun" + "Results on <date>" or "We will notify you…" | Done (Home, where the card shows the vote; an added name returns to where it started, #1701) | What is username voting? |
| R12 | the row is gone (discarded elsewhere) or unreadable | the Join page as the status says | — | — |

## Screens

All on the Join DashPay page (route `joinDashPay`, `page-joinDashPay`). The two choosing steps carry a header line
"Step n of 2 · title" (`registration-step`, after UX-SPEC C29's wizard header, without its segmented bar for two
steps); the progress and result screens have none. Width `formMaxWidth` (640).

1. **Choose** (`registration-name`): title "Choose your Dash username" (Android `choose_your_username`); the field
   (`registration-name-field`, `autocapitalize=off`, `spellcheck=false`, max 23 characters typed); the rule checklist
   from `check_username` (each rule a row with a pass / fail mark: "Between 3 and 23 characters", "Letters, numbers
   and hyphens only", "Must start and end with a letter or number", "No two hyphens in a row"); under it the
   availability line from `name_availability` (400 ms debounce, latest wins: "Checking…", "Username available",
   "Username taken", "This username has already been requested, but you can request it too…", "This username is
   blocked", "Could not check availability. You can still continue."). A contested label that can be
   chosen says instead, in the same line, "Needs a vote (2 weeks). Fee: about 0.25 DASH." (the engine's quote for the
   way it is paid; no price while it is read or when an invitation pays), after "Someone else asked for this username."
   where that holds; the ⓘ beside it is "What is username voting?" (DP1-08's sheet). Continue follows D3, but a vote
   takes new contenders only at its start (`joinable`): once it is closed or over, the line is "The vote on this
   username is closed. Choose another one."; while it could not be read, "The vote on this username couldn't be
   checked. Try again." with a "Try again" button. In both, Continue is there but disabled, and nothing is said of the vote or its fee. The
   identity's own open vote reads "The network is now voting on @x." instead, without a fee, and Continue is disabled
   too: there is nothing to ask for again; an instant username is typed as the name itself. The answer depends on the
   time, so it is read again each time a step shows the name, when the vote should close (from the vote's end), and when
   Continue is pressed for a name that needs a vote: Continue waits for that answer, and nothing moves meanwhile. A name
   read again keeps its last answer on screen until the new one is in. A name nobody new gets (its vote closed, taken
   or blocked) stays so through a read that fails, and when the page or the wallet's lock is left and come back to
   (kept in memory by network, wallet and name): the newest question that got a readable answer decides, and a refused
   start counts as one, once.
2. **Confirm** (`registration-confirm`): the username, the total from `registration_quote` for that label (D2), "From"
   and the balance that pays, and for a contested label one highlighted line, never behind the ⓘ: "Goes to a vote for
   {duration}. If someone else gets it or it's blocked, the payment isn't returned." (on a phone it comes before the
   total, so the action bar does not cover it at 360x640 and up in any language; {duration} is the
   vote period for a name nobody asked for yet, else the open contest's time left, `voteLeft`; when that is not known,
   "This username goes to a vote." stands in its place here, on step 1 and, in the voting card's words, on the offer). From the DashPay balance or an invitation it is "the voting
   fee isn't returned": the vote's fund is spent whatever the result, but nothing else was paid for an identity. The
   price and network fee, what stays in the DashPay balance, what returns to Shielded, and "A username can't be
   changed once it's registered." are behind Details (an ⓘ in a window, a row on a phone). The rows keep their place
   while the quote is read. A shortfall line when the quote's total exceeds the wallet's balance (D5);
   Back and "Confirm & pay". Confirm asks for the grant the quote names (`platformOp{maxDuffs, maxCredits}`) through
   U-05's `GrantModel` (the passphrase sheet when needed), then `start_registration`.
3. **Progress** (`registration-progress`, `data-phase`, `data-waiting`): "Creating your username" + "Your username @x is
   being created on the Dash network. It may take some time." (Android `creating_your_username_message`), the three
   steps with the current one marked (`(1/3) Processing payment`, `(2/3) Creating identity`, `(3/3) Registering
   username`), the wait line, and "You can close this page or the app: the registration goes on, and Home shows its
   progress." with "Let me know when it's done" (Home). R2–R8 add their lines and actions.
4. **Result**: R9 (`registration-done`), R10 (`registration-name-failed`), R11 (`registration-voting`), R7/R8
   (`registration-failed`).

The **credits path** (D6): a `ready` identity without a username (S17 "Choose a username") opens step 1 then a
confirm that quotes `grant_request(registerName{label})` ("Paid from your identity's credits: N credits") and calls
`register_name`; its result is R9 or R11.

## Resume rules

- **The engine's rows are the truth.** The Join page opens on the progress screen whenever the status is
  `registering{draft}`, for that draft's row, whatever the wizard's own state says; on a relaunch the wizard's state is
  empty and the row alone decides (R1–R8). Home's card and the chip (DP1-08) read the same row through the same
  `homeCard`/`chipState`; the wizard reuses `stepOf`, `failureText` and the step copy (D11).
- **No second asset lock.** The wizard never calls `start_registration` while the status is `registering`, while a
  registrations read lists an open row, or twice for one Confirm (the button is held while the call runs, and the
  model refuses a second start; D8). A row that waits is moved on with `resume_registration(draft, grant)` only; the
  engine's ledger refuses a second funding anyway (`registration.in_progress`), which the wizard maps to the progress
  screen of the draft it names.
- **After a relaunch** no run drives the row. The engine reports what it lacks first (`idle_wait`): `chainLock` while
  its lock has no recorded proof, then `Authorize` (or `Unlock`). Either way, with no run driving it (`running` false), the row waits
  for Continue (D21, D26), with the passphrase when "Require authentication for every payment" is on or the vault is not
  fully unlocked (D12). The engine then runs the keyless waits and the signing steps under one grant.
- **Before Confirm** nothing is spent or written: closing the app on step 1 or 2 drops the typed name, and a relaunch
  starts at the Join page (D13).
- **Done** shows once, in the session that watched the row end: after a relaunch the Join page says "You have joined
  DashPay as @x." (DP1-08 J5) or shows the voting card.

## Bindings

| Call | Used for |
|---|---|
| `check_username(label)` (sync, offline) | the checklist; no wallet needed |
| `name_availability(wallet, label)` | the availability line, debounced 400 ms, latest wins; `["dashpay","availability",w,label]` |
| `registration_quote(wallet, request)` | the confirm step's cost and grant, per label (`["dashpay","quote",w,label]`); DP1-08's fixed-label quote stays for the Join page |
| `start_registration(wallet, request, grant)` | Confirm & pay |
| `start_registration_past_unknown_funding(wallet, request, grant, past)` | after the wedge copy (m4 §2.2 "In progress"), D9 |
| `registrations(wallet)` | the progress screen's row (DP1-08's query key) |
| `resume_registration(wallet, draft, grant)` | Continue (R2, R6) |
| `discard_registration(wallet, draft)` | Choose another username on an unfunded failed row (R6, R7) |
| `finish_asset_locks(wallet, grant)` | R5 and Tools ▸ Repair "Finish transfers" (D10) |
| `grant_request(wallet, identity, registerName{label})`, `register_name(wallet, identity, label, grant)` | the credits path (D6) |
| `authorize` (through `GrantModel`) | every grant |

Re-reads: every `Platform` signal re-reads `["dashpay", …]` (DP1-08); a `leaseChanged` of a `registration` lease also
re-reads the registrations (D14).

## D-rows

| # | Decision | Why |
|---|---|---|
| D1 | The wizard lives on the Join DashPay page, not in a sheet. | DASHPAY IA: it "can be closed while it runs"; the chip and the card already lead to the Join page (DP1-08 D12), so the progress is one route for Home, the chip and the wizard. A sheet would close with navigation. |
| D2 | The cost is shown in Dash only. | The renderer has no exchange-rate source (no fiat anywhere in the app yet); the brief's "fiat if available". It comes with the price feed when one lands. |
| D3 | Continue is allowed when availability says `available`, `contestOpen` (another identity requested it: "This username has already been requested, but you can request it too and let the network vote to decide if you can have it", Android) or `unknown` (Platform did not answer: "Could not check availability…"); never on `invalid`, `taken` or `locked`. The confirm step's quote checks the label again. | Android lets the user go on after a network error ("you can try again at no extra cost") and offers to join an open contest; a taken or blocked name cannot be had (D16). |
| D4 | A contested label is allowed (the engine prices it at 0.25 Dash), with the voting explanation on steps 1 and 2. **Reversed (instant username during a vote):** Next on a contested label in the new-identity path opens iOS's "Create an instant username" sheet (body with the network's vote length: 2 weeks on mainnet, 90 minutes elsewhere). "Create instant username" is the primary, focused default (Enter takes it). It opens a form with iOS's explainer, the suggestion (the label + "2", trimmed first at the 23-character cap) and one live check line in iOS's order: rules, not contested, not the requested name, then availability (debounced 400 ms, stale answers dropped). "No, thanks" goes to step 2 with the contested label alone. Step 2 shows the instant line ("Instant username: @name"), the quote prices both names, and one `start_registration` carries `temporaryLabel`. The credits path (one `register_name`) and an invitation's claim get no offer: the voting card offers theirs once the contest is open (DP1-10 D13). | iOS `CreateUsernameViewController.swift` 1283-1302, `CreateInstantUsernameSheet.swift` 36-66, `CreateUsernameViewModel.swift` 1915-2000, `ConfirmUsernameRequestSheet.swift` 133-157 at f6e507b5; Android `ConfirmUsernameRequestDialogFragment.kt` 68-96 at 1a309058. The engine already takes `temporary_label`, prices both names and registers the temporary one right after ContestStarted. Originally left out because DP1-10 owned the screen. |
| D5 | `RegistrationQuote` gains `available_duffs` (m4 item 52, Contract-Version 26): the engine already computed it for the start's check (`plan.available_duffs`, `spendable_of`) and dropped it. The confirm step and the Join page say "You need at least N Dash" only when it is below the quote's total; `registration.funding_insufficient` at the start shows the start's own `needed`/`available`. This closes DP1-08 D18's follow-up: J1's shortfall no longer reads `Balances.total`. | The brief: expose it if cheap. It is one field through the engine, dw-app and the generated type; the m4 §3 listing is re-blessed. dw-ffi binds no DashPay record, so no Swift surface changes (the Swift T0 suite is run anyway, as the brief asks for a contract change). |
| D6 | "Choose a username" (S17) runs the credits path: step 1, a confirm quoting `grant_request(registerName{label})`, `register_name`. | An identity without a name pays from its credits (m4 §2.3); no asset lock. |
| D7 | Choose another username discards the row first (`discard_registration`) and is offered only while `!fundsCommitted`. A funded row is never discarded from the wizard. | m4 §2.2: discard refuses a committed row; the funds must not be stranded. |
| D8 | One start per Confirm: the model holds `starting` and refuses a second call, and the button is disabled while the grant is asked for and the call runs. | No second asset lock from a double click. |
| D9 | The recovery copy (R4–R8): "Your funds are safe. The payment is locked for this registration and DashPay Desktop finishes it once the network confirms it. If it does not finish, Tools ▸ Repair can finish the transfer." for a committed row; `registration.in_progress` past a wedged funding shows m4 §2.2's wedge copy verbatim and calls `start_registration_past_unknown_funding` only after the user confirms it. | m4 §2.2 names the copy; "a failed asset lock must never lose funds: show what the engine says about recovery". |
| D10 | Tools ▸ Repair gains "Finish transfers" (`finish_asset_locks`) under a `platformOp{maxDuffs: 1, maxCredits}` grant sized as DP1-02's quote bound, with its report ("N resumed, N completed, N still pending"); the "Asset locks" not-yet row keeps only "sending or cancelling unrecorded asset locks". | m4 §2.2: Finish transfers needs `max_duffs ≥ 1` for top-ups and spends none; R5 and DP1-08 S14 point to it. |
| D11 | The wizard reuses DP1-08's `stepOf`, `failureText`, `COPY.creating` and the card's wait lines (exported); it does not fork them. | One state machine for Home, the chip and the wizard. |
| D12 | A relaunch does not resume a row by itself: the progress screen offers Continue. | Resuming signs (the identity step with the lock's key, the name with the identity's); with "Require authentication for every payment" on (the default) that needs the passphrase, which an unasked sheet must not pop up for. |
| D13 | Steps 1–2 are not persisted. | Nothing is spent or written before Confirm; the mobile wallets restart the choice too. |
| D14 | A `leaseChanged` event for a `registration` lease re-reads the registrations (events.ts, additive). This fixes DP1-08's follow-up: a passphrase change revokes the flow's lease (`passphraseChange`) and parks the row without a `vaultLockState`. | The lease event is what the engine sends; no engine change. |
| D15 | While the progress screen shows a running row it re-reads `registrations` every 5 s, on top of the signals. | A run's `waiting` changes (InstantSend to ChainLock, a park) write no row, so no `Platform{Registration}` says so (engine research, `registration_flow.rs` `Step::Wait`/`Park`). The read is local (app.sqlite and memory). An engine signal on those changes is a follow-up (F6). |
| D16 | The availability check runs before Confirm, and the wizard does not offer Confirm on a `taken` or `locked` label; `start_registration` itself checks only a contested label (m4 §2.2), and refuses one nobody new gets: Confirm then, or as soon as the network's answer says so with nothing pressed, says "The vote on this username is closed. Choose another one." (or that the name is taken or blocked), with "Choose another username" in place of paying (Back, in a window only, leads to the name too) and nothing of the cost, of what pays or of anything short, and it stays so, page left or network gone, until the network says the name can be had. It never adds that nothing was paid, pressed or not: the window can't know that of a name an earlier press or a registration paid for, least of all after a restart. For the same reason no other refusal of a start says so ("The fee changed. Review it and confirm again.", "Couldn't check whether this wallet already has a DashPay identity. Try again."): each says what to do next. An error that may mean a payment ("It may have been sent…") stays beside the closed vote until Confirm is left or a later press succeeds or ends in another such error: one cancelled at the passphrase, or refused before it paid, says nothing of the press before it. A registration that had waited and stopped before it paid adds "Nothing was paid": that is the engine's own record of it. (A plain taken name ends `done` with `nameFailure: name.taken`, R10; a vote that closed after the payment also says that the payment, less fees, went to the DashPay balance, and Home's card, S17, keeps saying it until the identity has a username.) | The identity and its credits are then kept and the name is chosen again from credits (D6), so nothing is lost; but the user should not pay for an identity whose name they cannot have when the check could have said so. |
| D17 | The GL run is on public testnet, not T2. `scripts/e2e-tauri-registration.sh` creates wallet E in the app, funds it from fixture wallet A's Core coins with dwcli, registers a non-contested name (a digit 2–9), closes the app once the row has its lock's txid in `fundingSent`/`proofWaiting`, and resumes after the relaunch. A ledger (`DP1-09.json`, written exclusively, then per step) and a kept data root let a stopped run go on without a second wallet, payment or lock. | agentbox runs no dashmate devnet (no containers, nothing listening), as for DP2-07/08/09. Testnet writes are allowed for this acceptance only; E's phrase is kept 0600 in the fixture before any coin moves (BL-163). |
| D18 | The fixture models a run as `runs` (drafts with a run this session) and the registration lease: a row is advanced only while its run is there and its lease is live, or (a scenario's run) no registration lease exists; `relaunch()` keeps the world through `sessionStorage`, drops runs, grants and leases, and locks an encrypted vault. No proof, credit or coin is modelled: `availableDuffs` is the confirmed balance less CoinJoin coins, and a run debits nothing. Reads answer copies of the world's rows. | The flows to prove are the UI's (step, park, Continue, no second start); the engine's own accounting has its tests. A read answering the world's object, changed in place by `advance`, looked unchanged to the query cache (found in the e2e run). |
| D19 | A relaunch on step 1 or 2 lands on the Join card (D13); a relaunch after Confirm lands on Home with the card paused (`creatingPaused`), whose action opens the row's screen. | Home is the app's start; the card already leads to the Join page (DP1-08 D12). |
| D20 | The two steps' header is the line "Step n of 2 · title", without C29's segmented bar. | A bar of two segments says no more than the line; the progress screen keeps DP1-08's three-step bar (D11). |
| D21 | A row waits for Continue (`awaitsContinue`, status.ts) when it says `authorize`, or a keyless wait while no run drives it (first read as `!holdsKey`; corrected by D26). Home's card says `creatingPaused` and the page R2 for it; only other rows are polled (D15). The fixture reports an idle proofless row as `chainLock`, a parked run as `authorize`. | Review r1 H1: the engine's `idle_wait` reports an idle `fundingSent`/`proofWaiting` row with no recorded proof as `ChainLock` whether or not a run waits, and nothing moves the lock's status outside a run, so the old R1 mapping left a relaunched row on "Let me know when it's done" for ever. A run this app starts or resumes always holds a lease, so `!holdsKey` marks an idle row; taking a running row for idle costs one passphrase (resume hands a running flow the grant), the reverse strands the screen. An engine field saying whether a run drives the row would replace the inference (F7). |
| D22 | When the status is `noIdentity`, the Join page shows the newest row that failed for good with its funds committed (R8) instead of the intro. The fixture's status and start refusal follow the engine: `registering` names a row short of done and not failed for good (banner.rs `in_progress`); a start is refused by such a row or by a failed row with funds committed. | Review r1 M1: such a row is no longer `registering` but still blocks a start, so the funds-are-safe copy and Repair were only reachable after a refused Confirm. |
| D23 | While the draft this session started has no row in the cache yet, the page shows a busy progress screen, never the Join intro with Create. | Review r1 M2: between the start's answer and the registrations read, Create would have been offered again (the engine's guard still refuses a second lock). |
| D24 | The wedge keeps every blocker the engine named and starts past all of them; a refusal of that start shows inside the sheet. Step 2 takes the trimmed label. On the credits path step 2 shows `grant_request`'s credits bound and, for a contested label, the "I accept" check. "Choose another username" on a done row needs its identity. | Review r1 M3, M4, L1, L4. |
| D25 | Load flakes recorded (r2: the webkit axe tests of the Join page and the Tools sheets timed out at 30 s at load 219 and pass alone, 52/52; one `dashpay-join-waiting dark` screenshot timed out and passes alone): once each, the Home card `creatingPaused light` (chromium) and `error dark` (webkit) card-state tests timed out on their first read under load (box load 50–190); both pass alone and in the next full runs. In one full vitest run (after the r1 fixes) `files.test.ts` (not touched here) and the every-scenario JSON test failed on time; both pass alone, and the latter has its own 30 s timeout now. r5 (load 430–460): a full `cargo test --workspace` failed dw-desktop's two portal deadline tests, dw-engine's `the_key_window_parks_at_key_until_and_follows_the_proof_wait` and two runtime_tests bring-up waits; the key-window test passes alone and the gate at ca0762d1 (load ~60) ran 1942 Rust tests with no failure and no rerun; Swift T0's `doneOnlyAfterThePeakDelay` (an `eventually`) failed once at load and passed on the rerun (568 tests). | The common brief: rerun alone before blaming the code. |
| D26 | `RegistrationStatus` gains `running` (m4 item 53, Contract-Version 27): a driver runs the flow. `awaitsContinue` is `authorize`, or `!running` with `chainLock` or `network`; `instantSend` (never an idle wait), `sync` and `startup` are never paused (an idle row held there shows progress; when the hold lifts, `idle_wait` gives `authorize`/`unlock` and D15's poll sees the pause). The fixture reports `running` from its runs and `holdsKey` only for a grant made while the vault had no full-scope key. The GL fails when the screen shows anything but progress for the running row before the close, or stays paused a minute after Continue. | Review r2 H1: D21 read `!holdsKey` as idle, but `holds_key` means the lease holds a key of its *own*, which a run on an unlocked vault never has and a run past the InstantSend window has dropped: every Core registration on an unlocked wallet showed paused while it ran, D15's poll stopped, and Continue looped (resume hands a running flow the grant and the row still read paused). F7 done instead of a lease-table inference. |
| D27 | The stopped screen (R8) also offers "Choose another username": step 1, nothing discarded. A start the engine refuses shows the stopped row again (`registration.in_progress`), with a line saying its payment must be finished first (Repair). Step 2 says the cost could not be worked out when the credits bound fails, as for the quote. A draft of this session's that a fresh read no longer lists (discarded elsewhere) returns the page to the Join intro; a failed read shows the busy screen with a line, not busy. | Review r2 M1 (`funds_committed` is sticky, so a Settled or untracked-lock row reads committed though the engine's start gate takes a new start past it: the page had no way to Create), L1, L2. The fixture keeps `fundsCommitted` as its start-gate proxy, so there it refuses. |
| D28 | Sync events re-read a cached DashPay status that is `startupIncomplete` as well as `noIdentity` (events.ts `withoutIdentity`). | GL run 1 (fresh wallet E, created in the app) sat 30 min on "Looking for your DashPay identity…" and, relaunched, on "DashPay has not started", while dwcli on a copy of the same data read `noIdentity` within 30 s. `DashPay::status` reads the identity state with `try_read`; losing it to a sync pass's write makes the read not live, and a status without a live read is `startupIncomplete` (banner.rs `derive_status`). BL-153 re-read only `noIdentity` on sync, and a bring-up with nothing to report sends no Platform signal, so the first unlucky read stuck for the session. The status is an offline read, so one per sync event costs nothing. The engine side (a blocking read, or a signal once a pass releases the lock) is F11. |
| D29 | The registration's `fee_bound_worst` (quote, start check, funding step) is the funding permit's bound, `fees::asset_lock_fee` (base 81 B + 149 B for each coin the builder takes, at 100 duffs/B, + a rest of up to 18 200 duffs), no longer its own 300 B + 149 B an input. Regression test `a_grant_of_the_quote_runs_to_done`. | GL run 3: Confirm & pay under the quote's grant failed `platform.grant_exceeded` at `keysPrepared` five seconds after the start (funds not committed, no txid; the screen showed R6 with Continue and "Choose another username"). The funding step's own check passed (3 000 598 of 3 000 598 in the test), but the Mode B call permit charges `lock + asset_lock_fee_bound(funding_coin_count)`, about 450 duffs more, so a grant of exactly the quote could never fund; every engine test used a 10 DASH cap. m4 §2.1 already says the quote's fee is E0-04's `fee_bound_worst`. The failed row was discarded with dwcli and the GL ledger set back to `funded` by hand (noted in its steps). |
| D30 | A Core-funded quote's `grant.max_duffs` is the total plus one duff (`flow::PROOF_AUTHORITY_DUFFS`, never charged); the fixture's quote matches. `a_grant_of_the_quote_runs_to_done` runs a grant of the quote to done and pins that one of the bare total parks at `fundingSent`/`authorize`. | Review r4's suggested tightening of D29's test (no input slack) showed that the funding call charges the whole total, after which the identity step's proof signer (`Lease::uncounted_funding_signer`, needs `funding.available() > 0`) is refused `needs_grant{funding}`: a registration under exactly its quote paid, then paused for "Confirm to finish". The GL closes at `fundingSent`, so its run ended there and Continue after the relaunch made a new lease from a re-quoted grant (nothing left to charge on a funded row), which is why it passed. The duff also carries an own-key lease parked at the InstantSend window's end: Continue during the ChainLock wait rebinds that lease, and a rebind caps the Funding budget at `min(available, fresh)` (`lease/budget.rs`), so with 0 left one Continue could never finish. The fixture accepts a bare total and does not model the park (the renderer always passes the quote's grant); its tests and mocks use the quote's grant. Top-up takes that signer before its funding charge; the registration flow takes it at the identity step, and moving it is a lease-model change (F12). One duff is what Finish transfers already asks for the same signer (D10). |
| D31 | Repair's `fundingStep` takes a `draft` that is already a funding step (`registration/<n>/funding`) as it is, and its stuck list names a row without a label "A registration's funding (its username is no longer known)". | Sol r1 P1: `registrations` reports an orphan step (its row gone, Q7) with the step itself as its `draft` (m4 §2.2, registration.rs), which `fundingStep` wrapped again into `registration/registration/<n>/funding/funding`; `resolve_stuck_funding` refused it (flows.rs `is_funding_step`), so Repair's offered action failed for a funds-committed case DP1-09 sends users to. The engine's shape is the contract's, so the renderer changes. Test: an orphan from `registrations` resolves by its own step (repair.test.ts). |
| D32 | The fixture keeps a failed row's `fundingUnknown`, `chainLock` or `network` wait, as the engine does for an `Awaiting` row (a failure with an outstanding funding step); any other failed row waits for nothing. New scenario `dashpay-registration-failed-unknown` (a retryable timeout while the funding's outcome is unknown) reaches Home's `creatingRepair` card, the page's repair screen (R4) and Tools ▸ Repair's stuck list, whose resolve settles it. | Sol r1 P2: `reported` cleared every failed row's wait, so fixture tests showed the generic retry screen and Repair's `isStuck` missed the row; `tools-stuck-funding` is running and has no failure. Tests: fixture/registration.test.ts, registration.spec.ts R4, and its screen's axe pass (light, dark) in registration.spec.ts. |

## GL evidence (public testnet, 2026-10-16)

Run 4 of `scripts/e2e-tauri-registration.sh` passed (runs 1–3 found D28 and D29). Wallet E was created in the app
(`82fbfbdb…863f`, phrase kept 0600 in the fixture before any coin moved) and funded 0.1 tDASH from A
(`cb9df3ee…7189`). The wizard quoted 0.03000895 tDASH for `@dwdp109e4427`; Confirm & pay broadcast lock
`0dc38c1e654e043ec3eeb3ab9fb6176d9cc2f302b8f42e51c5dd4e3823083072`, and the GL closed the app at `fundingSent`
(waiting `instantSend`, `running` true, progress screen). On relaunch the row read `fundingSent`, waiting `chainLock`,
`running` false (paused); Continue under the passphrase resumed it, and 31 s later the screen said "Hello
@dwdp109e4427" with identity `3GM1i41fkWC4gJgWbYa3R5dnsSgPRa6mUppvuJ17LWuf`. One row, one asset lock: E spent
3 000 263 duffs against the quote's 3 000 895. The leak scan found no phrase or passphrase in the output, the run's
logs or the fixture's other files. Ledger: the fixture's `DP1-09.json` ("done"); E is in the fixture README (BL-163).

## Deferred

| # | What | Owner |
|---|---|---|
| F1 | The instant (temporary) username beside a contested one | DP1-10 |
| F2 | An initial profile (display name, avatar) entered in the wizard | DP4-03 (Edit Profile) |
| F3 | Invitation-funded registration and "Have an invitation?" | DP5-03 |
| F4 | Fiat beside the Dash cost | the price feed task |
| F5 | (done here: D5) | — |
| F6 | A `Platform{Registration}` signal when a run's `waiting` changes without a row write, so D15's poll can go | engine follow-up |
| F7 | (done here: D26, m4 item 53) | — |
| F8 | Continue's grant on a funded row could be `maxDuffs: 1` (the lock is paid), and a grant a running flow did not take could be revoked; today it expires | engine/contract follow-up (review r1 L2) |
| F9 | Finish transfers' credits bound is one non-contested registration's; several stranded rows or a contested one may park for another grant | follow-up (review r1 L3) |
| F10 | `start_registration` signals the row before `start_run` claims it, so a read in between sees `running: false` and `authorize` (paused, poll stopped) until the run's first write signals; send the signal after the claim | engine follow-up (review r3 nit; predates D26) |
| F11 | `DashPay::status` should not answer `startupIncomplete` just because a sync pass held the wallet manager's lock (`identity_read` `try_read`): wait briefly for the read, or signal `Platform{Startup}` when a non-live answer was given; D28 papers over it in the host | engine follow-up (BL-153) |
| F12 | The registration flow could take its proof signer before the funding charge, as top-up does; the extra duff (D30) can go only if a rebind (which replaces the lease's signers and caps Funding at what is left) also keeps a Funding authority, and an own-key park → Continue → done test pins it | engine follow-up (review r5 M1) |
| F13 | `dwcli identity resume` defaults `--max-duffs` to 0; on a running row whose own-key lease parked, that rebinds Funding to 0 and the proof signer is refused until the run ends; default or document `--max-duffs 1` for funded rows | dwcli follow-up (review r5 L4) |

## Slice plan

1. This document.
2. `Backend` bindings; the view model and the flow model with their tests.
3. The fixture: handlers for the calls, a registration run the tests advance, relaunch, scenarios.
4. The screens on the Join page; the placeholder and its tests go; Repair's Finish transfers.
5. Playwright flows (start, progress, relaunch and resume, failures, credits path) + axe; visual baselines.
6. The GL script on testnet (wallet E) and its run; `docs/parity.md` rows.
