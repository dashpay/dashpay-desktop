# Release checklist

> A stable release is cut and signed with [`STABLE-SIGNING.md`](STABLE-SIGNING.md). Where this page has the owner tag it or
> sign its checksums or update manifest by hand, that page wins.

How a release owner cuts `vX.Y.Z` (or a release candidate `vX.Y.Z-rc.N`). Every step comes from the repository as
it is: `.github/workflows/release.yml`, `ci/github/release-*.sh`, the test bar in
[`RELEASE-PLAN.md`](../research/gap-2026-10-31/RELEASE-PLAN.md). Steps marked **when available** need pasta's certificates or keys and are skipped
(and the notes say so) until they exist.

Work through it top to bottom and tick each box in the release's tracking issue or pull request.

## 1. Pick the commit

- [ ] The commit is on `main`. The workflow publishes nothing for a commit that isn't an ancestor of `main`
      (`ci/github/release-decide.sh`, then `release-publish.sh` again).
- [ ] A full CI run is green on that commit (`gh workflow run ci.yml --ref <tag>`, or `--ref main` for its head; the run a merge starts is
      usually the small suite, without Rust tests, Playwright or the Tauri E2E), and Release is green on it. Release no longer runs on a `main` push: run
      `gh workflow run release.yml --ref main` when the chosen commit is main's head (it builds, never
      publishes); for an older commit, tag a release candidate, or push a temporary branch at it and run
      release.yml on that branch (`--ref` takes a branch or tag, not a SHA). Nightly's latest run on `main` is green, or each red job has an issue that says
      why it doesn't block. UI gate and Tauri selftest run only by hand (`workflow_dispatch`): run both on the
      commit and have them green. A release candidate waits only for the full CI run (section 5); run the rest on its
      tag, before the final release.
- [ ] No open blocker or critical issue is tagged for this version.

## 2. Bump the version (one pull request)

The tag must equal the version in `rust/crates/dw-app/tauri.conf.json`: `ci/github/release-version.sh` fails the
run otherwise. The engine reads its own version from Cargo (`CARGO_PKG_VERSION`) and shows dash-qt's "pre-release
test build" warning unless the build version is exactly that, so Cargo and Tauri must agree.

- [ ] `rust/crates/dw-app/tauri.conf.json`: `"version": "X.Y.Z"`.
- [ ] `rust/Cargo.toml`: `[workspace.package] version = "X.Y.Z"`, then `cargo metadata --manifest-path rust/Cargo.toml
      --format-version 1 > /dev/null` to rewrite the workspace crates in `rust/Cargo.lock`.
- [ ] `apps/desktop/package.json`: `"version": "X.Y.Z"` (the npm SBOM's root component).
- [ ] Leave the fixture versions alone (`apps/desktop/src/fixture/scenarios.ts` and the tests that read it): they are
      test data, not the app's version.
- [ ] The release notes, `docs/release/X.Y.Z-notes.md` (section 3), in the same pull request.

A release candidate needs no bump: `vX.Y.Z-rc.N` takes the same `X.Y.Z` and the same notes file. Bump once for the
first candidate.

## 3. Write the notes

`release-publish.sh` uses `docs/release/X.Y.Z-notes.md` as the GitHub release body for `vX.Y.Z` and every
`vX.Y.Z-rc.N`; without the file the release gets a one-line body. A candidate's page starts with a collapsed, generated
list of the features and fixes merged since the last tag, so it doesn't wait for this file (a page over GitHub's limit
goes without the list). Follow [`1.0.1-notes.md`](1.0.1-notes.md):

- [ ] **Easy to scan.** Open on the page: the warnings, a few **Highlights** and a **Download** table with a link per
      system (in a "stable" block: a candidate's file names differ). Everything else is in `<details>` sections by area,
      with a blank line after `<summary>` and before `</details>`.
- [ ] **One line per paragraph and list item.** GitHub shows every line break in a release body, so don't wrap the text.
- [ ] Title `# DashPay Desktop X.Y.Z`, one paragraph on what the app is.
- [ ] **What is in X.Y**: by area, as the user sees it.
- [ ] **Known limitations**: what does not work or behaves surprisingly, in the user's words; signing and
      notarization state (section 6).
- [ ] **How X.Y was tested**: the test bar of section 4 as it was actually run, with OS and build.
- [ ] **Files**: one row per OS with the five bundles (Linux: AppImage, .deb, Flatpak), plus `SHA256SUMS` and the two SBOMs
      (`dashpay-desktop-X.Y.Z-sbom-rust.cdx.json`, `dashpay-desktop-X.Y.Z-sbom-npm.cdx.json`).
- [ ] **Install**: the first-launch steps for each OS (they change once signing exists).
- [ ] **Verify**: `gh attestation verify` and `sha256sum -c` for this version, and a pointer to
      [`verifying.md`](verifying.md).

## 4. Run the test bar

Test the commit that will ship: tag a release candidate (section 5) and test its `-rc.N` files, or, for a version
that skips candidates, the `dist-<os>` artifacts of a release.yml dispatch at the chosen commit (section 1; they
show the test-build warning, and they leave out the stable manifest URL that a signed stable tag build embeds
with `DW_ENABLE_UPDATER=1`, so this test does not exercise the updater; section 7 checks it). The final tag rebuilds the same commit with its own version stamp, so section 7 installs the
published files once more.

The minimal bar (RELEASE-PLAN §1), on public testnet, funded with the `dash-faucet` skill, on the Linux AppImage:

- [ ] 1. Create a wallet, write down the phrase, restore it in a second data folder: same balance.
- [ ] 2. Receive and send tDASH, both in Activity with the fee; Export CSV matches.
- [ ] 3. Register a username; add a contact (a second wallet), accept, pay the contact; both sides show it.
- [ ] 4. Core → Shielded, Shielded → an external shielded address (second wallet), Shielded → Core.
- [ ] 5. Restore an iOS-created testnet phrase holding Platform and shielded funds: all three balances appear; move
      the Platform funds to Core.
- [ ] 6. Start and stop mixing.
- [ ] 7. The Release run's launch checks passed on macOS and Windows (`launch-macos`, `launch-windows` artifacts),
      plus the manual screenshots below.

For 1.0 (RELEASE-PLAN §2, 0.9 and 1.0), also:

- [ ] Interactive QA of every user story on macOS, Windows and Linux (`agentic-qa`), with no open blocker or
      critical; accessibility pass (H-05).
- [ ] Mainnet canary with an iOS user (H-07): name, contact round trip, payments both ways, invitation claim,
      shielded round trip.
- [ ] H-01 security review findings fixed or accepted in writing; the kill -9 matrix (H-03) green.
- [ ] Every user story in `docs/parity.md` done or marked N/A with a reason.
- [ ] Signed with the real release key (section 6): the tag and `SHA256SUMS`. Without the B2 certificates, 1.0 ships
      unsigned binaries with a signed `SHA256SUMS` and the notes say so (RELEASE-PLAN §2, 0.9).

A bug that blocks the bar is fixed before the tag; anything else becomes an issue for the next version.

### Manual screenshots: macOS and Windows

The workflow screenshots only Linux: on the hosted macOS and Windows runners the capture returns a black screen
(release.yml header). A person takes these at release time, from the candidate's files:

- [ ] macOS (a real Mac, Apple silicon or Intel): open the dmg, drag to Applications, first launch. A default
      candidate (rc.6 on) is Developer ID signed, notarized and stapled. On the dmg: `codesign --verify --verbose=2`
      and `spctl --assess --type open --context context:primary-signature -vv`. On the app:
      `codesign --verify --deep --strict --verbose=2` and `spctl --assess --type execute -vv`. `codesign` reports
      `valid on disk`, `spctl` reports `accepted` and `source=Notarized Developer ID`, and `xcrun stapler validate`
      on each reports `The validate action worked!`. The first launch may ask you to confirm an app from the
      internet; it does not use **Open Anyway**. That override is only for a candidate built with
      `DW_RC_MACOS_SIGNING=0`. Then onboarding,
      Home of a testnet wallet,
      Settings ▸ About showing `X.Y.Z`, and Tools ▸ Information with its test-build warning (a candidate shows
      it; the final tag must not).
- [ ] Windows 11 (a real machine or VM): run the installer (the SmartScreen prompt, More info ▸ Run anyway), first
      launch, onboarding, Home, Settings ▸ About, Tools ▸ Information.
- [ ] Light and dark. Testnet data only; no real phrase, no mainnet address with funds.
- [ ] Post them on the release's tracking issue or pull request, committed to a `pr-artifacts/…` branch and linked
      by SHA-pinned raw URLs (the repository's `CLAUDE.md` rule), never to `main`.

## 5. Tag

- **The daily candidate.** `ci/release/cut-candidate.sh` tags one release candidate a day, with nobody's help: from
      02:30 UTC, the newest commit of `main` whose full CI run is green, as the next `vX.Y.Z-rc.N`. It waits for no
      Nightly, notes or manual test, and `main` stays open for merges the whole time. If a candidate's build fails, the
      next one gets the next number. The open issue "Nightly failure: the daily candidate" says when a day has none
      and why, unless an open issue labelled `release-hold` pauses them. Never delete a candidate's tag: the same number would be used again. How it runs: [`docs/ci.md`](../ci.md), "The daily candidate".
- [ ] After a stable release, bump the version (section 2) at once: no candidate is tagged until `main` has a new one.
- [ ] Linux testnet smoke (DEC-1806): on the published candidate's AppImage, and always before the final tag, on the
      candidate whose commit gets that tag. A fresh install and an upgrade from the previous release; create, restore,
      sync, receive and send, and each of the release's headline features once. The evidence goes in the release pull
      request and the release text, never key material (no phrase, no private key, no passphrase).
- [ ] Optional dry run of the whole build without publishing: `git tag v0.0.0-rel<N> <sha> && git push origin
      v0.0.0-rel<N>`. A tag that is not `vX.Y.Z[-rc.N]` builds and never starts the publish job. Delete it after.
- [ ] An extra release candidate by hand: `git tag -a vX.Y.Z-rc.N <sha> -m "DashPay Desktop X.Y.Z-rc.N"`, push it. It
      counts as that day's. It becomes a
      prerelease, never Latest. Its `.dmg` is signed, notarized and stapled in CI with no step of yours
      ([`RC-SIGNING.md`](RC-SIGNING.md), first section). To have the candidate signed by the release signer instead,
      Windows installer and `SHA256SUMS.asc` included, set the repository variable `DW_SIGN_RC=1` **before** pushing the tag and follow [`RC-SIGNING.md`](RC-SIGNING.md)
      (the pinned identities and the version bump must already be on `main`).
- [ ] Final: create a PGP-signed tag with the release key on the same commit as the last candidate (unless a fix landed
      since, in which case cut a new candidate first):

      ```sh
      git tag -s -u <RELEASE_PGP_FINGERPRINT> vX.Y.Z <sha> -m "DashPay Desktop X.Y.Z"
      git tag -v vX.Y.Z
      ```

      Check that `git tag -v vX.Y.Z` reports `Good signature` and that `Primary key fingerprint` matches the
      `RELEASE_PGP_FINGERPRINT` published in the release notes (and that the tagged commit matches `<sha>`). Until the
      release PGP key exists for pre-1.0 releases, fall back to an unsigned annotated tag (`git tag -a vX.Y.Z <sha> -m
      "DashPay Desktop X.Y.Z"`), where GitHub build attestations are the only signature.
- [ ] `git push origin vX.Y.Z`. Never move or re-push a tag that has published: fix forward with a new version.

## 6. What the workflow publishes

The Release run on the tag (`.github/workflows/release.yml`; only the `macos-sign` job of a candidate or a stable tag
reaches signing secrets, CI's Apple credentials):

1. `decide` checks the commit is on `main` and outputs `stable_tag=true` for a pushed final tag `vX.Y.Z` on `main`.
   `macos`, `windows`, `linux` and `flatpak` build and launch-check the unsigned bundles (`macos` also packs
   `dashpay-desktop-X.Y.Z-macos-unsigned.tar.gz` on stable tags for detached signing); `sbom` writes the two SBOMs
   (`ci/github/release-sbom.sh`); `checksums` writes `SHA256SUMS` over all seven files (and `unsigned.SHA256SUMS` on
   stable tags).
2. `publish` (the only job with write permissions):
   - **On `vX.Y.Z-rc.N` (keyless candidate):** attests and publishes the 8 base assets as a prerelease (never Latest,
     no `.asc`, no `latest.json`, unchanged even when `DW_SIGNING_REQUIRED=1`):
     - `dashpay-desktop-X.Y.Z-rc.N-macos-universal.dmg` (signed with CI's Developer ID, notarized and stapled by the
       `macos-sign` job; ad-hoc `"-"` signed and not notarized when `DW_RC_MACOS_SIGNING=0`);
     - `dashpay-desktop-X.Y.Z-rc.N-windows-x64-setup.exe` (unsigned NSIS installer);
     - `dashpay-desktop-X.Y.Z-rc.N-linux-x86_64.AppImage`, `dashpay-desktop-X.Y.Z-rc.N-linux-amd64.deb`, and
       `dashpay-desktop-X.Y.Z-rc.N-linux-x86_64.flatpak`;
     - `dashpay-desktop-X.Y.Z-rc.N-sbom-rust.cdx.json`, `dashpay-desktop-X.Y.Z-rc.N-sbom-npm.cdx.json` (CycloneDX JSON);
     - `SHA256SUMS`;
     - the phone test builds ([`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md)):
       `dashpay-mobile-X.Y.Z-rc.N-android-arm64.apk` (signed by `android-sign` with CI's candidate Android key) with
       `dashpay-mobile-X.Y.Z-rc.N-android-sbom-gradle.cdx.json`, and `dashpay-mobile-X.Y.Z-rc.N-ios-arm64.ipa`
       (unsigned). Each is published only when its job succeeded; the notes name any that is missing.
   - **On `vX.Y.Z-rc.N` with `DW_SIGN_RC=1` (signed candidate, [`RC-SIGNING.md`](RC-SIGNING.md)):** like a final
     tag below, attests the unsigned build inputs (including `dashpay-desktop-X.Y.Z-rc.N-macos-unsigned.tar.gz` and
     `unsigned.SHA256SUMS`) and publishes nothing. `release-publish-signed.yml` later publishes the prerelease with
     9 assets: the 8 above with the `.dmg` and `.exe` signed, plus `SHA256SUMS.asc`; no macOS app archive.
   - **On final `vX.Y.Z` (fail-closed default):** `macos-sign` signs, notarizes and staples the macOS app with CI's
     Developer ID in the detached form (`macos-signed-vX.Y.Z`: the detached signature, the signed `.dmg` and the
     notarized `.app.tar.gz`; `DW_STABLE_MACOS_LOCAL=1` leaves macOS to the signer's Mac). `publish` attests the
     unsigned build inputs and that file (so the signer and `release-publish-signed.yml` can `gh attestation verify`
     them) and holds back publishing until the other detached signatures are attached. An explicit `DW_ALLOW_UNSIGNED_STABLE=1` repository variable overrides this only
     when an unsigned pre-1.0 stable tag is explicitly intended.
3. A tag does not touch `continuous` or the per-build releases of `main`.
4. **Signed stable release publishing ([`SIGNING.md`](SIGNING.md)):** no Windows or PGP private key lives in GitHub
   Actions; CI's Apple Developer ID (`release-signing`) signs the macOS app and Azure Artifact Signing signs the Windows
   installer through OIDC in the approved `stable-signing` job. Pinned signer identities (`docs/release/signing-identities.json`, `docs/release/release-key.asc` and
   `docs/release/release-backup-key.asc`) live in this repository at the tag and fail closed until populated. On
   stable `vX.Y.Z` tags, CI embeds only the stable update manifest URL (`DW_ENABLE_UPDATER=1`; the two OpenPGP keys
   are pinned from `docs/release/`). The release signer takes CI's macOS signature (`ci/release/fetch-ci-macos.sh`;
   with `DW_STABLE_MACOS_LOCAL=1`, Dash Core Developer ID + `notarytool`/`stapler` on the Mac), signs locally on macOS
   (the release PGP key, and the YubiKey Authenticode fallback when Azure is unavailable), stores the detached
   signatures on this repository's branch `detached-sigs/<tag>`, and runs `.github/workflows/release-publish-signed.yml` (on
   `--ref vX.Y.Z` in the secret-less `release` environment). That attaches and verifies every signature against
   the exact attested unsigned build and publishes all **12** final assets (all attested):
   - the 8 base assets above (with signed/notarized macOS `.dmg` and signed Windows `.exe`);
   - `SHA256SUMS.asc` (detached armored PGP signature over the final `SHA256SUMS`);
   - `dashpay-desktop-X.Y.Z-macos-universal.app.tar.gz` (the notarized macOS app archive that updates use, listed in
     `SHA256SUMS`);
   - `stable-update.json` and `stable-update.json.asc`, the stable update manifest that the owner signs with the other
     detached signatures (`scripts/sign-stable-release.sh`, [`STABLE-UPDATES.md`](STABLE-UPDATES.md)). Published
     releases are immutable, so the manifest is on the release from the start; `release-attach.sh` refuses a stable
     release without it.

   No stable release carries `latest.json` (0.3.0 copies read it with a key that is no longer trusted); every script
   refuses one.

### Pinned identities & configuration for stable signing (zero CI secrets)

| Location | Kind | Used by | Purpose | Without it |
|---|---|---|---|---|
| `docs/release/signing-identities.json` | repo file (at tag) | `release-attach.sh`, `release-publish-signed.yml`, stable builds, `sign-stable-release.sh` | Pins 40-hex PGP fingerprints, 10-char `apple_team_id`, and either Azure `windows_signer` (organization and EKU) or the YubiKey `windows_leaf_sha256` via reviewed PR | Fails closed (placeholders rejected) |
| `docs/release/release-backup-key.asc` | repo file (at tag) | stable builds, `sign-stable-release.sh` | The backup key, which stable apps also accept on an update manifest; never verifies `SHA256SUMS.asc` | Only the release key signs manifests |
| `docs/release/release-key.asc` | repo file (at tag) | `release-attach.sh`, `release-publish-signed.yml` | Pinned armored PGP release public key (never loaded from `detached-sigs/<tag>`). A candidate signed in CI is checked against `ci_pgp_fingerprint` and `docs/release/ci-release-key.asc` instead, a separate key that never verifies a stable release ([`CI-SIGNING.md`](CI-SIGNING.md)) | Fails closed |
| `environment: release` | GitHub environment (0 secrets) | `release-publish-signed.yml` | Restricts signed-publish runs to `v*` tags | Manual workflow protection only |
| `DW_ALLOW_UNSIGNED_STABLE` | repo variable (escape hatch) | `release.yml`, `release-publish.sh` | Set to `1` only when intentionally publishing an unsigned pre-1.0 `vX.Y.Z` tag | Final `vX.Y.Z` tags fail closed and wait for signatures |

Rollout steps before 1.0 (full commands in [`SIGNING.md`](SIGNING.md)):

[`STABLE-SIGNING.md`](STABLE-SIGNING.md) is the current runbook.

- **Old updater secrets.** `TAURI_SIGNING_*` and the retired updater secrets do not belong in the GitHub `release`
  environment. `ED322B963B527B21` is retired; there is no stable minisign key to replace it. List that environment's
  secrets and delete any of those names if they are present.
- **Release key and backup key.** Pin `pgp_fingerprint`, `pgp_backup_fingerprint`, `docs/release/release-key.asc`
  and `docs/release/release-backup-key.asc` with `ci/release/pin-release-keys.sh --pgp-fpr … --pgp-backup-fpr …` in a
  reviewed PR. `release-attach.sh` refuses to publish while they are placeholders. At the tag, confirm the files are
  not the placeholders.
- **Before 2028-08-16:** extend the backup key's expiry, re-pin it, and ship a release built from the refreshed
  export ([`STABLE-UPDATES.md`](STABLE-UPDATES.md#the-keys)).
- **Required reviewers.** The secret-less `release` environment has none; the owner (`PastaPastaPasta`) approves a
  stable release in `stable-signing` ([`STABLE-SIGNING.md`](STABLE-SIGNING.md)). The detached signatures need no setup: they go to this repository's branch
  `detached-sigs/<tag>` (`ci/release/push-detached-sigs.sh`).
- **Release candidates:** an ordinary `-rc.N` tag (rc.6 on) ships a Developer ID signed, notarized and stapled
      `.dmg`, an unsigned Windows installer, and no `SHA256SUMS.asc`. The Install notes say so (notarized macOS;
      SmartScreen **More info ▸ Run anyway** on Windows). `DW_RC_MACOS_SIGNING=0` is the ad-hoc macOS exception
      (Gatekeeper right-click ▸ **Open**). With `DW_SIGN_RC=1` a candidate is signed on the detached path instead
      ([`RC-SIGNING.md`](RC-SIGNING.md)), and its notes get the wording from the comments marked `SIGNED` in
      `1.0.0-notes.md`.

## 7. Verify what was published

On a machine with `gh` logged in, in an empty directory:

```sh
sha=$(gh api repos/dashpay/dashpay-desktop/commits/vX.Y.Z --jq .sha)   # the tag's commit
gh release download vX.Y.Z --repo dashpay/dashpay-desktop
ls | wc -l                                  # 8 (12 signed: +SHA256SUMS.asc, +.app.tar.gz, +stable-update.json(.asc))
sha256sum -c SHA256SUMS                     # every file OK
for f in *; do
  gh attestation verify "$f" --repo dashpay/dashpay-desktop \
    --signer-workflow dashpay/dashpay-desktop/.github/workflows/release-publish-signed.yml \
    --source-ref refs/tags/vX.Y.Z --source-digest "${sha:?no commit for vX.Y.Z}"
done
# For keyless candidates (vX.Y.Z-rc.N) or unsigned releases, use
# --signer-workflow dashpay/dashpay-desktop/.github/workflows/release.yml instead.
jq -r '.metadata.component.name, (.components | length)' dashpay-desktop-X.Y.Z-sbom-*.cdx.json
```

- [ ] Base assets (8: 5 bundles, 2 SBOMs, `SHA256SUMS`; on a signed stable release also `SHA256SUMS.asc`, the
      `.app.tar.gz`, `stable-update.json` and `stable-update.json.asc`, 12 in all; never `latest.json`), `SHA256SUMS`
      checks, every file verifies against the tag and its commit.
- [ ] On a signed release, and on a default release candidate's macOS disk image: `codesign --verify --verbose=2`
      on the dmg and `codesign --verify --deep --strict --verbose=2` on the app report `valid on disk`;
      `spctl --assess --type open --context context:primary-signature -vv` on the dmg and
      `spctl --assess --type execute -vv` on the app report `accepted` with `source=Notarized Developer ID`;
      `xcrun stapler validate` on each reports `The validate action worked!` ([`verifying.md`](verifying.md)). A signed release
      also has `gpg --verify SHA256SUMS.asc SHA256SUMS` reporting `Good signature` for the published primary key
      fingerprint, and Windows `Get-AuthenticodeSignature` reporting `Status: Valid` on the NSIS installer. A default
      candidate has neither `SHA256SUMS.asc` nor a Windows signature (`Status: NotSigned`).
- [ ] Both SBOMs parse, name `dw-app` and `dashpay-desktop` at `X.Y.Z`, and hold no machine path
      (`grep -c 'file:///' dashpay-desktop-X.Y.Z-sbom-*.cdx.json` prints 0 for each).
- [ ] The release is marked as the notes intend (full release, or prerelease for a candidate), the body is
      `X.Y.Z-notes.md`, and the final tag is Latest.
- [ ] Install each bundle once more from the published files (the screenshots of section 4 can be these):
      Settings ▸ About shows `X.Y.Z`, and Tools ▸ Information shows no test-build warning on the final tag.
- [ ] The stable manifest names this release and verifies: `gh release download vX.Y.Z -p 'stable-update.json*'`,
      `gpg --verify stable-update.json.asc stable-update.json` (release key or backup key), and
      `jq '.version, .expires, .platforms[].url' stable-update.json` shows `X.Y.Z`, a future expiry, and every URL under
      `/releases/download/vX.Y.Z/`. Once the release is Latest:
      `curl -sL https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json | jq .version`.
- [ ] The previous stable release (1.0 or later), installed as an AppImage, finds the update in Settings ▸ About ▸
      Check for updates, installs it and restarts into `X.Y.Z` (and the same on macOS and Windows).
      `ship.sh` starts this for macOS and Linux. For Windows: `gh workflow run rc-smoke.yml -f tag=vOLD -f sha=<its commit>
      -f update_to=X.Y.Z -f update_sha=<its commit>`, and before it is Latest also `-f update_sums=<SHA-256 of its SHA256SUMS>`
      with `-f signing=<signing run>` while the files are not published. Nobody has to be at a machine. It compares the
      balance of the test wallet that the macOS and Linux app tests pay from, so it waits for those runs, and they for it.
### Before a stable release becomes Latest

The three app tests that `ci/release/ship.sh` starts cover a new install. This plan covers people who already have a
wallet. `ci/release/promotion-gate.sh` asks for its result when a stored format of the wallet changed, and names the
versions to start from: Latest, and versions that were taken back after it, because copies of those stay installed.
Go through the plan once for each of them. If no format changed, or no version is out yet, the gate doesn't ask.

Run it on testnet with the final files. It ends when every step has passed, not after a set time. It can start as soon
as the tag's build is done, because the Linux and macOS files don't change afterwards, and the Windows installer only
gets its signature. `ci/release/ship.sh` says so and prints the line for the result.

- [ ] 1. In the old version, make a wallet with a payment received and one sent, a DashPay username, a contact and a
      Shielded balance, and a second wallet with a payment. Lock a coin, label an address, make a payment request and
      change a setting. Note all of it with the balances and the Activity rows, and make a backup. Keep a copy of the
      data folder.
- [ ] 2. Open the same data with the new version. It unlocks with the same passphrase, says it is up to date, and shows
      the same balances (Dash, Platform and Shielded), Activity rows, username, contact, locked coin, label, payment
      request and setting.
- [ ] 3. Quit and start again during the first start after the update, while it syncs and right after it has caught up,
      and once more after ending it with `kill -9` during the sync. Balances and Activity stay the same each time.
- [ ] 4. Close the second wallet and open it again. Its balance and Activity stay the same.
- [ ] 5. Send a payment and receive one. Both show in Activity and are confirmed.
- [ ] 6. Send a payment in the old version, quit before it is in a block, and update. It shows once and is confirmed.
- [ ] 7. Restore the backup of step 1 and the recovery phrase, each in an empty data folder: same balances.
- [ ] 8. Copy a data folder that the new version has used, and open the copy with the old version. Write down what
      happens. It doesn't have to work, but the release notes say so if it doesn't.
- [ ] 9. What this version says it fixes and what its notes warn about: check each entry that a new install or CI can't
      show.

A step that fails holds the release until somebody knows why. If the version is at fault, take it back and ship the next
one.

When every step has passed, write the result, before or after the signing. Check first that the files you tested are the
ones the line names: `ci/release/build-files.sh` downloads and checks the files of a build and prints the checksum over
them, and the published ones are in `SHA256SUMS`. Write the result in an issue or a comment of this repository, with an account that can write to it:
the systems, the date, what step 8 showed, and which steps did not run on which system. It is public, so leave out
addresses and anything about your own wallets. Add one of these lines for each version you started from. `ship.sh`
prints the first, for the files of the build, and the gate prints the second, for the published ones:

```text
Test plan passed: vOLD to vX.Y.Z, build files <checksum that build-files.sh prints>
Test plan passed: vOLD to vX.Y.Z, SHA256SUMS <SHA-256 of SHA256SUMS>
```

Give its address to `ci/release/ship.sh` or `ci/release/promote.sh` as `--plan-result URL`. The gate checks the line, the
checksum and the author's access, and the release page links the result.

### Once it is Latest

- [ ] Update the README's tagged-release mention if it names a version.

## 8. Rollback

A published release cannot be made unpublished for people who downloaded it, and its attestations stay valid for its
bytes. So:

- [ ] A bad release: take it back at once with `ci/release/promote.sh --take-back vX.Y.Z --reason "<what is wrong>"
      --repo dashpay/dashpay-desktop`. It becomes a prerelease again with a warning at the top of its page, and the
      release before it, if there is one, is Latest. Check the Releases page. Then ship the fix as `vX.Y.(Z+1)`.
- [ ] The bad release is also what stable copies are offered while it is Latest. Marking it as a prerelease (above)
      takes it out at once: the app reads the Latest release's `stable-update.json`. Copies that already installed it
      stay on it (no downgrade is ever offered), so the fix ships as a newer version. If the release made Latest again
      has no manifest, or an expired one, Settings says that no update information is published until the fix is out.
- [ ] Delete the release (`gh release delete vX.Y.Z --repo dashpay/dashpay-desktop --yes`) only when
      its files must not be downloaded at all (for example, they lose funds). Keep the tag: the version is used and
      is never re-cut with other bytes.
- [ ] A publish job that failed half way: `release-publish.sh` refuses a release that exists but is incomplete
      ("finish or delete it by hand"). Delete that release (not the tag) and re-run the failed jobs of the same
      Release run; it rebuilds nothing it already has.
- [ ] A tag pushed by mistake that has not published (the run is still building): cancel the run, then
      `git push origin :refs/tags/vX.Y.Z` and `git tag -d vX.Y.Z`.
- [ ] The repository setting "Immutable releases" is **on**: a published release's files cannot be replaced. The candidate
      feed is a file on the branch `update-feed` ([`updater.md`](updater.md)), so nothing needs it off. A published release
      cannot be fixed in place: ship the fix as a new version.
