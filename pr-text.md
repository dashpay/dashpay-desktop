On Send, press Max just as the app recognizes a Shielded address you pasted, or as you clear one: the press was lost and the amount stayed empty. The same happened on phones and in windows.

Send had two amount fields, one for the Dash wallet and one for the other balances. When the address was recognized, one was taken away and the other put in its place. A press that began on the first field's Max ended on the second's, so neither was clicked.

## What the app does now

- Max fills in the amount, also when the address is recognized between press and release. It is the most the form can send as it is then.
- Nothing looks different, so there are no pictures.

## How

- `SendAmount` (`PayFromBalance.tsx`) draws both amounts, so the field and its Max stay the same elements when the form changes. What each shows is as before.
- Platform addresses and payments to other chains still draw their own field. Platform's Max is a switch, not a button.

## Visual and e2e

Visual: 604 passed, 0 failed; e2e amount-stays.spec.ts: 60 passed, 0 failed (phones and windows) at ff953a58d21025fe8319f4a09219af2fb4577f68

## Tests

`amount-stays.spec.ts`, in windows and on phones:

- Max pressed while the form turns from the Dash wallet to Shielded, and back. On `main` (83782d2cb4) all 30 tries fail.
- An amount half typed while the form turns goes on where it was. That works on `main` too; the test keeps it so.

At ff953a58d2: type check, lint, all 7,666 unit tests, `pnpm build` and `pnpm build:fixture` pass. The suites around Send, contacts, usernames, mixed coins, Shielded, Platform and fiat:

- Windows: 5,618 passed, 1 failed. The browser crashed in `send-pick-instant.spec.ts` (WebKit). Passed in 12 repeats.
- Phones: 2,884 passed, 1 failed. `username-vote-closed.spec.ts` (WebKit) stayed on Join DashPay's first step after Continue, a page this change doesn't touch. Passed in 10 repeats.

## Checklist

- [x] Tests cover the change.
- [x] No new text.
- [ ] Release note.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
