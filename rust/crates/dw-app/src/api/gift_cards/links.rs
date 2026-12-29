//! Web addresses in what a gift card seller says of a card. The app shows
//! them as links and opens only the ones a seller gave this run, over HTTPS.

use std::collections::HashSet;
use std::sync::Mutex;

use dashcore::hashes::sha256;
use reqwest::Url;

use super::claim_url;

/// The addresses given, by hash: a delivered card's text can hold a secret one.
#[derive(Default)]
pub(super) struct SellerLinks(Mutex<HashSet<[u8; 32]>>);

impl SellerLinks {
    /// The addresses in `texts` as written there; [`Self::page`] answers for them from now on.
    pub fn give(&self, texts: [Option<&str>; 2]) -> Vec<String> {
        let mut links: Vec<String> = texts.into_iter().flatten().flat_map(links_in).map(str::to_owned).collect();
        links.sort_unstable();
        links.dedup();
        let mut given = self.0.lock().unwrap_or_else(|p| p.into_inner());
        given.extend(links.iter().map(|link| hash(link)));
        links
    }

    /// The page `link` opens, when a seller gave it.
    pub fn page(&self, link: &str) -> Option<Url> {
        let given = self.0.lock().unwrap_or_else(|p| p.into_inner());
        given.contains(&hash(link)).then(|| page_url(link)).flatten()
    }
}

fn hash(link: &str) -> [u8; 32] {
    sha256::Hash::hash(link.as_bytes()).to_byte_array()
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

/// The longest address shown as a link; it also bounds the work on one start.
const MAX_LINK: usize = 2_048;
/// How far into a text links are looked for.
const MAX_TEXT: usize = 20_000;

fn has_scheme(text: &str) -> bool {
    strip_prefix_ci(text, "https://").or_else(|| strip_prefix_ci(text, "http://")).is_some()
}

/// Whether `text` starts with a domain and a path: `example.com/terms`. A
/// domain alone is a word too often ("e.g.", "Inc.and").
fn has_domain_and_path(text: &str) -> bool {
    let domain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let Some((host, path)) = text.split_once(|c| !domain(c)).map(|(host, _)| (host, &text[host.len()..])) else {
        return false;
    };
    let top = host.rsplit_once('.').map_or("", |(_, top)| top);
    top.len() >= 2
        && top.bytes().all(|b| b.is_ascii_alphabetic())
        && host.split('.').all(|label| !label.is_empty())
        && path.strip_prefix('/').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
}

/// An address as a seller writes one, with or without its scheme, as the
/// HTTPS page it names.
fn page_url(link: &str) -> Option<Url> {
    let rest = strip_prefix_ci(link, "https://").or_else(|| strip_prefix_ci(link, "http://")).unwrap_or(link);
    claim_url(&format!("https://{rest}"))
}

/// The address `text` starts with, without the punctuation that ends a
/// sentence or closes a bracket around it.
fn link_at(text: &str) -> Option<&str> {
    let head = &text[..text.bytes().take(MAX_LINK).take_while(u8::is_ascii_graphic).count()];
    if !has_scheme(head) && strip_prefix_ci(head, "www.").is_none() && !has_domain_and_path(head) {
        return None;
    }
    let mut link = &head[..head.find(['<', '>', '"', '[', ']', '{', '}', '|', '\\', '^', '`']).unwrap_or(head.len())];
    // "/café" names another page than "/caf". A script without upper and lower case ends the address.
    let goes_on = link.len() == head.len() && text[head.len()..].starts_with(|c: char| c.is_lowercase() || c.is_uppercase());
    if link.len() == MAX_LINK || goes_on {
        return None;
    }
    let mut unopened = link.matches(')').count().saturating_sub(link.matches('(').count());
    while let Some(last) = link.chars().next_back() {
        match last {
            ')' if unopened > 0 => unopened -= 1,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '(' => {}
            _ => break,
        }
        link = &link[..link.len() - 1];
    }
    page_url(link).map(|_| link)
}

fn links_in(text: &str) -> Vec<&str> {
    let mut links = Vec::new();
    let mut from = 0;
    let mut before = None;
    for (at, c) in text.char_indices().take(MAX_TEXT) {
        // A letter of another script may stand right before a scheme, as in Japanese, but not before a domain.
        let inside = |b: char| b.is_ascii_alphanumeric() || "/.@-_".contains(b) || (b.is_alphanumeric() && !has_scheme(&text[at..]));
        if at >= from
            && c.is_ascii_alphanumeric()
            && !before.is_some_and(inside)
            && let Some(link) = link_at(&text[at..])
        {
            links.push(link);
            from = at + link.len();
        }
        before = Some(c);
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_addresses_sellers_write() {
        for (text, found) in [
            ("https://www.icash.one/terms-and-conditions", vec!["https://www.icash.one/terms-and-conditions"]),
            ("1. Visit www.amazon.com/redeem.\n2. Sign in", vec!["www.amazon.com/redeem"]),
            ("(see https://www.dsw.com/en/us/). Or http://Walmart.com/fraud.", vec!["https://www.dsw.com/en/us/", "http://Walmart.com/fraud"]),
            ("[ www.ea.com/redeem]( http://www.ea.com/redeem)", vec!["www.ea.com/redeem", "http://www.ea.com/redeem"]),
            ("<a href=\"https://gold.razer.com\">gold.razer.com</a>", vec!["https://gold.razer.com"]),
            ("https://en.example.com/a_(b)?c=d&e=f#g", vec!["https://en.example.com/a_(b)?c=d&e=f#g"]),
            ("[www.ea.com/redeem](http://www.ea.com/redeem)", vec!["www.ea.com/redeem", "http://www.ea.com/redeem"]),
            ("Go to Walmart.com/giftcards or samsclub.com.", vec!["Walmart.com/giftcards"]),
            ("U.S./Canada, e.g./i.e. and/or 1.5/2.0, a@example.com/x", vec![]),
            ("at\u{202f}www.thredup.com\u{202f}and", vec!["www.thredup.com"]),
            ("https://example.co.jpにアクセス", vec!["https://example.co.jp"]),
            ("詳細はhttps://example.jp/a、münchen.de/x", vec!["https://example.jp/a"]),
            ("https://example.com/café/redeem www.example.com/straße https://example.com/a?q=ñ", vec![]),
            ("mail help@www.example.com or xhttps://example.com", vec![]),
            ("www. or https:// or javascript:alert(1) or ftp://example.com", vec![]),
            ("https://name:secret@example.com https://127.0.0.1/ https://example.com:8443/ https://box.local/", vec![]),
            ("é€日", vec![]),
        ] {
            assert_eq!(links_in(text), found, "{text}");
        }
    }

    #[test]
    fn a_long_text_takes_no_long_time() {
        let started = std::time::Instant::now();
        for text in [")".repeat(200_000), ",www.".repeat(4_000) + &")".repeat(20_000), "a.b/".repeat(50_000), "https://example.com/".repeat(10_000)] {
            assert!(links_in(&text).is_empty());
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn looks_only_so_far_and_cuts_no_address_there() {
        let at = |start: usize| " ".repeat(start) + "https://example.com/terms";
        assert_eq!(links_in(&at(MAX_TEXT - 1)), ["https://example.com/terms"]);
        assert!(links_in(&at(MAX_TEXT)).is_empty());
    }

    #[test]
    fn opens_only_what_a_seller_gave_and_over_https() {
        let links = SellerLinks::default();
        assert_eq!(links.page("www.example.com/terms"), None);
        let given = links.give([Some("See www.example.com/terms, WWW.Example.com."), Some("http://example.com/how www.example.com/terms")]);
        assert_eq!(given, ["WWW.Example.com", "http://example.com/how", "www.example.com/terms"]);
        let opened = |link| links.page(link).map(String::from);
        assert_eq!(opened("www.example.com/terms").as_deref(), Some("https://www.example.com/terms"));
        assert_eq!(opened("WWW.Example.com").as_deref(), Some("https://www.example.com/"));
        assert_eq!(opened("http://example.com/how").as_deref(), Some("https://example.com/how"));
        assert_eq!(opened("https://example.com/how"), None, "not as the seller wrote it");
        assert_eq!(opened("https://other.example/"), None);
    }
}
