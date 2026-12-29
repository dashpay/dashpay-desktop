# MG-04c: shared masternodes with a hardware wallet

Status: **accepted 2026-12-29: S1, for release 1.1; S2 dropped; S3 not now.** S1 goes through the funds gate, and no
code lands before stable 1.0.3 is out. It extends
[`MG-04b-shared-masternodes.md`](MG-04b-shared-masternodes.md) (cited "MG-04b D…") and touches MG-10b's wizard. Code
facts are read at desktop main `97dedff2ae`; Trezor facts at trezor-firmware `349bcae857`.

Origin: a user asked whether a Trezor can fund a v24 shared masternode, and a reply suggested "sign consent in the
desktop wallet, sign the funding transaction with coins from the hardware wallet, and put the refund address on the
Trezor". Half of that works. This document says which half, and proposes the changes that let a Trezor holder keep
the share's principal tied to the device.

**Verdict.** Funding a shared masternode straight from a Trezor can't be done: the firmware can't sign the
registration (§1.1). That part stops here. What the device can do safely is hold the share's **refund address**,
which it only displays, never signs for. Then a thief holding only the software wallet can't take the principal;
taking it would need every other owner's signature as well (§1.3). The smallest version worth building is that alone
(§7): funding stays the ordinary payment to the software wallet that users already make.

D-numbers here are MG-04c's.

## 1. What a Trezor can and can't do in a shared registration

### 1.1 It can't sign the registration's inputs (D1)

A party's coins enter a shared masternode only as inputs of the shared ProRegTx, signed `SIGHASH_ALL` over that
transaction (MG-04b §2.4, §4). Trezor firmware can't produce that signature. Each of the following is enough on its
own, on Model One (legacy firmware) and Model T (core firmware) alike:

1. **No payload for the signed transaction.** The registration is a DIP2 special transaction (`nVersion 3`, type 1),
   and its sighash serializes `vExtraPayload` whatever the hash type (MG-04b D102, `script/interpreter.cpp:1437-1438`).
   Trezor's `SignTx` has no `extra_data` field (`common/protob/messages-bitcoin.proto`, `message SignTx`). The firmware
   streams extra data only for previous and original transactions (`core/src/apps/bitcoin/sign_tx/bitcoinlike.py`,
   `write_prev_tx_footer`; `legacy/firmware/signing.c`, `send_req_2_orig_extradata`). The device would sign a digest
   without the payload, and Core would reject the signature.
2. **The collateral output can't be expressed.** The 1,000 DASH output pays `SHARED_COLLATERAL_SCRIPT`
   (`04445348437551`, `<"DSHC"> OP_DROP OP_1`; `dw-protx/src/shared/rules.rs`, `bad-protx-shares-collateral-script`).
   A Trezor `TxOutput` is an address, a derivation path, a multisig or a zero-value OP_RETURN. It has no raw-script
   output (`message TxOutput`).
3. **The other parties' coins are external inputs.** Under strict safety checks, which DashPay requires
   ([`hardware-wallets.md`](../hardware-wallets.md)), the device refuses an external input without a SLIP-19 ownership
   proof: "Unverifiable external input." (`core/src/apps/bitcoin/sign_tx/approvers.py`, `add_external_input`;
   `signing.c`, the same message). Neither dash-qt nor DashPay produces those proofs.

An existing coin can't stand in either: a shared payload must create its collateral in the registration itself
(`bad-protx-shares-external`, `dw-protx/src/shared/rules.rs`). The PSBT route hits the same firmware limits, and
`dw-hw` already refuses special transactions. Changing any of this would take three changes to Trezor firmware for a
coin that Trezor has dropped from its Safe series. This document does not pursue it.

### 1.2 The owner key stays a software key (D2)

A share owner signs Core's `SignCompact` over a raw 32-byte digest with no message prefix (MG-04b §4). Trezor signs
messages only with the coin's prefix (`DarkCoin Signed Message:\n`), so it can't hold an owner key. The wallet that
starts or joins a session stays a software wallet with a vault. Watch-only wallets, Trezor wallets among them, stay
refused there, as `Shared.tsx`'s `landing.watchOnly` does today.

### 1.3 What does work: the refund on the device

The refund script is fixed at registration, and nothing can change it afterwards. ProUpShareTx changes only the
reward script, and ProUpSharedRegTx only the operator and voting keys. The only way the collateral moves is a ProDisTx,
and Core's rules for it (`CheckProDisTxForList`, `evo/specialtxman.cpp:1699-1768` at v24.0.0-rc.3, unchanged at
v24.0.7 `:1776-1845`; mirrored in `dw-protx/src/shared/rules.rs`, `check_dissolution`) are:

- every non-actor share gets at least its principal, at its own refund script (`bad-prodis-payee`,
  `-penalty-floor`); the actor's output, if any, goes to the actor's refund script;
- everything not paid out is fee, at most 1,000,000 duffs (0.01 DASH), and it comes from the actor's share
  (`bad-prodis-fee`);
- **signed by one owner** (unilateral), the non-actors' bonuses together are at most the early penalty
  (`bad-prodis-bonus`, tested only when `!unanimous`);
- **signed by every owner** (unanimous), the bonuses have no cap. Core's own comment: "bonuses beyond the configured
  penalty are consented and remain valid".

So a share whose refund is a Trezor address has this property:

> A share's principal leaves for anywhere but the Trezor only if this share is the actor of a dissolution that
> **every** owner signs. As a non-actor it always gets at least its principal back to the Trezor. As the actor of a
> dissolution signed by its owner alone, it loses at most the early penalty plus 0.01 DASH.

The exception matters. With this share as the actor, all owners' signatures together can pay its whole amount, less
the fee, to the other shares' refund addresses. Someone holding this share's owner key **and** the agreement of every
other owner can take the principal. With two shares, that is one other person. This wallet never signs such a
dissolution: it signs a together dissolution only when it is Core's builder output, with every non-actor getting
exactly its principal (MG-04b §4, `together::check`). A stolen key isn't bound by that.

What is still gained: **a thief holding only the software wallet can't take the principal.** Alone, they can redirect
the share's future rewards (`update_share`) and force an early exit that costs at most the penalty plus 0.01 DASH
(`dissolve`, the standby). Taking the principal needs every other owner too. Today's flow can't offer even that:
MG-04b D10 always takes the refund as a fresh receive address of the session wallet, so whoever holds that wallet
holds the refund (`own_row`, `masternodes/shared/flow.rs`). The software wallet's owner key still needs protecting,
and the user is told so (§3.2).

The coins still have to pass through the software wallet on the way in (§1.1). Section 5.2 says how long, and §8 how
they come back when a session fails.

The flip side: the principal is only as safe as the Trezor's recovery words. If they are lost, nobody can spend the
refund. A refund in a hidden wallet also needs the same passphrase to spend it. The app says so where the user
chooses the Trezor (§3.2).

### 1.4 What the device shows before the user approves

The Trezor does only two things in this design, and both are things it already does for ordinary use:

| Step | Device request | What the device shows | What it can't show |
|---|---|---|---|
| Choosing the refund (D4) | `GetAddress` with `show_display` (`dw_hw::verify_address`), the same request as Receive's "Verify on Trezor" | the full address, for the user to compare with the app's screen; approve or cancel | that the address will become a masternode refund; the share, the terms, the other parties |
| Funding: the ordinary payment from the Trezor to the session wallet (made by hand in S1; prefilled by D9) | an ordinary `SignTx` of a P2PKH payment from the Trezor account | each recipient address and amount, the fee and the total; change to its own account is not shown as a recipient | that the recipient is this user's software wallet, or what the coins will fund |

Nothing about the masternode is ever on the device's screen. Section 6 lists what the app checks in its place.

## 2. Proposal

| # | Change | Slice |
|---|---|---|
| D3 | The refund can be **another wallet in this app**, a Trezor wallet included | S1 |
| D4 | A hardware-wallet refund or reward is **verified on the device** before the row is recorded | S1 |
| D5 | The reward can be another wallet in this app too | S1 |
| D6 | Dissolution states when the refund doesn't pay the session wallet | S1 |
| D7 | The refund can be **a given address** (P2PKH or P2SH) | S2, **dropped** |
| D8 | Start and join can take **exact contribution coins** | S3, not now |
| D9 | **Fund from another wallet:** a prefilled ordinary payment from the Trezor, made just before joining | S3, not now |
| D10 | A **return** action for the coins of a session that didn't go through | S3, not now |

Accepted: S1 alone (§7), for release 1.1. S2 is dropped. S3 is kept here for when S1 is in use and is looked at
again then.

Unchanged: the session protocol and both envelopes (dash-qt sees addresses only), the consent and funding checks,
the charges, the fences, the D17 reservation rules, the mainnet gate (start and join are testnet-only today), and the
no-operator-signing guard.

## 3. Refund and reward destinations (S1)

### 3.1 Requests

```rust
pub enum RefundChoice {
    ThisWallet,                    // today's D10: a fresh receive address of the session wallet (the default)
    Wallet { wallet: WalletId },   // D3: a fresh receive address issued in a Trezor wallet of this app
}
pub enum RewardChoice { Refund, NewAddress, Address { address: String }, Wallet { wallet: WalletId } } // + D5
```

`StartSharedRequest` and `JoinSharedRequest` gain `refund: RefundChoice`, and `update_share` takes the new
`RewardChoice::Wallet`. `own_row` issues the address in the chosen wallet with `issue_address(wallet,
REFUND_LABEL)` (or `REWARD_LABEL`), so the receiving wallet's address book names it. The record keeps which wallet it
came from (`refund_wallet`, `reward_wallet`), and the views show "Returns to: *wallet name*" in place of a bare
address. `dwcli mn shared start|join` gains `--refund this|wallet:ID`, and `--reward` gains `wallet:ID`. There is no
typed refund address (S2, dropped: D7).

Checks come before anything is reserved or issued, in this order:

1. The wallet is a Trezor wallet of this app (D11), open, on the session's network, and not the session wallet.
2. MG-04b's Core rules, unchanged and run on the built row: refund scripts unique, never the voting key or any owner
   key (`-dup-refund`, `-payee-reuse`).

The follow-up "issue the refund and reward addresses after Core's rules and coin selection pass" (MG-04b Follow-ups)
lands with S1, because S1 issues them in a second wallet.

### 3.2 Device verification (D4)

When the refund or reward wallet is a hardware wallet, `start_shared` and `join_shared` take an `operation_id` and
run `trezor_verify_address` (`send/psbt/hardware.rs`) on the issued address before they record the row. A refusal,
cancel or timeout records nothing. The issued address stays in the hardware wallet's book, as a Receive address that
nobody paid. The session stores the time of verification, and the views show "Verified on Trezor".

Verification is **required** here, while Receive only recommends it. The reason: the refund binds at least 100 DASH
for good. A swapped address (malware in the renderer, a corrupt account key) can't be corrected after registration,
and the user has the device at hand when choosing it.

Before the prompt, the choice reads:

> "When the masternode ends, this share's Dash goes back to this Trezor wallet. Two things still need protecting:
> *session wallet*, because its owner key, together with every other owner, could send this share elsewhere; and the
> Trezor's recovery words (and passphrase, for a hidden wallet), because without them the Dash can't be spent."

### 3.3 After the row is recorded

The row, with its refund and reward, is what the consent checks compare against (MG-04b §4, "its own row … exactly as
it recorded them"). A coordinator that edits it is refused `shared_funding_mismatch{row_changed}`, as today. A party
that wants another refund leaves the draft and joins again: there is no "change refund" call, matching D17.

### 3.4 Interop

A dash-qt party sees an address in `refundAddress` and nothing else. No key or envelope field is added (MG-04b D6).
The standby file's text ("Store this file with your refund-address backup") gets a variant for a hardware-wallet
refund: "Your Trezor's recovery words are the backup for the refund address."

### 3.5 Charges and grants

Unchanged. The funding signature is charged the session wallet's net debit `I − C` (MG-04b §6.3), which is already
the whole share: from that wallet's side the principal leaves at funding, wherever the refund points. A dissolution
is charged what the share gives up, the penalty plus fee, which doesn't depend on the refund script. No grant is
needed in the refund wallet, because nothing is signed there. Device verification is a prompt, not a spend.

## 4. Dissolution states when the refund pays another wallet (D6)

MG-04b D81 relies on one fact: every dissolution except an own one that omits its actor output pays the session
wallet's refund, so it shows up in the session wallet's history. With D3 that is no longer true for this wallet's
share. The rule becomes:

1. **Refund in another wallet of this app:** the engine looks for the dissolution in **the refund wallet's** history
   (BIP158 matches the refund script there). It reads `confirmed` for this session's own transaction, `conflicted`
   for another one that spends the collateral, and `dead{delisted}` as D94, all with D81's scan-height guard on that
   wallet's checkpoint. When the refund wallet is closed or removed, it falls back to rule 2.
2. **Fallback, when the refund wallet can't be read:** D81's list rule extends to every dissolve, standby and
   dissolve-together row whose transaction pays no script of the session wallet. Once the masternode is out of the
   synced list and the scan bound holds, the row reads `confirmed` with the reason `delisted_unseen`. The wallet
   can't tell its own dissolution from another party's here, so the view says "Dissolved; the refund went to *address*"
   and shows no amount. A party that dissolved first could have paid the penalty bonus too. (Before S2 was dropped this
   rule also covered typed refund addresses.)

The reward split, the registration's outflow in the session wallet's history, and MG-03's role scan (by owner key)
are unchanged.

## 5. Funding from a hardware wallet (S3, not now)

Not in the accepted version. Kept so the option is costed when S1 is in use.

### 5.1 Exact contribution coins (D8)

`StartSharedRequest` and `JoinSharedRequest` gain `inputs: Option<Vec<OutPoint>>`. When it is set, the contribution
is exactly those coins: each must be a candidate of `shared_candidates` (spendable, unlocked, held by no other row),
and their total must cover the target (share, plus the fee for the coordinator). Change follows today's rule: none
when it is below dust, which goes to the fee, otherwise a fresh internal address. With `None`, selection stays
largest-first. Every D17 rule holds: once recorded, no re-selection.

### 5.2 Fund from another wallet (D9)

When the session wallet can't cover the target, or the user picks a hardware wallet as the source, the start or join
screen offers "Move *amount* from *Trezor wallet*":

1. It opens the ordinary Send from the source wallet, prefilled with exactly the target, the recipient a fresh
   receive address of the session wallet labelled "Shared masternode funding", and the fee paid by the source wallet
   on top. This is the existing hardware path: an ordinary P2PKH payment that the device displays and approves.
   There is no new signing path.
2. Once that coin is spendable by the candidate rules, the screen continues the start or join with
   `inputs: [that coin]`, so the contribution has no change.
3. A note says what the user is accepting: "These coins sit in *wallet name* until the masternode is registered.
   After that, its share goes back to your Trezor when the masternode ends. Keep *wallet name* protected: its owner
   key, together with every other owner, could still send the share elsewhere."

The window can't be shorter. The consent digest commits to every prevout (MG-04b §4), so a participant's coins are
fixed when it joins, and the coordinator locks the terms over them.

### 5.3 Return (D10)

A session that ends without a registration leaves its coins in the session wallet: a draft discarded, an abandon
spend that confirmed (MG-04b D26), a conflict. Its pane then shows "Return *amount* to *Trezor wallet*". That opens
Send from the session wallet, prefilled to a fresh address of the source wallet that was verified on the device, and
charged under the normal Spend grant. The abandon spend itself still pays the session wallet (D26). Pointing it at
another wallet would turn a fee-only exit into an outflow, which needs that wallet's grant.

## 6. What the app checks because the device can't show it

The device sees an address, or an ordinary payment, and never the masternode (§1.4). Every fact below is checked by
the app, in the software session wallet, before the step it guards:

| Fact the user relies on | Checked by | When |
|---|---|---|
| The refund address belongs to the chosen Trezor account | the address is issued from that wallet's own receive chain and resolved to its derivation path (`hardware_address`, `own_funds_address_info`); the device derives it at that path, and the app refuses the result unless the device returns exactly the address it computed (`dw_hw` `display`, `Error::Mismatch`) | choosing the refund (D4) |
| The user compared it on the device | the row is recorded only after the device's approval; there is no unverified path | choosing the refund (D4) |
| The registration pays the principal back to that address | MG-04b's consent check: the transaction's share table carries this wallet's row exactly as recorded (owner key, amount, refund, reward), else `shared_funding_mismatch{row_changed}`; `payloadMatchesEnvelope` | every consent and funding signature (MG-04b §4) |
| Nothing else of the wallet is spent, and the debit is exactly the share | MG-04b's own-debit rule `I − C`, `foreign_input`, `signedOnlyOwnInputs` | every consent and funding signature |
| The terms are the ones the user saw (operator key, voting key, penalty, period) | MG-04b's terms diff and consent digest | approval |
| The address is valid as a refund under Core's rules | `dw-protx::shared::rules`: P2PKH or P2SH, unique among refunds, not the voting key or an owner key | building the row |
| After registration, the principal goes only to that address | the registration as mined is the one the wallet signed (txid in the history). This wallet signs a dissolution only as Core's builder output: alone, with the actor paying at most the penalty and fee (`dissolve`, standby; MG-04b §5, `BuildDissolution`); together, only with every non-actor getting exactly its principal and the actor its remainder (`together::check`, `Refusal::NotBuilt`). It never signs a dissolution that moves its share to others. Consensus enforces this only for single-owner dissolutions; against a stolen owner key plus every other owner, nothing in this wallet can help (§1.3) | every dissolution the wallet signs |
| (D9 only) The Trezor payment goes to this user's session wallet, for exactly the share | the recipient is a fresh receive address the app issued in the session wallet and resolves as that wallet's own; the amount equals the target; the user compares the address on the device with the app | building the prefilled payment |

## 7. Smallest version worth building, and what stays out

**Build: S1 alone (D3–D6), with a Trezor wallet as the only other wallet offered.** The user funds the session
wallet with an ordinary payment from the Trezor beforehand, as `hardware-wallets.md` already describes for funding a
software wallet, then starts or joins and picks the Trezor as the refund. This needs no new signing request, no new
transaction type on the device and no envelope change. It delivers the property that matters (§1.3): once the
masternode is registered, a thief holding only the software wallet can't take the share's principal.

S1's parts: `RefundChoice::{ThisWallet, Wallet}`, `RewardChoice::Wallet`, the device verification, D6's state rule,
`dwcli`, the facade fields with their E0-13 rows, [`mn-engine.md`](../contracts/mn-engine.md)'s contract delta, the
MG-10b picker and its copy. It goes through the funds gate (engine review Y, as MG-04b).

**Out of the first version:**
- **S2, a typed refund address (D7): dropped.** One slip binds at least 100 DASH to a stranger for good.
- **S3, coin control and the prefilled funding and Return (D8–D10): not now.** The payment by hand works; look again
  once S1 is in use.
- Signing the registration on a Trezor, directly or through PSBT (D1).
- An owner key on the device (D2).
- Other hardware vendors: the app supports Trezor only (`hardware-wallets.md`).
- A Core change to allow external collateral for shared masternodes: consensus, not this wallet.
- Anything operator-side (repo `CLAUDE.md`, product scope).

## 8. Failure and recovery

Each party's Dash stays in that party's own wallet until the registration is mined. No party, the coordinator
included, ever holds another party's coins. MG-04b adds no timeout (D20), and neither does this design.

| Where it stops | Whose Dash is held, where | For how long | How it comes back |
|---|---|---|---|
| The device refuses, is unplugged, times out or is the wrong wallet while verifying the refund | nobody's: nothing is reserved before the row is recorded | — | start or join again with the device connected; the unused address stays in the Trezor's book |
| The Trezor's funding payment is refused or unplugged before approval | nobody's: nothing was sent | — | pay again; the existing hardware Send behavior |
| The funding payment's result is unknown (approved, then disconnect) | the user's, either still on the Trezor or already in the session wallet | until it shows in Activity | the existing rule: check Activity for the transaction ID before paying again |
| Funded the session wallet, never joined | the user's, unreserved, in the session wallet | until the user acts | an ordinary Send back to the Trezor (S3 makes it one button) |
| Joined or started, before this wallet's funding signature left (`out_at` unset): another party goes silent, or the user changes their mind | the user's contribution, locked by the session in the session wallet | until the user discards | `discard_shared_session` releases the locks at once (MG-04b §9.3); then the Send back |
| This wallet's funding signature left (`out_at` set), and the registration never appears: a party stopped, double-spent or under-funded, or the coordinator never sent | the user's contribution, still locked in the session wallet; the registration could still be mined while every signature exists | until the registration is mined or the user abandons | `abandon_shared_session` spends one of the session's coins back to the session wallet (one ordinary fee); once that or the registration is in a block (about 2.5 minutes), the locks are released; then the Send back. Before that block, the registration may still win the race, and then the masternode simply exists with the refund on the Trezor |
| Registered, then a party wants out or disappears | the principal, in the collateral; no party can spend it except by a dissolution | until a dissolution | any owner can dissolve alone: early, its own share pays the penalty and the fee; after the early period, only the fee. Every dissolution this wallet signs, and every one another owner signs alone, pays this share's principal (less at most the penalty and fee when this share is the actor) to the Trezor refund. The standby file (MG-04b §9.4) lets the user dissolve even after losing the software wallet |
| The software wallet is stolen or compromised after registration | the principal, still in the collateral | until a dissolution | Alone, the thief can redirect this share's rewards or dissolve early, costing at most the penalty plus 0.01 DASH, and the principal goes to the Trezor. With every other owner's signature as well, they can take the principal (§1.3). **What the user does:** dissolve alone at once, before the others could sign. Either restore the wallet's backup on another install (the owner key is a keychain key, MG-04b D10) and choose Dissolve now, or broadcast the immediate variant from the standby file, which needs no key. Either pays the principal less at most the penalty and fee to the Trezor, and once it is in a block the masternode, and with it the exposure, is gone. The standby file in a stolen wallet is no risk: it pays only the refund scripts |
| The Trezor's recovery words are lost | the principal, paid to the refund address on dissolution | permanently | none. The choice screen says so (§3.2) |

A mixed session with dash-qt parties behaves the same: the refund is just an address in the envelope (§3.4).

## 9. Tests

Engine (`masternodes/shared/tests`), each with a mutant that a test kills:

- `own_row` with `Wallet`: the refund is the other wallet's fresh receive address, labelled there, and recorded with
  its wallet. Mutant: issued in the session wallet.
- Hardware refund: the row is recorded only after a successful `trezor_verify_address`. Refusal, cancel and timeout
  record nothing and reserve nothing. Mutant: verification skipped. Uses the existing emulator double in unit tests;
  the opt-in emulator run follows `hardware-wallets.md`.
- The three-wallet in-process creation (MG-04b's T0) with one participant's refund in a fourth, watch-only wallet:
  the registration's share table carries that script, the consent and funding checks pass, and the dissolution
  confirms through the refund wallet's history (D6 rule 1). Mutants: the history lookup reads the session wallet; the
  scan guard uses the session wallet's checkpoint.
- D6 rule 2, with the refund wallet removed: an own dissolution and another party's both read
  `confirmed{delisted_unseen}`, and only once the scan bound holds.
- Recovery: discard before `out_at` releases the locks, and abandon after it keeps them until a block. These are
  MG-04b's existing tests, re-run with a Trezor refund.
- Together dissolution, this share as the actor, refund on the Trezor: a request whose outputs pay this share's
  whole amount (less the fee) as bonuses to the other refunds, with the actor output omitted, is valid under
  `check_dissolution` when unanimous, and `approve_maintenance` refuses it `NotBuilt` and signs nothing. The same
  request with this share as a non-actor paid less than its principal is refused by consensus already. MG-04b's
  `test_QT_127_a_request_is_refused_unless_it_is_the_builders` (`dw-protx`) covers a penalty taken and an underpaid
  non-actor at the codec level; this adds the whole-share case and the engine path. Mutant: `together::check`
  accepting any request that `check_dissolution` accepts.
- dash-qt oracle: an envelope whose participant refund is not the session wallet's address parses and merges
  unchanged (MG-04b D78's fixture with one refund replaced).
- S3, if built later: `inputs` uses exactly the given coins and refuses a coin of another row. Mutant: falls back to
  largest-first.

UI (MG-10b): the destination picker, the device prompt, the recovery-words note and "Returns to", each in light and
dark, with before and after images on the PR (repo `CLAUDE.md`).

## D-rows

| D | Decision | Rationale |
|---|---|---|
| D1 | No Trezor signing of a shared registration, directly or through PSBT. | Three independent firmware limits: no current-transaction payload, no raw-script output, external inputs refused under strict checks (§1.1). An existing coin can't be the collateral (`bad-protx-shares-external`). |
| D2 | Owner keys stay keychain keys of a software session wallet; watch-only wallets stay refused as session wallets. | Consent and maintenance signatures are raw-digest compact signatures; Trezor signs only prefixed messages. |
| D3 | `RefundChoice { ThisWallet, Wallet }`; `ThisWallet` stays the default. | The refund is immutable, and consensus pays every non-actor at least its principal there and caps a single-owner dissolution's loss at the penalty plus 0.01 DASH; only a dissolution signed by every owner can move the share elsewhere (§1.3). So a Trezor refund means a thief with only the software wallet can't take the principal. The default keeps MG-04b's behavior and MG-04 D55's "refund lands in the balance". |
| D4 | A hardware refund or reward address is verified on the device before the row is recorded; there is no unverified path. | The binding is permanent and covers at least 100 DASH; the device is at hand when choosing. |
| D5 | `RewardChoice::Wallet`, verified the same way when the wallet is a hardware wallet. | Rewards are the part an owner key can redirect later; starting them on the device costs nothing extra. |
| D6 | The dissolution state comes from the refund wallet's history; otherwise D81's list rule, extended, with `delisted_unseen`. | The session wallet no longer sees the payment; claiming more than the list shows would be a guess. |
| D7 | **Dropped (PO, 2026-12-29):** no typed refund address. | One slip binds at least 100 DASH to a stranger for good. |
| D8 | **Not now.** `inputs` on start and join; the D17 rules unchanged. | Funding from a hardware wallet needs the contribution to be exactly the coin it sent, with no change. |
| D9 | **Not now.** Funding from a hardware wallet is an ordinary prefilled Send to the session wallet, made just before joining. | It is the only transaction the device can authorize (§1.1). The window is as short as the protocol allows, and the user is told so. |
| D10 | **Not now.** Return is a prefilled Send under the normal grant; the abandon spend keeps paying the session wallet. | Redirecting the abandon spend would turn a fee-only exit into an outflow that needs another grant. |
| D11 | **Accepted (PO, 2026-12-29):** S1, with a Trezor wallet as the only other wallet, for release 1.1, through the funds gate; S2 dropped; S3 not now. | S1 alone, with no new device request, means a thief holding only the software wallet can't take the principal; taking it needs every other owner's signature as well (§1.3). S2 adds the only path where a user error loses principal. S3 is convenience over a manual payment that already works. |
