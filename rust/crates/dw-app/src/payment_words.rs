//! What the phone's fingerprint or face prompt says of a payment: the amount
//! and whom it pays, from the terms the approval binds
//! (`dw_engine::PaymentTerms`), never from the window's words. The phrases
//! are the PIN step's (`components.pinStep` of the renderer's catalog;
//! its `promptWords.test.ts` compares them).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dw_engine::PaymentPayee;

/// Language tag, "Send {amount}", "to {who}". English last: the fallback.
const PHRASES: &[(&str, &str, &str)] = &[
    ("es", "Enviar {amount}", "a {who}"),
    ("pt-BR", "Enviar {amount}", "para {who}"),
    ("de", "{amount} senden", "an {who}"),
    ("fr", "Envoyer {amount}", "vers {who}"),
    ("it", "Invia {amount}", "a {who}"),
    ("pl", "Wyślij {amount}", "do: {who}"),
    ("ru", "Отправить {amount}", "Кому: {who}"),
    ("uk", "Відправити {amount}", "кому: {who}"),
    ("tr", "{amount} gönder", "Alıcı: {who}"),
    ("zh-Hans", "发送 {amount}", "到 {who}"),
    ("ja", "{amount}を送金", "{who}へ"),
    ("ko", "{amount} 보내기", "받는 곳: {who}"),
    ("ar", "إرسال {amount}", "إلى {who}"),
    ("en", "Send {amount}", "to {who}"),
];

/// Characters of an address shown at each end.
const ENDS: usize = 8;

/// The prompt's two lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaymentWords {
    pub(crate) duffs: u64,
    pub(crate) network: String,
    /// Each payee as shown, in order.
    pub(crate) payees: Vec<String>,
}

/// `text` with its middle left out once it is long.
pub(crate) fn short(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 2 * ENDS + 1 {
        return text.to_owned();
    }
    let end: String = chars[chars.len() - ENDS..].iter().collect();
    format!("{}…{end}", chars[..ENDS].iter().collect::<String>())
}

/// `duffs` as the wallet writes an amount: at least two decimals after a ".",
/// in every language (format/amount.ts), the unit after.
pub(crate) fn amount(duffs: u64, network: &str) -> String {
    let unit = if network == "mainnet" {
        "DASH"
    } else {
        "tDASH"
    };
    let frac = format!("{:08}", duffs % 100_000_000);
    let frac = frac.trim_end_matches('0');
    format!("{}.{frac:0<2} {unit}", duffs / 100_000_000)
}

impl PaymentWords {
    /// The title and the line under it in `language` (a BCP 47 tag), English
    /// for one the wallet has no words in. Several payees: the first, and how
    /// many more. No line under it for a transaction that pays nobody else.
    pub(crate) fn lines(&self, language: Option<&str>) -> (String, Option<String>) {
        let language = language.unwrap_or_default();
        let (tag, send, to) = PHRASES
            .iter()
            .find(|(tag, ..)| tag.eq_ignore_ascii_case(language))
            .or(PHRASES.last())
            .copied()
            .unwrap_or(("en", "Send {amount}", "to {who}"));
        // Left to right inside a right-to-left line, as the wallet's own.
        let isolated = |text: String| match tag {
            "ar" => format!("\u{2066}{text}\u{2069}"),
            _ => text,
        };
        let who = (self.payees.first()).map(|first| match self.payees.len() - 1 {
            0 => first.clone(),
            more => format!("{first} +{more}"),
        });
        (
            send.replace("{amount}", &isolated(amount(self.duffs, &self.network))),
            who.map(|who| to.replace("{who}", &isolated(who))),
        )
    }
}

/// How long a username stands for the address it was just proved to publish.
const PROVED_FOR: Duration = Duration::from_secs(10 * 60);
const MAX_PROVED: usize = 32;

/// Of whom, the username, and until when it counts.
type Proofs = VecDeque<(String, String, Instant)>;

/// Usernames Platform proved for whom a payment pays: only then does its
/// prompt say the username.
#[derive(Default)]
pub(crate) struct ProvedNames {
    /// The address a username's owner publishes now (`dashpay_tip_addresses`).
    addresses: Mutex<Proofs>,
    /// The identity a lookup of a username found (`resolve_user`, which a
    /// contact's review asks).
    owners: Mutex<Proofs>,
}

fn proofs(list: &Mutex<Proofs>) -> std::sync::MutexGuard<'_, Proofs> {
    list.lock().unwrap_or_else(|e| e.into_inner())
}

fn note(list: &Mutex<Proofs>, of: &str, username: &str) {
    let mut list = proofs(list);
    list.retain(|(known, _, _)| known != of);
    let until = Instant::now() + PROVED_FOR;
    list.push_back((of.to_owned(), username.to_owned(), until));
    while list.len() > MAX_PROVED {
        list.pop_front();
    }
}

fn proved(list: &Mutex<Proofs>, of: &str) -> Option<String> {
    (proofs(list).iter())
        .find(|(known, _, until)| known == of && Instant::now() < *until)
        .map(|(_, name, _)| name.clone())
}

impl ProvedNames {
    pub(crate) fn note_address(&self, address: &str, username: &str) {
        note(&self.addresses, address, username);
    }

    /// What looking up `username` answered: `owner`'s it is now, or no one's
    /// that is known.
    pub(crate) fn note_lookup(&self, username: &str, owner: Option<&str>) {
        let username = username.trim();
        proofs(&self.owners).retain(|(_, known, _)| !known.eq_ignore_ascii_case(username));
        if let Some(owner) = owner {
            note(&self.owners, owner, username);
        }
    }

    fn of_address(&self, address: &str) -> Option<String> {
        proved(&self.addresses, address)
    }

    pub(crate) fn of_identity(&self, id: &str) -> Option<String> {
        proved(&self.owners, id)
    }
}

/// A username as shown.
fn at(username: &str) -> String {
    format!("@{}", username.trim().trim_end_matches(".dash"))
}

/// How the prompt names `payee`: a username the wallet has just proved, else
/// the address or the identity itself, shortened as the review shortens it.
/// `contact` gives the username a contact shows by.
pub(crate) fn payee(
    payee: &PaymentPayee,
    names: &ProvedNames,
    contact: impl Fn(&str, &str) -> Option<String>,
) -> String {
    match payee {
        PaymentPayee::Address(address) => match names.of_address(address) {
            Some(name) => at(&name),
            None => short(address),
        },
        PaymentPayee::Contact {
            identity,
            contact: id,
        } => {
            match contact(identity, id).filter(|name| names.of_identity(id).as_ref() == Some(name))
            {
                Some(name) => at(&name),
                None => crate::shell::notices::short_id(id),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(payees: &[&str]) -> PaymentWords {
        PaymentWords {
            duffs: 150_000_000,
            network: "mainnet".into(),
            payees: payees.iter().map(|p| short(p)).collect(),
        }
    }

    const ADDRESS: &str = "XqTz1abcDEFghiJKLmnoPQRstuVWXyz234";

    #[test]
    fn a_payment_is_said_with_its_amount_and_payee() {
        let one = words(&[ADDRESS]);
        assert_eq!(
            one.lines(Some("en")),
            ("Send 1.50 DASH".into(), Some("to XqTz1abc…VWXyz234".into()))
        );
        assert_eq!(one.lines(None), one.lines(Some("en")));
        assert_eq!(one.lines(Some("xx")), one.lines(Some("en")));
        assert_eq!(one.lines(Some("DE")).0, "1.50 DASH senden");
        let (send, to) = one.lines(Some("ar"));
        assert_eq!(send, "إرسال \u{2066}1.50 DASH\u{2069}");
        assert!(to.is_some_and(|to| to.ends_with('\u{2069}')));
        let more = words(&[ADDRESS, "yOther", "yThird"]);
        assert!((more.lines(Some("en")).1).is_some_and(|to| to.ends_with(" +2")));
        let nobody = words(&[]).lines(Some("en"));
        assert_eq!(nobody, ("Send 1.50 DASH".into(), None));
    }

    #[test]
    fn amounts_keep_every_duff_and_name_the_networks_coin() {
        assert_eq!(amount(1, "testnet"), "0.00000001 tDASH");
        assert_eq!(amount(100_000_000, "mainnet"), "1.00 DASH");
        assert_eq!(amount(2_100_000_000_000_000, "mainnet"), "21000000.00 DASH");
    }

    #[test]
    fn a_username_stands_for_an_address_only_while_it_was_just_proved() {
        let proved = ProvedNames::default();
        let to = PaymentPayee::Address(ADDRESS.into());
        let none = |_: &str, _: &str| None;
        assert_eq!(payee(&to, &proved, none), short(ADDRESS));
        proved.note_address(ADDRESS, "alice.dash");
        assert_eq!(payee(&to, &proved, none), "@alice");
        proved.note_address(ADDRESS, "bob");
        assert_eq!(payee(&to, &proved, none), "@bob");
        for (_, _, until) in proofs(&proved.addresses).iter_mut() {
            *until = Instant::now();
        }
        assert_eq!(payee(&to, &proved, none), short(ADDRESS));
        for n in 0..=MAX_PROVED {
            proved.note_address(&format!("address {n}"), "x");
        }
        assert_eq!(proofs(&proved.addresses).len(), MAX_PROVED);
        assert_eq!(proved.of_address("address 0"), None);
        let contact = PaymentPayee::Contact {
            identity: "me".into(),
            contact: "5".repeat(44),
        };
        assert_eq!(payee(&contact, &proved, none), "555555…5555");
    }

    /// A contact is said by the username it shows by only once a lookup just
    /// found that name with it, as its review does; else by its identity.
    #[test]
    fn a_contacts_username_is_said_only_once_a_lookup_found_it_with_them() {
        let proved = ProvedNames::default();
        let (carol, other) = ("5".repeat(44), "6".repeat(44));
        let contact = PaymentPayee::Contact {
            identity: "me".into(),
            contact: carol.clone(),
        };
        let shows_by = |name: &'static str| move |_: &str, _: &str| Some(name.to_owned());
        let id = "555555…5555";
        assert_eq!(payee(&contact, &proved, shows_by("carol")), id, "not asked");
        proved.note_lookup(" carol ", Some(&carol));
        assert_eq!(payee(&contact, &proved, shows_by("carol")), "@carol");
        assert_eq!(payee(&contact, &proved, shows_by("caroline")), id);
        assert_eq!(payee(&contact, &proved, |_, _| None), id);
        proved.note_lookup("Carol", Some(&other));
        assert_eq!(payee(&contact, &proved, shows_by("carol")), id, "moved");
        proved.note_lookup("carol", Some(&carol));
        proved.note_lookup("carol", None);
        assert_eq!(payee(&contact, &proved, shows_by("carol")), id, "gone");
        proved.note_lookup("carol", Some(&carol));
        for (_, _, until) in proofs(&proved.owners).iter_mut() {
            *until = Instant::now();
        }
        assert_eq!(payee(&contact, &proved, shows_by("carol")), id, "long ago");
    }
}
