# Money figures (phone and window) and the one review layout (phone)

The figures below hold on a phone and in a window alike; the review layout is a phone's. The acceptance helpers are
`apps/desktop/e2e/mobile/moneyGeometry.ts` (the amount row) and `apps/desktop/e2e/mobile/reviewGeometry.ts`
(the review).

## Figures

- **Two forms.** A list, a balance, a caption or a label uses the short form (`brief`): 2 decimals at 1 coin
  or more, up to 4 below, and a non-zero amount under that reads as a bound ("<0.0001"). A row of a review or
  confirm the user confirms uses the exact form (`exact`): every duff, trailing zeros trimmed. A review never
  shows the short form.
- **Signs.** A debit's minus is U+2212. A bound ("<0.0001", "< $0.01") is isolated so right-to-left text
  cannot mirror it.
- **A window writes them the same.** The whole amount behind a short one is a hover away (its `title`) in Activity, on
  Home's total and beside Send's Review, and is what a review, a result and a transaction's details show. Send's Total
  keeps four decimals whatever its size, so the fee shows in it. A window's value in a currency is of the whole amount;
  a phone's is of the amount shown.
- **Decimal places.** Two is the default and means the rule above. A higher setting is the decimals the short form
  keeps; at 8 nothing is cut.
- **What stays exact.** A field's text, a minimum the wallet asks for, a request's amount, the coin tables (padded on a
  phone, so a column lines up), exports and what is copied.

## The review

- **One layout.** A headline (what arrives), then a card of rows that each read as a label at the start and a
  value at the end of one line. Who is paid keeps its label on the first line, and the address wraps under
  itself, never elided. A long figure keeps its digits and takes its unit to the next line.
- **One Total.** Every review where money leaves has one Total row.
  - It is marked `.review-summary-total` only when its figure is what the authorisation binds: "Total" when
    the grant is exact, "Total, up to" with the cap when the grant is a cap.
  - Where Platform may take more than the cap (its metered fee has none, as on Platform to Shielded and Top
    Up from Platform), the Total is the estimate ("Total, about"), unmarked (`.review-summary-sum`).
  - Send that also accepts a contact request is unmarked too (`.review-summary-sum`): a second grant, for
    Platform, rides along with the payment's.
- **Rounding.** What leaves rounds up to the duff, so a Total never reads below what is signed. What arrives
  rounds down, and the fees take the difference, so the rows add up.
- **The one exception.** A Total never reads above the balance it is taken from, as that balance is shown
  (rounded down). So a Total within a duff of a balance with part of a duff (a Max, or a typed amount that
  comes to the same) reads as the balance itself, up to 999 credits below what it binds; the two rules
  cannot both hold there. The row keeps its mark: its figure is the whole balance as shown, and what it
  binds is never more than that balance. Example: a Max over a balance of
  124,999,999,200 credits reads 1.24999999, the balance as shown, not 1.25000000. When the balance itself
  is whole duffs (the fixture's 1.25 tDASH, whose Max leaves 800 credits under a duff), the rounded-up Total
  and the balance read the same, and both rules hold.

  Where it applies: every review whose amount can be the whole of a balance held in credits, which can
  carry part of a duff. Each passes that balance (`takenFrom`, `takenDuffs`):
  - a payment or move from Shielded (Pay, Unshield, Shielded → Platform): the Shielded balance;
  - Withdraw (Platform → Dash wallet), which always takes the whole Platform balance: the Platform
    balance Home shows (`movableCredits`), so the Total reads as the amount field does;
  - Platform → Shielded: the same Platform balance;
  - Top Up from Shielded: the Shielded balance;
  - an identity's withdrawal (My Profile ▸ Withdraw, Max): the identity's credit balance.
  - Pay's two-step payment from Shielded or Platform to a Dash address (Send Max): step 1's credits,
    against the source's balance as From shows it (`useRouteSourceBalance`: Shielded's, or Platform's
    `movableCredits`), in the confirm sheet's Total and the phone footer's.

  Reviews taken from the Dash wallet (Shield, Top Up from Dash, Send, Move mixed, Return to Core) take
  whole duffs, so their Totals never fall within a duff of a balance. Top Up from Platform's Total is an
  estimate that rounds down, so it never reads above the balance either.
- **Headlines.** A headline never hedges an exact figure, and always hedges an estimate ("about") or a
  bound ("at least").
