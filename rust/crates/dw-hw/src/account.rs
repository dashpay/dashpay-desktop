use std::fmt;
use std::str::FromStr;

use dashcore::Network;
use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPubKey};

use crate::{Error, HARD, Result};

/// A device takes paths of up to eight steps, and an address adds two to its
/// account's.
const MAX_STEPS: usize = 6;

/// The highest account a device opens with its safety checks set to Strict.
const MAX_STRICT_ACCOUNT: u32 = 100;

/// Where an account is on the device, such as `m/44'/5'/0'`: its addresses
/// are at `<path>/0/<n>` and its change at `<path>/1/<n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPath(Vec<ChildNumber>);

pub(crate) fn coin(network: Network) -> Result<(&'static str, u32)> {
    match network {
        Network::Mainnet => Ok(("Dash", 5)),
        Network::Testnet => Ok(("Dash Testnet", 1)),
        _ => Err(Error::Unsupported),
    }
}

impl AccountPath {
    /// The first Dash account of `network`, Trezor Suite's "Dash #1".
    pub fn first(network: Network) -> Result<Self> {
        let (_, coin) = coin(network)?;
        Ok(Self(
            [44, coin, 0]
                .map(|index| ChildNumber::Hardened { index })
                .to_vec(),
        ))
    }

    /// Whether this is an account a device opens with strict safety checks.
    /// Any other is one it opens only after a warning, with them set to
    /// prompt.
    pub fn is_standard(&self, network: Network) -> bool {
        let Ok(first) = Self::first(network) else {
            return false;
        };
        self.0.len() == 3
            && self.0[..2] == first.0[..2]
            && matches!(self.0[2], ChildNumber::Hardened { index } if index <= MAX_STRICT_ACCOUNT)
    }

    /// `path` of a wallet that keeps this account as its first one, as the
    /// device knows it. A path of no address of that account stays as it is.
    pub fn on_device(&self, path: DerivationPath, network: Network) -> DerivationPath {
        let steps: &[ChildNumber] = path.as_ref();
        match Self::first(network) {
            Ok(first) if steps.len() == 5 && steps[..3] == first.0[..] => {
                [&self.0[..], &steps[3..]].concat().into()
            }
            _ => path,
        }
    }

    pub(crate) fn steps(&self) -> &[ChildNumber] {
        &self.0
    }

    pub(crate) fn address_n(&self) -> Vec<u32> {
        self.0.iter().map(|step| u32::from(*step)).collect()
    }
}

impl FromStr for AccountPath {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let steps = text.strip_prefix("m/").ok_or(Error::InvalidPath)?;
        let steps = steps
            .split('/')
            .take(MAX_STEPS + 1)
            .map(|step| {
                let digits = step.strip_suffix('\'');
                let index = digits.unwrap_or(step);
                if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(Error::InvalidPath);
                }
                let index: u32 = index.parse().map_err(|_| Error::InvalidPath)?;
                if index >= HARD {
                    return Err(Error::InvalidPath);
                }
                Ok(if digits.is_some() {
                    ChildNumber::Hardened { index }
                } else {
                    ChildNumber::Normal { index }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if steps.len() > MAX_STEPS {
            return Err(Error::InvalidPath);
        }
        Ok(Self(steps))
    }
}

impl fmt::Display for AccountPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("m")?;
        for step in &self.0 {
            match step {
                ChildNumber::Hardened { index } => write!(f, "/{index}'")?,
                other => write!(f, "/{}", u32::from(*other))?,
            }
        }
        Ok(())
    }
}

/// An account of a device: its public key and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    path: AccountPath,
    key: ExtendedPubKey,
}

impl Account {
    /// `Mismatch` for a key that is not one of `path`'s depth and last step.
    pub fn new(path: AccountPath, key: ExtendedPubKey) -> Result<Self> {
        coin(key.network)?;
        if usize::from(key.depth) != path.0.len() || Some(&key.child_number) != path.0.last() {
            return Err(Error::Mismatch);
        }
        Ok(Self { path, key })
    }

    pub fn path(&self) -> &AccountPath {
        &self.path
    }

    pub fn key(&self) -> &ExtendedPubKey {
        &self.key
    }

    pub fn network(&self) -> Network {
        self.key.network
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_back_as_written_and_nothing_else_parses() {
        for text in [
            "m/44'/5'/0'",
            "m/44'/5'/2147483647'",
            "m/0'",
            "m/0",
            "m/1'/2/3'/4/5'/6",
        ] {
            assert_eq!(text.parse::<AccountPath>().unwrap().to_string(), text);
        }
        for text in [
            "",
            "m",
            "m/",
            "44'/5'/0'",
            "M/44'",
            "m//0'",
            "m/44'/5'/0'/",
            "m/44''",
            "m/'",
            "m/+1",
            "m/-1",
            "m/ 1",
            "m/0x1",
            "m/2147483648",
            "m/99999999999'",
            "m/1/2/3/4/5/6/7",
            "m/1/2/3/4/5/6/7/8",
        ] {
            assert_eq!(
                text.parse::<AccountPath>(),
                Err(Error::InvalidPath),
                "{text}"
            );
        }
    }

    #[test]
    fn standard_accounts_are_the_networks_own_first_hundred_and_one() {
        let standard =
            |text: &str, network| text.parse::<AccountPath>().unwrap().is_standard(network);
        for text in ["m/44'/5'/0'", "m/44'/5'/100'"] {
            assert!(standard(text, Network::Mainnet), "{text}");
            assert!(!standard(text, Network::Testnet), "{text}");
            assert!(!standard(text, Network::Regtest), "{text}");
        }
        assert!(standard("m/44'/1'/7'", Network::Testnet));
        for text in [
            "m/44'/5'/101'",
            "m/44'/5'/0",
            "m/44'/5'",
            "m/44'/5'/0'/0",
            "m/0'",
            "m/49'/5'/0'",
        ] {
            assert!(!standard(text, Network::Mainnet), "{text}");
        }
    }

    #[test]
    fn only_addresses_of_the_wallets_account_move_to_the_devices() {
        let device: AccountPath = "m/44'/5'/3'/7".parse().unwrap();
        let moved = |text: &str| {
            let path: DerivationPath = text.parse().unwrap();
            device.on_device(path, Network::Mainnet).to_string()
        };
        assert_eq!(
            moved("m/44'/5'/0'/1/9").trim_start_matches("m/"),
            "44'/5'/3'/7/1/9"
        );
        for text in [
            "m/44'/5'/1'/1/9",
            "m/44'/1'/0'/1/9",
            "m/44'/5'/0'/1",
            "m/9'/5'/0'/0/0",
        ] {
            assert_eq!(
                moved(text).trim_start_matches("m/"),
                text.trim_start_matches("m/")
            );
        }
    }
}
