//! The payment protocol's HTTP: GET the `PaymentRequest`, POST the
//! `Payment`, read the `PaymentACK` (BIP71 media types). Both directions
//! use the URL policy (https), a 30-second timeout and BIP70's 50,000-byte
//! limit on the answer, counted as it streams in. The GET follows at most
//! three redirects, each to a URL the policy allows; the POST follows none,
//! so the `Payment` (and its refund address) goes to the payment URL only.
//!
//! No request goes to an IP literal, and where the wallet resolves a
//! request's host itself (its URL's or a redirect's), it connects only to
//! public addresses: nobody's URL makes the wallet connect to a local or
//! private one. A guarded transport (`Transport::guarded`, for a request URL
//! a provider's answer named) also reaches only hosts under its domains.
//! Both go through a configured proxy as the app's other calls do
//! (`crate::https::client_builder`). The proxy then resolves the request's
//! host, and which addresses it connects to is up to it. Its own name may
//! have a private address, unless the request goes to that name or, guarded,
//! it is under the domains.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dw_bip70::{
    ACK_MEDIA_TYPE, MAX_MESSAGE_BYTES, PAYMENT_MEDIA_TYPE, REQUEST_MEDIA_TYPE, UrlPolicy,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{Client, Response, Url, redirect};

/// The User-Agent the app's other HTTP clients send.
const USER_AGENT: &str = concat!("DashPayDesktop/", env!("CARGO_PKG_VERSION"));
pub(crate) const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FetchFailure {
    /// A URL the policy refuses.
    Insecure,
    /// No answer: no connection, TLS failed, or no response in time.
    Unreachable,
    /// The server answered with a redirect: one not followed (to a URL the
    /// policy refuses, one too many, or any on the POST), or one followed
    /// to a server that did not answer.
    Redirect,
    /// An HTTP status outside 2xx.
    Status(u16),
    /// An answer of another media type.
    WrongType,
    TooLarge,
    /// A 2xx answer whose body broke off.
    Interrupted,
}

impl FetchFailure {
    /// The server never answered: the only failure after which a link's
    /// own address may be offered.
    pub(crate) fn unanswered(&self) -> bool {
        *self == FetchFailure::Unreachable
    }

    fn of_send(e: &reqwest::Error, redirected: bool) -> FetchFailure {
        match e.is_redirect() || redirected {
            true => FetchFailure::Redirect,
            false => FetchFailure::Unreachable,
        }
    }
}

/// Tests: the addresses a name resolves to, in place of the system's.
#[cfg(test)]
pub(crate) type Lookup = fn(&str) -> Vec<IpAddr>;

#[derive(Clone)]
pub(crate) struct Transport {
    policy: UrlPolicy,
    domains: Option<&'static [&'static str]>,
    #[cfg(test)]
    lookup: Option<Lookup>,
    #[cfg(test)]
    proxy: Option<Url>,
    #[cfg(test)]
    allow_loopback: bool,
}

impl Transport {
    pub(crate) fn new(policy: UrlPolicy) -> Transport {
        Transport::with_domains(policy, None)
    }

    /// A transport reaching only hosts under `domains`, by name, at public
    /// addresses.
    pub(crate) fn guarded(policy: UrlPolicy, domains: &'static [&'static str]) -> Transport {
        Transport::with_domains(policy, Some(domains))
    }

    fn with_domains(policy: UrlPolicy, domains: Option<&'static [&'static str]>) -> Transport {
        Transport {
            policy,
            domains,
            #[cfg(test)]
            lookup: None,
            #[cfg(test)]
            proxy: None,
            #[cfg(test)]
            allow_loopback: policy == UrlPolicy::AllowHttpLoopback,
        }
    }

    /// Tests: names resolve through `lookup`, and connections go through
    /// `proxy` when given.
    #[cfg(test)]
    pub(crate) fn for_tests(mut self, lookup: Lookup, proxy: Option<Url>) -> Transport {
        self.lookup = Some(lookup);
        self.proxy = proxy;
        self
    }

    /// Tests: install a resolver seam without allowing loopback addresses.
    #[cfg(test)]
    fn for_tests_strict(mut self, lookup: Lookup) -> Transport {
        self.lookup = Some(lookup);
        self.allow_loopback = false;
        self
    }

    /// Whether `url` is https (as the policy allows) and, guarded, names a
    /// host under the domains: never an IP literal. The tests' loopback stub
    /// passes under the tests' policy only.
    pub(crate) fn allows(&self, url: &Url) -> bool {
        if self.policy.check(url.as_str()).is_err() {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host_without_brackets = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = host_without_brackets.parse::<IpAddr>() {
            #[cfg(test)]
            if self.allow_loopback && is_test_loopback(ip) {
                return true;
            }
            #[cfg(not(test))]
            let _ = ip;
            return false;
        }
        let Some(domains) = self.domains else {
            return true;
        };
        under(domains, host)
    }

    pub(crate) fn policy(&self) -> UrlPolicy {
        self.policy
    }

    /// A client following redirects only when given `redirected`, which it
    /// sets on the first redirect it is answered with. `url` and each
    /// redirect it follows name the hosts it may reach at public addresses
    /// only.
    fn client(
        &self,
        url: &Url,
        redirected: Option<Arc<AtomicBool>>,
    ) -> Result<Client, FetchFailure> {
        let this = self.clone();
        let guarded = match self.domains {
            Some(domains) => Guarded::Under(domains),
            None => Guarded::Hosts(Arc::default()),
        };
        guarded.add(url);
        let resolver = PublicOnly {
            guarded: guarded.clone(),
            #[cfg(test)]
            lookup: self.lookup,
            #[cfg(test)]
            allow_loopback: self.allow_loopback,
        };
        crate::updates::install_crypto_provider();
        let redirects = match redirected {
            Some(redirected) => redirect::Policy::custom(move |attempt| {
                redirected.store(true, Ordering::Relaxed);
                // `previous` holds the first URL too.
                if attempt.previous().len() > MAX_REDIRECTS {
                    attempt.error("too many redirects")
                } else if !this.allows(attempt.url()) {
                    attempt.error("a redirect to a URL that is not allowed")
                } else {
                    guarded.add(attempt.url());
                    attempt.follow()
                }
            }),
            None => redirect::Policy::none(),
        };
        let mut builder = crate::https::client_builder();
        builder = builder.dns_resolver(Arc::new(resolver));
        #[cfg(test)]
        if let Some(proxy) = &self.proxy {
            builder = builder
                .proxy(reqwest::Proxy::all(proxy.clone()).map_err(|_| FetchFailure::Unreachable)?);
        }
        builder
            .user_agent(USER_AGENT)
            .timeout(TIMEOUT)
            // One request each: a Payment is never posted twice by the client.
            .retry(reqwest::retry::never())
            .redirect(redirects)
            .build()
            .map_err(|_| FetchFailure::Unreachable)
    }

    /// GETs a `PaymentRequest`, with the URL that answered after any
    /// redirects.
    pub(crate) async fn fetch_request(&self, url: &Url) -> Result<(Vec<u8>, Url), FetchFailure> {
        if !self.allows(url) {
            return Err(FetchFailure::Insecure);
        }
        let redirected = Arc::new(AtomicBool::new(false));
        let response = self
            .client(url, Some(Arc::clone(&redirected)))?
            .get(url.clone())
            .header(ACCEPT, REQUEST_MEDIA_TYPE)
            .send()
            .await
            .map_err(|e| FetchFailure::of_send(&e, redirected.load(Ordering::Relaxed)))?;
        let served_by = response.url().clone();
        Ok((read(response, REQUEST_MEDIA_TYPE).await?, served_by))
    }

    /// POSTs a `Payment` and returns the `PaymentACK`'s bytes. A redirect
    /// is not followed (it reads as `Redirect`): the `Payment` is not sent
    /// on to a URL the request did not name.
    pub(crate) async fn post_payment(
        &self,
        url: &Url,
        payment: Vec<u8>,
    ) -> Result<Vec<u8>, FetchFailure> {
        if !self.allows(url) {
            return Err(FetchFailure::Insecure);
        }
        let response = self
            .client(url, None)?
            .post(url.clone())
            .header(CONTENT_TYPE, PAYMENT_MEDIA_TYPE)
            .header(ACCEPT, ACK_MEDIA_TYPE)
            .body(payment)
            .send()
            .await
            .map_err(|_| FetchFailure::Unreachable)?;
        read(response, ACK_MEDIA_TYPE).await
    }
}

/// The body of a 2xx answer of media type `media_type`, at most
/// `MAX_MESSAGE_BYTES`.
async fn read(mut response: Response, media_type: &str) -> Result<Vec<u8>, FetchFailure> {
    let status = response.status();
    if !status.is_success() {
        return Err(match status.is_redirection() {
            true => FetchFailure::Redirect,
            false => FetchFailure::Status(status.as_u16()),
        });
    }
    let content_type = (response.headers().get(CONTENT_TYPE))
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        });
    if content_type.as_deref() != Some(media_type) {
        return Err(FetchFailure::WrongType);
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_MESSAGE_BYTES as u64)
    {
        return Err(FetchFailure::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| FetchFailure::Interrupted)?
    {
        if body.len() + chunk.len() > MAX_MESSAGE_BYTES {
            return Err(FetchFailure::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Whether `host` is one of `domains` or a name under one.
fn under(domains: &[&str], host: &str) -> bool {
    let host = plain(host);
    domains
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn plain(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// The names a client may reach at public addresses only. Any other name it
/// asks for is its proxy's.
#[derive(Clone)]
enum Guarded {
    Under(&'static [&'static str]),
    /// The hosts of one request: its URL's and those it is redirected to.
    Hosts(Arc<Mutex<Vec<String>>>),
}

impl Guarded {
    fn add(&self, url: &Url) {
        if let (Guarded::Hosts(hosts), Some(host)) = (self, url.host_str()) {
            let mut hosts = hosts.lock().unwrap_or_else(|e| e.into_inner());
            hosts.push(plain(host));
        }
    }

    fn covers(&self, name: &str) -> bool {
        match self {
            Guarded::Under(domains) => under(domains, name),
            Guarded::Hosts(hosts) => {
                let hosts = hosts.lock().unwrap_or_else(|e| e.into_inner());
                hosts.contains(&plain(name))
            }
        }
    }
}

/// Resolves guarded names to public addresses only.
struct PublicOnly {
    guarded: Guarded,
    #[cfg(test)]
    lookup: Option<Lookup>,
    #[cfg(test)]
    allow_loopback: bool,
}

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let guarded = self.guarded.covers(&host);
        #[cfg(test)]
        let lookup = self.lookup;
        #[cfg(test)]
        let allow_loopback = self.allow_loopback;
        Box::pin(async move {
            #[cfg(test)]
            let found = match lookup {
                Some(lookup) => lookup(&host)
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, 0))
                    .collect(),
                None => system_lookup(host).await?,
            };
            #[cfg(not(test))]
            let found = system_lookup(host).await?;
            let reachable: Vec<SocketAddr> = found
                .into_iter()
                .filter(|a| {
                    if !guarded || is_public(a.ip()) {
                        return true;
                    }
                    #[cfg(test)]
                    return allow_loopback && is_test_loopback(a.ip());
                    #[cfg(not(test))]
                    false
                })
                .collect();
            if reachable.is_empty() {
                return Err("the name has no public address".into());
            }
            Ok(Box::new(reachable.into_iter()) as Addrs)
        })
    }
}

async fn system_lookup(
    host: String,
) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    let found = tokio::task::spawn_blocking(move || {
        (host.as_str(), 0)
            .to_socket_addrs()
            .map(Iterator::collect::<Vec<SocketAddr>>)
    })
    .await
    .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)??;
    Ok(found)
}

#[cfg(test)]
fn is_test_loopback(ip: IpAddr) -> bool {
    ip == IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
}

/// IANA's IPv4 special-purpose blocks, and multicast: refused whole,
/// globally reachable or not (no provider host lives in one).
const V4_SPECIAL: &[([u8; 4], u8)] = &[
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 31, 196, 0], 24),
    ([192, 52, 193, 0], 24),
    ([192, 88, 99, 0], 24),
    ([192, 168, 0, 0], 16),
    ([192, 175, 48, 0], 24),
    ([198, 18, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
];

/// An address on the public internet. IPv4: outside every special-purpose
/// block. IPv6: global unicast (`2000::/3`) only, outside the IETF protocol
/// assignments (`2001::/23`, Teredo and ORCHID among them) and the
/// documentation blocks (`2001:db8::/32`, `3fff::/20`); 6to4 (`2002::/16`)
/// and the well-known NAT64 prefix (`64:ff9b::/96`) only around a public
/// IPv4 address. Nothing else: mapped, compatible, local NAT64, unique
/// local, link-local, multicast.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let bits = u32::from(a);
            !V4_SPECIAL
                .iter()
                .any(|&(net, len)| bits >> (32 - len) == u32::from_be_bytes(net) >> (32 - len))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            let embedded = |hi: u16, lo: u16| {
                IpAddr::V4(std::net::Ipv4Addr::from(
                    (u32::from(hi) << 16) | u32::from(lo),
                ))
            };
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_public(embedded(s[6], s[7]));
            }
            if s[0] & 0xe000 != 0x2000 {
                return false;
            }
            if s[0] == 0x2002 {
                return is_public(embedded(s[1], s[2]));
            }
            let protocol_assignments = s[0] == 0x2001 && s[1] < 0x0200;
            let documentation =
                (s[0] == 0x2001 && s[1] == 0x0db8) || (s[0] == 0x3fff && s[1] < 0x1000);
            !(protocol_assignments || documentation)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private_addresses(_: &str) -> Vec<IpAddr> {
        [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ]
        .into_iter()
        .map(|ip| ip.parse().unwrap())
        .collect()
    }

    fn public_address(_: &str) -> Vec<IpAddr> {
        vec!["8.8.8.8".parse().unwrap()]
    }

    #[test]
    fn private_addresses_are_rejected_by_the_general_resolver() {
        let refused = [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ];
        let transport = Transport::new(UrlPolicy::HttpsOnly).for_tests_strict(private_addresses);
        for ip in refused {
            let host = if ip.contains(':') {
                format!("[{ip}]")
            } else {
                ip.to_owned()
            };
            let url = Url::parse(&format!("https://{host}/request")).unwrap();
            assert!(
                !transport.allows(&url),
                "literal address must be refused: {ip}"
            );
        }
        let resolver = PublicOnly {
            guarded: Guarded::Hosts(Arc::new(Mutex::new(vec!["merchant.test".into()]))),
            lookup: transport.lookup,
            allow_loopback: transport.allow_loopback,
        };
        let result =
            tauri::async_runtime::block_on(resolver.resolve("merchant.test".parse().unwrap()));
        assert!(
            result.is_err(),
            "private addresses must never be returned to the client"
        );
    }

    #[test]
    fn a_public_address_is_returned_by_the_general_resolver() {
        let transport = Transport::new(UrlPolicy::HttpsOnly).for_tests_strict(public_address);
        let resolver = PublicOnly {
            guarded: Guarded::Hosts(Arc::new(Mutex::new(vec!["merchant.test".into()]))),
            lookup: transport.lookup,
            allow_loopback: transport.allow_loopback,
        };
        let addrs =
            tauri::async_runtime::block_on(resolver.resolve("merchant.test".parse().unwrap()))
                .unwrap()
                .collect::<Vec<_>>();
        assert_eq!(addrs, vec!["8.8.8.8:0".parse().unwrap()]);
    }

    #[test]
    fn a_requests_host_is_guarded_in_any_spelling() {
        let hosts = Guarded::Hosts(Arc::default());
        hosts.add(&Url::parse("https://Merchant.test/request").unwrap());
        for name in ["merchant.test", "Merchant.TEST", "merchant.test."] {
            assert!(hosts.covers(name), "{name}");
        }
        for name in ["proxy.test", "pay.merchant.test", "test"] {
            assert!(!hosts.covers(name), "{name}");
        }
    }

    /// A listener at a loopback address, as the proxy or the merchant.
    async fn listener() -> (tokio::net::TcpListener, u16) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    fn at_loopback(_: &str) -> Vec<IpAddr> {
        vec!["127.0.0.1".parse().unwrap()]
    }

    fn through(proxy: &str, port: u16) -> Transport {
        let proxy = Url::parse(&format!("http://{proxy}:{port}")).unwrap();
        Transport::new(UrlPolicy::HttpsOnly).for_tests(at_loopback, Some(proxy))
    }

    async fn first_line(stream: &mut tokio::net::TcpStream) -> String {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).await.unwrap();
        line
    }

    /// #2684: a proxy whose name has a private address carries requests and
    /// payments, also beside a merchant of a similar name, and it alone
    /// resolves the merchant.
    #[tokio::test]
    async fn a_proxy_with_a_private_address_carries_requests_and_payments() {
        for (proxy, merchant) in [
            ("proxy.corp.test", "merchant.test"),
            ("proxy.merchant.test", "merchant.test"),
            ("corp.test", "pay.corp.test"),
        ] {
            for post in [false, true] {
                let (listener, port) = listener().await;
                let transport = through(proxy, port);
                let url = Url::parse(&format!("https://{merchant}/request")).unwrap();
                let call = async {
                    match post {
                        true => transport.post_payment(&url, Vec::new()).await.map(|_| ()),
                        false => transport.fetch_request(&url).await.map(|_| ()),
                    }
                };
                let line = async { first_line(&mut listener.accept().await.unwrap().0).await };
                tokio::select! {
                    ended = call => panic!("{proxy} got no connection: {ended:?}"),
                    line = line => assert_eq!(line, format!("CONNECT {merchant}:443 HTTP/1.1\r\n")),
                }
            }
        }
    }

    /// A request's own host stays public only: resolved by the wallet, or
    /// named like the proxy.
    #[tokio::test]
    async fn a_request_to_a_private_name_connects_nowhere() {
        for proxy in [None, Some("merchant.test"), Some("Merchant.Test.")] {
            let (listener, port) = listener().await;
            let (transport, url) = match proxy {
                Some(proxy) => (through(proxy, port), "https://merchant.test/request".into()),
                None => (
                    Transport::new(UrlPolicy::HttpsOnly).for_tests(at_loopback, None),
                    format!("https://merchant.test:{port}/request"),
                ),
            };
            let url = Url::parse(&url).unwrap();
            let refused = async {
                let get = transport.fetch_request(&url).await.map(|_| ());
                (
                    get,
                    transport.post_payment(&url, Vec::new()).await.map(|_| ()),
                )
            };
            tokio::select! {
                refused = refused => assert_eq!(
                    refused,
                    (Err(FetchFailure::Unreachable), Err(FetchFailure::Unreachable))
                ),
                _ = listener.accept() => panic!("connected beside the proxy {proxy:?}"),
            }
        }
    }

    /// A redirect can't make the proxy's own name a way in: from then on it
    /// is the request's host too.
    #[tokio::test]
    async fn a_redirect_to_the_proxys_private_name_is_not_followed() {
        use tokio::io::AsyncWriteExt;
        let (listener, port) = listener().await;
        let mut transport = through("proxy.corp.test", port);
        transport.policy = UrlPolicy::AllowHttpLoopback;
        let url = Url::parse("http://localhost:1/request").unwrap();
        let proxy = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let line = first_line(&mut stream).await;
            assert_eq!(line, "GET http://localhost:1/request HTTP/1.1\r\n");
            let to = "HTTP/1.1 302 Found\r\nLocation: https://proxy.corp.test/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(to.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
            listener.accept().await
        };
        tokio::select! {
            ended = transport.fetch_request(&url) => {
                assert_eq!(ended.map(|_| ()), Err(FetchFailure::Redirect));
            }
            again = proxy => panic!("the redirect was followed: {again:?}"),
        }
    }
}
