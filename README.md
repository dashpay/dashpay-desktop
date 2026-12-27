<p align="center">
  <img src="Resources/Icons/brand-dash-logo@3x.png" alt="Dash" width="167">
</p>

<h1 align="center">DashPay Desktop</h1>

<p align="center"><strong>The DashPay wallet for your desktop.</strong><br>
Send Dash, pay contacts by username, and manage your wallets on macOS, Windows and Linux.</p>

<p align="center">
  <a href="https://github.com/dashpay/dashpay-desktop/releases/latest"><img src="https://img.shields.io/github/v/release/dashpay/dashpay-desktop?display_name=tag&sort=semver&label=latest%20release" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-1677ff" alt="Platforms: macOS, Windows and Linux">
  <a href="https://github.com/dashpay/dashpay-desktop/releases"><img src="https://img.shields.io/github/downloads/dashpay/dashpay-desktop/total?label=downloads" alt="GitHub downloads"></a>
</p>

<p align="center">
  <img src="docs/screenshots/readme/home-dark.png" alt="DashPay Desktop Home in the dark theme showing Dash, Shielded and Platform balances, frequent contacts and recent activity" width="900">
</p>

DashPay Desktop brings the DashPay wallet from iOS and Android to the desktop. One recovery phrase holds your Dash wallet, your DashPay identity and contacts, your Shielded balance and your Platform addresses. On first run, the app asks which network to use (mainnet or testnet) before syncing anything. Dash Core (`dash-qt`) remains the power-user tool for running a node and advanced workflows; DashPay Desktop complements it with a wallet-first experience.

## Download

Get the installer for your operating system from the [latest release](https://github.com/dashpay/dashpay-desktop/releases/latest), or browse [all releases](https://github.com/dashpay/dashpay-desktop/releases) for release candidates.

<p>
  <a href="https://github.com/dashpay/dashpay-desktop/releases/latest"><img src="https://img.shields.io/badge/Download-macOS-111827?style=for-the-badge&logo=apple&logoColor=white" alt="Download for macOS"></a>
  <a href="https://github.com/dashpay/dashpay-desktop/releases/latest"><img src="https://img.shields.io/badge/Download-Windows-111827?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows"></a>
  <a href="https://github.com/dashpay/dashpay-desktop/releases/latest"><img src="https://img.shields.io/badge/Download-Linux%20AppImage-111827?style=for-the-badge&logo=linux&logoColor=white" alt="Download Linux AppImage"></a>
</p>

The release page also includes Linux `.deb` and Flatpak bundles when published. The AppImage and `.deb` need glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or later). On current 1.0 release candidates, the macOS app is signed with a Developer ID and notarized by Apple, while the Windows installer is not yet code-signed (Windows shows a first-run SmartScreen warning). See the [release notes](docs/release/1.0.0-notes.md#install) for per-OS install steps.

## Feature tour

### Home and balances

View your Dash wallet, Shielded balance and Platform balance together with sync status, fiat equivalents, frequent contacts and recent activity—in dark or light theme. Platform addresses are active on mainnet for receiving, adding from your Dash wallet, sending to Platform addresses and moving funds back to your Dash wallet.

<p><img src="docs/screenshots/readme/home-light.png" alt="Home and balances in the light theme" width="900"></p>

### Send

Send to a Dash address, a Platform address, a DashPay contact, a `dash:` payment link or a QR code read from an image or your screen. Review fees, InstantSend, change, coin control and multi-recipient payments before signing.

For a Trezor Model One or Model T, see [hardware wallet setup and limitations](docs/hardware-wallets.md). View your Trezor accounts while disconnected. To pay, review the payment in Send and approve it on your Trezor. You can also verify receive addresses and sign messages on the device.

<p><img src="docs/screenshots/readme/pay-dark.png" alt="Send screen in the dark theme" width="900"></p>

### DashPay contacts and usernames

Register a username, set your profile and avatar, top up or withdraw your identity balance, find contacts and pay people by name. Contact requests, notifications and payment history stay together.

<p><img src="docs/screenshots/readme/contacts-dark.png" alt="DashPay contacts and usernames in the dark theme" width="900"></p>

### Shielded

Move Dash between your Dash wallet and the Shielded pool—including Transfer Max across your Dash wallet and DashPay contact coins—receive privately with a shielded address and send shielded payments on mainnet and testnet. Moves between Shielded and Platform addresses work on mainnet and testnet. You can also pay for your DashPay username from Shielded, which keeps it apart from where your funds came from.

<p><img src="docs/screenshots/readme/shielded-dark.png" alt="Shielded receive address and QR code in the dark theme" width="900"></p>

### Swap

Buy Dash on mainnet through NEAR Intents, or sell it through NEAR Intents or Maya Protocol, in the built-in swap portal: pick the asset and network first, review a live quote and follow the order through settlement.

<p><img src="docs/screenshots/readme/swap-dark.png" alt="Swap flow with asset picker and live quote in the dark theme" width="900"></p>

### Gift cards

Spend Dash on gift cards through CTX and PiggyCards in a unified catalog that picks the best discount automatically and names the provider on every purchase step. Gift cards are experimental and off by default—enable each provider per network in **Settings → General → Gift cards** (PiggyCards is mainnet-only; CTX works on mainnet and testnet staging).

<p><img src="docs/screenshots/readme/gift-cards-dark.png" alt="Unified CTX and PiggyCards gift card catalog and quote in the dark theme" width="900"></p>

### CoinJoin

CoinJoin is off by default. Enable it in Settings → CoinJoin to mix Dash with live progress, round targets and amount controls, then spend mixed coins deliberately when you pay. (V24 denomination conversions remain on test networks only in 1.0.)

<p><img src="docs/screenshots/readme/coinjoin-dark.png" alt="CoinJoin mixing progress and controls in the dark theme" width="900"></p>

### Masternodes and governance

Track masternodes held by your wallet or watched by ProTx hash, inspect payouts and vote on governance proposals and contested usernames with your voting keys. Registration, key-change sends and shared-masternode sends remain on test networks only in 1.0.

<p><img src="docs/screenshots/readme/masternodes-dark.png" alt="Masternodes list and active node details in the dark theme" width="900"></p>

### Multiple wallets

Keep separate wallets in one app, switch between them from the toolbar and choose which wallets open at startup.

<p><img src="docs/screenshots/readme/multi-wallet-dark.png" alt="Toolbar wallet switcher with multiple wallets in the dark theme" width="900"></p>

## Security and backups

- **Recovery phrase:** Write down your 12- or 24-word recovery phrase, verify it during setup and keep a copy offline. The phrase restores your wallet, DashPay identity and balances, but it does not restore imported masternode keys or shared-masternode standby files.
- **Passphrase lock and auto-lock:** Protect the vault with a passphrase or your operating system's secret store where supported, and configure auto-lock plus the payment authorization spending limit in **Settings → Security**.
- **Quick unlock:** With a passphrase-protected wallet, turn on Touch ID on a supported Mac or Windows Hello on a supported PC in **Settings → Security → Unlocking**. Each device approval covers one payment, including fees. Set the spending limit to 0 to use quick unlock only for opening the wallet.
- **Encrypted backups:** Make an encrypted `.dwbackup` in **Settings → Backups** before upgrades. Automatic backups are on by default and keep the last 10 for each wallet; change how many to keep in **Settings → Backups → Automatic backups**. You can also import a Dash Core wallet here.
- **Dash Core export:** **Settings → Advanced → Export for Dash Core** writes an unencrypted file (`wallet.dat`, `dumpwallet`, or `importdescriptors` JSON) containing private keys.
- **Mainnet limitations:** See [Off on mainnet in 1.0](docs/release/1.0.0-notes.md#off-on-mainnet-in-10) for features available on test networks.
- **Verify downloads:** Every release file and `SHA256SUMS` carries a GitHub build attestation proving where and from what commit it was built (not that the code is safe). Verify both before installing:

```sh
gh attestation verify <downloaded-file> --repo dashpay/dashpay-desktop
gh attestation verify SHA256SUMS --repo dashpay/dashpay-desktop
sha256sum -c --ignore-missing SHA256SUMS      # Linux; on macOS: grep <file> SHA256SUMS | shasum -a 256 -c
```

Signed stable releases and signed candidates also include a detached PGP signature (`SHA256SUMS.asc`). Follow [`docs/release/verifying.md`](docs/release/verifying.md) and the release notes for full verification instructions.

## Dash Core and developer documentation

DashPay Desktop is the DashPay wallet on desktop, not a replacement for Dash Core (`dash-qt`). Keep Dash Core for running a node, operator tasks and other power-user workflows. DashPay Desktop includes the everyday desktop wallet tools most users need: coin control, PSBT, message signing, CSV export and Dash Core wallet import/export.

- [Build and test from source](docs/BUILDING.md)
- [DashPay product scope](docs/design/DASHPAY.md) · [Roadmap](docs/design/ROADMAP.md)
- [1.0 release notes](docs/release/1.0.0-notes.md)
- [Download verification guide](docs/release/verifying.md)

## License

DashPay Desktop is free software, released under the [MIT License](LICENSE).
