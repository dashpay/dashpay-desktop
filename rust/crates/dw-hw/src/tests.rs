use super::*;
use std::net::UdpSocket;
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub(crate) const ACCOUNT: &str = "tpubDDKn3FtHc74CaRrRbi1WFdJNaaenZkDWqq9NsEhcafnDZ4VuKeuLG2aKHm5SuwuLgAhRkkfHqcCxpnVNSrs5kJYZXwa6Ud431VnevzzzK3U";

pub(crate) fn account() -> Account {
    Account::new(
        AccountPath::first(Network::Testnet).unwrap(),
        ACCOUNT.parse().unwrap(),
    )
    .unwrap()
}

/// The emulator tests share one device.
static DEVICE: Mutex<()> = Mutex::new(());

pub(crate) struct Emulator {
    channel: UdpSocket,
    reject_on: Option<Model>,
    cancel_at: Option<Prompt>,
    hidden_prompt: Option<Prompt>,
}

impl Emulator {
    pub fn new(approve: bool) -> Self {
        let mut link = Self::at_port(Self::port());
        if !approve {
            let mut probe = Wire::new(Self::at_port(Self::port()));
            let features: proto::Features = probe.call(55, proto::Empty {}, 17).unwrap();
            link.reject_on = Some(Model::check(&features, false, true).unwrap());
        }
        link
    }

    fn port() -> u16 {
        std::env::var("DW_TREZOR_EMULATOR_PORT")
            .map(|port| port.parse().unwrap())
            .unwrap_or(24524)
    }

    fn at_port(port: u16) -> Self {
        let channel = UdpSocket::bind("127.0.0.1:0").unwrap();
        channel.connect(("127.0.0.1", port)).unwrap();
        Self {
            channel,
            reject_on: None,
            cancel_at: None,
            hidden_prompt: None,
        }
    }
}

impl Link for Emulator {
    fn cancelled(&self) -> bool {
        false
    }

    fn begin_cleanup(&mut self) {}

    fn prompt(&mut self, prompt: Prompt, _: Instant) -> Result<Reply> {
        if Some(&prompt) == self.cancel_at.as_ref() {
            return Err(Error::Cancelled);
        }
        let answer = match prompt {
            Prompt::PairAddress(_) => String::new(),
            Prompt::Pin => {
                #[derive(Clone, PartialEq, prost::Message)]
                struct DebugState {
                    #[prost(string, required, tag = "3")]
                    matrix: String,
                }
                let mut debug = Wire::new(Self::at_port(Self::port() + 1));
                let state: DebugState = debug.call(101, proto::Empty {}, 102)?;
                "1234"
                    .chars()
                    .map(|digit| char::from(b'1' + state.matrix.find(digit).unwrap() as u8))
                    .collect()
            }
            _ if self.hidden_prompt.is_some() => {
                assert_eq!(Some(&prompt), self.hidden_prompt.as_ref());
                "fixture".to_owned()
            }
            _ => String::new(),
        };
        let confirmation = (prompt == Prompt::PairPassphrase && self.hidden_prompt.is_some())
            .then(|| Zeroizing::new(answer.clone()));
        Ok(Reply {
            answer: Zeroizing::new(answer),
            confirmation,
        })
    }

    fn send(&mut self, packet: &[u8; 64], _: Duration) -> Result<()> {
        self.channel.send(packet).unwrap();
        if &packet[..5] == b"?##\x00\x1b" {
            let debug = UdpSocket::bind("127.0.0.1:0").unwrap();
            std::thread::sleep(Duration::from_millis(150));
            let mut decision = [0; 64];
            decision[..10].copy_from_slice(b"?##\x00\x64\x00\x00\x00\x02\x08");
            decision[10] = self.reject_on.is_none().into();
            let destination = ("127.0.0.1", Self::port() + 1);
            debug.send_to(&decision, destination).unwrap();
            // Only Model T asks for confirmation after rejecting a message.
            if self.reject_on == Some(Model::Touch) {
                std::thread::sleep(Duration::from_millis(250));
                decision[10] = 1;
                debug.send_to(&decision, destination).unwrap();
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<[u8; 64]> {
        self.channel
            .set_read_timeout(Some(timeout.min(Duration::from_secs(4))))
            .unwrap();
        let mut packet = [0; 64];
        match self.channel.recv(&mut packet) {
            Ok(64) => Ok(packet),
            _ => Err(Error::Transport),
        }
    }
}

#[test]
#[ignore = "requires a local T1B1 or T2T1 emulator with the all x12 test mnemonic"]
fn emulator() {
    let _device = DEVICE.lock().unwrap_or_else(PoisonError::into_inner);
    let first = AccountPath::first(Network::Testnet).unwrap();
    if std::env::var_os("DW_TREZOR_LOCKED_ONE").is_some() {
        for prompt in [Prompt::Pin, Prompt::PairPassphrase] {
            let mut link = Emulator::new(true);
            link.cancel_at = Some(prompt);
            assert_eq!(
                session(link, Network::Testnet, &first, None, pair_device),
                Err(Error::Cancelled)
            );
        }
        let mut hidden = Emulator::new(true);
        hidden.hidden_prompt = Some(Prompt::PairPassphrase);
        let (hidden_key, hidden_address) =
            session(hidden, Network::Testnet, &first, None, pair_device).unwrap();
        assert_ne!(hidden_key.key().to_string(), ACCOUNT);
        let mut reopen = Emulator::new(true);
        reopen.hidden_prompt = Some(Prompt::Passphrase);
        let path = DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
        session(
            reopen,
            Network::Testnet,
            &first,
            Some(&hidden_key),
            |device, key| {
                message(
                    device,
                    key,
                    &path,
                    &hidden_address,
                    b"Hidden wallet fixture",
                )
            },
        )
        .unwrap();
        assert_eq!(
            session(
                Emulator::new(true),
                Network::Testnet,
                &first,
                Some(&hidden_key),
                pair_device
            ),
            Err(Error::Mismatch)
        );
    }
    let main = AccountPath::first(Network::Mainnet).unwrap();
    let (main_key, main_address) = session(
        Emulator::new(true),
        Network::Mainnet,
        &main,
        None,
        pair_device,
    )
    .unwrap();
    let main_path = DerivationPath::from_str("m/44'/5'/0'/0/0").unwrap();
    session(
        Emulator::new(true),
        Network::Mainnet,
        &main,
        Some(&main_key),
        |device, key| message(device, key, &main_path, &main_address, b"Dash fixture"),
    )
    .unwrap();
    let network = Network::Testnet;
    let (key, address) = session(Emulator::new(true), network, &first, None, pair_device).unwrap();
    assert_eq!(key, account());
    let path = DerivationPath::from_str("m/44'/1'/0'/0/0").unwrap();
    let next = DerivationPath::from_str("m/44'/1'/0'/0/1").unwrap();
    let shown = session(
        Emulator::new(true),
        network,
        &first,
        Some(&key),
        |device, key| display(device, key, &next, false),
    )
    .unwrap();
    assert_ne!(shown, address);
    session(
        Emulator::new(true),
        network,
        &first,
        Some(&key),
        |device, key| message(device, key, &path, &address, b"Dash fixture"),
    )
    .unwrap();
    assert_eq!(
        session(
            Emulator::new(false),
            network,
            &first,
            Some(&key),
            |device, key| { message(device, key, &path, &address, b"Reject this message") }
        ),
        Err(Error::Cancelled)
    );
    let wrong = Account::new(
        "m/44'/1'/0'/0".parse().unwrap(),
        key.key().derive_pub(&[ChildNumber::from(0)]).unwrap(),
    )
    .unwrap();
    assert_eq!(
        session(
            Emulator::new(true),
            network,
            &first,
            Some(&wrong),
            pair_device
        ),
        Err(Error::Mismatch)
    );
    transaction::tests::emulator_payment(&key);
}

#[test]
fn message_display_limits() {
    assert_eq!(validate_message(b"Dash fixture\nLine 2"), Ok(()));
    assert_eq!(validate_message(&[b'a'; 1024]), Ok(()));
    for text in [b"".as_slice(), &[b'a'; 1025], b"a\0b", b"\x7f", b"\xff"] {
        assert_eq!(validate_message(text), Err(Error::Unsupported));
    }
}

#[test]
fn account_scope() {
    let drkp = "drkpS19nGNyoAxn6yWnv98rRYwdr3EUnXB1m7KETGH4P1Dts6M3YMPxL9kuCzGrnCyKcsFipEVnUH2Sx1LGhURnJUh4QbSZWsxMXVNj1sQBX4DB";
    let first = |network| AccountPath::first(network).unwrap();
    let read = |text, network| parse_account(text, network, &first(network));
    let main = read(drkp, Network::Mainnet).unwrap();
    let (_, public) = derive(&main, &"m/44'/5'/0'/0/0".parse().unwrap()).unwrap();
    assert_eq!(
        Address::p2pkh(&public, main.network()).to_string(),
        "XdTw4G5AWW4cogGd7ayybyBNDbuB45UpgH"
    );
    assert_eq!(read(drkp, Network::Testnet), Err(Error::Mismatch));
    assert_eq!(read(ACCOUNT, Network::Mainnet), Err(Error::Mismatch));
    let test = account();
    for text in [
        "m/44'/5'/0'/0/1",
        "m/44'/1'/1'/0/1",
        "m/44'/1'/0'/2/0",
        "m/44'/1'/0'/1/1'",
        "m/44'/1'/0'/1",
        "m/44'/1'/0'/0/1/2",
        "m/9'/1'/0'/0/1",
    ] {
        assert_eq!(
            derive(&test, &text.parse().unwrap()),
            Err(Error::Unsupported)
        );
    }
}

/// The key a device answers with must be of the path asked for: its depth
/// and its last step.
#[test]
fn an_account_key_must_be_of_its_path() {
    let of = |path: &str| parse_account(ACCOUNT, Network::Testnet, &path.parse().unwrap());
    assert_eq!(of("m/44'/1'/0'").unwrap(), account());
    for path in ["m/44'/1'/1'", "m/44'/1'/0", "m/0'", "m/44'/1'/0'/0"] {
        assert_eq!(of(path), Err(Error::Mismatch), "{path}");
    }
}

/// An account anywhere on the device gives its addresses' whole paths.
#[test]
fn addresses_of_a_custom_path_carry_it_to_the_device() {
    let key = account().key().derive_pub(&[ChildNumber::from(7)]).unwrap();
    let custom = Account::new("m/44'/1'/0'/7".parse().unwrap(), key).unwrap();
    let (address_n, public) = derive(&custom, &"m/44'/1'/0'/7/1/9".parse().unwrap()).unwrap();
    assert_eq!(address_n, [44 | HARD, 1 | HARD, HARD, 7, 1, 9]);
    let child = [7, 1, 9].map(ChildNumber::from);
    let expected = account().key().derive_pub(&child).unwrap().public_key;
    assert_eq!(public.inner, expected);
    assert_eq!(
        derive(&custom, &"m/44'/1'/0'/1/9".parse().unwrap()),
        Err(Error::Unsupported)
    );
}

/// Other accounts and paths on a real device: pairing, a message and a
/// payment with change at each, and the refusal of a custom path while the
/// device's safety checks are strict.
#[test]
#[ignore = "requires a local T1B1 or T2T1 emulator with the all x12 test mnemonic"]
fn emulator_other_accounts() {
    let _device = DEVICE.lock().unwrap_or_else(PoisonError::into_inner);
    let network = Network::Testnet;
    let strict = {
        let mut probe = Wire::new(Emulator::at_port(Emulator::port()));
        let features: proto::Features = probe.call(55, proto::Empty {}, 17).unwrap();
        features.safety_checks == Some(0)
    };
    let paths: &[&str] = if strict {
        &["m/44'/1'/1'", "m/44'/1'/100'"]
    } else {
        &["m/44'/1'/101'", "m/0'", "m/44'/5'/2'/7", "m/1'/2/3'/4/5'/6"]
    };
    for text in paths {
        let path: AccountPath = text.parse().unwrap();
        let (paired, address) =
            session(Emulator::new(true), network, &path, None, pair_device).unwrap();
        assert_eq!(paired.path(), &path);
        let first: DerivationPath = format!("{text}/0/0").parse().unwrap();
        session(
            Emulator::new(true),
            network,
            &path,
            Some(&paired),
            |device, account| message(device, account, &first, &address, b"Dash fixture"),
        )
        .unwrap();
        transaction::tests::emulator_payment(&paired);
    }
    let refused = if strict {
        (["m/44'/1'/101'", "m/0'"], Error::ForbiddenPath)
    } else {
        (["m/44'/1'/0'", "m/44'/1'/1'"], Error::Safety)
    };
    for text in refused.0 {
        let path: AccountPath = text.parse().unwrap();
        let result = session(Emulator::new(true), network, &path, None, pair_device);
        assert_eq!(result.unwrap_err(), refused.1, "{text}");
    }
}
