# Phone test builds on release candidates

Every release candidate `vX.Y.Z-rc.N` that publishes keyless (the default: no `DW_SIGN_RC=1`) also carries the phone
app, for testers who want to try it before it reaches the stores:

| File | What it is |
| --- | --- |
| `dashpay-mobile-X.Y.Z-rc.N-android-arm64.apk` | Android 10+ (API 29), 64-bit ARM phones. Signed with CI's **candidate** Android key. |
| `dashpay-mobile-X.Y.Z-rc.N-android-sbom-gradle.cdx.json` | CycloneDX SBOM of the Maven libraries inside that APK; it is published with the APK and only then. |
| `dashpay-mobile-X.Y.Z-rc.N-ios-arm64.ipa` | iOS 18+, **unsigned**, for those who want to sign it themselves. Everybody else installs the app with [TestFlight](#installing-for-testers). |

All three are in `SHA256SUMS` and get a GitHub attestation like the desktop files, and the release notes get a "Phone
test builds" section with one install line for each (`ci/github/release-publish.sh`, `phone_notes`). The builds open
mainnet by default, like the desktop app (no saved network choice reads as mainnet, `dw-engine/src/network_choice.rs`),
and show the pre-release test-build warning, as every candidate does.

A missing phone file never holds a candidate back, the same way a missing Flatpak does not. The candidate publishes
everything else with a `::warning::`, and the notes name the missing file and the reason. The run ends red when a job
failed, but not when only the candidate key is missing. When a job failed, `phone-candidate.yml` also opens the issue "Nightly failure: phone builds of a release candidate"
(`ci/github/phone-candidate-issue.sh`) with links to the failed jobs, and the next candidate published with both apps closes
it. The reasons:

- **No APK because the candidate key is not configured.** None of the four secrets below is set, or they are set but
  the certificate pin `DW_ANDROID_RC_CERT_SHA256` is not (then `android-sign` also fails, saying how to set it). That
  is the state until the owner adds them. There is no fallback key on purpose. An APK signed with any other key cannot be
  installed over the candidates before it, and a tester who uninstalls to get it loses the wallet on the phone.
- **No APK because a job failed.** The `android` build failed, or `android-sign` failed: only some of the four
  secrets are set, or the key's certificate is not the pinned one (see below).
- **No IPA because the `ios` job failed.**

A stable tag `vX.Y.Z` puts no phone app on the release page (TestFlight gets one, see below), and neither does a candidate signed through `DW_SIGN_RC=1`. Their assets
are unchanged. The nightly schedule (on `main`), `workflow_dispatch`, dry-run tags (`v0.0.0-rel<N>`) and
`-signcheck.N` rehearsals build both apps, so a breakage shows before a tag, and publish nothing. The unsigned APK and
its SBOM are then the run's `android-unsigned-apk` artifact, and the IPA is in `release-v<version>`. Pull requests
build neither: they check that the phone code compiles ([`ci.md`](../ci.md), "The phone app"). A push to `main` starts no Release run (`release.yml` triggers on tags, the schedule and dispatch); were
one to start, it would build no phone app (decide: `mobile`), so `continuous` never takes one.

## The jobs (`.github/workflows/release.yml`)

| Job | Runner | Holds a key | What it does |
| --- | --- | --- | --- |
| `android` | `ubuntu-24.04` | no | The pinned SDK (`ci/github/android-sdk.sh`), then `ci/github/android-release-build.sh`. That script repeats what `apps/desktop/scripts/android-build.sh release aarch64` sets up (the NDK sysroot for C code, symbols stripped from the library, `pnpm install --frozen-lockfile`) and runs `tauri android build --apk --target aarch64` itself, adding `--config` with the version from the tag: the CLI ignores a `TAURI_CONFIG` environment variable for the APK's version. It produces an **unsigned** release APK (arm64-v8a only) and its Gradle SBOM, both in the artifact `android-unsigned-apk`. |
| `android-sign` | `ubuntu-24.04`, environment `release-signing` | the candidate Android key and its certificate pin | Runs on candidates and `-signcheck.N` rehearsals only (decide: `sign_android`). Before any secret is in reach it fetches the pinned build tools and checks that the APK is the android job's unsigned one. Only the next step gets the four secrets and the certificate pin, and in it only `zipalign -P 16 4` and `apksigner sign` read the APK (`ci/github/android-sign.sh sign`); without all four secrets and the pin it signs nothing. A step without the secrets then runs `apksigner verify --print-certs` and checks the certificate against the pin (`android-sign.sh verify`, below). The certificate's SHA-256 is printed in the run and goes into the release notes. The signed APK and the SBOM go to `dist-android`. It builds nothing and runs no Gradle, cargo or npm. |
| `ios` | `macos-26` | no | `ci/github/ios-release-build.sh`: `xcodebuild archive` of `gen/apple` for `iphoneos` with code signing off, then stamps the versions into `Info.plist` and zips the `.app` under `Payload/` (`dist-ios`). |

Like the desktop jobs, `android` and `ios` hold no secret and restore no Actions cache. `ci/github/workflow-lint.py`
enforces that, and that a job in an environment builds nothing (rule 5). `ci/github/release-publish-test.sh` checks
the wiring. Only `publish` writes.

Android build choices:

- **arm64 only.** Every phone sold in years is arm64-v8a. A universal APK with x86_64 for emulators would be a second
  full release build of the Rust library (the most expensive step) and about twice the download. Emulator testing
  uses a local debug build (`android-build.sh debug`) instead.
- **The version code orders the candidates.** `ci/github/mobile-version.sh` gives X.Y.Z-rc.N the code
  `X·10⁷ + Y·10⁵ + Z·10³ + N`, and gives X.Y.Z itself `…999`. So rc.N+1 installs over rc.N, the release installs over
  its candidates, and every later version installs over every earlier one. The version name is the full version
  (`1.0.0-rc.3`). A store build later must use the same scheme or a higher one, because Android refuses a lower
  version code.
- **16 KB pages.** `dw-app/build.rs` links `libdw_app.so` with `-Wl,-z,max-page-size=16384` (NDK r27 still defaults to
  4 KB), `zipalign -P 16` aligns the native libraries in the APK, and `android-apk-check.sh` verifies every 64-bit
  `.so`'s ELF `PT_LOAD` segments.

## What is pinned

| Piece | Pin |
| --- | --- |
| Android platform 36, build tools 36.0.0, NDK r27b (27.1.12297006) | Google's zips, by SHA-256 in `ci/github/android-sdk.sh` (they also match the SHA-1s in Google's repository index). `sdkmanager` is not used, and the runner image's own SDK is deleted before the build. The SDK has no licence files, so the Android Gradle plugin cannot download a missing piece and fails instead. |
| Gradle wrapper jar | `gradle/wrapper/gradle-wrapper.jar` must be Gradle 9.6.1's official wrapper jar (SHA-256 in `android-gradle-setup.sh`). |
| Gradle distribution | 9.9.2, `distributionSha256Sum` written into this checkout's `gradle-wrapper.properties` before the wrapper runs. |
| Every Gradle dependency | `ci/android/verification-metadata.xml` (Gradle dependency verification, SHA-256), copied into the project for the CI build only. Google's mirror of Maven Central is asked first, since Central refuses busy runners (v1.0.0-rc.61 had no APK for it); the hashes are the same whoever serves the file. It covers the Android Gradle plugin, Kotlin, aapt2, lint, the AndroidX and Material libraries, and the Tauri plugins' Android dependencies. |
| Swift packages | The only remote one is `swift-rs`, which Tauri's iOS API package requires (`from: "1.0.9"`). `ios-release-build.sh` seeds the iOS package lockfiles before Xcode starts and verifies the build resolves revision `207e4bfe5d36fdd0cc08f28d1849ff94ac7e24b8` (tag 1.0.9). |
| JDK 17, Xcode | The runner supplies JDK 17. The iOS job pins `/Applications/Xcode_26.6.app` on `macos-26` and fails if it is absent. |
| Rust, protoc, Tenderdash sources, npm packages | As for the desktop: `rust-toolchain.toml`, `pinned-sources`, `pnpm install --frozen-lockfile`. |

**After a Gradle dependency changes** (a new AGP, Kotlin, AndroidX version, or a Tauri plugin bump that changes its
Android dependencies), the `android` job fails with Gradle's "Dependency verification failed" until the metadata is
regenerated, in a checkout where an Android build has run once (`android-build.sh release`):

```sh
cd rust/crates/dw-app/gen/android
rm -rf gradle/verification-metadata.xml .gradle build buildSrc/.gradle buildSrc/build app/build
export GRADLE_USER_HOME=$(mktemp -d)    # cold, as in CI: a warm one skips resolving buildSrc's classpath
./gradlew --write-verification-metadata sha256 --no-configuration-cache :app:assembleUniversalRelease \
  -PtargetList=aarch64 -ParchList=arm64 -PabiList=arm64-v8a -x rustBuildUniversalRelease -x rustBuildArm64Release
cp gradle/verification-metadata.xml ../../../../../ci/android/verification-metadata.xml
rm gradle/verification-metadata.xml
```

Review the diff before you commit it: every new entry is code that runs at build time or ships in the APK. A new
Gradle version needs its distribution SHA-256 (`https://services.gradle.org/distributions/gradle-<v>-bin.zip.sha256`)
in `android-gradle-setup.sh`. A new SDK piece needs its zip name, directory and SHA-256 in `android-sdk.sh`.

SBOMs: the Rust SBOM (`--target all`) already lists the phone library's Rust dependencies, Android- and iOS-only crates
included (`swift-rs` 1.0.9 among them), and the npm SBOM lists the renderer the phones share. The APK's Gradle SBOM
adds the Maven libraries packed into the APK. Tauri's own Swift and Kotlin code ships inside the `tauri` and
`tauri-plugin-*` crates, so the Rust SBOM lists it.

## The candidate Android key (owner, once)

The four secrets live in the `release-signing` environment beside the Apple credentials. Only `android-sign` can read
them, and only its signing step gets them ([`CI-SIGNING.md`](CI-SIGNING.md) describes the environment).

**The same key, checked.** The repository variable `DW_ANDROID_RC_CERT_SHA256` pins the candidate key's certificate
SHA-256, and it is required: without it `android-sign` signs nothing. `android-sign.sh verify` refuses an APK whose
certificate is not the pinned one. A replaced or test keystore therefore yields "no APK: its signing job failed", never
an APK that testers cannot install over the last one. Nothing is read from earlier releases. To change the key on
purpose (for example after a loss), set the variable to the new certificate and tell the testers that they must
reinstall.

**Back the key up before you set the secrets.** Every candidate must be signed with this same key: Android installs an
update only when it is signed like the installed app. If the key is lost, the next candidate needs a new key, and
every tester must uninstall the app to install it. That deletes their wallets, which only their recovery phrases can
bring back. Keep the `.p12` file and its password in two separate offline places (for example a password manager and
an encrypted offline drive), not only in GitHub. GitHub secrets cannot be read back.

1. Create the keystore. PKCS12, one RSA-4096 key, valid for 100 years. `keytool` asks for a password, and in a PKCS12
   keystore the key's password is the same:

   ```sh
   keytool -genkeypair -v -storetype PKCS12 -keystore dashpay-mobile-rc.p12 -alias dashpay-mobile-rc \
     -keyalg RSA -keysize 4096 -validity 36500 -dname "CN=DashPay Mobile release candidates, O=Dash"
   keytool -list -v -storetype PKCS12 -keystore dashpay-mobile-rc.p12 -alias dashpay-mobile-rc | grep 'SHA256:'
   ```

2. Set the four secrets:

   ```sh
   R=dashpay/dashpay-desktop
   base64 < dashpay-mobile-rc.p12 | tr -d '\n' | gh secret set ANDROID_RC_KEYSTORE_B64 --env release-signing --repo "$R"
   gh secret set ANDROID_RC_KEYSTORE_PASSWORD --env release-signing --repo "$R"   # prompts: the keystore password
   gh secret set ANDROID_RC_KEY_PASSWORD --env release-signing --repo "$R"        # prompts: the same password
   gh secret set ANDROID_RC_KEY_ALIAS --env release-signing --repo "$R" --body dashpay-mobile-rc
   ```

3. Pin the key's certificate (required: without the pin no candidate is signed). Print its SHA-256 from the keystore
   and set the repository variable:

   ```sh
   R=dashpay/dashpay-desktop
   cert=$(keytool -list -v -storetype PKCS12 -keystore dashpay-mobile-rc.p12 -alias dashpay-mobile-rc |
     sed -n 's/^[[:space:]]*SHA256: //p' | tr -d ':' | tr 'A-F' 'a-f')
   echo "$cert"                                                                  # 64 hex digits
   gh variable set DW_ANDROID_RC_CERT_SHA256 --repo "$R" --body "$cert"
   ```

4. Rehearse it without publishing: push a tag `vX.Y.Z-signcheck.N` on a commit of `main`, as for the macOS signing
   ([`RC-SIGNING.md`](RC-SIGNING.md)). The run's `android-sign` job prints `certificate SHA-256 …`, which must equal
   `$cert`, and its `dist-android` artifact holds the signed APK. Delete the tag afterwards. `release-signing` has no
   required reviewer (RC-SIGNING.md); if one is ever added, each candidate waits for one more approval
   (for `android-sign`).

Turning it off: delete the four secrets. Candidates then publish without an APK and their notes say why. Keep the
key: the next APK must still be signed with it. Out of scope here: the stable release's Android signing. The owner
signs a store or stable build locally, and with another key a stable build cannot install over a candidate.

## Installing (for testers)

**Android.** Download the `.apk` on the phone and open it. Android asks to allow the browser or file manager to install
unknown apps; allow it for that app. With a computer: `adb install -r dashpay-mobile-…-android-arm64.apk`. A later
candidate installs over this one and keeps the wallet. Do not uninstall to update, because uninstalling deletes the
wallet (the app keeps no cloud backup: `allowBackup="false"`). Optionally, check the signer against the release
notes: `apksigner verify --print-certs <apk>` (Android SDK build tools) prints `certificate SHA-256 digest`.

**iOS.** Install it with TestFlight, Apple's app for test versions (iOS 18 or later):

1. Install [TestFlight](https://apps.apple.com/app/testflight/id899247664) from the App Store.
2. Open <https://testflight.apple.com/join/paJDbEfq> on the iPhone or iPad, and tap **View in TestFlight**, then **Install**.

TestFlight brings the next versions, candidates included, and an update keeps the wallet. Do not delete the app to update,
because deleting it deletes the wallet. A TestFlight build works for 90 days. Report problems in TestFlight ("Send Beta
Feedback"). The project has tested the app on the iOS simulator only, so expect problems on a device.

A new wallet on a phone is protected by a PIN, or by a passphrase if you choose one ([`mobile.md`](../mobile.md)).

*Signing it yourself.* The candidate's `.ipa` is unsigned, for those who don't want to use TestFlight. Sign it with your own
Apple ID in AltStore or SideStore, Sideloadly, or Xcode (Devices and Simulators, after signing it with `codesign`):

- **Entitlements: none.** `dw-app_iOS.entitlements` is an empty dictionary, so signing with a free Apple ID drops nothing the
  app asks for. The usage strings and the URL schemes are in `Info.plist`, which signing keeps.
- **A free Apple ID** signs for 7 days and for at most 3 such apps. After 7 days the app stops opening until it is refreshed
  (AltStore and SideStore do that themselves). A refresh by the same tool and Apple ID keeps the app's data. Some tools give
  the app a new bundle identifier, and it then installs beside any other copy, with its own data.
- **Changing to TestFlight:** iOS doesn't update a copy with another signer. Write down the recovery phrase and restore the
  wallet with it in the TestFlight version.

**A wallet from a candidate before the #2296 fix.** On those builds, a "Set a PIN" that failed part-way, then "Use a
passphrase", could leave a wallet that still asks for the PIN and refuses the new passphrase. While more than one PIN
attempt is left, enter the right PIN once: the wallet then asks for the passphrase, which opens it. Once the last
attempt is reached it can't be told apart from a destroyed PIN wallet, and later builds do not repair it: restore it
with its recovery phrase.

## TestFlight

Every release tag, candidate or stable, reaches the TestFlight testers by itself. The
[public link](https://testflight.apple.com/join/paJDbEfq) lets anyone join. A desktop release doesn't wait for TestFlight,
and a failed upload doesn't stop it.

`.github/workflows/ios-testflight.yml` starts together with `release.yml`'s run of a tag and doesn't wait for its result.
It always runs from `main`, so it also works for a tag that doesn't contain it. A manual run, on `main`, is a dry run
unless `dry_run` is switched off. Its jobs:

1. `check` decides on `main` whether there is anything to do (`ci/github/ios-testflight-tag.sh`): a push started the
   Release run, its ref is a tag `vX.Y.Z` or `vX.Y.Z-rc.N` that points to the run's commit, and `main` contains that commit.
   Every other Release run (pull requests, the schedule, rehearsal tags) ends here without a failure.
2. `build` has no environment and no secret. It builds the unsigned archive of the tag's commit with that commit's
   `ci/github/ios-release-build.sh`, as `release.yml` does.
3. `sign` builds nothing and is the only job with the signing secrets. It uses `main`'s scripts and takes only the archive
   from `build`. From a temporary keychain it signs that archive
   (`ci/github/ios-sign-archive.sh`), exports the `.ipa`, runs the gates (`ci/github/ios-signing-gate.sh`) and reads the
   App Store Connect records. Unless it is a dry run, it then uploads, waits for processing, sets "What to Test" and brings
   the build to the testers (`ci/github/ios-testflight-asc.mjs`).
4. `again` runs when there was no success. When GitHub had no free machine for a job and dropped it, this starts
   `.github/workflows/ios-testflight-again.yml`, which waits for the run's end and repeats the dropped job, up to five
   attempts in all (`ci/github/ios-testflight-again.sh`). A job that ran and failed, ran out of time or was cancelled is
   never repeated.
5. `report` opens the issue "Nightly failure: TestFlight upload of a release tag" when a tag's run fails. The next tag that
   goes through closes it.

The gates check the organization, team, bundle id, version, build number, App Store profile, entitlements and the
`Apple Distribution` authority. A failed gate stops the run before the upload. The release's unsigned IPA is unaffected.

**What is uploaded.** Only a release tag: `mobile-version.sh` makes the tag's number the build number, and App Store Connect
refuses a number twice. Every build of `main` has the same number, so `main` takes dry runs only. By hand:

```sh
gh workflow run ios-testflight.yml -R dashpay/dashpay-desktop                                     # dry run of main
gh workflow run ios-testflight.yml -R dashpay/dashpay-desktop -f tag=v1.0.3-rc.1 -f dry_run=false  # upload a tag
```

**The testers.** The build goes to two groups:

- The internal group `DashPay Desktop Internal`, which the script creates if it is missing. Its testers must be users of the
  App Store Connect team, and they have the build at once.
- The external group behind the public link. The script finds it by the link (`PUBLIC_LINK` in the workflows), not by its
  name, and never creates it or changes its link, limit or testers. Without that group, or with the link switched off, the
  run fails after the internal group has the build. When Apple requires a Beta App Review, the script submits the build. The
  testers are told once Apple approves it.

The run's summary ends with one line for the public testers. "testers have it" and "waiting for Apple's review" are both a
success. Everything that keeps the build from them, for example a rejected review, is a failure with the reason.

**Two builds of one version.** Testers get the newest build, and Apple reviews only one build of a version at a time. So once
a new build is processed and the internal group has it, the script submits it. When Apple refuses it because an older build
of the version is still in review, the script withdraws the older one and submits again. The API can do that only by expiring
the older build, which can't be undone and takes it from the internal testers too. A build that the public testers have is
never withdrawn, and neither is one with a higher number or of another version. As Apple can approve a build at any moment,
one that is still in review leaves the external groups first, and goes back if Apple is done with it before it is expired. The
summary names the withdrawn build. If the withdrawal fails, the run fails and says so. When a run was stopped in the middle of
this, check the older build's groups in App Store Connect; the log names them. An older build is never submitted once a newer one of its version is
uploaded.

**What to Test** is the "Highlights" section of `docs/release/X.Y.Z-notes.md` on `main`, as plain text and without the entries that
name a desktop system, or a general sentence when there is none. The manual input `what_to_test` replaces it.

**The Mac that signs** is an Intel one, because GitHub is often short of arm64 ones. It has the same Xcode. If signing or the
upload fails there, a manual run can use an arm64 one: `-f mac=arm64`. That run builds the archive again first, and the build
always needs an arm64 Mac. Cancel the tag's waiting run before: two runs of
one tag sign one after the other. A cancelled run isn't repeated, but it opens the issue; close that by hand once the
upload went through.

**When a run failed,** run it again ("Re-run failed jobs"): an upload that App Store Connect already has is skipped, and
the rest is done. After three days the unsigned archive is gone, so use "Re-run all jobs". A repeated run uses
the same scripts of `main` as before. After a fix on `main`, start a new run with the tag, as above, and close the issue.

A build that was uploaded before this worked, or any other that App Store Connect already has, gets to the testers with a
manual run of `ios-testflight-testers.yml` on `main`:

```sh
gh workflow run ios-testflight-testers.yml -R dashpay/dashpay-desktop -f version=1.0.2 -f build_number=10002003
```

The same workflow with `only_read` changes nothing. It prints the installs and sessions of the newest builds, internal
testers included. For the testers behind the public link it prints how many installed the app and on what kind of device,
and how many opened it in the last 90 days, with their sessions and crashes (of the first 200 testers each). These are counts
only, without names or addresses. Every upload prints the same before it starts.

```sh
gh workflow run ios-testflight-testers.yml -R dashpay/dashpay-desktop -f only_read=true
```

**Export compliance.** The app declares `ITSAppUsesNonExemptEncryption = NO`: standard algorithms, no documentation
needed, with France left out of the App Store territories. Declaring YES without a documentation code is refused at
upload (ITMS-90592). Before adding France, file the French encryption declaration and configure its code.

The secrets of the `testflight` environment:

| Secret | Value |
| --- | --- |
| `APP_STORE_CONNECT_API_KEY_ID` | App Store Connect API key id (App Manager role) |
| `APP_STORE_CONNECT_API_ISSUER_ID` | App Store Connect issuer id |
| `APP_STORE_CONNECT_API_PRIVATE_KEY_BASE64` | base64 of the API `.p8` private key |
| `APPLE_DISTRIBUTION_CERTIFICATE_BASE64` | base64 of the Apple Distribution `.p12` |
| `APPLE_DISTRIBUTION_CERTIFICATE_PASSWORD` | password for that `.p12` |
| `IOS_APPSTORE_PROFILE_BASE64` | base64 of the App Store provisioning profile for `org.dash.wallet.mobile` |
| `SIGNING_NAME_DENYLIST` | optional comma-separated names that must never appear in signing metadata |

Creating the environment changes the repository settings, so record it in `ci/github/settings-baseline.json` as well.

`ci/github/ios-testflight-test.py` tests all of this against a stand-in for App Store Connect, without credentials.

## Cost

Each run that builds adds one `ubuntu-24.04` job (`android`, a cold release build of the Rust library for
`aarch64-linux-android` plus Gradle) and one `macos-26` job (`ios`, the same for `aarch64-apple-ios` plus Xcode). Both
run in parallel with the desktop jobs and need only `decide`. `android-sign` takes about a minute, on candidates only.
For the minutes measured on a real run, see the pull request that added these jobs.
