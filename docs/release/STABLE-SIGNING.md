# Signing a stable release

From 1.0.0, agents cut stable releases and CI signs them. This page is the runbook, and it replaces the owner's
by-hand steps. Where [`SIGNING.md`](SIGNING.md) or [`CHECKLIST.md`](CHECKLIST.md) says that the owner signs the
checksums or the update manifest on their own machine, this page wins. The owner decided this on 2026-12-21.

## The keys

| Signature | Key | Where it lives |
|---|---|---|
| `SHA256SUMS.asc` and the stable update manifest | the stable release key, `ECD49C103E7D3D731285265B0A6C10C8E8E3EF6E` (`pgp_fingerprint`) | the `stable-signing` environment, nowhere else: GitHub never shows a secret again, and no copy was kept |
| the update manifest, when the release key cannot sign | the owner's own key, `29590362EC878A81FD3C202B52527BEDABE87984` (`pgp_backup_fingerprint`) | the owner's hardware, never in CI |
| macOS app and disk image | CI's Developer ID | the `release-signing` environment |
| Windows installer | Azure Artifact Signing's Public Trust profile | Azure, reached with GitHub OIDC from the approved `stable-signing` job. The YubiKey remains the fallback |

Installed copies trust the first two keys and no other. **If the release key is lost or leaked**, the owner signs one
update manifest with the backup key, for a release that pins a new release key (`ci/release/pin-release-keys.sh`).

## What guards the stable key

- The `stable-signing` environment takes **`main` only**. The signing workflow and its scripts are therefore the
  reviewed ones on `main`, and a pushed tag or branch with a changed workflow cannot reach the key.
- It needs the owner's approval, from the account `PastaPastaPasta`, which may also have started the run. Administrators
  cannot skip the approval. **Agents never approve it**: they ask the owner, with the run's address and what the list
  below asks for. This holds although agents start runs while signed in to the same account: GitHub cannot tell them
  apart. An agent doesn't use the administrator's rights to get past the approval either, neither a bypass nor a change
  to the environment.
- `main` changes only through a pull request, and a change to the signing, updater or build files needs the approval of
  a second account, `thepastaclaw` ([`CODEOWNERS`](../../.github/CODEOWNERS)).
- `ci/release/stable-gate.sh` must pass in a step before the key is imported. It needs green CI and Nightly runs on the
  commit, the green Release run of the tag, and no open issue labelled `release-blocker` or `release-hold`. On the way
  through a candidate it also needs a published candidate of the same commit that has been out for 48 hours, and then it
  runs once more before anyone is asked. On the way through a pre-release the version must be newer than Latest.
- The signing job checks the build attestations, the macOS signature and the Windows publisher before it imports the key.
  It builds nothing and cannot write to the repository. Azure uses the same approval and OIDC. Supplying
  `windows_sig_ref` selects the YubiKey signature only on a tag that carries the YubiKey leaf pin.
- `release-publish-signed.yml` checks every signature again, against the identities pinned at the tag.

**What this does not stop.** A GitHub token with admin rights on the repository can change the environment's rules. The
daily [settings check](../../.github/workflows/settings-drift.yml) reports such a change, but only afterwards. Agents
should work with accounts that cannot administer this repository.

**To hold a release**, open an issue labelled `release-hold`. Signing is refused until it is closed, and so is making a
pre-release Latest. The daily candidate stops too: tag one by hand if it must carry the fix ([`ci.md`](../ci.md), "The
daily candidate").

## What the approver checks

The owner (`PastaPastaPasta`) approves, in person. The agent that cut the release checks this list first and gives the owner the result with the
run's address. Right before the approval, `ship.sh` is called again: none of the app tests may have failed. If one of these
does not hold, the run is rejected, with the reason:

1. The run is `release-sign-stable.yml` on `main`, and its commit is on `main`.
2. The signing files have changed since the last stable release only through pull requests that are accounted for:
   `git log <last stable tag>..<the run's commit> -- .github/workflows ci/release ci/github scripts docs/release/*.asc
   docs/release/signing-identities.json`.
3. The tag, the commit and, if there is one, the candidate are the ones that were announced, and `stable-gate.sh` passes
   from an up-to-date checkout of `main`. A run called "Sign vX.Y.Z at <commit> for a pre-release, …" has no summary before
   the approval, only its title:
   - The title's commit is the announced one and the one the tag names (`git fetch --force origin tag vX.Y.Z`, then
     `git rev-parse "vX.Y.Z^{commit}"`). The job signs no other, even if the tag moves later. Run the gate with
     `--route prerelease --sha <that commit>`.
   - The title names the build and says either `Azure Artifact Signing` or the YubiKey signature's commit. The job checks
     the build's attestations and the selected signature against the pinned publisher.
   - None of the app tests of the build the title names has failed: the newest on macOS, on Windows and on Linux. Their titles
     name the build. Look right before you approve, because they may still run or wait for a machine: `ship.sh` names those
     still open, and Latest needs all three green. If one has failed, reject the run.
   - They test the build's files, unsigned on Windows. Nobody has started the signed Windows
     installer yet, nor updated to this version. This is the owner's last decision. After it, the gate for
     Latest decides by those tests, by the ones of the signed files, and by the test plan if a stored format changed. So if
     something about the version should wait, reject the run or open a `release-hold` now.
4. The tag is annotated and signed by a known key: `git fetch --force origin tag vX.Y.Z`, then `git verify-tag vX.Y.Z`.
   On a machine that does not know the key, GitHub's answer counts if the tag's page also shows our account as the
   tagger: "Verified" there, or `gh api repos/dashpay/dashpay-desktop/git/tags/$(git rev-parse vX.Y.Z) --jq
   .verification.verified`. Without `--force`, git keeps an older copy of a tag that has moved.
5. An expedite reason, if there is one, is true.
6. If the gate names earlier Nightly runs that were not green, they are accounted for: open each and know why.
7. If the tag's Release run warns that a Linux bundle ships a library the third-party license notice does not cover, you
   know which library it is and that its license allows shipping it, and an issue to cover it before the next release is
   open (`docs/third-party-licenses.md`). The warning is an annotation on the job "Linux AppImage and .deb", not a red
   step.

## Ship a version: a pre-release, its tests, then Latest

A version is built once. The files of that build are tested while CI, Nightly, the Windows signature and the approval are
still pending. Then they are signed and published as a pre-release, the gate checks that the published files are the
tested ones, and the same release becomes Latest. It needs no candidate: cut one (`vX.Y.Z-rc.N`) for a bigger change that testers should try first.

**One command does it**, from an up-to-date checkout of `main`:

```sh
ci/release/ship.sh vX.Y.Z --repo dashpay/dashpay-desktop --commit <full SHA on main> --azure   # after the Azure pin is on main; repeat --azure on every call
```

Each call reads the state from GitHub, does every step that is ready, and says what it waits for. It keeps no notes of
its own, so it can be stopped at any time and continued from another machine. `--wait` goes on by itself until a person
is needed. With Azure enrollment complete, pass `--azure` and it stops for the approval of the owner. Before enrollment, it stops
for the Windows signature and prints the YubiKey command. A failed build is re-run once, a stopped publication up to twice. Any other failure, and a run that somebody
cancelled, is for a person to look at. `--again <step>` then starts the signing, the publication, an app test or the
update tests anew; the build, CI and Nightly are re-run on GitHub. The signing run and the
publication don't wait for the app tests of the build, so that the approval runs beside them. One that has failed stops both:
the next call of `ship.sh` says to reject a signing run that waits, and publishes nothing. So call it again right before the
approval. Latest needs all three green.
After the promotion it has the version before update
to the new one on macOS and Linux, and follows an update test from before the promotion that had not started (step 6). If one
fails, it prints the command that takes the version back, and does not run it.

What it does, step by step, for when one has to be done by hand:

1. **Choose a commit** of `main` with final notes (`docs/release/X.Y.Z-notes.md`), and **tag** it `vX.Y.Z` with a signed,
   annotated tag. `release.yml` builds. Meanwhile run what the commit still lacks:
   `gh workflow run ci.yml --ref vX.Y.Z`, and the same for `nightly.yml`.
2. **Test the build's files**, as soon as the tag's `release.yml` run is green. `ci/release/build-files.sh` downloads them,
   checks them as the signing run does and prints the checksum over them that the runs name in their title:

   ```sh
   FILES=$(ci/release/build-files.sh --tag "$TAG" --sha "$SHA" --run-id "$RUN" --repo "$R" --out <new directory>)
   for w in macos-qa.yml rc-smoke.yml linux-smoke.yml; do
     gh workflow run $w -R "$R" --ref main -f tag="$TAG" -f sha="$SHA" -f build="$RUN" -f files="$FILES"
   done
   ```

   If a stored format changed, the test plan can start now too ([`CHECKLIST.md`](CHECKLIST.md) section 7).
3. **Sign Windows**. Before Azure enrollment, the existing `windows_leaf_sha256` pin remains active. Use
   `ci/release/windows-signature.sh "$TAG" --run-id "$RUN" --repo "$R"` on the machine with the YubiKey and pass its
   detached-sigs commit. After the Azure signer pin is on `main`, leave `windows_sig_ref` empty. If Azure is unavailable,
   a reviewed pull request must change the pin back to `windows_leaf_sha256`, and that change must land in a new version's
   tag before using the YubiKey fallback.
4. **Sign the release.** The approver's list is above.

   ```sh
   gh workflow run release-sign-stable.yml -R "$R" --ref main -f tag="$TAG" -f release_run_id="$RUN" -f route=prerelease -f tag_sha="$SHA"
   ```

5. **Publish the pre-release** with that run's ID. There is no rehearsal: every check that can refuse runs before
   anything is attested or written. If the run stops half way, dispatch it again and it continues.

   ```sh
   gh workflow run release-publish-signed.yml -R "$R" --ref "$TAG" -f tag="$TAG" -f release_run_id="$RUN" -f sign_run_id="$SIGN_RUN"
   ```

   The page then says at the top that the version is under test. Installed copies read only the Latest release, so they
   are not offered it.
6. **Test what only the signed files can show.** Windows accepts the signed installer, installs it, and the app starts. And
   the version before is offered this one, installs it and restarts, on macOS and Linux: on the runner, a stand-in for
   github.com serves the signed files as Latest (`ci/update-test/`). `ship.sh` starts these with the signing run's files
   while step 5 still runs.

   Machines for macOS can be scarce for hours. So one of the two update tests may still wait for one at the promotion, when the
   other is green. The record on the release page then says that it had not run yet, with its link. This holds only for a run
   that never started, on its first attempt, with no failed or cancelled one for the same files before it: starting a failed test
   anew does not make it count as one that waits. Every other test must be green.

   `ci/release/promotion-gate.sh --tag "$TAG" --repo "$R"` says what is missing and prints the
   command for each run, on the published files. Anybody can run the gate: it only reads. While there is no stable update to find (nothing is Latest, or its
   update manifest is missing or expired; `ci/github/stable-feed.sh` says so), the app tests accept that the app finds
   nothing published. They then cannot tell a build with a wrong update address from a right one, so check by hand
   that the next version after that one is offered.
7. **Promote it**, from an up-to-date checkout of `main`: `ci/release/promote.sh "$TAG" --repo "$R"`. It refuses unless
   the gate passes, and says so when it needs `--plan-result URL`. Then one call makes the release Latest and replaces the notice on its page by the gate's record: the
   checksum and every run the decision rests on.
8. **Test the update with the real feed** from the version before: `macos-qa.yml` and `linux-smoke.yml` with that version as
   `tag` and the new one as `update_to`. Before the promotion GitHub offers no installed copy the new version, so step 6
   can only stand in for it. If the record on the release page names a test that had not run yet, follow that run too, and take
   the version back if it fails: `ship.sh` does both checks. On Windows somebody has to start it (`rc-smoke.yml`), as in [`CHECKLIST.md`](CHECKLIST.md) section 7.

**Never by hand on GitHub:** do not publish, finish or edit the draft or the pre-release, and do not press "Set as the
latest release". A draft continues by dispatching step 5 again. A version that somebody made Latest by hand never passed
its gate; `promote.sh` says so, and the way out is to take it back.

**How a test from before the signing counts for the published files.** The gate trusts no claim about it. An app test names
one checksum in its title, which GitHub writes from the run's inputs, and fails when the files it tests have another.
The gate works that checksum out again from the published files:

| Files | What the signing changes | How the gate compares them |
|---|---|---|
| Linux, SBOMs | nothing | the same SHA-256 |
| macOS | nothing: the build signs, notarizes and staples the app and the disk image already | the same SHA-256 |
| Windows installer | an Authenticode signature is added | the signature is taken off again (`ci/release/pe-signature.py`), and the rest has the same SHA-256. Only the signature itself and up to seven zero bytes before it can differ; a file with anything else in it is refused. The start test asks Windows about the signature |

The checksum in the title is the SHA-256 of the published `SHA256SUMS`, sorted by name, with the unsigned installer's
checksum in place of the signed one's. So one different byte in any file, but for that signature, makes the run count for
nothing. Then the start test of the signed installer is needed too. An app test of the published files still counts, by the SHA-256 of `SHA256SUMS` in its title,
and needs no start test, because it checks the signature itself. The newest run of either kind decides, so a failed one is not hidden by an older green one. The update
tests before the release name the SHA-256 of `stable-update.json`, which lists the checksum of each file an app can
update to. The workflows that run a downloaded app hold no secret, no environment and no write permission
(`ci/github/workflow-lint.py`, rule 7).

**No waiting time: a test plan.** A version stays a pre-release only until its tests have passed. Before you promote it,
go through "Before a stable release becomes Latest" in [`CHECKLIST.md`](CHECKLIST.md) section 7. If a stored format
changed since the Latest version, or since one that was taken back after it and may still be installed, users may not be
able to go back. Then the gate refuses until `--plan-result` names the plan's result for exactly these files: an issue or
a comment in this repository, by an account that can write to it. `ship.sh` stops there for a person. The record on the
release page names the changed formats and links the result. `ci/release/stored-formats.sh` decides, by the migrations,
version constants and stored types listed in `ci/release/stored-formats.txt`, in both versions and on `main`. Where these
lists disagree, the strictest entry counts, and the script prints which one. The Rust lint job fails when a version constant, or a type
inside a listed one, is missing from the list. It does not see a type that is stored without being listed, a changed
encoding whose version nobody raised, nor changes to `shielded.sqlite`, whose tables the pinned library changes without
a version.

**A version that fails its tests** is never promoted, and its number is used up: ship the fix as the next one. If it was
published already, say so on its page with the command below.

**Taking a version back**, before or after it became Latest:

```sh
ci/release/promote.sh --take-back "$TAG" --reason "What is wrong, for users" --repo "$R"
```

It is a pre-release again with a warning at the top of its page and "(taken back)" in its title, and the newest version
that is still out is Latest. If there is none, nothing is Latest until the next one, and installed copies say that no
update information is published. A version whose page or title says that it is under test or taken back never counts as
out, even if somebody made it a full release by hand; the script names it. An app that is open and has already found the
bad version still offers it until it checks again. The version can never be promoted again. Copies that already updated
stay on it until the next version.

**Two people at the same time.** The script asks for holds and for a newer version once more right before it writes, and
looks at Latest again afterwards. If Latest changed while the gate ran, it asks to be run again, because the formats
were compared with the version before. If that happened in the moment between the last check and the write, it finds out
right after the write, makes the version a pre-release under test again, and asks the same. (Only the call that wrote
does this: if it was cut off right after the write, calling it again does not compare the formats once more.) A version
that is taken back while somebody promotes it stays taken back: a promotion never writes the title, finds the word there
in the answer to its own write, and takes the version back again. Until then, for a moment, it is Latest: GitHub has no
way to make both in one step. If an older version won all the same, it puts the newest one back. If Latest is ever older
than it should be, run `ci/release/promote.sh` for the newest released version again.

**What this does not stop.** Every account that may edit releases can press the same button on GitHub. No script or
workflow here does, except on the older way below: there `release-publish-signed.yml` publishes straight to Latest.

## Azure enrollment checklist (DCG representative)

The repository owner creates the GitHub variables after receiving the values below. The representative performs these
steps in the Azure portal and Microsoft Entra. No tenant, account, profile or application identifier is committed here.

1. In the paid Azure subscription, register `Microsoft.CodeSigning` under **Subscriptions ▸ Resource providers**.
2. Create an **Artifact Signing Account** with the Basic SKU in a supported region. Record the account name and the
   region endpoint, such as `https://eus.codesigning.azure.net/`.
3. On the account, assign yourself **Artifact Signing Identity Verifier**. Under **Identity validations**, create a
   **Public** organization identity for **Dash Core Group, Inc.** and complete Microsoft's business verification. Use
   the legal publisher name, business identifier, address, company website and a company-domain primary email. The
   named representative completes Microsoft's government-ID check.
4. After the identity validation is **Completed**, create two profiles using that identity. Create one **Public Trust**
   profile for production and one **Public Trust Test** profile for the main-only dry run. Record each profile name,
   account name and endpoint.
5. Create one Microsoft Entra app registration and service principal for production. Add one federated credential with
   issuer `https://token.actions.githubusercontent.com`, audience `api://AzureADTokenExchange`, and the exact GitHub OIDC
   subject `repo:dashpay@11511719/dashpay-desktop@1409635492:environment:stable-signing`.
6. Create a separate Microsoft Entra app registration and service principal for the dry run. Add one federated
   credential with the same issuer and audience, and subject
   `repo:dashpay@11511719/dashpay-desktop@1409635492:ref:refs/heads/main`.
7. At the production profile scope, assign the production service principal **Artifact Signing Certificate Profile
   Signer**. At the test profile scope, assign only the test service principal that same role. Do not grant either
   principal subscription-wide signing access.
8. Return the following values to the repository owner. The owner records them as GitHub variables and runs the
   main-only dry run before using the stable workflow.

   - Entra application (client) ID
   - Test Entra application (client) ID
   - Entra tenant (directory) ID
   - Test Entra tenant (directory) ID
   - Azure subscription ID
   - Test Azure subscription ID
   - Production Artifact Signing endpoint URL, account name and profile name
   - Test Artifact Signing endpoint URL, account name and profile name
   - The certificate subject organization (`O=`) exactly as issued
   - The identity-specific EKU beginning `1.3.6.1.4.1.311.97.`
   - The SHA-256 fingerprint of the Microsoft Identity Verification Root Certificate Authority 2020

   The expected Microsoft root is the DER certificate published at
   <https://www.microsoft.com/pkiops/certs/Microsoft%20Identity%20Verification%20Root%20Certificate%20Authority%202020.crt>.
   Its SHA-256 fingerprint is `5367F20C7ADE0E2BCA790915056D086B720C33C1FA2A2661ACF787E3292E1270`.

The owner pins the returned organization and EKU in `docs/release/signing-identities.json`, and adds the Microsoft root
certificate to `docs/release/windows-ca.pem`, in a separate reviewed pull request. That pin is deliberately absent
until the enrollment and the dry run produce the real values. The YubiKey fallback requires that reviewed pin change
and a new version's tag. Passing `windows_sig_ref` alone cannot override the Azure signer pin.

## The older way: from a candidate straight to Latest

It stays until a version has shipped the way above.

`TAG` is `vX.Y.Z`, on the exact commit of a published candidate.

1. **Prepare.** `docs/release/X.Y.Z-notes.md` was final in the candidate: a later edit would be another commit, and need
   another candidate. The file holds both wordings between markers, and publishing picks the right one
   (`stable_notes` in `release-publish.sh`). CI and Nightly are green on the commit. Run
   them on the candidate's tag: `gh workflow run ci.yml --ref <candidate tag>`, and the same for `nightly.yml`. The run
   a merge started is usually CI's small suite, which the gate does not count (`docs/ci.md`, "Main").
   If the commit is still the head of `main`, the schedule may start a run on it, and the gate then waits for that one, as
   the newest. A green scheduled run that skipped its suites, because the commit had already passed them, does not count:
   the gate judges the full run behind it.
2. **Tag** the candidate's commit with a signed, annotated tag and push it. `release.yml` builds, signs the macOS app,
   attests everything and publishes nothing.
3. **Sign Windows** on the machine that has the YubiKey, from a checkout of the tag. Agents ask for the PIN through a
   private prompt; it never goes into a chat, a log or a file that stays.

   ```sh
   R=dashpay/dashpay-desktop; VERSION=${TAG#v}; SHA=$(git rev-parse "$TAG^{commit}"); W=$(mktemp -d)
   RUN=$(gh run list -R "$R" --workflow release.yml --branch "$TAG" --event push --limit 1 --json databaseId --jq '.[0].databaseId')
   ci/release/fetch-unsigned.sh --tag "$TAG" --tag-sha "$SHA" --run-id "$RUN" --repo "$R" --unsigned-dir "$W/unsigned" --sigs-dir "$W/sigs"
   ci/release/sign-windows.sh --version "$VERSION" --unsigned-dir "$W/unsigned" --sigs-dir "$W/sigs" --out-dir "$W/out" \
     --pkcs11-module "$(brew --prefix yubico-piv-tool)/lib/libykcs11.dylib" \
     --pkcs11-cert "pkcs11:id=%01;object=X.509%20Certificate%20for%20PIV%20Authentication;type=cert" --pkcs11-key "pkcs11:id=%01;type=private" \
     --chain docs/release/windows-chain.pem --tsa http://timestamp.digicert.com
   WIN=$(ci/release/push-detached-sigs.sh --tag "$TAG" --sigs-dir "$W/sigs")
   ```

4. **Sign the release.** The agent that starts the run checks its tag, commit and gate output and gives the owner
   (`PastaPastaPasta`) the result with the run's address. Only the owner approves.

   ```sh
   gh workflow run release-sign-stable.yml -R "$R" --ref main -f tag="$TAG" -f release_run_id="$RUN" -f windows_sig_ref="$WIN"
   ```

   `-f expedite_reason="…"` lowers the 48 hours to 2. Use it only for a security fix, a broken stable release, or the
   first release.
5. **Rehearse, then publish**, with the `sigs_ref` that the last job printed:

   ```sh
   gh workflow run release-publish-signed.yml -R "$R" --ref "$TAG" -f tag="$TAG" -f release_run_id="$RUN" -f sigs_ref="$SIGS" -f dry_run=true
   gh workflow run release-publish-signed.yml -R "$R" --ref "$TAG" -f tag="$TAG" -f release_run_id="$RUN" -f sigs_ref="$SIGS"
   ```

6. **Verify the public files** ([`CHECKLIST.md`](CHECKLIST.md) section 7), on all three systems.

A bad release: [`CHECKLIST.md`](CHECKLIST.md) section 8.
