# GC-01: CTX orders paid through a payment request

CTX answers a gift-card order with a `DASH.DASH` link that names a BIP70 payment request
(`dash:?r=https://…ctx.com/…`), usually with no address or amount of its own. This note records how
the desktop wallet pays such an order, how the two official wallets pay it, and why this wallet
broadcasts before it tells CTX. The code is `rust/crates/dw-app/src/api/gift_cards/ctx_request.rs`
(module doc) and `rust/crates/dw-app/src/api/bip70.rs`.

## On every network

Paying CTX requests is on everywhere: mainnet, testnet, devnet, regtest and the fixture backend.
Until 2026-12-17 it was off on mainnet behind `DW_CTX_REQUEST_PAY_MAINNET`, which no build set, so
every mainnet CTX order read as "CTX asks for a payment this wallet can't make". That day the owner
made a small real CTX purchase with the switch on, and CTX credited the order: CTX accepts a
`Payment` for a transaction this wallet has already broadcast. The switch is gone.

## What this wallet does

1. **The order.** The order's DASH price is CTX's `paymentCryptoAmount` (`paymentCryptoCurrency`
   `DASH`). The link's host must be under `ctx.com`, over https, by name. An IP literal is refused,
   and a redirect off those domains is not followed.
2. **Opening the request.** CTX is read under the CTX lock: the order must still be unpaid at the
   price shown. The lock is released before the request is fetched. The request is verified and
   paid only when:
   - its total is that price;
   - the link's own address and amount, when it has any, match exactly;
   - its payment URL is under the same domains.

   A request this wallet already paid through Send (under the request's own BIP70 key) is not
   opened.
3. **Before signing** (`check_fresh`, run from `draft_prepare`). CTX must have answered for the
   order within 10 seconds (`PROVIDER_FRESH`). Otherwise the order is read again: unpaid, at the
   same price, naming the same request link. If CTX can't be reached, the wallet signs nothing:
   "Can't reach CTX. Nothing was paid." The request is fetched once, when the order is opened.
   Neither official wallet fetches it twice, so CTX's server has never been asked for it twice.
   What is signed is that request, the one shown. Its own expiry is checked against the clock when
   it is signed: once it has passed, nothing is signed and the order offers "Get a new price".
4. **Broadcast.** CTX is read again: unpaid, the same price, the same request. Then:
   - The `Payment` (transaction, CTX's merchant data, a refund address) is saved with the order.
   - The transaction is broadcast under the CTX order's key (`ctx_invoice_key(order_id)`, not the
     request's own BIP70 key), inside the order's quote window and the request's expiry.
   - **The mark precedes the hand-off.** The engine's mark is written before any byte of the
     transaction leaves the wallet:
     - **Where:** `TxDraft::broadcast_inner_with_invoice`, `rust/crates/dw-engine/src/send/mod.rs`.
       `mark_sent` (:2502) comes before `fenced` (:2521) and `dispatch` (:2533).
     - **What it writes:** the claimed coins, the raw transaction, its inputs and the binding of the
       order key to the txid.
     - **How:** one SQLite transaction committed with `synchronous=FULL`
       (`set_scoped_settings_if_durable`, `AppDb::durably`).
     - **When it fails:** a mark that can't be written refuses the broadcast.
     - **When it is dropped:** only for a transaction that never left (`drop_mark`: a first attempt
       refused before the network took it).
     - **No other way out:** no command returns signed bytes (E0-04 §2), and the `Payment` is posted
       only for the txid the mark recorded.
   - So an order has one payment at most, across restarts. A saved `Payment` whose order has no
     mark never left the wallet. It is dropped, either when the broadcast fails or on the next read
     after a restart, and the order is as before: payable inside its price window, "This price
     expired." with "Buy again" after it.
   - A mark with no outcome (the app stopped after the mark, at the hand-off) reads as maybe sent,
     never as payable.
5. **Telling CTX.** The `Payment` is posted right after the broadcast. Later it is posted again at
   30 s, 2 min, 10 min, 30 min and 2 h, until CTX acknowledges it or shows the order paid. Six posts
   in all.
   - The wallet's retry posts them (`ctx_gift_card_post_due`, `useCtxPaymentRetry`). It runs while
     the wallet is open and CTX is on for its network: at unlock, when the next kept `Payment` is
     due, and when My gift cards is shown or read. After a failed run it waits 30 s, doubling up to 30 min.
     A phone app shown again past the due time runs it at once. Locking, another wallet or network,
     or CTX turned off stops it. Opening an order posts its due `Payment` too. The order list does
     not post.
   - It runs only for the selected wallet on the selected network, and only with CTX on in
     Settings there. Another wallet's reports wait until that wallet is selected.
   - It posts only for orders of the CTX account signed in now. Another account's reports wait
     until that account signs in again; with no CTX sign-in, nothing is posted.
   - A refreshed list, or My gift cards shown, does not cut a backoff short. A due report counts as
     handled only when the run changed what the order keeps (the report claimed, answered or
     forgotten, or the order's status). One left as it was is not handled and the run reports a
     failure: its claim could not be saved, CTX gave a status the wallet does not read, a read
     failed, or the post stopped early.
   - The retry reads what the wallet keeps first. With none due, nothing is contacted: no CTX
     sign-in refresh, no lookup, no connection. A due one has its order read from CTX first, as
     Order Details does, so a paid, fulfilled or refunded order forgets its `Payment` unposted.
   - A post is claimed and counted before it is sent. A slow one still counts, and one still running
     is not sent again. One retry runs per wallet at a time: it claims the run before it waits for
     the CTX lock, so a second call returns at once even while the first waits on CTX.
   - CTX off for the network (Settings) stops the posts.
   - It is posted only for the transaction the engine recorded for the order.
   - After the last post, an order CTX still shows unpaid (or rejected or expired) shows the order id
     and the txid, both copyable, and asks the user to contact CTX.
   - No lock is held across a fetch or a post.
6. **Network.** The request client goes through a configured proxy, like CTX's other calls
   (`crate::https::client_builder`, environment and system proxies). The resolver checks only names
   under CTX's domains, and only when the wallet resolves them itself. Those names connect only to
   public addresses:
   - IPv4: outside IANA's special-purpose blocks.
   - IPv6: global unicast outside `2001::/23`, `2001:db8::/32` and `3fff::/20`. 6to4 and NAT64
     addresses are allowed only when the IPv4 address inside them is public.

## What the official wallets do

**Android** (`dashpay/dash-wallet` @7361f70d,
`wallet/src/de/schildbach/wallet/payments/SendCoinsTaskRunner.kt`, `sendPrebuiltDirectPayment`
:1583) tells CTX first:

- It quarantines the transaction before the POST (:1650-1675): inputs locked, the SDK reservation
  held, the transaction persisted, the network watched.
- A POST that never left (`isDefinitelyNotSubmitted` :2015) releases everything; nothing is paid
  (:1703-1708).
- A timeout, an HTTP error, a broken body or a nack (`postPaymentForAck` :1794-1815) is ambiguous.
  The wallet does not broadcast. It keeps the quarantine and waits for the transaction to appear
  on the network, across restarts (:1716-1735).
- On an ACK the wallet broadcasts it itself (:1738).

**iOS** (`dashpay/dashwallet-ios` @b4f05cab,
`DashWallet/Sources/Models/PaymentProtocol/BIP70PaymentService.swift`, `confirmAndSend` :292) also
tells CTX first:

- It POSTs before it broadcasts (:327-354).
- On any POST failure it broadcasts nothing, drops the transaction, releases its inputs and throws
  `paymentNotAcknowledged`. The gift-card caller still records the order against the txid.
- On an ACK it broadcasts itself (:356-380).

Neither wallet broadcasts after a failed or unacknowledged POST. Both rely on CTX holding the
signed bytes in that case.

## Why this wallet broadcasts first

Signed bytes leave this wallet only through the engine's broadcast (E0-04 §2). The engine's
durable mark (coins claimed, raw transaction, inputs, the order key) is written right before the
hand-off. That mark is what keeps a restart from paying the same order twice and from spending the
same coins again. Posting first would hand the signed transaction to CTX before that mark exists,
or would need a mark that does not dispatch, which the engine does not have.

Telling CTX first helps when CTX can't be reached as the user pays: then nothing is paid. Here
the check before signing (step 3) covers CTX being out of reach at that moment, but not CTX
dropping out between that read and the `Payment` POST. Then this wallet has already broadcast and
CTX is told by the later posts, where telling CTX first would have sent nothing. An answer without
an ACK is ambiguous in both official wallets' own reading, and there the transaction reaches the
chain either way. The owner's real purchase on 2026-12-17 settled it: CTX credited the order.

## The four engine gaps that telling CTX first would need

Not needed while CTX accepts a `Payment` for a transaction already on the network. Build them if CTX
ever refuses one.

1. **Mark without dispatch.** Today the mark and the dispatch are one step
   (`broadcast_inner_with_invoice`, `dw-engine/src/send/mod.rs`). Telling CTX first needs a facade
   that marks and leaves the transaction in a new "shown, not dispatched" phase.
2. **Withdraw.** It needs a way to drop the mark and release the reservation, only for a marked
   transaction that was never dispatched. `drop_mark` and `PreparedTx::release` exist internally;
   there is no facade or phase for this.
3. **Dispatch later, by txid, after a restart.**
   - `resend_invoice_transaction` resends a stored invoice transaction.
   - `resume_rebroadcasts` skips invoice payments and needs a wallet-store record, which a
     transaction that was never dispatched does not have.
   - A crash between the POST and the broadcast would leave the transaction held forever, unless a
     launch step posts again and then dispatches it.
4. **Abandon.** History's Abandon must be refused for a marked invoice transaction that was shown
   to CTX and not seen on the network. Otherwise the user can free coins that CTX still holds signed
   bytes for.

Size: about 300 to 500 lines across dw-engine and dw-app, plus crash tests at each step. It is an
engine funds change, with its own funds review.

## Open limits

Before mainnet was turned on, these were listed as things to fix first. They are still open, and
none of them pays an order twice without the user pasting its link into Send:

- **A paid order is not polled after CTX reports it rejected.** Polling stops at "rejected", so a
  later refund shows only when the order is opened again.
- **Send does not refuse a CTX order's own `r=` link** ("Known limits" below). An order paid from
  its order screen can be paid a second time through Send.
- **Reopening checkout does not fetch the request again.** A request cached in the renderer is
  reused for up to 60 s, even after the order read showed that CTX now names another request. That
  request can't be paid (it is refused before signing), but reopening doesn't recover.
- **The request's expiry does not reach the signer.** An expired request is refused before
  preparing and at broadcast, but a request that expires during preparation is still signed. The
  signed transaction is then discarded.
- **A report doesn't reach the support card while its order can't be read.** Posting needs a
  successful CTX order read first (the earlier list path posted without it). While reads fail (CTX's
  API down, or the order not readable under the account signed in), the report never runs out of
  posts, so the "contact CTX" card with the order id and txid never appears.

Already true: retries keep running while the wallet stays open, for the selected wallet and network
with CTX on; a slow `Payment` POST counts against the six-post limit; a refreshed list cannot cut a
retry's backoff short; and retries post only for the CTX account that made the order (step 5).

## What an order shows

| # | Order state | What the app shows | What a press does |
| - | ----------- | ------------------ | ----------------- |
| 1 | Unpaid, request quoted, quote window open | Price, time left, "Continue to Pay" | Opens the confirm sheet. The merchant row shows "CTX" (or the signed request's verified name) and the requesting host, with no warning. |
| 2 | Request being fetched | "Getting CTX's payment request…" | — |
| 3a | Request not fetched (`fetchFailed`, or an error) | The reason | "Try again" fetches it again |
| 3b | Request expired, or its total is not CTX's price (`invalidAmount`: "CTX changed this order's price.") | The reason | "Get a new price" starts a new order at that merchant (or "Choose another store" when the merchant is unknown) |
| 3c | Request refused: off CTX's domains, a signature that fails, an untrusted certificate, malformed, wrong network, an unsupported output, too large | The reason | "Choose another store" |
| 4a | Refused before signing: CTX out of reach, or CTX now names another request | "Payment not sent": "Can't reach CTX. Nothing was paid." or "CTX changed this order's payment request. Open the order again." | "Try again" on the result |
| 4b | The request shown expired before it was signed | The expiry; nothing is signed | "Get a new price" |
| 5 | CTX's link can't be paid here (a request with no payment URL to send the `Payment` to included) | "CTX asks for a payment this wallet can't make. Nothing was paid." | "Choose another store" |
| 6 | CTX repriced the order | "CTX changed this order's price." | "Get a new price" |
| 7 | Quote expired unpaid | "This price expired." | "Buy again" |
| 8 | Marked sent, CTX not told yet (posts left), or the outcome unknown | Chip "Payment submitted". "Your payment may have been sent and could still reach CTX. Check Activity or contact support@ctx.com with order {id}." The list shows "Payment submitted". | Refresh. No Pay, no Delete. |
| 9 | Paid, no post left with CTX still showing it unpaid, or CTX rejected or expired it | Contact CTX, with the order id and the txid copyable | No Pay, no Delete |
| 10 | Acknowledged, then paid, then fulfilled | Progress, then the card | Delete under Details once fulfilled |
| 11 | Rejected with no payment | "Cancelled" | Delete |

A paid order can be deleted only once CTX fulfilled or refunded it. A `Payment` saved without a
mark is dropped on the next read, and the order goes back to row 1 (or row 7 past its window).

## Known limits

- **Send does not know a CTX order's request.** Pasting a CTX order's `r=` link into Send opens it
  under the request's own BIP70 key, not the CTX order's key. So an order already paid from its
  order screen could be paid a second time through Send. The other direction is closed: a request
  already paid through Send is not opened for its order.
  - Closing it means `bip70_open` refusing a link that an open CTX order of the wallet names, with
    "Pay this from its order."
  - `bip70_open` has no wallet id, and a stored order does not keep its `r=` link. So it would need
    the selected wallet passed in, the link kept with the order (or read again from CTX), and a scan
    of that wallet's CTX orders.
  - About 120 to 200 lines.
