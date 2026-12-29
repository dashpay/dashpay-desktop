# Verifying a download

Every file the release workflow publishes carries a GitHub build attestation: a signed statement, made by
GitHub Actions for this repository, that the file was built or assembled by `.github/workflows/release.yml`
(or `.github/workflows/release-publish-signed.yml` for detached-signed releases and candidates) from a given commit.
Signed stable releases (starting with 1.0) also carry a detached PGP signature (`SHA256SUMS.asc`), Apple
Developer ID signing and notarization on macOS (by default in the release workflow's `macos-sign` job, checked
against the pinned team before publishing), and Windows Authenticode signing.

A release candidate (`vX.Y.Z-rc.N`) is not that. From rc.6 on, the default candidate's macOS disk image is
signed with a Developer ID Application certificate, notarized by Apple and stapled, in the release workflow's
`macos-sign` job ([`RC-SIGNING.md`](RC-SIGNING.md)). There is no `SHA256SUMS.asc`. The Windows installer is
unsigned. Linux bundles are unsigned. Every file, including `SHA256SUMS`, is attested by `release.yml`. The
same candidate can also publish a release-candidate update feed (`latest.json` and a notarized macOS app
archive); only copies that turned on Get release candidates are offered it. It can also carry the phone test builds:
an Android APK signed with CI's candidate Android key, its Gradle SBOM, and an unsigned iOS IPA (see "Check a
phone test build" below).

Two other candidate shapes exist, and neither is the default:

- `DW_RC_MACOS_SIGNING=0` (rc.1 through rc.5, and any later candidate with that variable set) is ad-hoc signed
  on macOS (`Signature=adhoc`) and not notarized, and unsigned on Windows. There is still no `SHA256SUMS.asc`.
- A candidate the release signer signs (`DW_SIGN_RC=1`, [`RC-SIGNING.md`](RC-SIGNING.md)) has the same
  signatures as a stable release except the stable update files: `SHA256SUMS.asc`, a notarized `.dmg` and an
  Authenticode-signed installer, attested by `release-publish-signed.yml`.

Per-build `main` releases and the rolling `continuous` release are not release artifacts. They stay as last
built: ad-hoc signed on macOS and unsigned on Windows, with attestations only. A pull-request build is only a
CI artifact on its Actions run. It is not signed, not notarized and never published.

An attestation proves **where and from what the file was built**.

## Check a file

You need the [GitHub CLI](https://cli.github.com) (`gh`) and a GitHub login (`gh auth login`, or a `GH_TOKEN`): the
command asks GitHub for the attestation, even for a public repository, and any ordinary account will do. The
commands below were tested with gh 2.102.0. `gh attestation verify` appeared in 2.49, but the filters used here
(`--signer-workflow`, `--source-ref`, `--source-digest`) came in later releases and the exact version was not
checked: if `gh attestation verify --help` does not list a flag, update gh (or drop the flag and compare the
workflow, ref and commit in the `--format json` output yourself).

**Releases from before the move need `--owner`.** The repository moved to `dashpay` with 1.0.0-rc.64. GitHub keeps an
earlier file's attestation with its former owner, under the name the repository had then. So for those files, use
`--owner PastaPastaPasta` in place of `--repo …`, and name the workflow by its old path:

| Release | `--signer-workflow` |
|---|---|
| 1.0.0-rc.64 and later | `dashpay/dashpay-desktop/.github/workflows/…`, with `--repo dashpay/dashpay-desktop` |
| 1.0.0-rc.58 to rc.63 | `PastaPastaPasta/dashpay-desktop/.github/workflows/release.yml` |
| 0.1.0 to 1.0.0-rc.57 | `PastaPastaPasta/dashwallet-desktop/.github/workflows/release.yml` |

```sh
gh attestation verify dash-wallet-0.1.0-macos-universal.dmg --owner PastaPastaPasta \
  --signer-workflow PastaPastaPasta/dashwallet-desktop/.github/workflows/release.yml --source-ref refs/tags/v0.1.0
```

With `--owner`, keep `--signer-workflow`: without it, an attestation from any repository of that owner passes.
`--source-ref` requires the branch or tag the workflow ran on; without it, a branch build passes too. The published builds of
`main` (every `dashpay-desktop-continuous-…` file and every `v<version>-dev.<run>+<sha>` release) are all from before the
move:

```sh
gh attestation verify <file> --owner PastaPastaPasta \
  --signer-workflow PastaPastaPasta/dashwallet-desktop/.github/workflows/release.yml \
  --source-ref refs/heads/main
```

For a tagged release use the tag, for example `--source-ref refs/tags/v0.1.0` (`--signer-workflow` alone checks
the workflow file, not the branch or tag it ran on). Signed 1.0+ releases and signed candidates (with `SHA256SUMS.asc`) published via the
detached-sigs workflow use `--signer-workflow dashpay/dashpay-desktop/.github/workflows/release-publish-signed.yml`
for the final published assets (while the unsigned CI inputs carry attestations from `release.yml`).

It prints the workflow, the commit and the run that built the file, and exits non-zero when the file's digest has
no attestation from this repository (or none that satisfies the filters). The same works for every other file (`.exe`, `.AppImage`, `.deb`, `.flatpak`, the two SBOMs) and for
`SHA256SUMS`. Verification goes by the file's contents, so a renamed copy verifies too, and so does
`dashpay-desktop-continuous-macos-universal.dmg` from the rolling `continuous` release: it is the same file as the
per-build one.

To see exactly what was attested: `gh attestation verify <file> --repo dashpay/dashpay-desktop --format json`.
To pin a file to a commit, add `--source-digest <full commit sha>`.

## Check SHA256SUMS and its PGP signature

Each release has `SHA256SUMS` (file names only). It is itself attested, so verify it first, then check the files
against it:

```sh
gh attestation verify SHA256SUMS --repo dashpay/dashpay-desktop
sha256sum -c --ignore-missing SHA256SUMS        # Linux (and Git Bash)
grep <file name> SHA256SUMS | shasum -a 256 -c  # macOS, one file
```

`--ignore-missing` skips the downloads you did not fetch. The `continuous` release has its own `SHA256SUMS`, which
lists its `dashpay-desktop-continuous-…` names.

Signed releases (1.0 and later, and release candidates signed the same way) also publish a detached armored PGP signature,
`SHA256SUMS.asc`, which is attested alongside `SHA256SUMS`. Import the release public key named in the release
notes, confirm its full 40-character primary key fingerprint matches the release notes, and verify
`SHA256SUMS.asc` before checking file hashes:

```sh
gpg --import <release-public-key.asc>
gpg --fingerprint <PRIMARY_FINGERPRINT>         # compare every character against the release notes
gpg --verify SHA256SUMS.asc SHA256SUMS
```

Look for `gpg: Good signature from …` and confirm that `Primary key fingerprint:` matches the fingerprint
published in the release notes. The stable release key signs with its primary key, so `gpg` prints that one fingerprint.

A release candidate whose signatures were made in CI ([`CI-SIGNING.md`](CI-SIGNING.md)) is the one exception: its
`SHA256SUMS.asc` is signed by a key of CI's own, `docs/release/ci-release-key.asc` at the candidate's tag, whose
fingerprint is `ci_pgp_fingerprint` in `docs/release/signing-identities.json`. That key signs candidates only. A
stable release is never signed by it, and the publish workflow refuses one that is.

Which of the two keys a candidate must carry follows from how it was signed, and its attestation says which:

```sh
gh attestation verify SHA256SUMS.asc --repo dashpay/dashpay-desktop \
  --signer-workflow dashpay/dashpay-desktop/.github/workflows/release-publish-signed.yml \
  --format json --jq '.[0].verificationResult.signature.certificate.buildConfigURI'
```

- `…/.github/workflows/release-sign.yml@refs/tags/<tag>`: signed in CI. `Primary key fingerprint:` must be
  `ci_pgp_fingerprint`.
- `…/.github/workflows/release-publish-signed.yml@refs/tags/<tag>`: signed by the release signer.
  `Primary key fingerprint:` must be `pgp_fingerprint`, as for a stable release.

The other fingerprint is not a pass: the publish workflow refuses it too. `docs/release/ci-release-key.asc` on
`main` also carries every CI key that was revoked since; import it as well to learn of a revocation.

## Check the stable update manifest

A stable release (1.0 and later) also has `stable-update.json` and `stable-update.json.asc`, signed with
the other detached signatures and published with the release. It is what installed copies update from
([`STABLE-UPDATES.md`](STABLE-UPDATES.md)). Both files are attested like the rest, but its OpenPGP signature is what
the app checks. It must verify against the release key (`pgp_fingerprint`) or the
backup key (`pgp_backup_fingerprint`), and name only this release's files with their hashes:

```sh
gpg --import docs/release/release-key.asc docs/release/release-backup-key.asc
gpg --verify stable-update.json.asc stable-update.json   # Primary key fingerprint: one of the two
jq -r '.platforms[] | "\(.sha256)  \(.url | split("/") | last)"' stable-update.json | sort -u | sha256sum -c --ignore-missing
```

From 1.0 on, a stable release never has `latest.json` (0.x releases did, signed with a key that is now retired). One on
a 1.0 or later release did not come from the release process.

## Check the macOS signature and notarization

On a stable release (1.0 and later), on a default release candidate (rc.6 on), and on a candidate signed by the
release signer, both the `.dmg` and `DashPay Desktop.app` inside it are signed with a Developer ID Application
certificate and notarized by Apple. Check the disk image before you open it:

```sh
codesign --verify --verbose=2 dashpay-desktop-<version>-macos-universal.dmg
xcrun stapler validate dashpay-desktop-<version>-macos-universal.dmg
spctl --assess --type open --context context:primary-signature -vv dashpay-desktop-<version>-macos-universal.dmg
```

After copying `DashPay Desktop.app` to `/Applications`, check the app:

```sh
codesign --verify --deep --strict --verbose=2 "/Applications/DashPay Desktop.app"
xcrun stapler validate "/Applications/DashPay Desktop.app"
spctl --assess --type execute -vv "/Applications/DashPay Desktop.app"
```

`codesign --verify` reports `valid on disk` and `satisfies its Designated Requirement`. `spctl` reports `accepted`
with `source=Notarized Developer ID`. `xcrun stapler validate` reports `The validate action worked!`. The first
launch may still ask you to confirm an app downloaded from the internet. It does not ask you to use **Open Anyway**.

**Ad-hoc candidates, `main` builds and `continuous`:** a candidate built with `DW_RC_MACOS_SIGNING=0` (rc.1
through rc.5, and any later candidate with that variable set), a per-build `main` release, and `continuous` are
ad-hoc signed and not notarized. `spctl` does not report `source=Notarized Developer ID`, and `stapler validate`
fails. On first launch, macOS Gatekeeper blocks the app until you allow it explicitly (right-click the app ▸
**Open**, or allow it under **System Settings ▸ Privacy & Security ▸ Open Anyway**). That path is not the one for
a default release candidate.

## Check the Windows signature

On signed releases (1.0 and later), the NSIS installer (`dashpay-desktop-<version>-windows-x64-setup.exe`) carries
an Authenticode signature with an RFC 3161 timestamp. The normal stable path uses the Dash Core Group, Inc. Azure
Artifact Signing identity. A release made during the fallback path uses the pinned YubiKey certificate. Both paths are
verified against the identity pinned at the tag by the publish workflow.

- **In File Explorer:** right-click the `.exe` ▸ **Properties** ▸ **Digital Signatures** tab ▸ select the
  signature ▸ **Details**. Confirm it says **This digital signature is OK** and shows a valid timestamp.
- **In PowerShell:**

```powershell
Get-AuthenticodeSignature .\dashpay-desktop-<version>-windows-x64-setup.exe |
  Format-List Status, StatusMessage, SignerCertificate, TimeStamperCertificate
```

`Status` must be `Valid`.

For an Azure-signed installer, also confirm that the signer certificate's organization is the value in
`docs/release/signing-identities.json` under `windows_signer.organization`, and that its identity-specific EKU is the
value under `windows_signer.eku`. The daily leaf certificate is expected to change. A YubiKey-signed installer instead
matches `windows_leaf_sha256`.

**A default release candidate has no Windows signature and no `SHA256SUMS.asc`.** Its installer is unsigned
(`Status: NotSigned`). On first launch, Windows SmartScreen shows "Windows protected your PC"; click **More
info** ▸ **Run anyway** to install (see the release notes' Install section). Do not look for `SHA256SUMS.asc`
on that release: it is not published. The same is true of a candidate built with `DW_RC_MACOS_SIGNING=0`, of
per-build `main` releases, and of `continuous`. Only a stable release, or a candidate signed with `DW_SIGN_RC=1`,
has `SHA256SUMS.asc` and an Authenticode signature.

## Check an SBOM

Each release also carries two software bills of materials in CycloneDX JSON:
`dashpay-desktop-<version>-sbom-rust.cdx.json` lists the Rust crates the app is built from (every platform's
dependencies), and `dashpay-desktop-<version>-sbom-npm.cdx.json` the renderer's declared production npm dependencies
(`package.json` `dependencies` and the packages they pull in). The npm one does not list build tools such as Vite,
even where they add a little code to the bundle (Vite's module-preload polyfill). The `continuous` release has
them as `dashpay-desktop-continuous-sbom-rust.cdx.json` and `dashpay-desktop-continuous-sbom-npm.cdx.json`.
They are made by the same workflow run as the bundles
(`ci/github/release-sbom.sh`), listed in `SHA256SUMS` and attested like every other file, so they are checked the
same way:

```sh
gh attestation verify dash-wallet-0.1.0-sbom-rust.cdx.json --owner PastaPastaPasta \
  --signer-workflow PastaPastaPasta/dashwallet-desktop/.github/workflows/release.yml \
  --source-ref refs/tags/v0.1.0
sha256sum -c --ignore-missing SHA256SUMS
```

(0.1.0 itself has no SBOMs; they start with the next release. The names show the pattern.) A passing check
proves the SBOM came from the release workflow run on that ref and commit, the same run as the bundles of that
release: compare the commit `--format json` prints for the SBOM and for a bundle. It does not prove the SBOM is
complete; it lists what Cargo and the pnpm lockfile resolve, not code vendored by hand. To read one:
`jq -r '.components[] | "\(.name) \(.version)"' <file>`.

## Check a phone test build

A default release candidate can carry `dashpay-mobile-<version>-android-arm64.apk`, its
`dashpay-mobile-<version>-android-sbom-gradle.cdx.json` and `dashpay-mobile-<version>-ios-arm64.ipa`
([`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md)). All three are in `SHA256SUMS` and attested by `release.yml`, so the
two checks above apply to them as they are:

```sh
gh attestation verify dashpay-mobile-1.0.0-rc.12-android-arm64.apk --owner PastaPastaPasta \
  --signer-workflow PastaPastaPasta/dashwallet-desktop/.github/workflows/release.yml \
  --source-ref refs/tags/v1.0.0-rc.12
sha256sum -c --ignore-missing SHA256SUMS
```

The APK is also signed, with the candidate key. Its certificate's SHA-256 is printed in the release notes, and it is
the same on every candidate. Android checks it for you on an update: a phone refuses to install an APK over the
candidate it has unless both carry the same certificate. To check one yourself, use `apksigner` from the Android SDK
build tools (36.0.0 is the version CI uses):

```sh
apksigner verify --print-certs dashpay-mobile-1.0.0-rc.12-android-arm64.apk | grep 'certificate SHA-256'
```

It prints `Signer #1 certificate SHA-256 digest: <64 hex>`, which must equal the release notes' value. A candidate
that says "no APK" has none to check; it was not signed with another key instead.

On an iPhone or iPad, install the app with TestFlight; iOS checks its signature itself
([`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md#installing-for-testers)). The IPA on the release page is not signed: only the
attestation and `SHA256SUMS` say where it came from. Check them before you sign it yourself.

## What you are getting

- **Per-build releases** are named `v<version>-dev.<run>+<short commit>`: one for each push to `main` (a burst of
  pushes can skip one), never edited. Since 11-25 a push to `main` builds nothing, so no new ones appear.
- **`continuous`** was replaced by every push to `main` until 11-25, never by an older commit; its files keep the
  same names. It now stays at the last merge built before then; its notes say which commit it holds.
  Nothing refreshes or repairs it automatically any more: if a file is missing or its checksum does not match
  `SHA256SUMS`, do not install it. Verify a tagged release instead, and report the broken snapshot.
- **Tagged releases** (`vX.Y.Z` and `vX.Y.Z-rc.N`) are made by the same workflow from the tag. Final 1.0+
  releases are full releases and ship signed (PGP `SHA256SUMS.asc`, macOS Developer ID + notarization,
  Windows Authenticode, plus GitHub build attestations) once detached signatures are attached (enforced by
  default — stable tags fail closed). Release candidates (`-rc.N`) are prereleases. A default candidate's
  `.dmg` is Developer ID signed, notarized and stapled; its Windows installer is unsigned, and it has no
  `SHA256SUMS.asc`. It may also carry the phone test builds (a candidate-key APK and an unsigned IPA; see
  above). A candidate signed by the release signer (`docs/release/RC-SIGNING.md`, `DW_SIGN_RC=1`)
  adds `SHA256SUMS.asc` and an Authenticode installer. A candidate with `DW_RC_MACOS_SIGNING=0` is ad-hoc
  signed on macOS. `main` builds and `continuous` are prereleases and stay ad-hoc signed on macOS and unsigned
  on Windows. They are not the release-candidate disk image.

A branch or pull-request build is only a CI artifact on its Actions run and is never attested or published.
