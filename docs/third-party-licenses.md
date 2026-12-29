# Third-party licenses

Every desktop bundle ships `THIRD-PARTY-LICENSES.txt`: each third-party component's name, version, license, source and
license texts. Settings ▸ About ▸ Third-party licenses shows the same text (on a phone, About ▸ Licenses).

The notice is generated in development and committed, so a release build downloads nothing for it:

| File (in `apps/desktop/licenses`) | What it is |
|---|---|
| `THIRD-PARTY-LICENSES.txt` | the notice; never edit it by hand |
| `index.json` | what the notice was made from: crates and npm packages (shipped or not), the release tools' pins, and the package behind each library the Linux bundles carry |
| `upstream/` | license texts of crates and packages that ship none of their own (or not all of them), and `added.json`, which names them |

## What it covers

Part 1, the app itself:

- the Inter typeface, the icons, and the projects whose code this app's own is ported from;
- the npm packages in the renderer (`dependencies` and all they bring), and the helpers Vite and Rolldown add;
- every crate cargo compiles for `dw-app`, git dependencies and build dependencies included, on Linux, Windows, macOS,
  Android and iOS;
- the Rust standard library, from the toolchain's own notice.

Part 2, what single packages add: WebKitGTK, the Ubuntu 22.04 libraries, the runtime and the start scripts of the
AppImage; Tauri's GStreamer plugin in the .deb; the Flatpak's tray icon libraries; and NSIS in the Windows installer.

It does not cover the Android app's Gradle libraries, the logos of payment providers and coins (their owners'
trademarks), or the runtimes the bundles use but do not carry: WebView2, and the Flatpak's GNOME runtime.

## Updating it

A change to `rust/Cargo.lock` or `apps/desktop/pnpm-lock.yaml` needs part 1 again:

```sh
cd apps/desktop
pnpm install --frozen-lockfile
pnpm run licenses    # needs cargo and the toolchain of rust-toolchain.toml
git add licenses
```

It stops when a component has no license file. Add its text (from its repository) under `licenses/upstream` and name it
in `added.json`.

A new WebKitGTK, AppImage runtime, Tauri CLI, NSIS or Flathub shared-modules pin, or a library the AppImage did not
carry before, needs part 2 as well. Take the Linux bundles of a recent release, or of a `release.yml` dispatch:

```sh
python3 -I scripts/licenses-packages.py X.AppImage X.deb /tmp/packages.json   # needs Docker, cargo and the network
node scripts/licenses.mjs --packages /tmp/packages.json
```

## Checks

| Check | Where | Fails when |
|---|---|---|
| `pnpm licenses:check` | every `pnpm build`, so every release build and CI's renderer job | the lockfiles hold a crate or package the index does not know (or no longer hold one), a pin moved, or the notice was edited; reads only the checkout |
| `dw-licensed-modules` (`vite.config.ts`) | every production build | the bundle holds an npm package the notice does not cover |
| `licenses.mjs --check-cargo` | CI, Rust lint | cargo compiles another set of crates for `dw-app`; the answer is the same on every machine |
| `ci/github/third-party-licenses.py` | release builds: `release-stage.sh` (.deb, AppImage), `release-build-facts.sh` (the app out of the .dmg, the installed Windows app), `flatpak-bundle.sh` | a bundle ships no notice or another one, or a Linux bundle carries a library the notice does not name (a warning in a final version, X.Y.Z) |

A stable release is the exact commit of a published candidate, so a library that the runner's image gained since that
candidate only warns: the build log names it, and the next release's notice must cover it.
