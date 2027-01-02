# Build DashPay Desktop

This page contains the developer build, test and compatibility notes that used to live in the repository README. The product overview is in [`README.md`](../README.md). Run shell commands from the repository root unless a command says otherwise.

## Build from source

Requirements: Rust 1.98.1 (`rust/rust-toolchain.toml`; rustup installs it), protoc 29+, libclang, Node 24 and
pnpm (the version in `apps/desktop/package.json`). On Linux the Tauri build needs the WebKitGTK development
packages ([`apps/desktop/README.md`](../apps/desktop/README.md), "Setup").

```sh
cd apps/desktop
pnpm install --frozen-lockfile
pnpm tauri dev                  # the app with hot reload, on the real engine
pnpm tauri build                # the release binary and the bundles for this OS
```

The bundles land in `rust/target/release/bundle/`. Release builds come from the `Release` workflow on a `v*`
tag (`.github/workflows/release.yml`, [`docs/ci.md`](ci.md)). For development, read
[`apps/desktop/README.md`](../apps/desktop/README.md) (renderer, tests, launch options, the self-test),
[`CLAUDE.md`](../CLAUDE.md), [`docs/design/DESIGN.md`](design/DESIGN.md) and
[`docs/design/ROADMAP.md`](design/ROADMAP.md).

## Layout

```
apps/desktop/             Tauri renderer: React 19 + TypeScript + Vite (apps/desktop/README.md)
rust/                     Cargo workspace (members = crates/*, bin/*)
  crates/dw-app           the Tauri 2 app: commands over dw-engine, event bridge, deep links
  crates/dw-engine        Engine: tokio runtime, per-network sessions over
                          PlatformWalletManager<SqlitePersister> + dash_sdk::Sdk
  crates/dw-vault         Passphrase vault (Argon2id) and OS secret store for the seed
  crates/dw-appdb         App database: labels, payment requests, address book
  crates/dw-uri, dw-units, dw-message, dw-compat   dash-qt-compatible pure libraries
                          (dw-compat: wallet.dat / dumpwallet / descriptor readers and writers)
  crates/dw-psbt          Dash Core PSBT subset (BIP174 v0): parse, analyze, sign, finalize
  crates/dw-console       local RPC console: dash-qt grammar, redaction, Core result shapes
  crates/dw-desktop       OS services (autostart, single instance, notifications, QR from images)
  crates/dw-coinjoin, dw-governance, dw-protx, dw-p2p   mixing, governance and masternodes over SPV
  crates/dw-hw, dw-bip70, dw-walletconnect, dw-explore   Trezor, payment requests, WalletConnect, Explore's directory
  crates/dw-fs            owner-only files and folders
  crates/dw-store-upgrade, dw-shielded-drain   what older releases wrote, moved to today's stores
  crates/dw-update-manifest   the stable update manifest and its signature
  crates/tauri-plugin-dw-device   the phones' native parts
  bin/dwcli               CLI over dw-engine (regtest L1/L2 driver)
docs/                     design, contracts, ADRs, research; docs/release holds the release notes
regtest/                  Dash Core regtest harness (docker compose, pytest, functional tests)
ci/, .github/workflows/   CI, the nightly run and the release workflow
```

## The engine from the command line

`dwcli` drives the engine without a UI. Rust tests for the whole workspace: `cd rust && cargo test --workspace`.

CLI:

```sh
cd rust
DW="cargo run -p dwcli -- --datadir /tmp/dw --network regtest --dapi http://127.0.0.1:2443 --peer 127.0.0.1:19899 --passphrase-file /tmp/dw-pass"
$DW init-vault                      # encrypted with the first line of --passphrase-file
$DW create
echo "<mnemonic>" | $DW import --birth-height 0
$DW sync --min-height 101           # SPV until the wallet has scanned height 101
$DW list
$DW send --to <address>:<duffs>
```

`dwcli --help` lists every command: history, receive, utxos, lock/unlock, book, sign and verify.
M2 added:

- wallet lifecycle and tools: `load-states`, `load`, `unload`, `watch-only` (from a BIP44 account
  xpub), `xpub`, `rescan`, `birth-height`, `abandon`, `resend`, `extras`, `export-csv`, `fees`,
  `summary` (coin-control estimate), `node-info`, `console` (one console line), `watch-events`;
- dash-qt compatibility: `inspect`, `import-dump`, `import-wallet-dat`, `import-key`,
  `export-core`, `core-compat`, `addresses`;
- backups: `backup`, `restore`, `backups`;
- PSBT: `psbt-create`, `psbt-analyze`, `psbt-sign`, `psbt-broadcast`.

### Import formats, backups and PSBT

The engine reads and writes dash-qt's files (contract: [`docs/contracts/m2-engine.md`](contracts/m2-engine.md) §2.6–2.8):

| What | Status |
|---|---|
| Recovery phrase, 12–24 words, BIP39 passphrase, Core-compatibility check | works |
| `wallet.dat`, SQLite descriptor wallet or legacy Berkeley DB, encrypted or not | works when the wallet holds its mnemonic or a 64-byte seed |
| `dumpwallet` file | HD wallet rebuilt from the phrase or 64-byte seed, checked against the header xprv; loose keys are counted, not imported |
| `listdescriptors true` JSON (with a phrase), raw 64-byte `hdseed` hex | works; a seed of 16 to 63 bytes, or an xprv without a phrase: `compat.unsupported_hd_material` |
| Watch-only wallet from a BIP44 account xpub | works; it cannot sign or send |
| Export for dash-qt | phrase + passphrase (`upgradetohd`), `wallet.dat` (SQLite descriptor wallet), `dumpwallet` file, `importdescriptors` JSON; written 0600, never over an existing file |
| Backup / restore | `.dwbackup` v1 ([`docs/contracts/dwbackup-v1.md`](contracts/dwbackup-v1.md)): one wallet, encrypted, network-bound |
| Automatic backups | when a wallet is added or a session opens with the data key; `<wallet id>.YYYY-MM-DD-HH-MM.dwbackup` (`-2` to `-99` after the minute for more of one minute), keeps 0–10, 10 by default (Settings ▸ Backups ▸ Automatic backups); none on a phone whose PIN, biometric or lock protects the wallet |
| PSBT | Create Unsigned (Pay ▸ Advanced, when paying an address), load (Tools ▸ PSBT) from a file (binary or base64, under 100 MiB) or the clipboard (base64), analyze, sign, broadcast, copy, save |

The phrase, `wallet.dat`, `dumpwallet`, `listdescriptors`, export and PSBT paths are checked
against dashd v24 in the regtest `restore` suite, watch-only in `l2-tools`; backups by
`rust/crates/dw-engine/tests/r2_compat_offline.rs`.

## Rust on a Linux host

The Rust workspace, `dwcli` and the regtest suites build and run on a plain Linux host. On
Ubuntu (checked on 26.04):

```sh
sudo apt install build-essential clang libclang-dev libssl-dev pkg-config cmake unzip curl
curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal   # rust-toolchain.toml installs 1.98.1
# protoc 29+: Ubuntu's protobuf-compiler is 3.21, too old. Use the release zip, as the Dockerfiles do
# (or `mise use -g protoc@32`):
curl -fsSLO https://github.com/protocolbuffers/protobuf/releases/download/v29.3/protoc-29.3-linux-x86_64.zip
sudo unzip -o protoc-29.3-linux-x86_64.zip -d /usr/local bin/protoc 'include/*'
cd rust && cargo test --workspace
```

Neither an engine data directory nor any directory above it may be group- or world-writable unless
it has the sticky bit (platform-wallet-storage refuses the database and names the directory; `/tmp`
at 1777 is fine). Under the umask 002 of Ubuntu and Fedora desktops a plain `mkdir` gives 0775, so the
app, dwcli and the tests never rely on the umask:

- The directories on the path to a database or secret are created 0700: the data root and any missing
  parents (a new `~/.local/share` too), the network directories, `backups/` (with storage's
  `backups/auto`), `avatars/`, `spv/` and the vault. The databases, the vault, backups and key exports are 0600
  (`app.sqlite` too), and so are the settings files and the open-session marker. What dash-spv writes
  inside `spv/` takes the umask's mode, behind the 0700 network directory.
- Files written outside the data root are created 0600 too: CSV exports (transactions, address book),
  saved PSBTs and the log-export zip. Saving over an existing file replaces it with a new 0600 one.
- What the app owns loses group and other access when it already has it (an older build created it with
  the umask's mode): the default data root, and the network
  directories, `backups/`, `backups/auto/`, `avatars/`, `spv/`, the vault directory and `app.sqlite` (the engine
  logs a warning). The settings files are replaced by 0600 ones on their next write. `avatars/` is a
  disposable cache: when it cannot be created (a stray file of that name), the engine logs a warning and
  disables avatars for the session instead of failing to open the network.
- Modes are changed through a descriptor, never by path: each directory is opened with
  `O_NOFOLLOW` relative to its parent (`rust/crates/dw-fs`; `O_PATH` on
  Linux, so a search-only parent such as a 0711 `/home` is fine), so a symlink swapped in after the
  check is not followed. A symlink in place of one of the app's directories is followed but nothing
  behind it changes, and nothing changes below a directory another user can write; both are logged.
  One of the app's directories that another user owns is an error naming it. Root and the owner of
  `/` (root inside a Flatpak or other user namespace) count as the user, as in the storage check.
- An existing `--datadir` or chosen directory, and every existing parent, keep their mode: they are
  the user's. If one is group-writable, opening the network fails and the storage error (on stderr)
  names it and the `chmod go-w` that fixes it.

## Regenerating README screenshots

The product screenshots in `docs/screenshots/readme/` come from the deterministic fixture build:

```sh
bash apps/desktop/scripts/readme-screenshots.sh
```

The script runs `apps/desktop/e2e/readme-screenshots.spec.ts` inside the pinned Playwright container
used by `apps/desktop/scripts/e2e-docker.sh` and optimizes the resulting PNGs when `pngquant` or
`oxipng` is installed.

## The earlier Swift apps

The first two UIs over the same engine, a SwiftUI macOS app and a SwiftCrossUI app, are retired (roadmap
U-08): the Tauri app replaced them, and they were never part of a release. Their sources, the vendored
SwiftCrossUI and their CI jobs are in the history before the commit that removed them
(`git log --diff-filter=D -- Package.swift`); their build, test and demo instructions are in the README's
history before the 0.1 rewrite (`git log -p -- README.md`).

## Parity

[`docs/parity.md`](parity.md) lists every dash-qt (QT-xxx) and iOS (IOS-xxx) checklist item with its
status, milestone and test reference.

## Checks

- Generated bindings are never hand-edited: the Tauri bindings (`apps/desktop/src/api/generated`) come from
  `cd rust && DW_UPDATE_BINDINGS=1 cargo test -p dw-app`, and CI fails when they are stale.
- GitHub Actions runs the Linux checks on pull requests and on `main`, and macOS, Windows and the regtest suites
  every night ([`docs/ci.md`](ci.md)).
