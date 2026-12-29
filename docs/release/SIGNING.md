# Release signing runbook (stable 1.0+ — Dash Core detached-sigs model)

> **Changed for 1.0.0 (owner, 2026-12-21): follow [`STABLE-SIGNING.md`](STABLE-SIGNING.md) to cut a stable release.**
> CI signs `SHA256SUMS` and the stable update manifest with a stable key of its own, in the `stable-signing`
> environment. The passages below that have the owner sign those two by hand, or that say no stable PGP key enters
> GitHub Actions, describe the earlier model. The rest still applies: how signatures are detached, attached, checked
> and published, and how the installer is signed on the YubiKey.

Stable releases of DashPay Desktop follow the Dash Core signing model (`dashpay/dash` `contrib/` and
`dashpay/dash-detached-sigs`): **for a stable release, no Windows, PGP, or stable updater private key enters GitHub
Actions.** The one key CI uses for a stable release is CI's Apple Developer ID (team `44RJ69WHFF`), the same one that
signs every release candidate (see [CI-signed macOS app](#ci-signed-macos-app-stable-tags) below). CI builds unsigned
artifacts and attests them; the `macos-sign` job signs, notarizes and staples the macOS app in the detached form the
signer's Mac would make; the release signer takes that macOS signature, signs Windows on the YubiKey PIV code-signing
certificate, and signs `SHA256SUMS` and the stable update manifest with the DashPay Desktop release PGP key, stores
the small detached signatures in this repository on the branch `detached-sigs/<tag>` (`ci/release/push-detached-sigs.sh`), and a
zero-secret verification/attach step (`ci/github/release-attach.sh` / `.github/workflows/release-publish-signed.yml`)
verifies, re-attaches, attests, and publishes the final release. A stable release carries no `latest.json` and no
minisign signature. Its stable update manifest is signed with the release key or the backup key on the signer's
machine, with the other detached signatures, and is published with the release
([`STABLE-UPDATES.md`](STABLE-UPDATES.md)). The signer's copy-paste checklist for 1.0 is
[`STABLE-SIGNING.md`](STABLE-SIGNING.md).

Release candidates (`vX.Y.Z-rc.N`) are signed in CI by default ([`RC-SIGNING.md`](RC-SIGNING.md), first section).
The `macos-sign` job signs, notarizes and staples the `.dmg` with CI's Developer ID, and the
`dashpay-desktop-rc-feed` job signs the candidate update feed (`latest.json`, with the notarized `.app.tar.gz`)
with CI's candidate updater key, both in the `release-signing` environment. The Windows installer and the Linux
bundles stay unsigned, and there is no `SHA256SUMS.asc`: 10 assets with GitHub Sigstore build provenance
attestations. `DW_RC_MACOS_SIGNING=0` and `DW_RC_UPDATER=0` turn those two jobs off (8 keyless assets, as rc.1 to
rc.5). A candidate opts in to the detached path instead with the repository variable `DW_SIGN_RC=1` set before its
tag is pushed; it then publishes 9 assets (signed `.dmg` and `.exe`, `SHA256SUMS.asc`, no updater feed), signed on
the signer's Mac ([`RC-SIGNING.md`](RC-SIGNING.md)) or by `release-sign.yml` in the `release-signing` environment
with the Windows signature still made on the YubiKey ([`CI-SIGNING.md`](CI-SIGNING.md)). The `main` per-build
prereleases and `continuous` are no longer published (merges stopped starting Release on 11-25). Of a stable
release, CI signs only the macOS app.

### CI-signed macOS app (stable tags)

By default `release.yml` runs `macos-sign` on a stable tag `vX.Y.Z` too (decide: `sign_macos`), in the
`release-signing` environment, with the same secrets and variables as a candidate (`APPLE_CERTIFICATE`,
`APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8`; `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`). It builds nothing. It runs
`ci/release/sign-macos.sh`, the script of step 3 below, on the unsigned `.app` archive the run packed, with CI's
Developer ID and the App Store Connect API key in place of the signer's Keychain identity and `dash-notary` profile.
That makes the three things step 3 makes on the Mac: the detached signature `osx/DashPay Desktop.app/`, the notarized
`dashpay-desktop-<version>-macos-universal.app.tar.gz` that the stable update manifest names, and the signed,
notarized, stapled `.dmg`. It launches the signed app out of the signed `.dmg` for 30 s, as for a candidate, and
uploads the three in one file, `dashpay-desktop-<version>-macos-ci-signed.tar`, as the run artifact
`macos-signed-v<version>`. The `publish` job attests that file with the unsigned inputs.

The tag stays on the detached path (decide: `detached`): the run publishes nothing, and `dist-macos` and
`unsigned.SHA256SUMS` still hold the unsigned `.dmg`. The signer runs `ci/release/fetch-ci-macos.sh` instead of
`sign-macos.sh` in step 3. Everything after that is unchanged: the final `SHA256SUMS` and `SHA256SUMS.asc` list CI's
signed `.dmg` and notarized `.app.tar.gz`, the stable update manifest is signed offline from those same files,
`detached-sigs/<tag>` carries CI's `osx/` beside the YubiKey's `win/`, and `release-attach.sh` checks CI's signature
exactly as it checks one made on the Mac (pinned team ID, notarization, staple, byte-identical re-attachment onto
CI's attested unsigned app, the `.dmg`'s interior). Windows Authenticode, `SHA256SUMS.asc` and the stable update
manifest are still signed only on the signer's machine; a stable release still never carries `latest.json`; and the
stable app still embeds the stable update manifest URL (`DW_ENABLE_UPDATER=1`).

To sign a stable tag's macOS app on the Mac instead, set the repository variable `DW_STABLE_MACOS_LOCAL=1` before
the tag is pushed: `macos-sign` then skips the tag and step 3 runs `sign-macos.sh` as written. `DW_RC_MACOS_SIGNING`
applies to candidates only, and `DW_ALLOW_UNSIGNED_STABLE=1` (an unsigned stable override) signs nothing.

If `macos-sign` fails on a stable tag, `checksums` and `publish` do not run, so nothing is attested and step 2 cannot
start. Re-run the failed jobs for a passing outage (`gh run rerun <run> --failed`, which keeps CI signing). To sign
macOS on the Mac instead, set `DW_STABLE_MACOS_LOCAL=1` and re-run all jobs (`gh run rerun <run>`), so that `decide`
reads the variable again; the build starts over. If `fetch-ci-macos.sh` refuses CI's signature in step 3, the inputs
`fetch-unsigned.sh` verified are still good: sign them with `sign-macos.sh` as below.

Every release build compiles from its checkout and the lockfiles: the `release.yml` build jobs restore no Rust or
pnpm cache, nor any other Actions cache (runs on main write the caches a tag's run reads, and restoring one can
write any file on the runner), and every third-party action is pinned to a commit SHA. `ci/github/workflow-lint.py`
enforces both on every pull request.

> **Nightly track:** automated nightly signing (separate macOS Developer ID cert + revocable API key in CI,
> unsigned Windows, separate CI updater key, separate bundle ID and app name `"DashPay Desktop Nightly"` for
> side-by-side install, plus cross-channel key-rejection tests) is tracked in issue #781 and not built: there is no
> nightly update feed.

---

## Reproducibility status (plain statement)

**None of the CI build targets are byte-for-byte reproducible today** (there is no Guix or hermetic build
container yet):

| Target | Reproducible today? | Why |
|---|---|---|
| Linux AppImage, `.deb`, Flatpak | **No** | The AppImage and `.deb` are built on hosted `ubuntu-22.04` (glibc 2.35 floor, #2155) and the Flatpak on `ubuntu-24.04`, with live apt packages. The AppImage bundles the pinned WebKitGTK (`ci/github/webkitgtk.pin`) built from source on 22.04 by the `webkitgtk` job of the release's run or of an earlier `release.yml` run on `main` with the same pinned inputs, at most 30 days old (#2160), not 22.04's own 2.50.4; a WebKitGTK update is a pin bump there. The renderer loads only the app's own content (CSP `default-src 'self'`), runner timestamps, and non-hermetic `linuxdeploy` / `dpkg-deb` / `flatpak-builder` metadata. |
| macOS universal `.dmg` / `.app` | **No** | Built on hosted `macos-latest` and packed on `macos-15-intel`, with Xcode/SDK updates, Vite/Rust timestamps, and non-deterministic `hdiutil` HFS+/APFS volume UUIDs and timestamps. |
| Windows NSIS `.exe` | **No** | Built on hosted `windows-latest` with MSVC/Windows SDK/NSIS timestamps. |

**What IS deterministic and cryptographically bound:**

- CI attests every unsigned build file and `unsigned.SHA256SUMS` with GitHub Sigstore build provenance
  (`actions/attest-build-provenance`) before the signer downloads them.
- `ci/github/release-attach.sh` verifies that the unsigned CI inputs match `unsigned.SHA256SUMS` before
  attaching any signature.
- Re-attaching `win/dashpay-desktop-<ver>-windows-x64-setup.exe.pem` via `osslsigncode attach-signature`
  reproduces the **exact signed Windows `.exe`** byte-for-byte on both macOS and Linux.
- Re-attaching `osx/DashPay Desktop.app/` via `ci/github/macos-detached-sig.py apply` verifies every non-signature
  file and every non-signature Mach-O byte is unchanged, reproduces the **exact signed, notarized, stapled
  `DashPay Desktop.app`** byte-for-byte, and `pack-app` packs a **byte-identical**
  `dashpay-desktop-<ver>-macos-universal.app.tar.gz` on both macOS and Linux.
- Because `hdiutil` is non-deterministic, `sign-macos.sh` builds, signs, notarizes, and staples
  `dashpay-desktop-<ver>-macos-universal.dmg` once on macOS around that exact signed `.app`; during attach,
  `release-attach.sh` mounts the `.dmg` on macOS and proves via `diff -qr` that its interior `DashPay Desktop.app`
  is byte-for-byte identical to the freshly re-attached `DashPay Desktop.app` from CI's unsigned build + `osx/`.

---

## Windows Authenticode from a YubiKey on macOS

**Yes — Authenticode signing works directly on macOS from a YubiKey PIV slot** using `osslsigncode` with the
OpenSSL PKCS#11 provider (`libp11`) and Yubico's PIV PKCS#11 library (`libykcs11.dylib`, or OpenSC's
`opensc-pkcs11.so`).

### What to install on macOS

```sh
brew install osslsigncode libp11 yubico-piv-tool opensc gnupg gh jq
```

Why each package is needed:
- `osslsigncode` (Homebrew `2.16`, linked against `openssl@4`): signs PE/NSIS installers, extracts detached
  PKCS#7 PEM signatures (`extract-signature -pem`), re-attaches them (`attach-signature`), and verifies them.
- `libp11` (Homebrew `0.4.21`): installs the OpenSSL 4 PKCS#11 **provider** at
  `$(brew --prefix libp11)/lib/ossl-modules/pkcs11prov.dylib` (OpenSSL 4 removed the legacy `ENGINE` API, so
  `osslsigncode` loads `pkcs11prov.dylib` via `-provider`).
- `yubico-piv-tool` (Homebrew `2.7.3`): provides `$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib`
  (Yubico's PIV PKCS#11 module) and `yubico-piv-tool -a status` to inspect PIV slots.
- `opensc` (Homebrew `0.27.1`): provides `pkcs11-tool` (to inspect exact PKCS#11 object IDs/URIs) and
  `$(brew --prefix opensc)/lib/opensc-pkcs11.so` as an alternative PKCS#11 module if `libykcs11.dylib` has
  any slot quirk.

### Finding your YubiKey PIV slot, URI, and certificate chain

With the YubiKey plugged in:

```sh
# 1. Confirm which PIV slot holds Dash Core's code-signing certificate (9a):
yubico-piv-tool -a status

# 2. List PKCS#11 objects to get the exact CKA_ID / label for -pkcs11cert and -key:
YKCS11="$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib"
pkcs11-tool --module "$YKCS11" --list-objects
```

In `libykcs11`, PIV slot `9a` maps to `id=%01`, slot `9c` (Digital Signature) maps to `id=%02`, and slot `9d`
maps to `id=%03`. The code-signing certificate is in slot `9a`:

```sh
export WIN_PKCS11_MODULE="$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib"
export WIN_PKCS11_CERT="pkcs11:id=%01;object=X.509%20Certificate%20for%20PIV%20Authentication;type=cert"
export WIN_PKCS11_KEY="pkcs11:id=%01;type=private"
```

- **Certificate chain (`--chain` / `-ac`):** the YubiKey PIV slot holds only the leaf code-signing certificate.
  The intermediate is committed as `docs/release/windows-chain.pem`; pass
  `--chain docs/release/windows-chain.pem` so Windows verifies the full chain without needing online AIA
  fetches. You can check the issuer of the cert on the YubiKey with:
  ```sh
  yubico-piv-tool -s 9a -a read-certificate | openssl x509 -noout -subject -issuer -fingerprint -sha256
  ```
- **Timestamp server (`--tsa` / `-ts`):** use an RFC 3161 SHA-256 timestamp server matching your CA:
  - DigiCert: `http://timestamp.digicert.com` (default in `ci/release/sign-windows.sh`)
  - Sectigo / Comodo: `http://timestamp.sectigo.com`
  - GlobalSign: `http://timestamp.globalsign.com/tsa/r6advanced1`
- **Installer `.exe` vs inner `dashpay-desktop.exe`:** mirroring Dash Core's `dash-detached-sigs`
  (`win/dashcore-24.0.3-win64-setup-unsigned.exe.pem`), single-pass `osslsigncode` signs the NSIS setup
  installer (`dashpay-desktop-<version>-windows-x64-setup.exe`), which satisfies Windows SmartScreen when
  downloaded from a browser. The inner `dashpay-desktop.exe` extracted by the installer remains unsigned unless
  repackaged in a 2-pass Windows NSIS build (which would only be needed if Windows 11 Smart App Control
  enforcement is required later).

---

## Items only the release signer (Pasta) can decide or provide

Written for the earlier model. [`STABLE-SIGNING.md`](STABLE-SIGNING.md) says what a stable release needs now.

1. **Detached signatures live in this repository** (Pasta, 11-29): one orphan branch per release,
   `detached-sigs/<tag>`, holding only `<tag>/` (the layout of `dashpay/dash-detached-sigs`).
   `ci/release/push-detached-sigs.sh` writes it, and the workflows fetch it from `$GITHUB_REPOSITORY`. There is no
   separate repository to create. The branch carries no `.github/`, so pushing it starts no workflow. Re-signing a
   tag adds a commit and is never forced. A ruleset on `refs/heads/detached-sigs/*` against deletion and
   non-fast-forward pushes is recommended; GitHub Actions still has to be able to add commits.
2. **Pinned signer identities in the main repo (1.0 BLOCKER):** read strictly from this repository at the tag, never
   from `detached-sigs/<tag>` and never from mutable repository variables. Placeholders fail closed.
   - `apple_team_id` (`44RJ69WHFF`) and `windows_leaf_sha256` (Dash Core Group, Inc., expires 2027-02-21) are
     pinned. The leaf's intermediate CA is in `docs/release/windows-chain.pem` (`sign-windows.sh --chain`), checked
     against Dash Core 24.0.3's signed installer.
   - `pgp_fingerprint` and `docs/release/release-key.asc`: the stable release key, pinned with
     `ci/release/pin-release-keys.sh --pgp-fpr <FPR>`.
   - `docs/release/windows-ca.pem` (optional): the Windows CA roots for `osslsigncode verify -CAfile`. While it holds
     no certificate, the checks use Homebrew's CA bundle.
3. **macOS Developer ID:** by default CI's, in the `release-signing` environment (the same certificate and API key
   that sign candidates, team `44RJ69WHFF`; nothing new to set). Only with `DW_STABLE_MACOS_LOCAL=1`: the Dash Core
   identity in the login Keychain on his Mac (`security find-identity -v -p codesigning`, team `44RJ69WHFF`) and a
   `notarytool` Keychain profile `dash-notary`.
4. **Windows YubiKey:** PIV slot `9a` (`pkcs11:id=%01`), the committed
   `docs/release/windows-chain.pem`, and an RFC 3161 TSA (`http://timestamp.digicert.com`; Dash Core 24.0.3 used
   `http://timestamp.sectigo.com`). Single-pass signing of the NSIS installer, as in Dash Core.
5. **GitHub `release` environment (zero secrets, no required reviewer):** restricted to `v*` tags. Agents publish when
   the gates pass; the second account decides before, when it approves the signing run in `stable-signing`
   ([`STABLE-SIGNING.md`](STABLE-SIGNING.md)). It must hold **zero secrets** ([Repository settings](#repository-settings)).
6. **No stable minisign key:** `ED322B963B527B21` signs nothing, and no stable release carries `latest.json`.
   `plugins.updater.pubkey` in `tauri.conf.json` is empty, and `tauri-build.sh` refuses a stable build with any
   minisign key or `TAURI_SIGNING_PRIVATE_KEY`. Stable updates use the stable update manifest, signed with the release
   key or the backup key, both pinned with `ci/release/pin-release-keys.sh --pgp-fpr … --pgp-backup-fpr …`
   ([`STABLE-UPDATES.md`](STABLE-UPDATES.md)). The `release` environment holds neither `TAURI_SIGNING_PRIVATE_KEY`
   nor `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
7. **Required pre-publish rehearsal (`dry_run=true`):** before **every** stable release, once `vX.Y.Z` is
   signed and staged on `staging-dmg-vX.Y.Z`, run `release-publish-signed.yml` first with
   `-f dry_run=true`. That executes the **entire** `macos-15` verification and attachment pipeline, including:
   - confirming that the repacked `.app.tar.gz` deflate/zlib stream on `macos-15` is byte-identical to the
     `.app.tar.gz` listed in `SHA256SUMS` (packed by `macos-sign`, and checked again by `fetch-ci-macos.sh` on the
     signer's Mac; or packed on the signer's Mac with `DW_STABLE_MACOS_LOCAL=1`), catching any macOS/Python zlib
     implementation drift before publication;
   - live Windows CA chain/CRL verification;
   - Apple Developer ID, notarization and `.dmg` layout checks.

   It stops cleanly **before** final attestation, public GitHub Release creation, and staging-draft cleanup.
8. **Fail-closed default:** final stable tags (`vX.Y.Z`) fail closed automatically and wait for detached
   signatures (CI's macOS signature included: it is fetched, checked and re-attached like the others). No repo
   variable is required to enforce signing. (`DW_ALLOW_UNSIGNED_STABLE=1` is an explicit escape hatch only if an
   unsigned pre-1.0 stable tag is ever needed. When it is set, CI signs nothing, omits the updater endpoint from all
   three platform builds, and the release is never Latest.)

### Accepted risk (CI verification tooling)

- **Homebrew formula versions (`L5`):** Homebrew is used by the release signer on their Mac, as shown in the local
  setup above. The hosted `release-publish-signed.yml` job pins its `macos-15` runner, builds the pinned
  `osslsigncode` source with the runner's OpenSSL through `ci/github/install-signing-tools.sh`, and uses the
  runner's GnuPG. It does not install signing tools with Homebrew. The remaining risk is bounded by pinning all
  cryptographic trust anchors in the main repository at the tag (`windows_leaf_sha256`, `apple_team_id` + Developer
  ID OIDs, `pgp_fingerprint` + `release-key.asc`, `pgp_backup_fingerprint` + `release-backup-key.asc`), and by
  `gh attestation verify` on every unsigned input. That the `release` environment holds no secret and admits only `v*`
  tags is an owner setting ([Repository settings](#repository-settings)).

---

## Repository settings

The release path relies on these GitHub settings, which only the owner can change:

| Setting | Required |
|---|---|
| `release` environment | `v*` tags only; no secret; no required reviewer, because the decision to release is the approval in `stable-signing` |
| `release-signing` environment | `v*` tags only; required reviewers as the owner decides ([`CI-SIGNING.md`](CI-SIGNING.md)) |
| `stable-signing` environment | branch `main` only; `thepastaclaw` as required reviewer; self-review prevented; no admin bypass ([`STABLE-SIGNING.md`](STABLE-SIGNING.md)) |
| `release-tags` ruleset | creation, update and deletion of tags (every tag, or at least `v*`) for the owner only; release creation restricted (#1929, M1) |
| Immutable releases | on (#1929, M1). The candidate feed is a file on the branch `update-feed`, so no published release has to change |
| `update-feed` branch | exists; serves `candidate/latest.json`; no deletion and no force-push |
| `main` branch protection | the required checks, and code-owner review, so `.github/CODEOWNERS` gates the workflows, `ci/`, the build inputs, the Tauri configs, the updater and the signing material |
| Actions | only the actions the workflows use; SHA pinning required (#1929, L2) |
| Default workflow token | read-only; cannot approve pull requests |
| `settings-audit` environment | deployment branches: `main` only; secrets `SETTINGS_AUDIT_TOKEN` (a fine-grained token for this repository, read-only Administration and Webhooks) and `SETTINGS_ADMIN_BASELINE`; then the repository variable `SETTINGS_AUDIT_ENABLED` set to `true`, which turns on the admin comparison |

`.github/workflows/settings-drift.yml` compares them every day (`ci/github/settings-drift.py`), and a difference
fails the run until it is undone or recorded:

- the committed `ci/github/settings-baseline.json` holds what the public API shows (the environments other than
  `settings-audit`, the rulesets without bypass actors, main's required checks). Record a change with
  `python3 -I ci/github/settings-drift.py --repo dashpay/dashpay-desktop --write ci/github/settings-baseline.json`
  in a reviewed pull request;
- the admin-only settings (ruleset bypass actors, main's branch protection, Actions settings, immutable releases,
  the OIDC subject template, deploy keys, webhooks, collaborators per role) are compared with
  `SETTINGS_ADMIN_BASELINE`, the output of
  `python3 -I ci/github/settings-drift.py --repo dashpay/dashpay-desktop --print-admin`. Its log says
  only whether they match; `--admin --explain` on the owner's machine says what differs. The admin step falls
  back to the workflow token when a secret is unset, so a masked `***` value in its log does not mean a secret
  is set.

Nothing about secrets or variables is read.

---

## Step-by-step release signing runbook

### Step 0 — One-time Mac & repository setup

```sh
# Install signing tools
brew install osslsigncode libp11 yubico-piv-tool opensc gnupg gh jq

# Only for DW_STABLE_MACOS_LOCAL=1 (CI signs the stable macOS app otherwise): the Developer ID identity in Keychain
security find-identity -v -p codesigning
# Expected output includes:
#   1) <SHA1> "Developer ID Application: <Dash Core Team Name> (<TEAM_ID>)"
#      1 valid identities found

# Only for DW_STABLE_MACOS_LOCAL=1: store Apple notarization credentials once in the macOS login Keychain
# (omit --password so notarytool prompts securely without saving it in shell history or ps args)
xcrun notarytool store-credentials "dash-notary" \
  --apple-id "<apple-id@example.com>" \
  --team-id "<TEAM_ID>"
# Expected output:
#   App-specific password for <apple-id@example.com>: ********
#   Validating your credentials...
#   Success. Credentials saved to Keychain.
# (Alternatively, pass --api-key-path / --api-key-id / --api-issuer to sign-macos.sh.)

# Pin the release key and the backup key by PR (already done for 1.0; re-run after extending a key's expiry)
ci/release/pin-release-keys.sh --pgp-fpr "<40_HEX_RELEASE_KEY_FPR>" --pgp-backup-fpr "<40_HEX_BACKUP_KEY_FPR>"
# writes release-key.asc, release-backup-key.asc and signing-identities.json; commit those 3 files

# In GitHub Settings -> Environments -> release:
#   1. Delete ALL secrets (TAURI_SIGNING_PRIVATE_KEY, TAURI_SIGNING_PRIVATE_KEY_PASSWORD).
#   2. Keep deployment branch/tag rule limited to v* tags.
#   3. Leave Required Reviewers empty: the approval of a release is that of the stable-signing environment.
```

---

### Step 1 — Tag and push the release commit

**Credential / device:** Pasta's real PGP key (YubiKey OpenPGP or local GPG key).

```sh
export VERSION=1.0.0
export TAG="v${VERSION}"
export REPO=dashpay/dashpay-desktop
export PGP_FPR="<40_HEX_PRIMARY_FPR>"

git fetch origin
git tag -s -u "$PGP_FPR" "$TAG" origin/main -m "DashPay Desktop ${VERSION}"
git tag -v "$TAG"
# Expected output:
#   object <full-commit-sha>
#   type commit
#   tag v1.0.0
#   gpg: Good signature from "..."
#   Primary key fingerprint: XXXX XXXX ...

# Record the exact commit SHA from the locally verified signed tag (trust anchor for Step 2):
export TAG_SHA=$(git rev-parse "${TAG}^{commit}")
echo "TAG_SHA=$TAG_SHA"

git push origin "$TAG"
```

Wait for the `Release` workflow run on `$TAG` to finish green. Because final stable tags fail closed by default:
- CI builds all 5 unsigned bundles, 2 SBOMs, `SHA256SUMS`, and `dashpay-desktop-1.0.0-macos-unsigned.tar.gz`.
- `macos-sign` signs, notarizes and staples the macOS app with CI's Developer ID (`macos-signed-v1.0.0`), unless
  `DW_STABLE_MACOS_LOCAL=1` is set.
- The `publish` job attests the unsigned build inputs (and `macos-signed-v1.0.0`'s file) and holds back publishing (no unsigned GitHub release is
  created). Record the Actions run ID:

```sh
export RUN_ID=$(gh run list --repo "$REPO" --workflow release.yml --branch "$TAG" --limit 1 --json databaseId --jq '.[0].databaseId')
echo "RUN_ID=$RUN_ID"
```

---

### Step 2 — Download and verify the unsigned CI build

**Credential / device:** `gh` GitHub login (read-only).

Use the fail-closed helper `ci/release/fetch-unsigned.sh` with the locally recorded `$TAG_SHA` from Step 1
(it refuses if the remote tag moved, if the Actions run built a different commit, or if any single file fails
`gh attestation verify` or `unsigned.SHA256SUMS`, exposing files to `$UNSIGNED` only after every check passes):

```sh
export WORK="$HOME/dashpay-desktop-release-work/${TAG}"
export UNSIGNED="$WORK/unsigned"
export SIGS="$WORK/sigs"
export OUT="$WORK/out"
rm -rf "$WORK"
mkdir -p "$OUT"

ci/release/fetch-unsigned.sh \
  --tag "$TAG" \
  --tag-sha "$TAG_SHA" \
  --run-id "$RUN_ID" \
  --repo "$REPO" \
  --unsigned-dir "$UNSIGNED" \
  --sigs-dir "$SIGS"
# Expected output:
#   ✓ Verification succeeded! (for every file)
#   every file prints ": OK"
#   fetch-unsigned: verified ... attested unsigned files for v1.0.0 (<TAG_SHA>)
```

---

### Step 3 — macOS: take CI's signature (default), or sign on the Mac

**By default CI signed the macOS app** ([CI-signed macOS app](#ci-signed-macos-app-stable-tags)). Take its detached
signature, signed `.dmg` and notarized `.app.tar.gz` from the Release run; no Apple credential is needed:

```sh
ci/release/fetch-ci-macos.sh \
  --tag "$TAG" \
  --tag-sha "$TAG_SHA" \
  --run-id "$RUN_ID" \
  --repo "$REPO" \
  --unsigned-dir "$UNSIGNED" \
  --sigs-dir "$SIGS" \
  --out-dir "$OUT"
```

It checks the run as `fetch-unsigned.sh` does, verifies the artifact `macos-signed-$TAG` with `gh attestation verify`
against `release.yml` at the tag, accepts only the detached signature, the `.dmg` and the `.app.tar.gz`, and checks
that the detached signature applied to the attested unsigned app packs to exactly CI's `.app.tar.gz`. Only then does it
write `$SIGS/osx/DashPay Desktop.app`, `$OUT/dist/dashpay-desktop-${VERSION}-macos-universal.dmg` and
`$OUT/feed/dashpay-desktop-${VERSION}-macos-universal.app.tar.gz`, and it never writes over an existing one. Expected
output ends with `fetch-ci-macos: done`.

**With `DW_STABLE_MACOS_LOCAL=1` set for the tag** (the run has no `macos-signed-$TAG`), sign on the Mac.

**Credential / device:** Dash Core `"Developer ID Application: ..."` identity in macOS Keychain + Apple
notarization Keychain profile `"dash-notary"` (or `--api-key-path` / `--api-key-id` / `--api-issuer`).

```sh
export APPLE_IDENTITY="Developer ID Application: <Dash Core Team Name> (<TEAM_ID>)"

ci/release/sign-macos.sh \
  --version "$VERSION" \
  --unsigned-dir "$UNSIGNED" \
  --sigs-dir "$SIGS" \
  --out-dir "$OUT" \
  --identity "$APPLE_IDENTITY" \
  --notary-profile "dash-notary"
```

Expected output:
- `codesign --verify --deep --strict`: `valid on disk`, `satisfies its Designated Requirement`
- `notarytool submit --wait --timeout 60m`: `"status": "Accepted"` (on failure, prints `notarytool log <id>`)
- `stapler validate`: `The validate action worked!`
- `spctl --assess --type execute -vv`: `accepted`, `source=Notarized Developer ID`
- `macos-detached-sig`: extracts into `$SIGS/osx/DashPay Desktop.app`, round-trip applies to a fresh copy of the
  unsigned `.app`, confirms `diff -qr` is empty, packs deterministic `$OUT/feed/dashpay-desktop-${VERSION}-macos-universal.app.tar.gz`,
  and writes signed/notarized/stapled `$OUT/dist/dashpay-desktop-${VERSION}-macos-universal.dmg`.

---

### Step 4 — Sign Windows NSIS installer with YubiKey (PKCS#11)

**Credential / device:** YubiKey holding Dash Core's Windows code-signing certificate (enter PIV PIN when
prompted; touch YubiKey if touch policy is enabled).

```sh
ci/release/sign-windows.sh \
  --version "$VERSION" \
  --unsigned-dir "$UNSIGNED" \
  --sigs-dir "$SIGS" \
  --out-dir "$OUT" \
  --pkcs11-module "$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib" \
  --pkcs11-cert "pkcs11:id=%01;object=X.509%20Certificate%20for%20PIV%20Authentication;type=cert" \
  --pkcs11-key "pkcs11:id=%01;type=private" \
  --chain docs/release/windows-chain.pem \
  --tsa "http://timestamp.digicert.com"
```

Expected output:
- `osslsigncode sign`: `Succeeded`
- `osslsigncode extract-signature -pem`: writes `$SIGS/win/dashpay-desktop-${VERSION}-windows-x64-setup.exe.pem`
- `osslsigncode attach-signature` + `cmp`: byte-identical round-trip
- `osslsigncode verify`: `Signature verification: ok` and `Succeeded`

---

### Step 5 — Copy unchanged Linux/SBOM files

**Credential / device:** none.

```sh
for suffix in linux-x86_64.AppImage linux-amd64.deb linux-x86_64.flatpak sbom-rust.cdx.json sbom-npm.cdx.json; do
  cp "$UNSIGNED/dashpay-desktop-${VERSION}-${suffix}" "$OUT/dist/"
done
```

---

### Step 6 — Write final `SHA256SUMS` and PGP-sign it

**Credential / device:** Pasta's real PGP key (`$PGP_FPR`).

```sh
ci/release/sign-checksums.sh \
  --version "$VERSION" \
  --dist-dir "$OUT/dist" \
  --feed-dir "$OUT/feed" \
  --sigs-dir "$SIGS" \
  --gpg-key "$PGP_FPR"
```

Expected output:
- `gpg: Good signature from "..."`
- `Primary key fingerprint: ...` matching `$PGP_FPR`
- Prints all 8 lines of `SHA256SUMS` (5 bundles + 2 SBOMs + `.app.tar.gz`). A `latest.json` in `$OUT/feed` is refused.

Then sign the stable update manifest from the same final files, into the detached signatures
([`STABLE-UPDATES.md`](STABLE-UPDATES.md)). The release key signs it; add `--backup` to sign with the backup key's
YubiKey instead:

```sh
scripts/sign-stable-release.sh --version "$VERSION" --dir "$OUT/dist" --dir "$OUT/feed" --out "$SIGS/stable"
```

Expected output ends with `sign-stable-release: done; $SIGS/stable holds stable-update.json and
stable-update.json.asc`. The manifest is valid for 366 days. A published release is immutable, so a new manifest
comes with a new release.

---

### Step 7 — Store detached signatures on `detached-sigs/$TAG` in this repository

**Credential / device:** push access to `dashpay/dashpay-desktop`; the release PGP key signs the commit.

The `$SIGS` directory (~40 KB total; zero binaries) contains:

```text
unsigned.SHA256SUMS
osx/DashPay Desktop.app/manifest.json
osx/DashPay Desktop.app/Contents/MacOS/dashpay-desktop.arm64.cs
osx/DashPay Desktop.app/Contents/MacOS/dashpay-desktop.x86_64.cs
osx/DashPay Desktop.app/Contents/_CodeSignature/CodeResources
osx/DashPay Desktop.app/Contents/CodeResources
win/dashpay-desktop-1.0.0-windows-x64-setup.exe.pem
SHA256SUMS
SHA256SUMS.asc
stable/stable-update.json
stable/stable-update.json.asc
```

`ci/release/push-detached-sigs.sh` checks that `$SIGS` holds only those files (small regular files, no link, nothing
that looks like a private key), commits them under `$TAG/` on the branch `detached-sigs/$TAG` (a first commit with
no parent; a re-sign adds a commit on top, never a forced push), pushes, and prints only the commit's hash:

```sh
SIGS_COMMIT=$(ci/release/push-detached-sigs.sh --tag "$TAG" --sigs-dir "$SIGS" --gpg-key "$PGP_FPR") &&
  export SIGS_COMMIT && echo "SIGS_COMMIT=$SIGS_COMMIT"
```

---

### Step 8 — Attach, verify, attest, and publish

#### Option A (recommended): Publish via `.github/workflows/release-publish-signed.yml` (mints Sigstore attestations on every final signed asset)

1. Stage the signed, notarized `.dmg` in a temporary draft release on `staging-dmg-${TAG}` (`release-publish-signed.yml`
   refuses `dmg_draft_tag == tag` so the draft is deleted only **after** the final `$TAG` release publishes
   successfully, preserving the staged `.dmg` if publish fails):

   ```sh
   gh release create "staging-dmg-${TAG}" "$OUT/dist/dashpay-desktop-${VERSION}-macos-universal.dmg" \
     --repo "$REPO" --draft --title "Staging signed dmg for ${TAG}"
   ```

2. **(Required before every stable release)** Dispatch `release-publish-signed.yml` with `-f dry_run=true`
   first and wait for it to pass green. This exercises the entire `macos-15` attach/verify pipeline — in
   particular verifying that `macos-15`'s repacked `.app.tar.gz` (zlib/deflate stream) is byte-identical to
   the locally packed `.app.tar.gz` listed in `SHA256SUMS`, alongside live Windows CA chain + CRL verification
   and Apple Developer ID + notarization checks — without minting final attestations, publishing, or deleting
   `staging-dmg-${TAG}`:

   ```sh
   gh workflow run release-publish-signed.yml \
     --repo "$REPO" \
     --ref "$TAG" \
     -f tag="$TAG" \
     -f release_run_id="$RUN_ID" \
     -f sigs_ref="$SIGS_COMMIT" \
     -f dry_run=true
   ```

3. Dispatch `release-publish-signed.yml` on `--ref "$TAG"` to attest and publish (zero secrets in CI, and
   no approval: the `release` environment has no required reviewer):

   ```sh
   gh workflow run release-publish-signed.yml \
     --repo "$REPO" \
     --ref "$TAG" \
     -f tag="$TAG" \
     -f release_run_id="$RUN_ID" \
     -f sigs_ref="$SIGS_COMMIT"
   ```

   The workflow runs on `macos-15` in the secret-less `release` environment, enforces `github.ref == refs/tags/$TAG`,
   checks out `github.sha` and asserts `refs/tags/$TAG^{commit} == HEAD`, verifies every downloaded unsigned
   artifact from `$RUN_ID` with `gh attestation verify` against `release.yml`, fetches `detached-sigs/$TAG`
   from this repository at `$SIGS_COMMIT` (empty `sigs_ref`: that branch's tip), runs `ci/github/release-attach.sh` using the pinned identities from the main repo at `$TAG`
   (`docs/release/signing-identities.json`, `docs/release/release-key.asc`, and `docs/release/windows-ca.pem` when
   populated — comparing `unsigned.SHA256SUMS` byte-for-byte with CI's copy, attaching Windows `.pem` +
   `osslsigncode verify` with pinned leaf hash, attaching macOS `osx/` + Developer ID OID/Team ID `codesign -R` /
   `spctl` / `stapler`, verifying the staged `.dmg` Developer ID cert type (`codesign -R` + `spctl --assess --type open --context context:primary-signature`),
   staple, top-level `{DashPay Desktop.app, Applications -> /Applications}` layout, and interior `.app` modes/bytes,
   refusing any `updater/` directory (no `latest.json`), verifying `stable/stable-update.json` and its signature
   against the release key and the backup key as the app does, verifying all 8 hashes in `SHA256SUMS`, and verifying
   `SHA256SUMS.asc` with `GOODSIG` + pinned primary fingerprint while rejecting revoked/expired keys), attests all
   12 final assets with `actions/attest-build-provenance`, publishes the exact attested copies via
   `ci/github/release-publish.sh`, and then deletes the `staging-dmg-${TAG}` draft.

#### Option B: Local attach, verify, and publish from macOS

**Must be run on macOS:** `ci/github/release-attach.sh` fails closed on non-Darwin hosts so Apple `codesign`,
`spctl`, `stapler`, and `.dmg` layout checks cannot be silently skipped (`--allow-non-darwin` is strictly for
Linux test suites, never for publishing).

If you need to attach and publish directly from your Mac (without GitHub Actions attesting the final signed
assets — the unsigned CI build inputs remain attested from Step 1):

```sh
ci/github/release-attach.sh \
  --version "$VERSION" \
  --unsigned-dir "$UNSIGNED" \
  --sigs-dir "$SIGS" \
  --out-dir "$WORK/attached" \
  --signed-dmg "$OUT/dist/dashpay-desktop-${VERSION}-macos-universal.dmg" \
  --identities-file docs/release/signing-identities.json \
  --pgp-pubkey docs/release/release-key.asc
# Add `--win-ca-file docs/release/windows-ca.pem` if populated.

TAG_SHA=$(git rev-parse "${TAG}^{commit}")
GITHUB_EVENT_NAME=push GITHUB_REF="refs/tags/${TAG}" GITHUB_SHA="$TAG_SHA" \
GITHUB_REPOSITORY="$REPO" VERSION="$VERSION" \
DIST="$WORK/attached/dist" FEED="$WORK/attached/feed" \
SIGNED_MANIFEST="$WORK/attached/signed-manifest.json" \
DW_SIGNING_REQUIRED=1 GH_TOKEN="$(gh auth token)" \
  bash -c 'ci/github/release-publish.sh prepare && ci/github/release-publish.sh publish'
```

Then run the verification checklist in [`CHECKLIST.md`](CHECKLIST.md) §7 and [`verifying.md`](verifying.md).
