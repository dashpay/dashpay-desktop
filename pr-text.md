The form says when a username is paid at a public address. The review, where the payment is confirmed, didn't. And on small phones the review opened with its warning about high fees out of view, under the number pad.

## What the app does now

- **Public address:** the review says it in the form's words: "@name receives this at a public Dash address. Payments to it can be linked." It is there for a public Dash or Platform address, whichever balance pays, and is about the address this review pays. Payments in Shielded, to contacts and to plain addresses don't have it, as in the form.
- **High fees, on a phone:** "Fees are 32% of this amount." now stands right under the network fee instead of in a box below the list. So it is in view when the review opens, on every phone size tested. Before, it was not on a 360 × 640 phone. Same words, same warning background. In a window the box stays where it was.
- **Narrow phone, larger text:** for a username with both lines the card can be too tall for the number pad. The review then opens at its top, with everything in view, and the number pad is a scroll away, as long reviews already do. Tested sizes where this happens, at text × 1.3: 360 × 640, and 360 × 740 on Android.

No new text to translate.

## Where the warning shows

Every payment that uses this review, once each: Send (addresses, usernames, contacts), payment requests, gift cards and swaps. The sheets for funding Platform, moving from Platform and Shielded have their own warning and are unchanged.

## Before and after

Test data only.

| | Before (`main`, d6d07ed387) | After (0230f1c07e) |
|---|---|---|
| iPhone, a username, with the warning, 390 × 844, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-light-fees-user.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-light-fees-user.png" width="200"> |
| iPhone, a username, with the warning, 390 × 844, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-dark-fees-user.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-dark-fees-user.png" width="200"> |
| Android, a username, with the warning, 390 × 844, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-light-fees-user.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-light-fees-user.png" width="200"> |
| Android, a username, with the warning, 390 × 844, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-dark-fees-user.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-dark-fees-user.png" width="200"> |
| iPhone, the same, 360 × 640, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-light-fees-user-small.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-light-fees-user-small.png" width="200"> |
| iPhone, the same, 360 × 640, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-dark-fees-user-small.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-dark-fees-user-small.png" width="200"> |
| Android, the same, 360 × 640, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-light-fees-user-small.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-light-fees-user-small.png" width="200"> |
| Android, the same, 360 × 640, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-dark-fees-user-small.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-dark-fees-user-small.png" width="200"> |
| iPhone, the same, 360 × 640, text × 1.3, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-light-fees-user-large.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-light-fees-user-large.png" width="200"> |
| iPhone, the same, 360 × 640, text × 1.3, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-dark-fees-user-large.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-dark-fees-user-large.png" width="200"> |
| Android, the same, 360 × 640, text × 1.3, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-light-fees-user-large.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-light-fees-user-large.png" width="200"> |
| Android, the same, 360 × 640, text × 1.3, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-dark-fees-user-large.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-dark-fees-user-large.png" width="200"> |
| iPhone, an address, with the warning, 360 × 640, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-light-fees-address.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-light-fees-address.png" width="200"> |
| iPhone, an address, with the warning, 360 × 640, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-dark-fees-address.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-dark-fees-address.png" width="200"> |
| Android, an address, with the warning, 360 × 640, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-light-fees-address.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-light-fees-address.png" width="200"> |
| Android, an address, with the warning, 360 × 640, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-dark-fees-address.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-dark-fees-address.png" width="200"> |
| iPhone, a 63-letter username in French, 390 × 844, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-light-long-fr.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-light-long-fr.png" width="200"> |
| iPhone, a 63-letter username in French, 390 × 844, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/iphone-dark-long-fr.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/iphone-dark-long-fr.png" width="200"> |
| Android, a 63-letter username in French, 390 × 844, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-light-long-fr.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-light-long-fr.png" width="200"> |
| Android, a 63-letter username in French, 390 × 844, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/android-dark-long-fr.png" width="200"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/android-dark-long-fr.png" width="200"> |
| Window, paid from the Dash wallet, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/window-light-core.png" width="360"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/window-light-core.png" width="360"> |
| Window, paid from the Dash wallet, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/window-dark-core.png" width="360"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/window-dark-core.png" width="360"> |
| Window, paid from Platform, light | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/window-light-platform.png" width="360"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/window-light-platform.png" width="360"> |
| Window, paid from Platform, dark | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/before/window-dark-platform.png" width="360"> | <img src="https://raw.githubusercontent.com/dashpay/dashpay-desktop/f4b5865b2be40d41ac579c9882d6ef42b21251e3/after/window-dark-platform.png" width="360"> |

## Visual and e2e

Visual: 604 passed, 0 failed; e2e confirm-pin-keys.spec.ts + review-public-recipient.spec.ts: 259 passed, 0 failed (phones and window) at 0230f1c07e7eeebfef224a2d0c57d31ca26f9447

## Tests

- `e2e/reviewPublic.ts`, in a window and on phones: each balance that can pay a public address, the payments without the line, a username paid in Shielded (their Shielded address is paid), a form that changes behind the open review, and nothing moving from the first frame on.
- `e2e/mobile/confirm-pin-keys.spec.ts`, on four phone sizes at text × 1 and × 1.3, for a username and an address: Total, the fee, the warning and the line are in view at opening, and the amount and every key can be reached by scrolling. Also the longest username in French, and the warning whole in every language at 320 wide and the largest text.

At 0230f1c07e: type check, lint, all 7,659 unit tests, `pnpm build` and `pnpm build:fixture` pass.

The wide run was at 52d5f10ec7, before the last merge of `main` (#3410, and Rust):

- Windows: 5,627 passed, 0 failed (Send, contacts, usernames, mixed coins, Shielded, fiat, languages).
- Phones, the same areas: two tests of `review-locales.spec.ts` ("resume-sent at 360 × 640") failed once on a machine that stood still for more than five seconds, before they reached what they check; both passed when repeated. Everything else passed.

## Checklist

- [x] Tests cover the change.
- [x] No new text.
- [ ] Release note.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
