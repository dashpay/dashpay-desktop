//! App Connect v2 transition signing requests (`dashpay://sign`, DIP
//! pasta-app-connect, "sign URI").
//!
//! Format:
//! `dashpay://sign?v=2&n=<m|t|d>&exp=<unix seconds>&st=<base64url(unsigned transition)>[&app=<base58 appId>][&cb=<percent-encoded https URL>]`

use crate::connect::{
    Callback, NetworkSel, Params, Refusal, base64url_decode, base64url_encode, dashpay_host,
};
use crate::deeplink::base58;

/// Whole `dashpay://sign` URI ceiling when read by the wallet's own scanner or
/// entered/pasted (8 KiB).
pub const MAX_SIGN_URI_BYTES_SCANNER: usize = 8 * 1024;
/// Whole `dashpay://sign` URI ceiling when delivered by the operating system
/// (tapped link or system camera scan; 28 KiB).
pub const MAX_SIGN_URI_BYTES_OS: usize = 28 * 1024;
/// Serialized unsigned state transition length bounds (1 to 20,480 bytes).
pub const MIN_ST_BYTES: usize = 1;
pub const MAX_ST_BYTES: usize = 20 * 1024;
/// Canonical unpadded base64url characters for [`MAX_ST_BYTES`] (`ceil(20480 * 4 / 3)`).
const MAX_ST_CHARS: usize = (MAX_ST_BYTES * 4).div_ceil(3);
/// Maximum ASCII digits for `exp` (Unix seconds).
const MAX_EXP_DIGITS: usize = 11;
/// Maximum time `exp` may lie in the future: 1 hour + 2 minutes.
pub const MAX_EXP_AHEAD_SECS: u64 = 60 * 60 + 2 * 60;
/// Maximum Base58 characters for a 32-byte `app` contract id.
const MAX_APP_ID_CHARS: usize = 45;

const DASHPAY_PREFIX: &str = "dashpay://";
const SIGN_HOST: &str = "sign";

/// Whether a `sign` request's `exp` timestamp is inside the allowed freshness
/// window against a wall clock or block time in Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignAge {
    /// Strictly in the future (`exp > now`) and at most 1 hour + 2 minutes ahead.
    Fresh,
    /// `exp <= now`.
    Expired,
    /// `exp > now + 3720`.
    TooFarAhead,
}

/// A parsed `dashpay://sign` URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignUri {
    pub network: NetworkSel,
    /// Expiry timestamp in Unix seconds.
    pub expires_at_secs: u64,
    /// Decoded unsigned serialized state transition bytes (`1..=20480` bytes).
    pub transition_bytes: Vec<u8>,
    /// Optional 32-byte app contract id for display only.
    pub app_id: Option<[u8; 32]>,
    /// Optional validated `https` return link.
    pub callback: Option<Callback>,
}

impl SignUri {
    /// Judges `exp` against `now_secs` (Unix seconds).
    ///
    /// DIP rule: refused when not in the future (`exp <= now_secs`), or more
    /// than one hour plus two minutes ahead (`exp > now_secs + 3720`).
    pub fn age(&self, now_secs: u64) -> SignAge {
        if self.expires_at_secs <= now_secs {
            SignAge::Expired
        } else if self.expires_at_secs - now_secs > MAX_EXP_AHEAD_SECS {
            SignAge::TooFarAhead
        } else {
            SignAge::Fresh
        }
    }

    /// Canonical `dashpay://sign` URI string, writing parameters in the DIP's
    /// normative order (`v`, `n`, `exp`, `st`, optional `app`, optional `cb`).
    pub fn encode(&self) -> String {
        let mut out = format!(
            "dashpay://sign?v=2&n={}&exp={}&st={}",
            self.network.code(),
            self.expires_at_secs,
            base64url_encode(&self.transition_bytes)
        );
        if let Some(app_id) = &self.app_id {
            out.push_str("&app=");
            out.push_str(&base58(app_id));
        }
        if let Some(cb) = &self.callback {
            out.push_str("&cb=");
            out.push_str(&crate::qurl::to_percent_encoding(cb.url()));
        }
        out
    }
}

/// Whether `s` is a `dashpay://sign` link (only the scheme and host verb are
/// read; [`parse`] decides whether it is valid).
pub fn is_sign_link(s: &str) -> bool {
    dashpay_host(s.trim()).as_deref() == Some(SIGN_HOST)
}

/// Parses a `dashpay://sign` URI with surrounding whitespace trimmed and a
/// whole-URI byte cap (`max_bytes`: [`MAX_SIGN_URI_BYTES_SCANNER`] for scanned
/// or entered input, [`MAX_SIGN_URI_BYTES_OS`] for OS-delivered links).
pub fn parse(uri: &str, max_bytes: usize) -> Result<SignUri, Refusal> {
    let uri = uri.trim();
    if uri.len() > max_bytes {
        return Err(Refusal::invalid("URI is too long"));
    }
    if dashpay_host(uri).as_deref() != Some(SIGN_HOST) {
        return Err(Refusal::invalid("not a dashpay://sign URI"));
    }
    let rest = &uri[DASHPAY_PREFIX.len()..];
    if rest.contains('#') {
        return Err(Refusal::invalid("URI has a fragment"));
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    if rest[..authority_end].chars().count() != SIGN_HOST.len() {
        return Err(Refusal::invalid("URI has userinfo or a port"));
    }
    let after = &rest[authority_end..];
    let (path, query) = after.split_at(after.find('?').unwrap_or(after.len()));
    if !(path.is_empty() || path == "/") {
        return Err(Refusal::invalid("URI has a path"));
    }
    let Some(query) = query.strip_prefix('?') else {
        return Err(Refusal::invalid("URI has no query"));
    };
    let params = Params::read(query, &["n", "v", "exp", "st", "app", "cb"])?;

    let version = params.get("v");
    if version != Some("2") {
        let shown = match version {
            None => "(none)",
            Some(v) if (1..=3).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit()) => v,
            Some(_) => "(unreadable)",
        };
        return Err(Refusal::unsupported(format!("URI version {shown}")));
    }

    let network = params
        .get("n")
        .and_then(NetworkSel::from_code)
        .ok_or_else(|| Refusal::invalid("unknown network"))?;

    let exp_str = params
        .get("exp")
        .filter(|e| !e.is_empty())
        .ok_or_else(|| Refusal::invalid("expiry is missing"))?;
    if exp_str.len() > MAX_EXP_DIGITS || !exp_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refusal::invalid("expiry is malformed"));
    }
    let expires_at_secs = exp_str
        .parse::<u64>()
        .map_err(|_| Refusal::invalid("expiry is malformed"))?;

    let st_encoded = params
        .get("st")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Refusal::invalid("state transition is missing"))?;
    if st_encoded.len() > MAX_ST_CHARS {
        return Err(Refusal::invalid("state transition is too long"));
    }
    let transition_bytes = base64url_decode(st_encoded)
        .ok_or_else(|| Refusal::invalid("state transition is not canonical base64url"))?;
    if !(MIN_ST_BYTES..=MAX_ST_BYTES).contains(&transition_bytes.len()) {
        return Err(Refusal::invalid("state transition length is out of range"));
    }

    let app_id = match params.get("app") {
        None => None,
        Some(raw) => {
            if raw.is_empty() || raw.len() > MAX_APP_ID_CHARS {
                return Err(Refusal::invalid("app id is malformed"));
            }
            let decoded = dashcore::base58::decode(raw)
                .map_err(|_| Refusal::invalid("app id is not base58"))?;
            let id: [u8; 32] = decoded
                .try_into()
                .map_err(|_| Refusal::invalid("app id must be 32 bytes"))?;
            Some(id)
        }
    };

    let callback = params.get("cb").map(Callback::parse).transpose()?;

    Ok(SignUri {
        network,
        expires_at_secs,
        transition_bytes,
        app_id,
        callback,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::Status;
    use crate::deeplink::{DeepLink, classify_link};

    const APP_ID_B58: &str = "Hj6B9qRVHcVB97LZGEQvKm7zFsCP85cuSkEAssc1XWL7";

    fn sample_st() -> Vec<u8> {
        vec![0x01, 0x02, 0x03, 0x04, 0xaa, 0xbb]
    }

    fn sample_uri() -> String {
        format!(
            "dashpay://sign?v=2&n=t&exp=1800000000&st={}&app={APP_ID_B58}&cb=https%3A%2F%2Fgov.dashhq.org%2Fsign%3Fr%3D1",
            base64url_encode(&sample_st())
        )
    }

    #[test]
    fn parses_valid_sign_uri_and_roundtrips() {
        let uri = sample_uri();
        let parsed = parse(&uri, MAX_SIGN_URI_BYTES_SCANNER).unwrap();
        assert_eq!(parsed.network, NetworkSel::Testnet);
        assert_eq!(parsed.expires_at_secs, 1_800_000_000);
        assert_eq!(parsed.transition_bytes, sample_st());
        assert_eq!(
            parsed.app_id.as_ref().map(|a| a.as_slice()),
            Some(dashcore::base58::decode(APP_ID_B58).unwrap().as_slice())
        );
        let cb = parsed.callback.as_ref().unwrap();
        assert_eq!(cb.host(), "gov.dashhq.org");
        assert_eq!(
            cb.with_status(Status::Ok),
            "https://gov.dashhq.org/sign?r=1&ac=ok"
        );
        // Round-trip via encode -> parse
        let reencoded = parsed.encode();
        assert_eq!(
            parse(&reencoded, MAX_SIGN_URI_BYTES_SCANNER).unwrap(),
            parsed
        );
    }

    /// Yappr's `dashpay://sign` vector (APP_CONNECT_PROFILE.md, `sign-vector.json`):
    /// an unsigned IdentityUpdate adding a charter key, with `app` and `cb`.
    pub(crate) const YAPPR_VECTOR_URI: &str = "dashpay://sign?v=2&n=t&exp=1798761600&st=BgAS2oxQJb2pjXqhafyr3Acja8doY0b3bdEAgTf8elodPgEBAQAGAAIDAQHFBuZIasZSgf2HK1a5thFwpH9gBWu5nC4OCm3tTeT4gRBzdWJtaXR0ZWRDaGFydGVyACECe2jHSenyI6QP5yelSMVdiOjgJHQKlpQOizlDkLSzC-JBIFk0kzTsm2ADGAmCzRQ0vulwmk_T7YCVuUbounHIG4eXBaa0zemhTlHtDNm58i9T6cTqFs30oXMMryVhGWNIdokAAAAA&app=64VKCEsdQnHvaKxVobZ2x4u93JJzuWi1SSDFdsCbVR9s&cb=https%3A%2F%2Fyap.pr%2Fmoderation-teams%2F%3Fcontract%3Dsocial";
    pub(crate) const YAPPR_VECTOR_ST_HEX: &str = "060012da8c5025bda98d7aa169fcabdc07236bc7686346f76dd1008137fc7a5a1d3e01010100060002030101c506e6486ac65281fd872b56b9b61170a47f60056bb99c2e0e0a6ded4de4f881107375626d6974746564436861727465720021027b68c749e9f223a40fe727a548c55d88e8e024740a96940e8b394390b4b30be2412059349334ec9b6003180982cd1434bee9709a4fd3ed8095b946e8ba71c81b879705a6b4cde9a14e51ed0cd9b9f22f53e9c4ea16cdf4a1730caf2561196348768900000000";

    #[test]
    fn parses_yappr_sign_vector_byte_exact() {
        let parsed = parse(YAPPR_VECTOR_URI, MAX_SIGN_URI_BYTES_SCANNER).unwrap();
        assert_eq!(parsed.network, NetworkSel::Testnet);
        assert_eq!(parsed.expires_at_secs, 1_798_761_600);
        let hex: String = parsed
            .transition_bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, YAPPR_VECTOR_ST_HEX);
        assert_eq!(
            parsed.app_id.map(|a| base58(&a)).as_deref(),
            Some("64VKCEsdQnHvaKxVobZ2x4u93JJzuWi1SSDFdsCbVR9s")
        );
        let cb = parsed.callback.as_ref().unwrap();
        assert_eq!(cb.url(), "https://yap.pr/moderation-teams/?contract=social");
        assert_eq!(
            cb.with_status(Status::Declined),
            "https://yap.pr/moderation-teams/?contract=social&ac=declined"
        );
        assert_eq!(parsed.encode(), YAPPR_VECTOR_URI);
    }

    #[test]
    fn accepts_case_insensitive_scheme_host_trailing_slash_reordered_and_unknown_params() {
        let st = base64url_encode(&sample_st());
        let uri = format!("  DASHPAY://SIGN/?foo=bar&st={st}&exp=1800000100&n=m&v=2&extra=1 \n");
        let parsed = parse(&uri, MAX_SIGN_URI_BYTES_SCANNER).unwrap();
        assert_eq!(parsed.network, NetworkSel::Mainnet);
        assert_eq!(parsed.expires_at_secs, 1_800_000_100);
        assert_eq!(parsed.transition_bytes, sample_st());
        assert_eq!(parsed.app_id, None);
        assert_eq!(parsed.callback, None);
    }

    #[test]
    fn rejects_bad_shape_version_network_exp_st_app_cb() {
        let st = base64url_encode(&sample_st());
        // Wrong or missing version -> unsupported
        for u in [
            format!("dashpay://sign?v=1&n=t&exp=100&st={st}"),
            format!("dashpay://sign?v=3&n=t&exp=100&st={st}"),
            format!("dashpay://sign?n=t&exp=100&st={st}"),
        ] {
            let err = parse(&u, MAX_SIGN_URI_BYTES_SCANNER).unwrap_err();
            assert_eq!(err.status, Status::Unsupported, "{u}");
        }
        // Invalid shapes / params -> invalid
        for u in [
            format!("dashpay://sign:80?v=2&n=t&exp=100&st={st}"),
            format!("dashpay://u@sign?v=2&n=t&exp=100&st={st}"),
            format!("dashpay://sign/extra?v=2&n=t&exp=100&st={st}"),
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}#frag"),
            "dashpay://sign".to_owned(),
            format!("dashpay://sign?v=2&v=2&n=t&exp=100&st={st}"),
            format!("dashpay://sign?v=2&n=x&exp=100&st={st}"),
            format!("dashpay://sign?v=2&n=t&st={st}"),
            format!("dashpay://sign?v=2&n=t&exp=-1&st={st}"),
            format!("dashpay://sign?v=2&n=t&exp=123456789012&st={st}"),
            format!("dashpay://sign?v=2&n=t&exp=abc&st={st}"),
            "dashpay://sign?v=2&n=t&exp=100".to_owned(),
            "dashpay://sign?v=2&n=t&exp=100&st=".to_owned(),
            // Non-canonical base64url (padding or non-zero trailing bits)
            "dashpay://sign?v=2&n=t&exp=100&st=AA==".to_owned(),
            "dashpay://sign?v=2&n=t&exp=100&st=AB".to_owned(),
            // Bad app id (not base58, wrong length, > 45 chars)
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}&app=not0base58"),
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}&app=1234"),
            format!(
                "dashpay://sign?v=2&n=t&exp=100&st={st}&app={}",
                "1".repeat(46)
            ),
            // Bad callback (http, IP, userinfo)
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}&cb=http%3A%2F%2Fgov.dashhq.org"),
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}&cb=https%3A%2F%2F127.0.0.1"),
            format!("dashpay://sign?v=2&n=t&exp=100&st={st}&cb=https%3A%2F%2Fu%40gov.dashhq.org"),
        ] {
            let err = parse(&u, MAX_SIGN_URI_BYTES_SCANNER).unwrap_err();
            assert_eq!(err.status, Status::Invalid, "{u}: {err}");
        }
    }

    #[test]
    fn enforces_scanner_vs_os_uri_limits_and_st_20kib_cap() {
        // 10 KiB transition fits in OS 28 KiB limit, fails scanner 8 KiB limit.
        let medium = vec![0x42u8; 10 * 1024];
        let uri_medium = format!(
            "dashpay://sign?v=2&n=t&exp=1800000000&st={}",
            base64url_encode(&medium)
        );
        assert!(uri_medium.len() > MAX_SIGN_URI_BYTES_SCANNER);
        assert!(uri_medium.len() <= MAX_SIGN_URI_BYTES_OS);
        assert_eq!(
            parse(&uri_medium, MAX_SIGN_URI_BYTES_SCANNER)
                .unwrap_err()
                .status,
            Status::Invalid
        );
        assert_eq!(
            parse(&uri_medium, MAX_SIGN_URI_BYTES_OS)
                .unwrap()
                .transition_bytes,
            medium
        );

        // Exactly 20 KiB transition fits in OS 28 KiB limit.
        let max_st = vec![0x55u8; MAX_ST_BYTES];
        let uri_max = format!(
            "dashpay://sign?v=2&n=t&exp=1800000000&st={}",
            base64url_encode(&max_st)
        );
        assert!(uri_max.len() <= MAX_SIGN_URI_BYTES_OS);
        assert_eq!(
            parse(&uri_max, MAX_SIGN_URI_BYTES_OS)
                .unwrap()
                .transition_bytes
                .len(),
            MAX_ST_BYTES
        );

        // 20 KiB + 1 byte transition is refused even under OS limit.
        let over_st = vec![0x55u8; MAX_ST_BYTES + 1];
        let uri_over = format!(
            "dashpay://sign?v=2&n=t&exp=1800000000&st={}",
            base64url_encode(&over_st)
        );
        assert_eq!(
            parse(&uri_over, MAX_SIGN_URI_BYTES_OS).unwrap_err().status,
            Status::Invalid
        );
    }

    #[test]
    fn exp_freshness_window_matches_dip() {
        let make = |exp| SignUri {
            network: NetworkSel::Testnet,
            expires_at_secs: exp,
            transition_bytes: sample_st(),
            app_id: None,
            callback: None,
        };
        let now = 1_800_000_000;
        assert_eq!(make(now).age(now), SignAge::Expired);
        assert_eq!(make(now - 1).age(now), SignAge::Expired);
        assert_eq!(make(now + 1).age(now), SignAge::Fresh);
        assert_eq!(make(now + MAX_EXP_AHEAD_SECS).age(now), SignAge::Fresh);
        assert_eq!(
            make(now + MAX_EXP_AHEAD_SECS + 1).age(now),
            SignAge::TooFarAhead
        );
    }

    #[test]
    fn classify_routes_dashpay_sign_and_never_needs_newer_wallet() {
        let uri = sample_uri();
        assert!(is_sign_link(&uri));
        assert!(!crate::connect::needs_newer_wallet(&uri));
        assert_eq!(classify_link(&uri), DeepLink::DashSign(uri));
        assert_eq!(
            classify_link("DASHPAY://SIGN?v=2"),
            DeepLink::DashSign("DASHPAY://SIGN?v=2".into())
        );
        // Uphold inside a dashpay://sign query still routes as DashSign, as connect does.
        assert_eq!(
            classify_link("dashpay://sign?v=2&ret=uphold"),
            DeepLink::DashSign("dashpay://sign?v=2&ret=uphold".into())
        );
    }

    #[test]
    fn callback_host_enforces_dns_length_limits() {
        let st = base64url_encode(&sample_st());
        let base = format!("dashpay://sign?v=2&n=t&exp=1800000000&st={st}");
        let bad_cb = Refusal::invalid("callback is not an https URL without credentials");

        let l63 = "a".repeat(63);
        let host_253 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(53));
        assert_eq!(host_253.len(), 253);
        let host_254 = format!("{l63}.{l63}.{l63}.{}.example", "b".repeat(54));
        assert_eq!(host_254.len(), 254);
        let label_63 = format!("{l63}.example");
        let label_64 = format!("{}.example", "a".repeat(64));
        let giant_label = format!("{}.example", "a".repeat(400));

        for host in [
            host_253.as_str(),
            label_63.as_str(),
            "xn--bcher-kva.example",
        ] {
            let uri = format!("{base}&cb=https%3A%2F%2F{host}%2Fsign");
            let parsed = parse(&uri, MAX_SIGN_URI_BYTES_SCANNER).unwrap();
            assert_eq!(parsed.callback.unwrap().host(), host);
        }

        for host in [
            host_254.as_str(),
            label_64.as_str(),
            giant_label.as_str(),
            "a..example",
            "gov.dashhq.org.",
        ] {
            let uri = format!("{base}&cb=https%3A%2F%2F{host}%2Fsign");
            let err = parse(&uri, MAX_SIGN_URI_BYTES_SCANNER).unwrap_err();
            assert_eq!(err, bad_cb, "sign cb host {host}");
        }
    }
}
