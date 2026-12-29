//! Assets the wallet treats as canonical. A token-list row is one of these only
//! when its chain, symbol and contract all match. The symbol is never trusted
//! to spell the id.

use super::DexAsset;

/// `(chain, symbol, contract)`. EVM contracts compare case-insensitively;
/// every other contract (base58) compares exactly.
const KNOWN_CONTRACTS: &[(&str, &str, &str)] = &[
    ("ETH", "USDC", "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"),
    ("ETH", "USDT", "0xdAC17F958D2ee523a2206206994597C13D831ec7"),
    ("ARB", "USDC", "0xaf88d065e77c8cC2239327C5EDb3A432268e5831"),
    ("BASE", "USDC", "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"),
    ("SOL", "USDC", "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
    ("SOL", "USDT", "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"),
    ("TRON", "USDT", "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t"),
    ("TON", "USDT", "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs"),
    ("SUI", "USDC", "0xdba34672e30cb065b1f93e3ab55318768fd6fef66c15942c9f7cb846e2f900e7::usdc::USDC"),
    ("BSC", "USDT", "0x55d398326f99059fF775485246999027B3197955"),
];

pub(super) fn symbol_has_id_separator(symbol: &str) -> bool {
    symbol.bytes().any(|b| b == b'-' || b == b'.')
}

fn native_symbol(chain: &str) -> &str {
    match chain {
        "ARB" | "BASE" | "OP" | "SCROLL" | "HOOD" => "ETH",
        "PLASMA" => "XPL",
        "BSC" => "BNB",
        "TRON" => "TRX",
        "TON" => "GRAM",
        "STELLAR" => "XLM",
        "THOR" => "RUNE",
        "MAYA" => "CACAO",
        "GNO" => "XDAI",
        "XLAYER" => "OKB",
        "MONAD" => "MON",
        other => other,
    }
}

fn contracts_match(known: &str, got: Option<&str>) -> bool {
    let Some(got) = got else {
        return false;
    };
    if known.as_bytes().get(..2).is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"0x")) {
        known.eq_ignore_ascii_case(got)
    } else {
        known == got
    }
}

/// The contract half of a catalog id, if it has one.
pub(super) fn contract_of_id(id: &str) -> Option<&str> {
    let rest = id.split_once('.')?.1;
    let contract = rest.split_once('-')?.1;
    (!contract.is_empty()).then_some(contract)
}

pub(super) fn is_canonical_row(chain: &str, symbol: &str, contract: Option<&str>) -> bool {
    if symbol_has_id_separator(symbol) {
        return false;
    }
    let chain = chain.to_ascii_uppercase();
    let symbol = symbol.to_ascii_uppercase();
    let contract = contract.map(str::trim).filter(|c| !c.is_empty());
    if KNOWN_CONTRACTS
        .iter()
        .any(|(known_chain, known_symbol, addr)| {
            *known_chain == chain && *known_symbol == symbol && contracts_match(addr, contract)
        })
    {
        return true;
    }
    contract.is_none() && symbol == native_symbol(&chain)
}

pub(super) fn asset_is_canonical(asset: &DexAsset) -> bool {
    is_canonical_row(&asset.chain, &asset.symbol, contract_of_id(&asset.id))
}

/// True when `id` is the spelling of a canonical asset, whatever row produced it.
pub(super) fn id_spells_canonical(id: &str) -> bool {
    if id.contains('~') {
        return false;
    }
    let Some((chain, rest)) = id.split_once('.') else {
        return false;
    };
    if rest.contains('.') {
        return false;
    }
    let (symbol, contract) = match rest.split_once('-') {
        Some((symbol, contract)) => (symbol, Some(contract)),
        None => (rest, None),
    };
    is_canonical_row(chain, symbol, contract)
}
