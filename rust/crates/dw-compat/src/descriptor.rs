//! The output descriptors Dash Core descriptor wallets use, as far as this
//! wallet needs them: the checksum (`src/script/descriptor.cpp`
//! `DescriptorChecksum`), single-key `pkh(KEY/path/*)` descriptors over one
//! BIP32 master key (what `createwallet` / `upgradetohd` write), the
//! `listdescriptors true` JSON and the `importdescriptors` request JSON.
//!
//! Dash Core v24 descriptor wallets hold three of them, all rooted at the
//! BIP32 master key: `44h/<coin>h/0h/0/*` (receive, active external),
//! `44h/<coin>h/0h/1/*` (change, active internal) and the CoinJoin
//! `9h/<coin>h/4h/0h/0/*` (inactive, `"coinjoin": true`).

use serde::Deserialize;
use zeroize::Zeroizing;

const INPUT_CHARSET: &str = "0123456789()[],'/*abcdefgh@:$%{}IJKLMNOPQRSTUVWXYZ&+-.;<=>?!^_|~ijklmnopqrstuvwxyzABCDEFGH`#\"\\ ";
const CHECKSUM_CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const GENERATOR: [u64; 5] = [
    0xf5dee51989,
    0xa9fdca3312,
    0x1bab10e32d,
    0x3706b1677a,
    0x644d626ffd,
];

fn polymod_step(chk: u64, value: u64) -> u64 {
    let top = chk >> 35;
    let mut chk = ((chk & 0x7_ffff_ffff) << 5) ^ value;
    for (i, g) in GENERATOR.iter().enumerate() {
        if (top >> i) & 1 == 1 {
            chk ^= g;
        }
    }
    chk
}

/// The 8-character checksum of `desc` (without `#`). `None` when `desc` has a
/// character outside Core's input charset.
pub fn checksum(desc: &str) -> Option<String> {
    // Core expands the descriptor into a symbol list before checksumming it.
    // That list holds the whole input, private key included, so the symbols
    // are fed straight into the checksum state instead of being stored.
    let mut chk = 1u64;
    let mut group = 0u64;
    let mut grouped = 0;
    for c in desc.chars() {
        let v = INPUT_CHARSET.find(c)? as u64;
        chk = polymod_step(chk, v & 31);
        group = group * 3 + (v >> 5);
        grouped += 1;
        if grouped == 3 {
            chk = polymod_step(chk, group);
            group = 0;
            grouped = 0;
        }
    }
    if grouped > 0 {
        chk = polymod_step(chk, group);
    }
    for _ in 0..8 {
        chk = polymod_step(chk, 0);
    }
    let c = chk ^ 1;
    Some(
        (0..8)
            .map(|i| char::from(CHECKSUM_CHARSET[((c >> (5 * (7 - i))) & 31) as usize]))
            .collect(),
    )
}

/// `desc#checksum`.
pub fn with_checksum(desc: &str) -> Option<String> {
    Some(format!("{desc}#{}", checksum(desc)?))
}

/// Splits `desc#checksum` and verifies the checksum; a descriptor without one
/// is accepted as is.
pub fn strip_checksum(s: &str) -> Result<&str, DescriptorError> {
    match s.rsplit_once('#') {
        None => Ok(s),
        Some((desc, sum)) => {
            if checksum(desc).as_deref() == Some(sum) {
                Ok(desc)
            } else {
                Err(DescriptorError::BadChecksum)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DescriptorError {
    BadChecksum,
    /// Not `pkh(KEY/path/*)` over a master key.
    Unsupported(String),
    /// The JSON is not `listdescriptors` output.
    Json(String),
}

impl std::fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadChecksum => f.write_str("descriptor checksum mismatch"),
            Self::Unsupported(d) => write!(f, "unsupported descriptor: {d}"),
            Self::Json(d) => write!(f, "not listdescriptors output: {d}"),
        }
    }
}

impl std::error::Error for DescriptorError {}

/// A `pkh(KEY/path/*)` descriptor rooted at a BIP32 master key.
#[derive(Clone, PartialEq, Eq)]
pub struct PkhDescriptor {
    /// The extended key as written (`xprv`/`tprv` or `xpub`/`tpub`). Secret
    /// when private.
    pub key: Zeroizing<String>,
    /// Path below the key, `h` for hardened steps as Core writes them, without
    /// the final `/*`.
    pub path: String,
}

impl std::fmt::Debug for PkhDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PkhDescriptor")
            .field("path", &self.path)
            .field("private", &self.is_private())
            .finish_non_exhaustive()
    }
}

impl PkhDescriptor {
    /// Parses `pkh(KEY/a/b/.../*)`, checksum optional. Key origins
    /// (`[fingerprint/path]KEY`) are refused: Core writes the master key
    /// without one, and a key with an origin is not a master key.
    pub fn parse(s: &str) -> Result<Self, DescriptorError> {
        let desc = strip_checksum(s.trim())?;
        let inner = desc
            .strip_prefix("pkh(")
            .and_then(|d| d.strip_suffix(')'))
            .ok_or_else(|| DescriptorError::Unsupported("not pkh(...)".into()))?;
        if inner.starts_with('[') {
            return Err(DescriptorError::Unsupported(
                "key origin: not a master key".into(),
            ));
        }
        let (key, rest) = inner
            .split_once('/')
            .ok_or_else(|| DescriptorError::Unsupported("no derivation path".into()))?;
        let path = rest
            .strip_suffix("/*")
            .ok_or_else(|| DescriptorError::Unsupported("not a ranged descriptor".into()))?;
        let step_ok = |s: &str| {
            let digits = s.strip_suffix(['h', '\'']).unwrap_or(s);
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        };
        if !path.split('/').all(step_ok) {
            return Err(DescriptorError::Unsupported(format!("path {path:?}")));
        }
        Ok(Self {
            key: Zeroizing::new(key.to_owned()),
            path: path.replace('\'', "h"),
        })
    }

    pub fn is_private(&self) -> bool {
        self.key.starts_with("xprv") || self.key.starts_with("tprv")
    }

    /// `pkh(KEY/path/*)#checksum`. Contains the private key when `key` is one.
    pub fn to_string_with_checksum(&self) -> Zeroizing<String> {
        use std::fmt::Write as _;
        // Pre-allocate the exact final length ("pkh(" + key + "/" + path + "/*)#" + 8-char checksum)
        // so the buffer never reallocates and abandons an unzeroed copy of `key`.
        let mut out = Zeroizing::new(String::with_capacity(
            4 + self.key.len() + 1 + self.path.len() + 3 + 9,
        ));
        let _ = write!(out, "pkh({}/{}/*)", self.key.as_str(), self.path);
        // Base58 keys, digits, `h`, `/`, `*` and parentheses are all in the
        // input charset, so the checksum always exists.
        let sum = checksum(&out).unwrap_or_default();
        out.push('#');
        out.push_str(&sum);
        out
    }

    /// The `m/…` path of the chain (`m/44'/1'/0'/0`).
    pub fn chain_path(&self) -> String {
        format!("m/{}", self.path.replace('h', "'"))
    }
}

/// A chain of a master key that importing a Dash Core wallet restores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdChain {
    Receive,
    Change,
    CoinJoin,
}

impl HdChain {
    /// The chain `desc` describes under the master key `root`, if it
    /// is one of them. Core writes them as `pkh`, and `migratewallet` adds
    /// `combo` ones of the same keys. The checksum is not verified.
    pub fn of(desc: &str, root: &str) -> Option<Self> {
        let body = desc.split_once('#').map_or(desc, |(body, _)| body);
        let path = body
            .strip_prefix("pkh(")
            .or_else(|| body.strip_prefix("combo("))?
            .strip_prefix(root)?
            .strip_prefix('/')?
            .strip_suffix("/*)")?
            .replace('\'', "h");
        let coin = if root.starts_with('x') { "5h" } else { "1h" };
        let (purpose, rest) = path.split_once('/')?;
        let rest = rest.strip_prefix(coin)?.strip_prefix('/')?;
        match (purpose, rest) {
            ("44h", "0h/0") => Some(Self::Receive),
            ("44h", "0h/1") => Some(Self::Change),
            ("9h", "4h/0h/0") => Some(Self::CoinJoin),
            _ => None,
        }
    }
}

/// Whether `desc` is of one key, not of a script such as a multisig.
pub(crate) fn is_single_key(desc: &str) -> bool {
    ["pk(", "pkh(", "combo("]
        .iter()
        .any(|f| desc.starts_with(f))
}

/// One entry of `listdescriptors true`.
#[derive(Clone, Deserialize)]
pub struct ListedDescriptor {
    pub desc: String,
    #[serde(default)]
    pub mnemonic: Option<String>,
    #[serde(default, rename = "mnemonicpassphrase")]
    pub mnemonic_passphrase: Option<String>,
    #[serde(default)]
    pub timestamp: Option<u64>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub internal: Option<bool>,
    #[serde(default)]
    pub coinjoin: Option<bool>,
    #[serde(default)]
    pub range: Option<(u32, u32)>,
    #[serde(default)]
    pub next_index: Option<u32>,
}

impl std::fmt::Debug for ListedDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListedDescriptor")
            .field("active", &self.active)
            .field("internal", &self.internal)
            .field("coinjoin", &self.coinjoin)
            .finish_non_exhaustive()
    }
}

impl Drop for ListedDescriptor {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.desc.zeroize();
        if let Some(m) = &mut self.mnemonic {
            m.zeroize();
        }
        if let Some(p) = &mut self.mnemonic_passphrase {
            p.zeroize();
        }
    }
}

#[derive(Deserialize)]
struct ListDescriptors {
    descriptors: Vec<ListedDescriptor>,
}

/// What a `listdescriptors true` dump says about the wallet's HD root.
pub struct ListedWallet {
    /// The active receive descriptor (BIP44 account 0, external chain).
    pub external: PkhDescriptor,
    /// The phrase and passphrase, when the wallet was created with one.
    pub mnemonic: Option<(Zeroizing<String>, Zeroizing<String>)>,
    /// `next_index` of the active receive and change chains (addresses
    /// handed out).
    pub issued: (u32, u32),
    /// Descriptors of the master key that are none of its [`HdChain`]s.
    pub other_chains: u32,
}

impl std::fmt::Debug for ListedWallet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListedWallet")
            .field("external", &self.external)
            .field("has_mnemonic", &self.mnemonic.is_some())
            .field("issued", &self.issued)
            .field("other_chains", &self.other_chains)
            .finish()
    }
}

/// Reads `listdescriptors true` output (the object, or its `descriptors`
/// array). Needs an active external `pkh` descriptor with a private master
/// key at `44h/<coin>h/0h/0`; every private descriptor must use that same key.
pub fn parse_listdescriptors(json: &[u8]) -> Result<ListedWallet, DescriptorError> {
    let listed: Vec<ListedDescriptor> = match serde_json::from_slice::<ListDescriptors>(json) {
        Ok(l) => l.descriptors,
        Err(_) => serde_json::from_slice::<Vec<ListedDescriptor>>(json)
            .map_err(|e| DescriptorError::Json(e.to_string()))?,
    };
    let mut external = None;
    let mut mnemonic = None;
    let mut issued = (0, 0);
    let mut keys = Vec::new();
    for d in &listed {
        let parsed = PkhDescriptor::parse(&d.desc)?;
        if !parsed.is_private() {
            return Err(DescriptorError::Unsupported(
                "public descriptor: listdescriptors needs `true` (private keys)".into(),
            ));
        }
        keys.push(parsed.key.clone());
        if d.active {
            let next = if d.internal == Some(true) {
                &mut issued.1
            } else {
                &mut issued.0
            };
            *next = d.next_index.unwrap_or(0).max(*next);
        }
        if let (Some(m), true) = (&d.mnemonic, mnemonic.is_none()) {
            mnemonic = Some((
                Zeroizing::new(m.clone()),
                Zeroizing::new(d.mnemonic_passphrase.clone().unwrap_or_default()),
            ));
        }
        let is_receive = d.active
            && d.internal != Some(true)
            && d.coinjoin != Some(true)
            && parsed.path.starts_with("44h/")
            && parsed.path.ends_with("h/0h/0");
        if is_receive && external.is_none() {
            external = Some(parsed);
        }
    }
    let external = external.ok_or_else(|| {
        DescriptorError::Unsupported("no active pkh receive descriptor at 44h/<coin>h/0h/0".into())
    })?;
    if keys.iter().any(|k| k.as_str() != external.key.as_str()) {
        return Err(DescriptorError::Unsupported(
            "descriptors use more than one master key".into(),
        ));
    }
    let other_chains = listed
        .iter()
        .filter(|d| HdChain::of(d.desc.trim(), &external.key).is_none())
        .count() as u32;
    Ok(ListedWallet {
        external,
        mnemonic,
        issued,
        other_chains,
    })
}

/// One request of `importdescriptors`.
pub struct ImportRequest {
    pub descriptor: PkhDescriptor,
    /// UNIX seconds to rescan from, or `None` for `"now"`.
    pub timestamp: Option<u64>,
    pub active: bool,
    pub internal: bool,
    /// Inclusive end of the range to import.
    pub range_end: u32,
    pub next_index: u32,
}

fn write_json_string(out: &mut String, s: &str) {
    use std::fmt::Write as _;
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The `importdescriptors` request array, one object per line, as dashd's
/// `importdescriptors '<json>'` takes it. Contains private keys when the
/// descriptors are private.
pub fn import_descriptors_json(requests: &[ImportRequest]) -> Zeroizing<String> {
    use std::fmt::Write as _;
    // Reserve an upper bound before writing any private key, so `out` never
    // reallocates and frees a copy of one. A descriptor adds 17 bytes to its
    // key and path, a JSON escape writes at most six bytes per input byte, and
    // the rest of a line is under 160 bytes.
    let cap: usize = 4 + requests
        .iter()
        .map(|r| 160 + 6 * (17 + r.descriptor.key.len() + r.descriptor.path.len()))
        .sum::<usize>();
    let mut out = Zeroizing::new(String::with_capacity(cap));
    out.push_str("[\n");
    for (i, r) in requests.iter().enumerate() {
        let desc = r.descriptor.to_string_with_checksum();
        out.push_str(" {\"desc\": ");
        write_json_string(&mut out, &desc);
        out.push_str(", \"timestamp\": ");
        match r.timestamp {
            Some(t) => {
                let _ = write!(out, "{t}");
            }
            None => out.push_str("\"now\""),
        }
        let _ = writeln!(
            out,
            ", \"active\": {}, \"internal\": {}, \"range\": [0, {}], \"next_index\": {}}}{}",
            r.active,
            r.internal,
            r.range_end,
            r.next_index,
            if i + 1 < requests.len() { "," } else { "" },
        );
    }
    out.push_str("]\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: &str = include_str!("../../../../testdata/compat/listdescriptors_plain.json");

    #[test]
    fn checksums_match_dashd() {
        // Checksums dashd wrote into listdescriptors_plain.json.
        let v: serde_json::Value = serde_json::from_str(LISTED).unwrap();
        for d in v["descriptors"].as_array().unwrap() {
            let full = d["desc"].as_str().unwrap();
            let (body, sum) = full.rsplit_once('#').unwrap();
            assert_eq!(checksum(body).unwrap(), sum, "{body}");
            assert_eq!(strip_checksum(full).unwrap(), body);
        }
        assert_eq!(
            strip_checksum("pkh(tpub/0/*)#aaaaaaaa"),
            Err(DescriptorError::BadChecksum)
        );
        assert!(checksum("pkh(é)").is_none());
    }

    #[test]
    fn parses_listdescriptors_of_dashd() {
        let w = parse_listdescriptors(LISTED.as_bytes()).unwrap();
        assert_eq!(w.external.path, "44h/1h/0h/0");
        assert!(w.external.is_private());
        assert_eq!(w.external.chain_path(), "m/44'/1'/0'/0");
        let (m, p) = w.mnemonic.as_ref().unwrap();
        assert!(m.starts_with("abandon abandon"));
        assert_eq!(p.as_str(), "TREZOR");
        // dashd handed out four receive addresses and one change address.
        assert_eq!(w.issued, (4, 1));
        assert_eq!(w.other_chains, 0);
        let foreign = LISTED.replacen("/9h/1h/4h/0h/0/*)", "/44h/1h/1h/0/*)", 1);
        let foreign: String = foreign
            .lines()
            .map(|l| match l.split_once("/44h/1h/1h/0/*)#") {
                // Without its checksum, which is of the replaced path.
                Some((head, tail)) => format!("{head}/44h/1h/1h/0/*){}", &tail[8..]),
                None => l.to_owned(),
            })
            .collect();
        assert_eq!(
            parse_listdescriptors(foreign.as_bytes())
                .unwrap()
                .other_chains,
            1
        );
        let v: serde_json::Value = serde_json::from_str(LISTED).unwrap();
        let first = v["descriptors"][0]["desc"].as_str().unwrap();
        assert_eq!(w.external.to_string_with_checksum().as_str(), first);
    }

    #[test]
    fn rejects_foreign_descriptors() {
        for bad in [
            "wpkh(tprv8ZgxMBicQKsPd/0/*)",
            "pkh([d34db33f/44h]tprv8ZgxMBicQKsPd/0/*)",
            "pkh(tprv8ZgxMBicQKsPd/0/1)",
            "pkh(tprv8ZgxMBicQKsPd/x/*)",
        ] {
            assert!(PkhDescriptor::parse(bad).is_err(), "{bad}");
        }
        let d = PkhDescriptor::parse("pkh(tpubX/44'/1'/0'/1/*)").unwrap();
        assert_eq!(d.path, "44h/1h/0h/1");
        assert!(!d.is_private());
        assert!(parse_listdescriptors(b"{}").is_err());
    }

    #[test]
    fn hd_chains_are_told_from_other_descriptors() {
        let of = |desc: &str| HdChain::of(desc, "tpubX");
        assert_eq!(of("pkh(tpubX/44'/1'/0'/0/*)#x"), Some(HdChain::Receive));
        assert_eq!(of("combo(tpubX/44h/1h/0h/1/*)"), Some(HdChain::Change));
        assert_eq!(of("pkh(tpubX/9h/1h/4h/0h/0/*)"), Some(HdChain::CoinJoin));
        assert_eq!(
            HdChain::of("pkh(xpubX/44h/5h/0h/0/*)", "xpubX"),
            Some(HdChain::Receive)
        );
        for other in [
            "pkh(tpubY/44h/1h/0h/0/*)",
            "pkh(tpubXY/44h/1h/0h/0/*)",
            "pkh(tpubX/44h/5h/0h/0/*)",
            "pkh(tpubX/44h/1h/1h/0/*)",
            "pkh(tpubX/44h/1h/0h/0/7)",
            "pkh(tpubX/0h/0/*)",
            "combo([d34db33f]02ab)",
            "sh(multi(1,02ab,02cd))",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
        assert!(is_single_key("combo([d34db33f]02ab)#x"));
        assert!(is_single_key("pk(02ab)"));
        assert!(!is_single_key("sh(multi(1,02ab,02cd))"));
        assert!(!is_single_key("addr(yX)"));
    }

    #[test]
    fn import_json_is_valid_json() {
        let req = ImportRequest {
            descriptor: PkhDescriptor::parse("pkh(tprvA/44h/1h/0h/0/*)").unwrap(),
            timestamp: Some(1_700_000_000),
            active: true,
            internal: false,
            range_end: 999,
            next_index: 3,
        };
        let json = import_descriptors_json(&[req]);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let d = v[0]["desc"].as_str().unwrap();
        assert!(strip_checksum(d).is_ok());
        assert_eq!(v[0]["range"][1], 999);
        assert_eq!(v[0]["timestamp"], 1_700_000_000u64);
    }

    #[test]
    fn write_json_string_matches_serde_json() {
        for sample in [
            "pkh(tprv8ZgxMBicQKsPd/44h/1h/0h/0/*)#abcd1234",
            "quote\"slash\\ctrl\x00\x08\x0c\n\r\t\x1f",
            "café 🚀",
        ] {
            let mut got = String::new();
            write_json_string(&mut got, sample);
            let want = serde_json::Value::String(sample.to_owned()).to_string();
            assert_eq!(got, want, "sample={sample:?}");
        }
    }
}
