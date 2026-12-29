//! Multi-chain address validation and chain metadata for Dash DEX.

use bech32::Bech32;
use bech32::primitives::decode::CheckedHrpstring;
use sha3::{Digest, Keccak256};

const BASE58: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

fn is_base58(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| BASE58.contains(&b))
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_bech32_chars(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(crate) fn is_evm_chain(chain: &str) -> bool {
    matches!(
        chain,
        "ETH" | "ARB" | "AVAX" | "BASE" | "BSC" | "BERA" | "MONAD" | "POL" | "OP" | "GNO" | "XLAYER"
            | "SCROLL" | "PLASMA" | "HOOD" | "ADI"
    )
}

/// Returns true if `addr` looks like a Dash mainnet or testnet Base58 address.
pub(crate) fn looks_like_dash_address(addr: &str) -> bool {
    let bytes = addr.as_bytes();
    bytes.len() == 34
        && matches!(bytes[0], b'X' | b'7' | b'y' | b'8')
        && is_base58(addr)
}

pub(crate) fn is_evm_address(addr: &str) -> bool {
    addr.len() == 42 && (addr.starts_with("0x") || addr.starts_with("0X")) && is_hex(&addr[2..])
}

/// Validates that `address` matches the expected format for `chain` (uppercased).
pub(crate) fn validate_external_address(chain: &str, address: &str) -> Result<(), String> {
    let addr = address.trim();
    if addr.is_empty() {
        return Err("Enter an address.".into());
    }
    let chain = chain.to_ascii_uppercase();
    if chain != "DASH" && looks_like_dash_address(addr) {
        return Err(format!(
            "That looks like a Dash address. Enter a {} address instead.",
            chain_display_name(&chain)
        ));
    }

    let looks_evm = is_evm_address(addr);
    if is_evm_chain(&chain) {
        if !looks_evm {
            return Err(format!(
                "Enter a valid {} (0x…) address.",
                chain_display_name(&chain)
            ));
        }
        return if eip55_ok(&addr[2..]) {
            Ok(())
        } else {
            Err(typo(&chain))
        };
    }
    if looks_evm {
        return Err(format!(
            "That looks like an EVM (0x…) address, not a {} address.",
            chain_display_name(&chain)
        ));
    }

    let shape_ok = match chain.as_str() {
        "BTC" => validate_btc(addr),
        "LTC" => validate_ltc(addr),
        "DOGE" => {
            (26..=35).contains(&addr.len())
                && matches!(addr.as_bytes().first(), Some(b'D' | b'9' | b'A'))
                && is_base58(addr)
        }
        "BCH" => validate_bch(addr),
        "ZEC" => {
            addr.len() == 35
                && (addr.starts_with("t1") || addr.starts_with("t3"))
                && is_base58(addr)
        }
        "SOL" => (32..=44).contains(&addr.len()) && is_base58(addr),
        "NEAR" => validate_near(addr),
        "ADA" => {
            let lower = addr.to_ascii_lowercase();
            lower.starts_with("addr1")
                && (55..=120).contains(&lower.len())
                && is_bech32_chars(&lower[5..])
        }
        "XRP" => {
            (25..=35).contains(&addr.len())
                && addr.starts_with('r')
                && is_base58(addr)
        }
        "TRON" => addr.len() == 34 && addr.starts_with('T') && is_base58(addr),
        "TON" => validate_ton(addr),
        // Neither has a checksum of its own, so a cut-off one must not pass. Starknet's may leave out leading zeros.
        "SUI" | "STRK" => {
            let digits = if chain == "SUI" { 64..=64 } else { 60..=64 };
            addr.strip_prefix("0x").or(addr.strip_prefix("0X")).is_some_and(|hex| digits.contains(&hex.len()) && is_hex(hex))
        }
        "STELLAR" => addr.len() == 56 && addr.starts_with(['G', 'C']) && base32(addr).is_some(),
        "THOR" => validate_bech32_exact(addr, "thor1", 38),
        "MAYA" => validate_bech32_exact(addr, "maya1", 38),
        "KUJI" => validate_bech32_exact(addr, "kujira1", 38),
        _ => !addr.chars().any(char::is_whitespace) && addr.len() >= 10,
    };

    if !shape_ok {
        return Err(format!(
            "That doesn't look like a valid {} address.",
            chain_display_name(&chain)
        ));
    }
    if !checksum_ok(&chain, addr) {
        return Err(typo(&chain));
    }
    Ok(())
}

fn typo(chain: &str) -> String {
    format!(
        "That {} address has a typo. Check it and try again.",
        chain_display_name(chain)
    )
}

/// EIP-55: the case of an address's hex letters is its checksum, a letter
/// upper case where the Keccak-256 of the lower-case hex has a digit of 8
/// or more. An address all in one case carries none.
fn eip55_ok(hex: &str) -> bool {
    let has = |case: fn(&u8) -> bool| hex.as_bytes().iter().any(case);
    if !has(u8::is_ascii_uppercase) || !has(u8::is_ascii_lowercase) {
        return true;
    }
    let hash = Keccak256::digest(hex.to_ascii_lowercase());
    hex.bytes().enumerate().all(|(i, c)| {
        let digit = (hash[i / 2] >> (4 * (1 - i % 2))) & 0xf;
        c.is_ascii_digit() || c.is_ascii_uppercase() == (digit >= 8)
    })
}

fn checksum_ok(chain: &str, addr: &str) -> bool {
    match chain {
        "BTC" => segwit_or_base58check_ok(addr, "bc"),
        "LTC" => segwit_or_base58check_ok(addr, "ltc"),
        "BCH" if addr.starts_with(['1', '3']) => base58check_len(addr) == Some(21),
        "DOGE" | "TRON" => base58check_len(addr) == Some(21),
        "ZEC" => base58check_len(addr) == Some(22),
        "STELLAR" => stellar_checksum_ok(addr),
        "THOR" => bech32_ok(addr, "thor"),
        "MAYA" => bech32_ok(addr, "maya"),
        "KUJI" => bech32_ok(addr, "kujira"),
        _ => true,
    }
}

fn base32(text: &str) -> Option<Vec<u8>> {
    let (mut held, mut bits, mut bytes) = (0u32, 0, Vec::new());
    for b in text.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'2'..=b'7' => b - b'2' + 26,
            _ => return None,
        };
        held = ((held << 5) | u32::from(value)) & 0xfff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    Some(bytes)
}

/// A Stellar address ends in its own CRC16 (XMODEM, low byte first).
fn stellar_checksum_ok(addr: &str) -> bool {
    let Some(bytes) = base32(addr).filter(|b| b.len() == 35) else {
        return false;
    };
    let (payload, checksum) = bytes.split_at(33);
    let crc = payload.iter().fold(0u16, |crc, byte| {
        (0..8).fold(crc ^ (u16::from(*byte) << 8), |c, _| if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 })
    });
    checksum == crc.to_le_bytes()
}

fn base58check_len(addr: &str) -> Option<usize> {
    dashcore::base58::decode_check(addr).ok().map(|payload| payload.len())
}

fn segwit_or_base58check_ok(addr: &str, hrp: &str) -> bool {
    let lower = addr.to_ascii_lowercase();
    if lower.starts_with(&format!("{hrp}1")) {
        bech32::segwit::decode(&lower).is_ok_and(|(h, _, _)| h.as_str() == hrp)
    } else {
        base58check_len(addr) == Some(21)
    }
}

fn bech32_ok(addr: &str, hrp: &str) -> bool {
    CheckedHrpstring::new::<Bech32>(&addr.to_ascii_lowercase())
        .is_ok_and(|checked| checked.hrp().as_str() == hrp)
}

fn validate_btc(addr: &str) -> bool {
    if (26..=35).contains(&addr.len())
        && matches!(addr.as_bytes().first(), Some(b'1' | b'3'))
        && is_base58(addr)
    {
        return true;
    }
    let lower = addr.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("bc1q") {
        return (rest.len() == 38 || rest.len() == 58) && is_bech32_chars(rest);
    }
    if let Some(rest) = lower.strip_prefix("bc1p") {
        return rest.len() == 58 && is_bech32_chars(rest);
    }
    false
}

fn validate_ltc(addr: &str) -> bool {
    if (26..=35).contains(&addr.len())
        && matches!(addr.as_bytes().first(), Some(b'L' | b'M' | b'3'))
        && is_base58(addr)
    {
        return true;
    }
    let lower = addr.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("ltc1q") {
        return (rest.len() == 38 || rest.len() == 58) && is_bech32_chars(rest);
    }
    if let Some(rest) = lower.strip_prefix("ltc1p") {
        return rest.len() == 58 && is_bech32_chars(rest);
    }
    false
}

fn validate_bch(addr: &str) -> bool {
    if (26..=35).contains(&addr.len())
        && matches!(addr.as_bytes().first(), Some(b'1' | b'3'))
        && is_base58(addr)
    {
        return true;
    }
    let lower = addr.to_ascii_lowercase();
    let body = lower.strip_prefix("bitcoincash:").unwrap_or(&lower);
    body.len() == 42
        && matches!(body.as_bytes().first(), Some(b'q' | b'p'))
        && is_bech32_chars(body)
}

fn validate_near(addr: &str) -> bool {
    let lower = addr.to_ascii_lowercase();
    if lower.len() == 64 && is_hex(&lower) {
        return true;
    }
    (2..=64).contains(&lower.len())
        && lower.contains('.')
        && !lower.starts_with('.')
        && !lower.ends_with('.')
        && lower
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

fn validate_ton(addr: &str) -> bool {
    if let Some(hex_part) = addr.strip_prefix("0:") {
        return hex_part.len() == 64 && is_hex(hex_part);
    }
    addr.len() == 48
        && (addr.starts_with("EQ")
            || addr.starts_with("UQ")
            || addr.starts_with("kQ")
            || addr.starts_with("0Q"))
        && addr
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_bech32_exact(addr: &str, prefix: &str, data_len: usize) -> bool {
    let lower = addr.to_ascii_lowercase();
    lower
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.len() == data_len && is_bech32_chars(rest))
}

/// Normalize NEAR Intents blockchain slugs (e.g. `"btc"`, `"cardano"`) into
/// canonical uppercase chain codes (`"BTC"`, `"ADA"`).
pub(crate) fn canonical_chain(near_blockchain: &str) -> String {
    match near_blockchain.to_ascii_lowercase().as_str() {
        "cardano" => "ADA".into(),
        "gnosis" => "GNO".into(),
        "starknet" => "STRK".into(),
        other => other.to_ascii_uppercase(),
    }
}

pub(crate) fn chain_display_name(chain: &str) -> &'static str {
    match chain.to_ascii_uppercase().as_str() {
        "BTC" => "Bitcoin",
        "ETH" => "Ethereum",
        "ARB" => "Arbitrum",
        "BASE" => "Base",
        "OP" => "Optimism",
        "POL" => "Polygon",
        "AVAX" => "Avalanche",
        "BSC" => "BNB Smart Chain",
        "GNO" => "Gnosis",
        "BERA" => "Berachain",
        "MONAD" => "Monad",
        "XLAYER" => "X Layer",
        "SOL" => "Solana",
        "NEAR" => "NEAR",
        "DOGE" => "Dogecoin",
        "LTC" => "Litecoin",
        "BCH" => "Bitcoin Cash",
        "ZEC" => "Zcash",
        "XRP" => "XRP Ledger",
        "ADA" => "Cardano",
        "TRON" => "TRON",
        "TON" => "TON",
        "SUI" => "Sui",
        "STRK" => "Starknet",
        "THOR" => "THORChain",
        "MAYA" => "Maya",
        "KUJI" => "Kujira",
        "STELLAR" => "Stellar",
        "APTOS" => "Aptos",
        "ABS" => "Abstract",
        "SCROLL" => "Scroll",
        "PLASMA" => "Plasma",
        "MOVEMENT" => "Movement",
        "ALEO" => "Aleo",
        "MIDEN" => "Miden",
        "FOGO" => "Fogo",
        "HOOD" => "Robinhood Chain",
        "HYPERCORE" => "HyperCore",
        "ADI" => "ADI Chain",
        "QTC" => "QTC",
        "PRL" => "PRL",
        "DASH" => "Dash",
        _ => "External",
    }
}

/// Format-valid example addresses used only for `dry: true` indicative quotes.
pub(crate) fn example_address(chain: &str) -> Option<&'static str> {
    match chain.to_ascii_uppercase().as_str() {
        "BTC" => Some("bc1qxhgnnp745zryn2ud8hm6k3mygkkpkm35020js0"),
        "ETH" | "ARB" | "AVAX" | "BASE" | "BSC" | "BERA" | "GNO" | "MONAD" | "OP" | "POL"
        | "XLAYER" | "SCROLL" | "PLASMA" | "HOOD" | "ADI" => Some("0x51a1449b3B6D635EddeC781cD47a99221712De97"),
        "BCH" => Some("qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a"),
        "DOGE" => Some("DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L"),
        "LTC" => Some("ltc1qd5wm03t5kcdupjuyq5jffpuacnaqahvfsdu8smf8z0u0pqdqpatqsdrn8h"),
        "SOL" => Some("DYw8jCTfwHNRJhhmFcbXvVDTqWMEVFBX6ZKUmG5CNSKK"),
        "NEAR" => Some("alice.near"),
        "ADA" => Some("addr1qx2fxv2umyhttkxyxp8x0dlpdt3k6cwng5pxj3jhsydzer3n0d3vllmyqwsx5wktcd8cc3sq835lu7drv2xwl2wywfgse35a3x"),
        // Not an account that requires a destination tag: those are never quoted.
        "XRP" => Some("rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH"),
        // Not a token's own contract: USDT is never quoted to it.
        "TRON" => Some("TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL"),
        "TON" => Some("EQDrjaLahLkMB-hMCmkzOyBuHJ139ZUYmPHu6RRBKnbdLIYI"),
        "SUI" => Some("0xd1b72982e40348d069bb1ff701e634c117bb5f741f44dff91e472d3b01461e55"),
        "STRK" => Some("0x049d36570d4e46f48e99674bd3fcc84644ddd6b96f7c741b1562b82f9e004dc7"),
        "ZEC" => Some("t1K79TgQbqu74d6rBmsMu2oFEXEwAmdYiT7"),
        "STELLAR" => Some("GA7QYNF7SOWQ3GLR2BGMZEHXAVIRZA4KVWLTJJFC7MGXUA74P7UJVSGZ"),
        "THOR" => Some("thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jws"),
        "MAYA" => Some("maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_major_chains_and_rejects_cross_chain_and_dash() {
        assert!(validate_external_address("BTC", "bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh").is_ok());
        assert!(validate_external_address("ETH", "0x742d35cC6634c0532925A3b844bc9E7595F0beB1").is_ok());
        assert!(validate_external_address("ARB", "0x742d35cC6634c0532925A3b844bc9E7595F0beB1").is_ok());
        assert!(validate_external_address("SOL", "DYw8jCTfwHNRJhhmFcbXvVDTqWMEVFBX6ZKUmG5CNSKK").is_ok());
        assert!(validate_external_address("NEAR", "alice.near").is_ok());
        assert!(validate_external_address("THOR", "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jws").is_ok());
        assert!(validate_external_address("MAYA", "maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq").is_ok());
        assert!(validate_external_address("TRON", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").is_ok());
        assert!(validate_external_address("XRP", "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh").is_ok());

        // Dash addresses rejected for external chains (even permissive Base58 ones like SOL).
        assert!(validate_external_address("BTC", "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T").is_err());
        assert!(validate_external_address("SOL", "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T").is_err());
        // EVM address rejected for non-EVM chain.
        assert!(validate_external_address("BTC", "0x742d35cC6634c0532925A3b844bc9E7595F0beB1").is_err());
        assert!(validate_external_address("NEAR", "0x742d35cC6634c0532925A3b844bc9E7595F0beB1").is_err());
    }

    #[test]
    fn accepts_addresses_with_valid_checksums() {
        for (chain, addr) in [
            ("BTC", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"),
            ("BTC", "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4"),
            ("BTC", "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq"),
            ("BTC", "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3"),
            ("BTC", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0"),
            ("BTC", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
            ("BTC", "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy"),
            ("LTC", "ltc1qd5wm03t5kcdupjuyq5jffpuacnaqahvfsdu8smf8z0u0pqdqpatqsdrn8h"),
            ("LTC", "LM2WMpR1Rp6j3Sa59cMXMs1SPzj9eXpGc1"),
            ("LTC", "MGv9cSYnaRSTZNzYaN7bhbgmozoGkKBvCn"),
            ("BCH", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"),
            ("DOGE", "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L"),
            ("ZEC", "t1K79TgQbqu74d6rBmsMu2oFEXEwAmdYiT7"),
            ("TRON", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"),
            ("THOR", "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jws"),
            ("MAYA", "maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq"),
            ("KUJI", "kujira166n4w5039meulfa3p6ydg60ve6ueac7tgy53k9"),
        ] {
            assert_eq!(validate_external_address(chain, addr), Ok(()), "{chain} {addr}");
        }
    }

    #[test]
    fn rejects_a_mistyped_character_as_a_typo() {
        for (chain, addr) in [
            ("BTC", "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx"),
            ("BTC", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj2"),
            ("BTC", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kemeawh"),
            ("BTC", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqh2y7hd"),
            ("BTC", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb"),
            ("BTC", "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLz"),
            ("LTC", "ltc1qd5wm03t5kcdupjuyq5jffpuacnaqahvfsdu8smf8z0u0pqdqpatqsdrn8g"),
            ("LTC", "LM2WMpR1Rp6j3Sa59cMXMs1SPzj9eXpGc2"),
            ("DOGE", "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7M"),
            ("ZEC", "t1K79TgQbqu74d6rBmsMu2oFEXEwAmdYiT8"),
            ("TRON", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6u"),
            ("THOR", "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jwq"),
            ("MAYA", "maya1x9jj85ugrpf8j0nhq9p7c4qjn9a2ufnhmlvt5e"),
        ] {
            assert_eq!(
                validate_external_address(chain, addr),
                Err(format!(
                    "That {} address has a typo. Check it and try again.",
                    chain_display_name(chain)
                )),
                "{chain} {addr}"
            );
        }
    }

    /// EIP-55's own test addresses, on every chain that uses them.
    #[test]
    fn a_mixed_case_evm_address_is_checked_and_one_case_carries_no_checksum() {
        const VECTORS: [&str; 8] = [
            "0x52908400098527886E0F7030069857D2E4169EE7",
            "0x8617E340B3D01FA5F11F306F4090FD50E238070D",
            "0xde709f2102306220921060314715629080e2fb77",
            "0x27b1fdb04752bbc536007a920d24acb045561c26",
            "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
            "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
            "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
            "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
        ];
        for chain in [
            "ETH", "ARB", "AVAX", "BASE", "BSC", "BERA", "MONAD", "POL", "OP", "GNO", "XLAYER", "SCROLL",
            "PLASMA", "HOOD", "ADI",
        ] {
            let typo = Err(format!(
                "That {} address has a typo. Check it and try again.",
                chain_display_name(chain)
            ));
            for addr in VECTORS {
                assert_eq!(validate_external_address(chain, addr), Ok(()), "{chain} {addr}");
                let hex = &addr[2..];
                for one_case in [
                    format!("0x{}", hex.to_ascii_lowercase()),
                    format!("0x{}", hex.to_ascii_uppercase()),
                ] {
                    assert_eq!(validate_external_address(chain, &one_case), Ok(()), "{one_case}");
                }
            }
            // One digit changed, two swapped, and one letter in the other case.
            for addr in [
                "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAec",
                "0x5aAeb6053F3E94C9b9A09f33669453E7Ef1BeAed",
                "0x5aaeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
            ] {
                assert_eq!(validate_external_address(chain, addr), typo, "{chain} {addr}");
            }
        }
    }

    #[test]
    fn a_mistyped_stellar_and_a_cut_off_starknet_address_are_refused() {
        let stellar = example_address("STELLAR").unwrap();
        assert_eq!(
            validate_external_address("STELLAR", &stellar.replace("GMZ", "GMB")),
            Err("That Stellar address has a typo. Check it and try again.".into())
        );
        assert_eq!(validate_external_address("STELLAR", "CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75"), Ok(()));
        for wrong in [format!("{stellar}?memo=1"), format!("{stellar}:1"), stellar.to_ascii_lowercase(), stellar[..55].to_owned()] {
            assert!(validate_external_address("STELLAR", &wrong).is_err(), "{wrong}");
        }
        for chain in ["STRK", "SUI"] {
            let full = example_address(chain).unwrap();
            assert_eq!(validate_external_address(chain, full), Ok(()));
            assert!(validate_external_address(chain, &full[..20]).is_err(), "{chain}");
        }
    }

    #[test]
    fn chains_the_provider_lists_have_names() {
        assert_eq!(chain_display_name(&canonical_chain("stellar")), "Stellar");
        for slug in [
            "abs", "adi", "aleo", "aptos", "arb", "avax", "base", "bch", "bera", "bsc", "btc", "cardano", "doge", "eth", "fogo", "gnosis", "hood",
            "hypercore", "ltc", "miden", "monad", "movement", "near", "op", "plasma", "pol", "prl", "qtc", "scroll", "sol", "starknet", "sui",
            "ton", "tron", "xlayer", "xrp", "zec",
        ] {
            assert_ne!(chain_display_name(&canonical_chain(slug)), "External", "{slug}");
        }
    }

    #[test]
    fn example_addresses_validate() {
        for chain in [
            "BTC", "ETH", "GNO", "SCROLL", "PLASMA", "HOOD", "ADI", "BCH", "DOGE", "LTC", "SOL", "NEAR", "ADA", "XRP", "TRON", "TON", "SUI", "STRK", "ZEC", "STELLAR", "THOR", "MAYA",
        ] {
            let addr = example_address(chain).expect("example");
            assert_eq!(validate_external_address(chain, addr), Ok(()), "{chain} {addr}");
        }
    }
}
