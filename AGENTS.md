# Agent rules for dashwallet-desktop

## No visible UI on the developer's Mac

The developer works on this machine while agents build and test. These rules override any task prompt.

- Do not open windows, apps, panels or prompts on the host. That rules out:
  - `open`, `osascript`, and launching the desktop app (`pnpm tauri dev`, `DashPay Desktop.app`) with a visible window;
  - running Simulator or Codex computer use;
  - anything that triggers Touch ID, Keychain, notification-permission or file-panel dialogs.
- Do visual QA offscreen only: Playwright on the fixture backend in the pinned Playwright image (`apps/desktop/scripts/e2e-docker.sh`; `DW_VISUAL=1` for the visual spec). Write PNGs with `DW_WRITE_SCREENSHOTS=1` and look at them with the Read tool.
- Tests that touch the real Keychain, Touch ID or notifications must be opt-in behind an environment variable and must not run by default.
- Do Linux GUI checks of the real app under Xvfb or in Docker (`apps/desktop/scripts/e2e-tauri.sh` under `xvfb-run`, `apps/desktop/scripts/atspi-walk-docker.sh`); nothing appears on the host.

## UI artifacts on every UI pull request

Every pull request that changes anything a user sees (the renderer, styles, icons, copy) carries its UI artifacts on the PR itself, in the description or a PR comment:

- screenshots or a short recording of every changed state, in light **and** dark;
- before and after for any state that changed: "before" from the exact base revision, "after" from the PR head;
- fixture data only: no real seeds, keys, addresses tied to real funds, or private hostnames or IPs. Open every image before you upload it;
- images committed to a non-main assets branch (for example `pr-artifacts/pr<N>`), never to `main`, and linked inline by raw URLs pinned to that branch's commit SHA;
- each image captioned with its state and the revision it was shot at.

A local screenshot run, committed visual baselines, or "N states shot" in the description does not count.

## Every string in every language

The app ships in English and 13 translations, all complete, and the required renderer check fails when one is not.
A pull request that adds or changes a string in `apps/desktop/src/i18n/catalog/` carries its translations, from
`apps/desktop`, once the English is final and `main` is merged in:

1. `node scripts/i18n.mjs export` writes the missing and changed texts, with their context, to `.i18n/`.
2. A Claude Sonnet 5.6 subagent translates each file it names ("Translate <file>. It says how.") and imports its answer.
3. A second Sonnet, which did not translate them, reads texts about money, keys, backups, deletion or unknown outcomes.
4. Commit `src/i18n/locales/` with the string.

Never copy English into a translation, and never edit `sources.json` by hand. `node scripts/i18n.mjs keep <key>` is for
an English typo whose meaning did not change. Longer languages (German, Russian, French) need the same room as English:
wrap or grow, never cut. `docs/design/LOCALIZATION.md`,
"In your pull request", has the steps and what a reviewer checks.

## Decide and land

Agents run this project from the idea to the merge. The repository owner does not answer questions from work threads.
This section says who decides; it lowers no check, review or release rule.

- Decide it yourself. Take the option you would recommend and say so in the pull request or your report.
- A pull request lands by default. When its checks are green and its reviews are in, hand it to the product owner
  thread, which runs the merge gate and merges. Never ask whether you may merge, and never post the gate's status
  yourself.
- When you cannot decide, ask the product owner thread. What it cannot decide goes to the product manager. Only the
  product manager may take a question to the owner, and only when every agent before it agrees that it needs them.
- Do not end with a question or a list of open points for the owner. Send them to the product owner thread, and go on
  with the work that does not depend on the answer.
- Agents never approve the signing of a stable release and never spend money. Those requests go up the same way.

## Product scope

This app is the DashPay wallet on the desktop: the iOS and Android wallets, adapted to macOS, Windows and Linux. It is not a full replacement for Dash Core. Dash Core (dash-qt) stays the power-user tool. The authoritative scope is `docs/design/DASHPAY.md` (DEC-01, §5a); the task plan is `docs/design/ROADMAP.md`.

- Build first: what the mobile apps do. That means the DashPay identity, username, contacts and payments flows; send and receive; history; CoinJoin; backup and restore; security (PIN or password, biometrics, auto-lock); the iOS tools and settings.
- Add a Dash Core feature only when an ordinary wallet user on a desktop would miss it. Examples: coin control, PSBT, sign and verify messages, CSV export, and opening a dash-qt wallet to move funds.
- Add the wallet-holder masternode and governance flows (milestone MG, release 1.1), after the DashPay core. They are owner-side only (DASHPAY §5a). In scope:
  - governance: proposal list and detail; voting yes/no/abstain with the wallet's masternode voting keys, one or many masternodes at once; creating a proposal (collateral transaction, confirmations, submit, resume); the governance clock, superblock dates and budget;
  - my masternodes: masternodes whose collateral, owner, voting or payout key is in this wallet; tracking any masternode and attaching its keys; status from the SPV masternode list; payouts attributed in history; evonode status and claimable credits; evonode Platform credit withdrawal to the payout address;
  - the registration wizard: ProRegTx for regular masternodes and evonodes, with collateral funded new, from an existing UTXO, or held externally and proven with a signed message. The operator's public key, service address and Platform node details are entered as the operator gives them; a self-operator may fill the operator key from this wallet's masternode keychain;
  - ProUpRegTx: the owner changes the voting, payout or operator key;
  - v24 shared masternodes: creation (2-8 shares), reward-address change, key rotation, dissolution, standby;
  - optional: voting on contested DPNS names with the wallet's masternode voting keys.
- Leave to the Rust node and its CLI: operator and server tasks. Do not build UI for these. If a task asks for one, say so in your report rather than building it:
  - running a masternode or evonode, node administration, and debug and peer tools beyond the existing console;
  - operator-key-signed transactions: ProUpServTx (service updates, including "Unban" after PoSe) and ProUpRevTx (revocation);
  - generating or holding an operator BLS secret for a node the wallet does not derive, and Platform node operation.
- The wallet never signs with an operator key, and it generates no operator secret outside the existing keychain reveal flow.
