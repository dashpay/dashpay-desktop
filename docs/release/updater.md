# Updates (PK-03)

DashPay Desktop can update itself from a signed feed on this repository's GitHub Releases. It is off unless all three of
these allow it:

1. **The build.** Only release builds read a feed. On a pushed stable tag `vX.Y.Z` on `main` (`decide` job's
   `signed_stable`), `release.yml` passes `DW_ENABLE_UPDATER=1` to `ci/github/tauri-build.sh`, which merges
   `rust/crates/dw-app/tauri.updater.conf.json` (the stable update manifest URL) with `bundle.createUpdaterArtifacts:
   false`, so CI builds with zero private keys. The stable track trusts only the owner's release key and backup key,
   OpenPGP keys pinned into the build from `docs/release/` (the stable update manifest,
   [`STABLE-UPDATES.md`](STABLE-UPDATES.md)). CI holds the release key in `stable-signing`; the owner holds the
   backup. It has no minisign key: `plugins.updater.pubkey` in `tauri.conf.json` is empty, and `tauri-build.sh`
   refuses a stable build with any. A release candidate (`vX.Y.Z-rc.N`, and its rehearsal `vX.Y.Z-signcheck.N`) built
   by `release.yml` embeds the candidate feed and the stable manifest URL ([the release-candidate
   track](#the-release-candidate-track)). Every other build (main, pull requests, dry runs, dev, local) has no feed:
   no updater plugin at all, and Settings ▸ About says that this build does not update itself and links to the
   releases page.
2. **The install.** The Flatpak bundle has no update source and a .deb or .rpm installed from a file has no package
   repository, so the user installs the next one by hand from the releases page, which Settings links to. A macOS app
   run from the disk image or from a translocated path cannot replace itself: Settings asks the user to move it to
   Applications first. Any app under `/Volumes/` counts as the disk image, so one installed on a writable external
   drive is asked to move too; that is the conservative choice. The AppImage, the Windows installer (NSIS) and the
   macOS app in a writable folder update themselves.
3. **The user.** Settings ▸ About ▸ Updates has "Check for updates automatically", off by default, and a "Check for
   updates" button. Nothing is fetched until the user turns the setting on (which checks once then) or presses the
   button. On a release candidate it also has "Get release candidates", off by default. While the app runs, the
   automatic check comes a minute after launch, then once a day, or every 6 hours with "Get release candidates" on. The
   time counts from the last check, whoever asked for it.

When a check finds a new version, **Update available** appears above Settings in the sidebar. It opens the
Updates card without starting the download. After installation the shortcut changes to **Restart to update**
and opens the same card. With the sidebar collapsed, the icons show these labels on hover or keyboard focus.

The card shows the version and **Release notes**, which opens that release's page
(`…/releases/tag/vX.Y.Z` on this repository). It is downloaded, its signature checked and installed when the user
clicks **Download and install**, and the app restarts when the user clicks **Restart now**, through the normal quit
path: the engine locks and flushes the wallets first. Only the steps that close the engine wait while a payment is
being sent, a wallet mixes, a Dash Platform step runs or DashPay Desktop is still starting: Restart everywhere, and on
Windows Install. On macOS and Linux the download and install run alongside mixing.

On Windows the installer must replace the running app, so the one button is **Install and restart**; the engine is
shut down the same way before the installer starts. The busy check runs at the click and again once the download is
done, just before the engine closes. If something started meanwhile, the download is kept and the card says the
update is ready to install, with why it waits. If the installer then fails to start, DashPay Desktop shows its window
again (Tauri hid it, and removed the tray icon, before the installer ran) and asks for a restart, over every screen.

An AppImage is updated in place: the new release replaces the file at the same path and keeps its name, because
desktop entries, shortcuts and the link handler's entry point at that path. The app does this step itself, not the
updater plugin (`updates::appimage`): it verifies the package, writes it to a hidden file beside the app
(`.dashpay-desktop-update-….part`) with the app's permissions, syncs it, and renames it over the app. If the app is
killed, the power fails, the disk is full or the folder can't be written to, the old app stays as it was. An update
removes partial files more than a day old, and refuses to replace a file that is no AppImage. The version that is installed does the replacing, so this protects updates from 1.0.3
on. Its restart starts the new file with the
AppImage runtime's variables (`APPIMAGE`, `APPDIR`, `OWD`, `ARGV0`) and every entry on the old image's mount (the
bundle's hooks add them to `LD_LIBRARY_PATH`, `XDG_DATA_DIRS`, `PATH` and others) removed, in the directory the app
was started from, and without inheriting any descriptor (the runtime passes the app the pipe its mount lives by; the app marks it
close-on-exec at start, so a browser it opens does not hold the mount either), so
the old image is unmounted once the old process ends (`shell::appimage::restart`). The update
that installs this version still restarts the old way: its restart is the previous version's.

What is checked (`rust/crates/dw-app/src/updates.rs`):

- For a stable release, on either track, the manifest's OpenPGP signature against the two keys built into the app,
  then each download's size and SHA-256 against the manifest ([`STABLE-UPDATES.md`](STABLE-UPDATES.md) lists every
  refusal).
- For a release from the candidate feed, each artifact's minisign signature against the pinned candidate key. The
  signature names the version it was signed for (`requireSignedVersion`). A feed that pairs a newer version number
  with an older signed build is refused, and so is a signature that names no version.
- From the stable manifest only a stable version newer than the running one is offered; from the candidate feed
  only a release candidate `X.Y.Z-rc.N` newer than the running one, never a stable version: the candidate key is
  CI's, so it must not be able to mint what looks like a stable release (#1929, L1). Any other pre-release, a version
  with build metadata, or an older or equal version is not offered, and nothing can downgrade the app.
- Every package must come from its own release on this repository,
  `https://github.com/dashpay/dashpay-desktop/releases/download/v<version>/<file>`. For a stable release the
  signed manifest names that URL; the candidate feed's URLs are not signed, so a check that names
  any other host, tag or path fails (`app.update_check`). A candidate download that announces or sends more than
  512 MiB (`MAX_DOWNLOAD`, about four times the largest bundle) is given up (`app.update_download`): the package is
  held in memory until it is verified. A stable download stops at the manifest's signed size. The running version is the version `release.yml` stamped
  into the build (`1.0.0-rc.6`) when it has the app's `X.Y.Z`: a candidate's bundles all say `X.Y.Z`, so comparing
  with the bundle's version would never offer it the next candidate, nor `X.Y.Z` itself.
- The stable feed is `https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json`
  and its `.asc`. GitHub's "latest" is the newest full release, never a pre-release. The owner signs both with the
  other detached signatures (`scripts/sign-stable-release.sh`), and the release is published with them: releases are
  immutable, so nothing is added later. No stable release carries `latest.json`: `sign-checksums.sh`,
  `release-attach.sh` and `release-publish.sh` refuse one. When the manifest answers 404 (a Latest release without
  one), the app says that no update information is published. Any other failed answer (a 403, a 5xx,
  a proxy's refusal) says that the update server could not be reached. The plugin reports both the same way, so the
  app asks the feed URL once more for its status in that case only.
- On the release-candidate track one check reads both feeds at once, and the newer of what they offer is shown: a
  stable release `X.Y.Z` once it replaces its candidates, a candidate of a later version otherwise. A feed that fails
  or stalls does not hide the other's offer. When neither offers anything and one failed, the check fails: it does not
  say "up to date". A candidate's signature is checked at download, so whoever can write the `update-feed` branch can
  put a made-up newer candidate, which never installs, in front of the stable offer; with "Get release candidates" off
  the stable release is offered again.
- The check gives up after 30 s and a download after 60 s without data, so a stalled connection never blocks the
  next check.
- The request carries no wallet data and no identifier: it is the static URL, the updater's user agent and an
  `Accept` header. The status request after a failed check is the same URL with neither header. GitHub sees the IP
  address and the time.

## The stable track

- **The stable key is held apart from every other key.** `release-sign-stable.yml` signs the stable update manifest in the
  `stable-signing` environment, before the release is published ([`STABLE-SIGNING.md`](STABLE-SIGNING.md)). The owner's
  key, never in CI, is the backup.
- The old stable minisign key `ED322B963B527B21` (and the dead `7A4629E8E5438F3C`) is retired: it was once a GitHub
  secret. 0.3.0 and older read `latest.json` with it; no stable release carries `latest.json` again, so those copies
  are never offered an update and their users install 1.0 by hand. `verify-minisign.py` still refuses both keys.
- A signed stable release has 12 assets: the five bundles, the two SBOMs, the notarized
  `dashpay-desktop-X.Y.Z-macos-universal.app.tar.gz` (in `SHA256SUMS`), `SHA256SUMS`, `SHA256SUMS.asc`,
  `stable-update.json` and `stable-update.json.asc`. A manifest is valid for up to 366 days; a new one comes with a new
  release.
- Final stable tags (`vX.Y.Z`) fail closed automatically: `release.yml` holds back unsigned binaries and
  `release-publish.sh` refuses any final `vX.Y.Z` release missing verified attached signatures (`SHA256SUMS.asc`, the
  app archive, the stable update manifest, and `signed-manifest.json` with all 12 hashes and pinned identities) unless `DW_ALLOW_UNSIGNED_STABLE=1`
  is explicitly set, and then the release is never Latest. Release candidates (`vX.Y.Z-rc.N`) never touch the stable
  track; their own feed is signed by a different key, below.

## The release-candidate track

Testers can follow the release candidates from inside the app. The track has its own feed and its own key, so
nothing signed for a candidate can reach a copy that did not ask for candidates, and the
stable key is reachable only from `main`, after an approval.

- **The key.** A minisign key pair of its own, key ID `204CD5E2247145F9`. Its public key is pinned in
  `rust/crates/dw-app/dashpay-desktop-rc-updater.pub`; it is neither retired key (`ED322B963B527B21`,
  `7A4629E8E5438F3C`). `tauri-build.sh`, `sign-rc-feed.sh` and `release-publish.sh` each refuse a pinned candidate key
  that is retired, or that equals a minisign key put back in `tauri.conf.json` (`verify-minisign.py
  --distinct-from-tauri`), and the app reads no feed at all while `tauri.conf.json` has one. The private key and its password
  are the `release-signing` environment's secrets `DASHPAY_DESKTOP_RC_UPDATER_KEY` and
  `DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD`, and nowhere else. It replaced key `62E35E5FD661FA21` in rc.64, a copy of which
  was kept outside GitHub. That key's last signature is the former feed's offer of rc.64.
- **The build.** On a candidate tag whose macOS dmg CI signs (`decide`'s `rc_feed`), `release.yml` passes
  `DW_RC_UPDATER=1` to `tauri-build.sh`, which merges `rust/crates/dw-app/tauri.candidate.conf.json`: the candidate
  feed and the stable manifest URL as the endpoints, with no private key in the build. The app sees from the candidate
  endpoint that it is a candidate. It verifies whatever the candidate feed serves with the pinned candidate key only,
  and a stable release with the two stable keys only.
  `gh variable set DW_RC_UPDATER --body 0 --repo dashpay/dashpay-desktop` turns this off: candidates are
  built without a feed again.
- **The choice.** A candidate's Settings ▸ About ▸ Updates has "Get release candidates", off by default and saved in
  the UI settings (`updateChannel`, `stable` unless set). While it is off, checks read the stable manifest alone, and
  the candidate is offered the first stable release newer than itself. Turned on, checks read the candidate feed too.
  Turned off again, a found update is dropped and nothing older is offered: the copy stays on its candidate until a
  newer stable release is out. Once a candidate updates to a stable release it is a stable build, which has no
  candidate track: to test candidates again, install one by hand. A stable build ignores the choice: it reads only the
  stable manifest, with only the two stable keys. The card doesn't let the choice change while an update downloads or
  installs; dw-app installs only an update found on the track that is chosen at the click.
- **The feed.** `https://raw.githubusercontent.com/dashpay/dashpay-desktop/update-feed/candidate/latest.json`
  (`CANDIDATE_FEED_URL` in `updates.rs`): a file on the branch `update-feed`, which holds nothing else. It is not a
  release asset, so published releases can be immutable (#1950), and the stable feed (`/releases/latest/`) can never
  serve it. The branch is made once by hand; publishing fails while it is missing. Candidates up to rc.63 read the
  former feed, `latest.json` of the prerelease `dashpay-desktop-rc-feed`. It stays at rc.64 for good, whose build reads
  the new one, so those copies move over by updating to rc.64. Its `latest.json` names the newest candidate,
  and its URLs are that candidate's own release assets: the AppImage, the NSIS installer and the notarized macOS
  app archive (`dashpay-desktop-X.Y.Z-rc.N-macos-universal.app.tar.gz`, packed by `ci/release/pack-notarized-app.sh`
  from the signed, stapled dmg). The Flatpak and the .deb don't update themselves on any track.
- **The signing job.** `release.yml`'s `dashpay-desktop-rc-feed` job, in the `release-signing` environment, builds
  nothing and installs nothing, like `macos-sign`: it downloads the Linux and Windows `dist` artifacts and the
  notarized app archive, and `ci/release/sign-rc-feed.sh` signs each with the candidate key (Python 3 standard
  library only, `ci/release/minisign-sign.py`; each signature names the version, `requireSignedVersion`), writes
  `latest.json` and verifies it against the pinned public key. The key is in the environment of that one step only.
- **Publishing.** `release-publish.sh` verifies the feed again against the pinned candidate key and the candidate's
  exact asset URLs, adds `latest.json` and the app archive to the candidate's release (10 desktop assets; with the phone test builds, which
  the feed does not name, up to 13: [`MOBILE-CANDIDATES.md`](MOBILE-CANDIDATES.md)), then writes
  the branch's `candidate/latest.json`: only when its version is newer than the one there, so a re-run of
  an older tag never moves the track back. A re-run over a candidate release that is already complete re-signs
  rebuilt files, so the feed then takes that release's own `latest.json`, whose signatures match the files it
  kept. Candidates with a feed publish one at a time (one concurrency group; GitHub cancels a pending one when a third
  arrives, and that tag's run is then re-run by hand). The write names the file version it replaces, so a feed that changed meanwhile is refused. A candidate signed on the detached path (`DW_SIGN_RC=1`), a signed dispatch and a rehearsal publish
  no feed; a rehearsal still signs with the candidate key, and no copy is ever offered a `-signcheck.N` version.
- **Candidates up to 1.0.1-rc.2** have no stable manifest URL and never offer a stable release. On a copy with
  the candidate feed, with "Get release candidates" off, the Updates card explains this and links to the
  [releases page](https://github.com/dashpay/dashpay-desktop/releases/latest). With it on, "up to date" only means
  the candidate feed has no newer candidate. You can install a stable release by hand once one newer than your
  candidate is out. You can also update to 1.0.1-rc.3 or later first. Those candidates can offer a newer stable
  release with "Get release candidates" on or off.

## Trying it locally

No build makes minisign updater artifacts any more: `tauri-build.sh` refuses `TAURI_SIGNING_PRIVATE_KEY`. To try the
stable manifest flow end to end with throwaway keys, run `scripts/sign-stable-release-test.sh`. Without
`DW_ENABLE_UPDATER=1`, `pnpm tauri build` builds as before, and Settings ▸ About says this build does not update itself.
