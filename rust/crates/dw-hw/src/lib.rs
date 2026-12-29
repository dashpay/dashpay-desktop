#![forbid(unsafe_code)]

use std::sync::{Mutex, TryLockError};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use dashcore::{Address, Network, PublicKey};
use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPubKey};

mod account;
mod proto;
#[cfg(test)]
mod tests;
mod transaction;
mod unlock;
mod wire;

use account::coin;
pub use account::{Account, AccountPath};
pub use unlock::{Interaction, Prompt, Reply};
use unlock::{Model, Unlock};
use wire::{Link, Usb, Wire};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("Connect a Trezor Model One or Model T and try again.")]
    Missing,
    #[error("Connect only one Trezor at a time.")]
    Multiple,
    #[error("Another hardware operation is in progress.")]
    Busy,
    #[error("Cannot open the Trezor. Close other wallet apps and check USB permissions.")]
    Usb,
    #[error("The Trezor disconnected or timed out. Reconnect it and try again.")]
    Transport,
    #[error("Check the firmware on your Trezor in Trezor Suite.")]
    Firmware,
    #[error("Dash requires a Trezor Model One or Model T.")]
    Model,
    #[error("Use Model One firmware 1.12.1–1.15.x or Model T firmware 2.9–2.13.")]
    Version,
    #[error("Finish backing up your Trezor on the device before connecting.")]
    Backup,
    #[error("Set safety checks to Strict on your Trezor.")]
    Safety,
    #[error("Dash requires universal firmware, not Bitcoin-only firmware.")]
    Universal,
    #[error("Finish setup or recovery in Trezor Suite, then close it and reconnect.")]
    NotReady,
    #[error("Incorrect PIN. Your Trezor increases the wait after each failed attempt.")]
    WrongPin,
    #[error(
        "The Trezor did not finish checking the PIN within the 15-minute session. Check the delay on the device."
    )]
    PinTimeout,
    #[error("The hidden wallet passphrases did not match. Nothing was sent.")]
    PassphraseMismatch,
    #[error("Check the PIN positions or hidden wallet passphrase and try again.")]
    InvalidInput,
    #[error("The Trezor declined the request. Check the device and Dash support.")]
    Refused,
    #[error("Trezor request cancelled.")]
    Cancelled,
    #[error("The Trezor response could not be verified.")]
    Protocol,
    #[error("The device account does not match. Check your Trezor and hidden wallet.")]
    Mismatch,
    #[error("Pairing expired. Reconnect your Trezor and confirm the account again.")]
    PairingExpired,
    #[error(
        "Only Dash and Dash Testnet, standard addresses and unsigned Core payments are supported."
    )]
    Unsupported,
    #[error("Enter a derivation path of 1 to 6 steps, such as m/44'/5'/0'.")]
    InvalidPath,
    #[error("The Trezor's strict safety checks refuse this derivation path.")]
    ForbiddenPath,
}

type Result<Value> = std::result::Result<Value, Error>;
const HARD: u32 = 1 << 31;

fn derive(account: &Account, path: &DerivationPath) -> Result<(Vec<u32>, PublicKey)> {
    let steps: &[ChildNumber] = path.as_ref();
    let Some(
        [
            ChildNumber::Normal {
                index: branch @ 0..=1,
            },
            ChildNumber::Normal { index },
        ],
    ) = steps.strip_prefix(account.path().steps())
    else {
        return Err(Error::Unsupported);
    };
    if *index >= HARD {
        return Err(Error::Unsupported);
    }
    let child = account
        .key()
        .derive_pub(&[steps[steps.len() - 2], steps[steps.len() - 1]])
        .map_err(|_| Error::Mismatch)?;
    let mut address_n = account.path().address_n();
    address_n.extend([*branch, *index]);
    Ok((address_n, PublicKey::new(child.public_key)))
}

fn initialize(
    device: &mut Wire<impl Link>,
    session: Option<&[u8]>,
    strict: bool,
) -> Result<(Model, proto::Features)> {
    let state: proto::Features = device.call(
        0,
        proto::Initialize {
            session_id: session.map(<[u8]>::to_vec),
        },
        17,
    )?;
    let model = Model::check(&state, session.is_some(), strict)?;
    let current = state.session_id.as_deref().ok_or(Error::Protocol)?;
    if current.len() != 32 || session.is_some_and(|expected| expected != current) {
        return Err(Error::Mismatch);
    }
    Ok((model, state))
}

fn read_account(
    device: &mut Wire<impl Link>,
    network: Network,
    path: &AccountPath,
    unlock: Option<&mut Unlock>,
) -> Result<Account> {
    let response = device.public_key(
        proto::GetPublicKey {
            address_n: path.address_n(),
            coin_name: coin(network)?.0.into(),
            ignore_xpub_magic: true,
        },
        unlock,
    )?;
    parse_account(&response.xpub, network, path)
}

fn parse_account(text: &str, network: Network, path: &AccountPath) -> Result<Account> {
    if text.len() > 112 {
        return Err(Error::Mismatch);
    }
    let mut bytes = dashcore::base58::decode_check(text).map_err(|_| Error::Mismatch)?;
    if network == Network::Mainnet && bytes.starts_with(&[0x02, 0xfe, 0x52, 0xcc]) {
        bytes[..4].copy_from_slice(&[0x04, 0x88, 0xb2, 0x1e]);
    }
    let key = ExtendedPubKey::decode_32(&bytes).map_err(|_| Error::Mismatch)?;
    if key.network != network {
        return Err(Error::Mismatch);
    }
    Account::new(path.clone(), key)
}

fn session<Value, Transport: Link>(
    link: Transport,
    network: Network,
    path: &AccountPath,
    expected: Option<&Account>,
    action: impl FnOnce(&mut Wire<Transport>, &Account) -> Result<Value>,
) -> Result<Value> {
    let mut device = Wire::new(link);
    let strict = path.is_standard(network);
    let (model, state) = initialize(&mut device, None, strict).inspect_err(|_| device.cancel())?;
    let result = (|| {
        let mut unlock = Unlock::new(model, &state, expected.is_none());
        let account = read_account(&mut device, network, path, Some(&mut unlock))?;
        let resume = |device: &mut Wire<Transport>| {
            let (current, features) = initialize(device, state.session_id.as_deref(), strict)?;
            if current != model
                || unlock.pin
                || (model == Model::One
                    && (features.passphrase_protection() != unlock.asked
                        || (state.passphrase_protection() && !unlock.asked)))
            {
                return Err(Error::Mismatch);
            }
            Ok(())
        };
        resume(&mut device)?;
        if expected.is_some_and(|stored| *stored != account) {
            return Err(Error::Mismatch);
        }
        let before = device.buttons;
        let value = action(&mut device, &account)?;
        if device.buttons == before {
            return Err(Error::Protocol);
        }
        resume(&mut device)?;
        if read_account(&mut device, network, path, None)? != account {
            return Err(Error::Mismatch);
        }
        Ok(value)
    })();
    if result.is_err() {
        device.cancel();
    }
    let cleanup = device.end_session();
    result.and_then(|value| cleanup.map(|()| value))
}

fn usb<'scope, Value>(
    network: Network,
    path: &AccountPath,
    expected: Option<&Account>,
    interaction: Interaction<'scope>,
    action: impl FnOnce(&mut Wire<Usb<'scope>>, &Account) -> Result<Value>,
) -> Result<Value> {
    static ACTIVE: Mutex<()> = Mutex::new(());
    let _guard = match ACTIVE.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(error)) => error.into_inner(),
        Err(TryLockError::WouldBlock) => return Err(Error::Busy),
    };
    coin(network)?;
    session(Usb::open(interaction)?, network, path, expected, action)
}

fn on_account<'scope, Value>(
    account: &Account,
    interaction: Interaction<'scope>,
    action: impl FnOnce(&mut Wire<Usb<'scope>>) -> Result<Value>,
) -> Result<Value> {
    usb(
        account.network(),
        account.path(),
        Some(account),
        interaction,
        |device, _| action(device),
    )
}

fn display(
    device: &mut Wire<impl Link>,
    account: &Account,
    path: &DerivationPath,
    pairing: bool,
) -> Result<Address> {
    let (address_n, public) = derive(account, path)?;
    let expected = Address::p2pkh(&public, account.network());
    if pairing {
        device.preview_address(expected.to_string())?;
    }
    let shown: proto::Address = device.call(
        29,
        proto::GetAddress {
            address_n,
            coin_name: coin(account.network())?.0.into(),
            show_display: true,
        },
        30,
    )?;
    if shown.address != expected.to_string() {
        return Err(Error::Mismatch);
    }
    Ok(expected)
}

fn pair_device(device: &mut Wire<impl Link>, account: &Account) -> Result<(Account, Address)> {
    let mut path = account.path().steps().to_vec();
    path.extend([ChildNumber::from(0); 2]);
    let address = display(device, account, &DerivationPath::from(path), true)?;
    Ok((account.clone(), address))
}

pub fn pair(
    network: Network,
    path: &AccountPath,
    interaction: Interaction<'_>,
) -> Result<(Account, Address)> {
    usb(network, path, None, interaction, pair_device)
}

pub fn verify_address(
    account: &Account,
    path: &DerivationPath,
    address: &Address,
    interaction: Interaction<'_>,
) -> Result<()> {
    on_account(account, interaction, |device| {
        if display(device, account, path, false)? != *address {
            return Err(Error::Mismatch);
        }
        Ok(())
    })
}

pub fn validate_message(text: &[u8]) -> Result<()> {
    if text.is_empty()
        || text.len() > 1024
        || !text
            .iter()
            .all(|byte| byte.is_ascii_graphic() || matches!(byte, b' ' | b'\n'))
    {
        return Err(Error::Unsupported);
    }
    Ok(())
}

fn message(
    device: &mut Wire<impl Link>,
    account: &Account,
    path: &DerivationPath,
    address: &Address,
    text: &[u8],
) -> Result<String> {
    let (address_n, public) = derive(account, path)?;
    if Address::p2pkh(&public, account.network()) != *address {
        return Err(Error::Mismatch);
    }
    let signed: proto::MessageSignature = device.call(
        38,
        proto::SignMessage {
            address_n,
            message: text.to_vec(),
            coin_name: coin(account.network())?.0.into(),
        },
        40,
    )?;
    if signed.address != address.to_string() || !matches!(signed.signature.first(), Some(31..=34)) {
        return Err(Error::Mismatch);
    }
    let signature = STANDARD.encode(signed.signature);
    dw_message::verify_message(&signed.address, &signature, text, account.network())
        .map_err(|_| Error::Protocol)?;
    Ok(signature)
}

pub fn sign_message(
    account: &Account,
    path: &DerivationPath,
    address: &Address,
    text: &[u8],
    interaction: Interaction<'_>,
) -> Result<String> {
    validate_message(text)?;
    on_account(account, interaction, |device| {
        message(device, account, path, address, text)
    })
}

pub use transaction::{sign, validate_payment, validate_shape};
