# Signing a release candidate in CI

[`RC-SIGNING.md`](RC-SIGNING.md) has the release signer sign a candidate on their own Mac. This file is the other
way to do the same job: `.github/workflows/release-sign.yml` signs the macOS app and `SHA256SUMS` on a hosted
runner, so after the one-time setup below the signer's own part of a candidate is the Windows signature (step 2
of "Each candidate") and two approvals. The Windows installer is still signed on the YubiKey: its key cannot
leave it. Both ways publish the same 9
assets through `release-publish-signed.yml`, with the same checks. A stable `vX.Y.Z` is not signed by this workflow
([`SIGNING.md`](SIGNING.md)): of a stable release CI signs only the macOS app, in `release.yml`'s `macos-sign` job with
the same Apple credentials as below (unless `DW_STABLE_MACOS_LOCAL=1`); CI's PGP key never signs one, and the stable
update manifest is signed by the owner's keys only ([`STABLE-UPDATES.md`](STABLE-UPDATES.md)).

The examples use `v1.0.0-rc.2`. Substitute the real tag everywhere.

## How it works

One dispatch, two jobs:

| Job | Runs | Sees secrets | Can write to the repository |
|---|---|---|---|
| `sign` | `fetch-unsigned.sh`, `windows-verify-pinned.sh`, `sign-macos.sh`, `sign-checksums.sh` on `macos-15` | yes, through the `release-signing` environment only | no (`contents: read`) |
| `publish` | `release-publish-signed.yml`: `release-attach.sh`, attestation, `release-publish.sh` | no (`release` environment, zero secrets) | yes |

- **Nothing from the project is built where the keys are.** `release.yml` built and attested the unsigned files on
  the tag push. The `sign` job builds only the pinned `osslsigncode` helper with the runner's OpenSSL and uses the
  runner's GnuPG. It installs no project dependency, downloads the unsigned files, checks every attestation, and
  signs them.
- **The job that can publish trusts nothing from the job that signs.** `sign` hands over only the detached
  signatures and the signed `.dmg` (the run artifact `ci-signed-v<version>`). `publish` re-attaches them to CI's own
  unsigned bytes and verifies each one against the identities pinned in this repository at the tag, exactly as it
  does for signatures made on a Mac.
- **Only the owner's tags reach the keys.** The `release-signing` environment accepts `v*` tags only, so no branch
  or pull request can reach the secrets, and the `release-tags` ruleset lets only the repository owner create, move
  or delete a `v*` tag. It has no required reviewer: every candidate's macOS dmg is signed in `release.yml` with no
  click ([`RC-SIGNING.md`](RC-SIGNING.md), first section; decision of 11-30).

| Signature | Key | Where the key lives |
|---|---|---|
| macOS `.app` and `.dmg`: Developer ID, hardened runtime, notarized, stapled | Developer ID Application certificate; App Store Connect API key for the notary service | secrets `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8` |
| Windows installer: Authenticode, SHA-256, RFC 3161 timestamp | the code-signing certificate's key | on the release signer's YubiKey, never in GitHub: the signer signs, CI attaches the signature and checks it against the pinned certificate |
| `SHA256SUMS.asc` | a PGP key of CI's own, accepted for candidates only | secrets `RELEASE_PGP_PRIVATE_KEY`, `RELEASE_PGP_PASSPHRASE` |
| Release-candidate update feed | minisign key `204CD5E2247145F9`. The `dashpay-desktop-rc-feed` job runs in `release.yml`, separately from this detached-signature workflow ([`updater.md`](updater.md)) | `release-signing` environment secrets `DASHPAY_DESKTOP_RC_UPDATER_KEY` and `DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD` |
| Release-candidate Android APK (APK Signature Scheme v2 and v3) | CI's candidate Android key, the same for every candidate so that each installs over the last ([`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md)) | secrets `ANDROID_RC_KEYSTORE_B64`, `ANDROID_RC_KEYSTORE_PASSWORD`, `ANDROID_RC_KEY_ALIAS`, `ANDROID_RC_KEY_PASSWORD`; its certificate's SHA-256 pinned (required) in the repository variable `DW_ANDROID_RC_CERT_SHA256` |

That last key is used in `release.yml`, not here: its `android-sign` job is the third job there in `release-signing`,
beside `macos-sign` and `dashpay-desktop-rc-feed`, and like them it builds nothing. It fetches the pinned Android
build tools and checks the APK the `android` job built before any secret is in reach. Only its `zipalign` and
`apksigner sign` step gets the four secrets. A later step without them verifies the signature and refuses any
certificate other than the one `DW_ANDROID_RC_CERT_SHA256` pins. Without the secrets, or without the pin, the
candidate publishes no APK and its notes say the key is not configured. No iOS key is in CI: the candidate's IPA is
unsigned.

## One-time setup

Only the repository owner can do these. Every secret goes straight from the owner's machine into GitHub; none is
sent to anyone, and no agent handles one. `R` below is `dashpay/dashpay-desktop`.

**Run the blocks in bash.** On macOS type `bash` first. zsh, the default there, passes a `# note` after a command
to the command as arguments, and it cuts `$NAME:e…` short. The blocks are written for bash, the macOS one
included.

### 1. The `release-signing` environment (3 minutes)

```sh
R=dashpay/dashpay-desktop
gh api -X PUT "repos/$R/environments/release-signing" --input - <<JSON
{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
JSON
gh api -X POST "repos/$R/environments/release-signing/deployment-branch-policies" -f name='v*' -f type=tag
```

Or on github.com: **Settings ▸ Environments ▸ New environment**, name `release-signing`; leave **Required
reviewers** off (a reviewer would hold every candidate's macOS signing for a click); under **Deployment branches and
tags** choose **Selected branches and tags** and add the tag rule `v*`. The existing `release` environment gets nothing new, and no workflow reads a secret from it.
It still holds two secrets from the old updater setup, `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: delete them there, and do not move them here
([`RC-SIGNING.md`](RC-SIGNING.md#the-signers-checklist)).

Check it before any secret goes in:

```sh
gh api "repos/$R/environments/release-signing" --jq '[.protection_rules[].type] | sort | join(" ")'
gh api "repos/$R/environments/release-signing/deployment-branch-policies" --jq '[.branch_policies[] | "\(.type) \(.name)"] | join(", ")'
```

The first line must print `branch_policy` and the second exactly `tag v*`. `branch v*` is the same pattern added as a branch
rule: any pushed branch whose name starts with `v` could then use the secrets, and a tag could not. Delete that
rule and add the tag rule.

The checks inside `release-sign.yml` (a candidate tag, on `main`) are read from the tagged commit, so they bind
only a tag made from `main`. Whoever can push a `v*` tag can push one with another workflow that names this
environment. The tag ruleset closes that: only you create, move or delete `v*` tags (**Settings ▸ Rules ▸ Rulesets**,
`release-tags`: target `v*`, creations, updates and deletions restricted, bypass list: yourself).

### 2. Apple: the certificate and the notary key (15 minutes)

CI gets a **Developer ID Application** certificate of its own, of the team pinned as `apple_team_id`. Do not
export the identity that signs Dash Core and the stable releases: that key stays off hosted runners
([`SIGNING.md`](SIGNING.md)), and a certificate of CI's own can be revoked without touching anything signed with
the other. A team can hold five.

1. **Keychain Access ▸ Certificate Assistant ▸ Request a Certificate From a Certificate Authority**, common name
   `DashPay Desktop CI`, **Saved to disk**. The private key is made in your Keychain and never leaves it.
2. The team's Account Holder (only that role can) uploads the request at
   <https://developer.apple.com/account/resources/certificates/add>, **Developer ID Application**, and downloads
   the `.cer`.
3. Open the `.cer` so it joins its key. In **Keychain Access ▸ My Certificates** there are now two
   `Developer ID Application: …` identities; the new one expires five years from today. Right-click it,
   **Export**, format `.p12`, with a new password.
4. Upload it, then delete the new identity (the certificate and its private key) from your Keychain, so signing
   by name on this Mac still finds exactly one:

```sh
base64 -i ~/Desktop/developer-id.p12 | gh secret set APPLE_CERTIFICATE --env release-signing --repo "$R"
gh secret set APPLE_CERTIFICATE_PASSWORD --env release-signing --repo "$R"     # prompts: paste the .p12 password
rm ~/Desktop/developer-id.p12
```

The notary key: <https://appstoreconnect.apple.com/access/integrations/api> ▸ **Team Keys** ▸ **+**, name
`dashwallet-desktop notarization`, access **Developer**. Download the `.p8` (it downloads once) and note the
**Key ID** and the **Issuer ID** shown on that page.

```sh
gh secret set APPLE_API_KEY_P8 --env release-signing --repo "$R" < ~/Downloads/AuthKey_<KEY_ID>.p8
gh variable set APPLE_API_KEY_ID --env release-signing --repo "$R" --body "<KEY_ID>"
gh variable set APPLE_API_ISSUER_ID --env release-signing --repo "$R" --body "<ISSUER_ID>"
rm ~/Downloads/AuthKey_<KEY_ID>.p8
```

### 3. PGP: a key of CI's own for a candidate's `SHA256SUMS.asc` (10 minutes)

CI signs a candidate's checksums with a key made for that and nothing else. It is not your release key, and not
a subkey of it: a compromised run can sign with whatever key CI holds, and a subkey of the release key verifies
as the release key wherever that key is trusted, a stable release of this app included. `release-attach.sh`
accepts CI's key for a release candidate signed in CI and refuses it for everything else. Your own key keeps
signing the tag ([`RC-SIGNING.md`](RC-SIGNING.md) section 3) and every stable release.

```sh
export GNUPGHOME=$(mktemp -d)
gpg --quick-generate-key "DashPay Desktop candidate signing (CI) <you@example.org>" ed25519 sign 2y   # asks for a new passphrase
CI_FPR=$(gpg --list-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')
gpg --armor --export "$CI_FPR" > ci-release-key.asc && echo "$CI_FPR"          # both are public: step 6

# Before anything is uploaded or deleted: what lets you revoke or re-install this key without GitHub.
BACKUP=<a directory on the offline medium that holds your other signing material>
cp "$GNUPGHOME/openpgp-revocs.d/$CI_FPR.rev" "$BACKUP/dashwallet-ci-$CI_FPR.rev"
gpg --armor --export-secret-keys "$CI_FPR" > "$BACKUP/dashwallet-ci-$CI_FPR.secret.asc"    # still under its passphrase
gpg --show-keys "$BACKUP/dashwallet-ci-$CI_FPR.secret.asc" | grep -q "$CI_FPR" &&
  test -s "$BACKUP/dashwallet-ci-$CI_FPR.rev" && echo "backup ok"
```

Go on only after `backup ok`:

```sh
gpg --armor --export-secret-keys "$CI_FPR" | gh secret set RELEASE_PGP_PRIVATE_KEY --env release-signing --repo "$R"
gh secret set RELEASE_PGP_PASSPHRASE --env release-signing --repo "$R"         # prompts: paste that passphrase
gpgconf --kill all && rm -rf "$GNUPGHOME" && unset GNUPGHOME
```

Do not certify this key with your own. A certification would make gpg show CI's key as valid to everyone who
trusts yours, and only the fingerprint would then tell a candidate's signature from a release's.

### 4. Windows: Azure Artifact Signing for stable releases

Stable signing defaults to Azure Artifact Signing in `release-sign-stable.yml`. The signing job runs from `main`, waits
for the `stable-signing` approval, and uses GitHub's OIDC token. It stores no Azure password or certificate in GitHub.
The production service principal has the **Artifact Signing Certificate Profile Signer** role only on the production
profile. The dry-run service principal has that role only on the test profile.
The exact Azure enrollment steps and the values the DCG representative must return are in the final checklist in this
document's companion issue, #2727.

The repository owner supplies the returned identifiers as GitHub variables after enrollment:

- `AZURE_PROD_CLIENT_ID`, `AZURE_PROD_TENANT_ID` and `AZURE_PROD_SUBSCRIPTION_ID` in the `stable-signing` environment;
- `AZURE_PROD_SIGNING_ENDPOINT`, `AZURE_PROD_SIGNING_ACCOUNT` and `AZURE_PROD_SIGNING_PROFILE` in the `stable-signing` environment;
- `AZURE_TEST_CLIENT_ID`, `AZURE_TEST_TENANT_ID`, `AZURE_TEST_SUBSCRIPTION_ID`, `AZURE_TEST_SIGNING_ENDPOINT`,
  `AZURE_TEST_SIGNING_ACCOUNT` and `AZURE_TEST_SIGNING_PROFILE` at repository scope for
  [`windows-artifact-signing-dry-run.yml`](../../.github/workflows/windows-artifact-signing-dry-run.yml).

Run the dry-run workflow on `main` with the run ID of a successful main `Release` run. It signs that run's installer with
the test profile, verifies the Authenticode signer and timestamp, and creates no release. Do this before using Azure for
a stable tag.

Azure issues a new leaf certificate regularly. Step 4 of the stable rollout therefore waits for the first signed
installer. Pin the organization (`O=`) and Azure identity EKU in `docs/release/signing-identities.json`, and commit the
Microsoft Identity Verification Root Certificate Authority 2020 in `docs/release/windows-ca.pem`, in a separate pull
request. Until that pull request is in the tag, use the YubiKey fallback below.

### 5. Windows fallback: the YubiKey stays where it is (10 minutes, once)

CI holds nothing for Windows. A code-signing key issued today must live in certified hardware, so the installer is
signed on the YubiKey as in [`RC-SIGNING.md`](RC-SIGNING.md), and CI takes that signature from this repository's
branch `detached-sigs/<tag>`. Two things from that file, each done once:

- the tools and the YubiKey's PKCS#11 details ([section 2](RC-SIGNING.md#2-one-time-setup-on-the-signers-mac),
  "Tools" and "YubiKey PIV");
- the certificate's SHA-256 for step 6, the `WIN_LEAF` line of that checklist's item a.

### 6. Pin the public identities (one pull request to `main`, before the tag)

`release-publish-signed.yml` reads these from the tagged commit, and placeholders fail closed.
`docs/release/signing-identities.json`:

```json
{
  "schema": 1,
  "pgp_fingerprint": "<your release key's, as it is today: it signs the tag and stable releases>",
  "ci_pgp_fingerprint": "<40 hex, CI's key from step 3>",
  "apple_team_id": "<10 characters, in parentheses in the Developer ID identity's name>",
  "windows_signer": {
    "organization": "<the Azure certificate's exact O= value>",
    "eku": "<the identity-specific 1.3.6.1.4.1.311.97.... EKU>"
  }
}
```

For the YubiKey fallback, use `windows_leaf_sha256` instead of `windows_signer`.

- `docs/release/ci-release-key.asc`: the file from step 3. `pgp_fingerprint` and `release-key.asc` stay your own
  release key's and are not read for a candidate signed in CI; the two fingerprints must be two different keys,
  and `release-key.asc` must not carry a subkey that CI holds.
- `docs/release/windows-ca.pem`: the Microsoft Identity Verification Root Certificate Authority 2020 for Azure, or the
  root and intermediate certificates for the YubiKey fallback. Azure requires this file.

### 7. Android: the candidate APK key (10 minutes, optional)

Without it, candidates publish no APK and say so. With it, every candidate carries an APK that testers can install
over the previous one. Create the PKCS12 keystore and back it up offline before anything else: a lost key forces every
tester to uninstall, which deletes their wallets. Then set the four secrets in `release-signing` and pin its
certificate in the repository variable `DW_ANDROID_RC_CERT_SHA256` (required: without it no candidate is signed). The commands are in [`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md#the-candidate-android-key-owner-once).

## Each candidate

1. The version bump, the notes and the pins of step 6 are on `main`, and `DW_SIGN_RC` is `1`
   ([`RC-SIGNING.md`](RC-SIGNING.md) section 1). Push the tag and wait for its Release run
   ([`RC-SIGNING.md`](RC-SIGNING.md) section 3). It ends with the notice that the tag holds unsigned binaries.
2. Sign the Windows installer on the Mac with the YubiKey and push the signature. The PKCS#11 module and the
   slot's ID (`%01` is slot 9a) are from [`RC-SIGNING.md`](RC-SIGNING.md) section 2; osslsigncode asks for the
   PIV PIN:

   ```sh
   export REPO=dashpay/dashpay-desktop TAG=v1.0.0-rc.2 VERSION=1.0.0-rc.2 PGP_FPR=<release key's 40-hex fingerprint>
   export YKCS11="$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib"
   cd ~/src/dashwallet-desktop && git fetch origin --tags && git checkout --detach "$TAG"
   export TAG_SHA=$(git rev-parse "$TAG^{commit}")
   export RUN_ID=$(gh run list --repo "$REPO" --workflow release.yml --branch "$TAG" --event push --limit 1 --json databaseId --jq '.[0].databaseId')
   export WORK="$HOME/dashwallet-release-work/$TAG" && rm -rf "$WORK" && mkdir -p "$WORK"
   ci/release/fetch-unsigned.sh --tag "$TAG" --tag-sha "$TAG_SHA" --run-id "$RUN_ID" --repo "$REPO" \
     --unsigned-dir "$WORK/unsigned" --sigs-dir "$WORK/sigs" &&
   ci/release/sign-windows.sh --version "$VERSION" --unsigned-dir "$WORK/unsigned" --sigs-dir "$WORK/sigs" --out-dir "$WORK/out" \
     --pkcs11-module "$YKCS11" --pkcs11-cert "pkcs11:id=%01;object=X.509%20Certificate%20for%20PIV%20Authentication;type=cert" --pkcs11-key "pkcs11:id=%01;type=private" \
     --chain docs/release/windows-chain.pem --tsa "http://timestamp.digicert.com" &&
   SIGS_COMMIT=$(ci/release/push-detached-sigs.sh --tag "$TAG" --sigs-dir "$WORK/sigs" --gpg-key "$PGP_FPR") &&
     export SIGS_COMMIT && echo "$SIGS_COMMIT"
   ```

   `sign-windows.sh` prints `Timestamp Server Signature verification: ok`, `Signature verification: ok` and
   `Succeeded`, then `sign-windows: done`; it stops, writes no signature, and nothing after it runs, if the
   timestamp did not verify, because the workflow would refuse that signature. What is pushed is two small files, `unsigned.SHA256SUMS` and
   `win/dashpay-desktop-1.0.0-rc.2-windows-x64-setup.exe.pem`; no binary and no key, on this repository's branch
   `detached-sigs/<tag>`. `SIGS_COMMIT` is the full commit hash the workflow asks for. It must be the tip of that branch when the
   job runs, so signing again for the same tag (which adds a commit there) means dispatching with the new hash.
3. Rehearse. This signs for real and verifies everything, then stops before attesting and publishing:

   ```sh
   gh workflow run release-sign.yml --repo "$REPO" --ref "$TAG" -f tag="$TAG" -f release_run_id="$RUN_ID" \
     -f windows_sig_ref="$SIGS_COMMIT" -f dry_run=true
   ```

   Open the run, check it is on your tag and commit, and choose **Review deployments ▸ release-signing ▸ Approve
   and deploy**. The job attaches the Windows signature and checks it against `windows_leaf_sha256`, timestamp
   included, before it uses any key of its own. Most of its time is Apple's notary service, usually a few minutes for each of its two
   submissions. The `publish` job asks for nothing more: the `release` environment has no required reviewer. A green rehearsal ends with the
   notice `dry_run=true on v1.0.0-rc.2 …`.
4. Publish: the same command without `-f dry_run=true`, and the same approval.
5. Verify the published candidate as in [`RC-SIGNING.md`](RC-SIGNING.md) section 7, with one difference. The PGP
   key is CI's, `docs/release/ci-release-key.asc` at the tag, and the primary fingerprint gpg prints is
   `ci_pgp_fingerprint`:

   ```sh
   gpg --import docs/release/ci-release-key.asc && gpg --verify SHA256SUMS.asc SHA256SUMS
   ```

If a run fails, nothing is published. A wrong secret or variable is fixed in the environment and the same command
is run again. A Windows signature that fails its check is made again and pushed, and the run is dispatched with the
new commit. A fault in a script or in a pin needs a fix on `main` and the next candidate, because both are read
from the tagged commit.

The signing and publishing jobs build the same SHA-256-pinned `osslsigncode` source archive.
Both jobs use OpenSSL 4 and GnuPG as supplied by the `macos-15` runner image. The keyless macOS
release-script tests build the same archive on `macos-26`, which has OpenSSL 4 and GnuPG too, to exercise detached-signature
verification.

## Rotating and revoking

- **Apple:** revoke the API key in App Store Connect and upload a new one at any time. Revoke the certificate only
  if its key leaked: Gatekeeper then refuses every app signed with it.
- **Windows:** nothing of it is in CI. A new certificate on the YubiKey needs a new `windows_leaf_sha256` on
  `main` before the next tag.
- **PGP:** make a new key as in step 3, writing its public key somewhere else than the repository (`NEW_KEY`
  below), and pin its fingerprint; from then on the old key verifies nothing. `docs/release/ci-release-key.asc`
  on `main` then gains the new key and keeps every earlier one with its revocation, so people who kept an old
  key learn it was revoked. From a checkout of `main`, with `OLD_FPR` the outgoing key's fingerprint:

  ```sh
  ROT=$(mktemp -d) && chmod 700 "$ROT"
  gpg --homedir "$ROT" --import docs/release/ci-release-key.asc             # every CI key so far, revocations included
  sed 's/^:-----BEGIN/-----BEGIN/' "$BACKUP/dashwallet-ci-$OLD_FPR.rev" | gpg --homedir "$ROT" --import
  gpg --homedir "$ROT" --import "$NEW_KEY"
  gpg --homedir "$ROT" --armor --export > docs/release/ci-release-key.asc   # all of them, nothing dropped
  gpg --show-keys docs/release/ci-release-key.asc     # one key without "revoked": the new one; every earlier one revoked
  gpgconf --homedir "$ROT" --kill all && rm -rf "$ROT"
  ```

  The saved revocation certificate has a colon in front of its `-----BEGIN` line, which the `sed` removes. The
  publish job still accepts only the pinned key. The key expires two years after it was made; replace it the same
  way before then.
- **Android:** the candidate key cannot be replaced without every tester reinstalling. Restore it from its backup.
  To change it on purpose, set `DW_ANDROID_RC_CERT_SHA256` to the new certificate's SHA-256, replace the four
  secrets, and tell testers to reinstall (back up their recovery phrases first).
- **Shutting CI signing down:** delete the `release-signing` environment, which removes every secret at once, and
  revoke the Apple API key and CI's PGP key as above. Keep the Android keystore's backup: a later candidate APK must
  still be signed with it. A workflow that names a deleted environment creates it
  again without its rules, but with nothing in it.

## Appendix: a cloud-held Windows key

The stable workflow uses these scripts for Azure. They also carry the parts needed for other cloud-held keys, should
the YubiKey ever stop being the place for the Windows key:

- `ci/release/sign-windows.sh --jsign-jar` signs through [jsign](https://ebourg.github.io/jsign/), which speaks to
  Azure Artifact Signing (`TRUSTEDSIGNING`), DigiCert KeyLocker (`DIGICERTONE`), SSL.com eSigner (`ESIGNER`), Azure
  Key Vault, Google Cloud KMS and AWS KMS, and detaches the signature the same way.
- A service with one long-lived certificate keeps the `windows_leaf_sha256` pin. Azure Artifact Signing issues a
  new certificate every day, so it is pinned by `windows_signer` instead (the organization, and the EKU Microsoft
  assigns to one validated identity), under roots in `docs/release/windows-ca.pem`;
  `ci/github/windows-verify-pinned.sh` then also requires a verified timestamp.
- The stable workflow's default path signs in with the repository's OIDC token, runs `sign-windows.sh` with a SHA-pinned
  jsign release, and verifies the detached signature before the stable PGP key is imported.
