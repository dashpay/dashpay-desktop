use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::*;

struct Server {
    host: LogoHost,
    base: String,
    hits: Arc<AtomicUsize>,
}

/// Answers every request with `head` and `body`, counting requests.
fn serve(head: &'static str, body: Vec<u8>) -> Server {
    serve_with(move |_| (head, body.clone()))
}

/// Answers each request with what `answer` gives for its request line.
fn serve_with(answer: impl Fn(&str) -> (&'static str, Vec<u8>) + Send + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&hits);
    thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            counted.fetch_add(1, Ordering::SeqCst);
            let mut reader = BufReader::new(&mut socket);
            let mut request = String::new();
            let _ = reader.read_line(&mut request);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let (head, body) = answer(&request);
            let _ = write!(socket, "{head}\r\nConnection: close\r\n\r\n");
            let _ = socket.write_all(&body);
        }
    });
    Server {
        host: LogoHost {
            scheme: "http",
            host: "127.0.0.1",
            port: Some(port),
            path: "/image/",
            also: None,
        },
        base: format!("http://127.0.0.1:{port}"),
        hits,
    }
}

fn install_tls() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn client() -> Client {
    install_tls();
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn picture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut bytes), format)
        .unwrap();
    bytes
}

fn png_head(len: usize) -> &'static str {
    Box::leak(format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {len}").into_boxed_str())
}

fn decoded(data_url: &str) -> image::DynamicImage {
    let png = STANDARD.decode(data_url.strip_prefix(PREFIX).unwrap()).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    image::load_from_memory_with_format(&png, ImageFormat::Png).unwrap()
}

#[test]
fn only_https_logos_under_the_piggycards_image_path_are_allowed() {
    for good in [
        "https://piggy.cards/image/catalog/brand.png",
        " https://piggy.cards/image/a.jpg?v=2 ",
    ] {
        assert!(PIGGY.parse(good).is_some(), "{good}");
    }
    for bad in [
        "http://piggy.cards/image/a.png",
        "https://piggy.cards:8443/image/a.png",
        "https://cdn.piggy.cards/image/a.png",
        "https://piggy.cards.example.invalid/image/a.png",
        "https://user@piggy.cards/image/a.png",
        "https://user:pass@piggy.cards/image/a.png",
        "https://piggy.cards/images/a.png",
        "https://piggy.cards/a/image/a.png",
        "https://piggy.cards/image/../index.php",
        "https://piggy.cards/image/a.png#x",
        "file:///image/a.png",
        "data:image/png;base64,AAAA",
        "/image/a.png",
        "",
    ] {
        assert!(PIGGY.parse(bad).is_none(), "{bad}");
    }
}

#[tokio::test]
async fn a_logo_on_another_host_is_never_requested() {
    let server = serve(png_head(0), Vec::new());
    let elsewhere = Url::parse("http://localhost/image/a.png").unwrap();
    assert_eq!(fetch(&client(), &server.host, &elsewhere).await, Err(LogoError::Refused));
    let other_path = Url::parse(&format!("{}/other/a.png", server.base)).unwrap();
    assert_eq!(fetch(&client(), &server.host, &other_path).await, Err(LogoError::Refused));
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_good_logo_becomes_a_small_png_data_url() {
    for (format, width, height) in [
        (ImageFormat::Png, 300, 150),
        (ImageFormat::Jpeg, 64, 64),
        (ImageFormat::Gif, 200, 400),
    ] {
        let body = picture(width, height, format);
        let server = serve(png_head(body.len()), body);
        let url = Url::parse(&format!("{}/image/brand", server.base)).unwrap();
        let logo = fetch(&client(), &server.host, &url).await.unwrap();
        let image = decoded(&logo);
        assert!(image.width() <= SIDE && image.height() <= SIDE, "{format:?}");
        assert!(image.width() == width.min(SIDE) || image.height() == height.min(SIDE));
    }
}

#[tokio::test]
async fn an_oversized_logo_is_refused() {
    let body = vec![0x89; MAX_BYTES + 1];
    let declared = serve(png_head(body.len()), body.clone());
    let url = Url::parse(&format!("{}/image/big.png", declared.base)).unwrap();
    assert_eq!(fetch(&client(), &declared.host, &url).await, Err(LogoError::Oversize));

    let undeclared = serve("HTTP/1.1 200 OK\r\nContent-Type: image/png", body);
    let url = Url::parse(&format!("{}/image/big.png", undeclared.base)).unwrap();
    assert_eq!(fetch(&client(), &undeclared.host, &url).await, Err(LogoError::Oversize));
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let body = picture(16, 16, ImageFormat::Png);
    let server = serve_with(move |request| {
        if request.contains("/image/moved.png") {
            ("HTTP/1.1 302 Found\r\nLocation: /image/target.png\r\nContent-Length: 0", Vec::new())
        } else {
            (png_head(body.len()), body.clone())
        }
    });
    let url = Url::parse(&format!("{}/image/moved.png", server.base)).unwrap();
    assert_eq!(fetch(&client(), &server.host, &url).await, Err(LogoError::Status));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    install_tls();
    let following = Client::builder().build().unwrap();
    assert_eq!(fetch(&following, &server.host, &url).await, Err(LogoError::Status));
    assert_eq!(server.hits.load(Ordering::SeqCst), 3);
    let target = Url::parse(&format!("{}/image/target.png", server.base)).unwrap();
    assert!(fetch(&client(), &server.host, &target).await.is_ok());
}

#[tokio::test]
async fn content_that_is_not_an_image_is_refused() {
    let html = b"<html><body>not a logo</body></html>".to_vec();
    let mut truncated = picture(40, 40, ImageFormat::Png);
    truncated.truncate(truncated.len() / 2);
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec();
    for body in [html, truncated, svg] {
        let server = serve(png_head(body.len()), body);
        let url = Url::parse(&format!("{}/image/a.png", server.base)).unwrap();
        assert_eq!(fetch(&client(), &server.host, &url).await, Err(LogoError::NotImage));
    }
}

#[test]
fn a_huge_picture_in_a_small_file_is_refused() {
    let image = image::GrayImage::new(MAX_SIDE + 1, 1);
    let mut body = Vec::new();
    image::DynamicImage::ImageLuma8(image)
        .write_to(&mut Cursor::new(&mut body), ImageFormat::Png)
        .unwrap();
    assert!(body.len() < MAX_BYTES);
    assert_eq!(reencode(&body), Err(LogoError::NotImage));
}

#[tokio::test]
async fn a_brand_logo_is_fetched_once_and_only_from_its_catalog_source() {
    let body = picture(32, 32, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let logos = Logos::new(server.host);
    assert_eq!(logos.logo(&client(), "45", || true).await, None);
    logos.remember(HashMap::from([
        ("45".to_owned(), Url::parse(&format!("{}/image/45.png", server.base)).unwrap()),
        ("46".to_owned(), Url::parse("https://example.invalid/image/46.png").unwrap()),
    ]));
    let first = logos.logo(&client(), "45", || true).await.unwrap();
    assert_eq!(logos.logo(&client(), "45", || true).await.as_deref(), Some(first.as_str()));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(logos.logo(&client(), "46", || true).await, None);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn only_decisive_answers_are_cached() {
    let missing = serve("HTTP/1.1 404 Not Found\r\nContent-Length: 0", Vec::new());
    let busy = serve("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0", Vec::new());
    for (server, hits) in [(missing, 1), (busy, 2)] {
        let logos = Logos::new(server.host);
        let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();
        logos.remember(HashMap::from([("45".to_owned(), url)]));
        assert_eq!(logos.logo(&client(), "45", || true).await, None);
        assert_eq!(logos.logo(&client(), "45", || true).await, None);
        assert_eq!(server.hits.load(Ordering::SeqCst), hits);
    }
}

#[tokio::test]
async fn a_logo_is_not_fetched_once_gift_cards_are_no_longer_allowed() {
    let body = picture(16, 16, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let logos = Logos::new(server.host);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();
    logos.remember(HashMap::from([("45".to_owned(), url)]));
    assert_eq!(logos.logo(&client(), "45", || false).await, None);
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    assert!(logos.logo(&client(), "45", || true).await.is_some());
}

#[test]
fn a_new_catalog_replaces_the_logo_sources() {
    let logos = Logos::new(PIGGY);
    let url = |name: &str| Url::parse(&format!("https://piggy.cards/image/{name}.png")).unwrap();
    logos.remember(HashMap::from([("45".to_owned(), url("a")), ("88".to_owned(), url("b"))]));
    logos.remember(HashMap::from([("45".to_owned(), url("c"))]));
    let sources = logos.sources.lock().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources["45"], url("c"));
}

#[tokio::test]
async fn logo_sources_load_once_until_the_catalog_changes() {
    let logos = Logos::new(PIGGY);
    let loads = AtomicUsize::new(0);
    let url = Url::parse("https://piggy.cards/image/45.png").unwrap();
    let load = || async {
        loads.fetch_add(1, Ordering::SeqCst);
        Some(HashMap::from([("45".to_owned(), url.clone())]))
    };
    logos.load_sources(load).await;
    logos.load_sources(load).await;
    assert_eq!(loads.load(Ordering::SeqCst), 1);
    assert_eq!(logos.sources.lock().unwrap()["45"], url);
    logos.catalog_changed();
    logos.load_sources(load).await;
    assert_eq!(loads.load(Ordering::SeqCst), 2);
    logos.catalog_changed();
    logos.load_sources(|| async { None }).await;
    logos.load_sources(load).await;
    assert_eq!(loads.load(Ordering::SeqCst), 2, "a failed load waits before it is tried again");
}

#[cfg_attr(windows, ignore = "dw_fs::PrivateCacheDir is Unix-only: Windows keeps logos in memory")]
#[tokio::test]
async fn disk_cache_reuses_downloaded_logos_across_restarts() {
    let root = dw_testutil::private_tempdir();
    let cache_dir = root.path().join("gift-card-logos");
    let body = picture(48, 48, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();

    let first_run = Logos::new(server.host);
    first_run.remember(HashMap::from([("45".to_owned(), url.clone())]));
    let logo1 = first_run
        .logo_cached(&client(), "45", Some(&cache_dir), || true)
        .await
        .unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    let after_restart = Logos::new(server.host);
    after_restart.remember(HashMap::from([("45".to_owned(), url)]));
    let logo2 = after_restart
        .logo_cached(&client(), "45", Some(&cache_dir), || true)
        .await
        .unwrap();
    assert_eq!(logo1, logo2);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1, "served from local disk cache without network");
}

#[cfg(unix)]
#[tokio::test]
async fn disk_cache_skips_symlinked_directory_without_writing_outside() {
    let root = dw_testutil::private_tempdir();
    let outside = root.path().join("outside");
    dw_fs::create_private_dir(&outside).unwrap();
    let linked = root.path().join("linked-cache");
    std::os::unix::fs::symlink(&outside, &linked).unwrap();

    let body = picture(32, 32, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();

    let logos = Logos::new(server.host);
    logos.remember(HashMap::from([("45".to_owned(), url)]));
    let logo = logos
        .logo_cached(&client(), "45", Some(&linked), || true)
        .await;
    assert!(logo.is_some());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn disk_cache_rejects_dangling_symlink_without_creating_target() {
    let root = dw_testutil::private_tempdir();
    let missing_target = root.path().join("outside-missing-dir");
    let dangling = root.path().join("dangling-cache");
    std::os::unix::fs::symlink(&missing_target, &dangling).unwrap();

    let body = picture(32, 32, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();

    let logos = Logos::new(server.host);
    logos.remember(HashMap::from([("45".to_owned(), url)]));
    let logo = logos
        .logo_cached(&client(), "45", Some(&dangling), || true)
        .await;
    assert!(logo.is_some());
    assert!(!missing_target.exists(), "dangling symlink target must never be created");
}

#[cfg(unix)]
#[tokio::test]
async fn disk_cache_repairs_empty_or_corrupt_entry_on_download() {
    let root = dw_testutil::private_tempdir();
    let cache_dir = root.path().join("gift-card-logos");
    let body = picture(32, 32, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();

    let cache = dw_fs::PrivateCacheDir::open(&cache_dir, true).unwrap();
    let digest = dashcore::hashes::sha256::Hash::hash(url.as_str().as_bytes());
    let name = format!("logo-{digest}.png");
    cache
        .write_new_exclusive("empty.tmp", &name, &[])
        .unwrap();

    let logos = Logos::new(server.host);
    logos.remember(HashMap::from([("45".to_owned(), url.clone())]));
    let logo1 = logos
        .logo_cached(&client(), "45", Some(&cache_dir), || true)
        .await
        .unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    let after_restart = Logos::new(server.host);
    after_restart.remember(HashMap::from([("45".to_owned(), url)]));
    let logo2 = after_restart
        .logo_cached(&client(), "45", Some(&cache_dir), || true)
        .await
        .unwrap();
    assert_eq!(logo1, logo2);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1, "repaired entry must serve from disk on restart");
}

#[test]
fn ctx_logo_host_allows_only_https_s3_bucket() {
    assert!(CTX.parse("https://ctx-spend.s3.us-west-2.amazonaws.com/0/abc123").is_some());
    assert!(CTX.parse("http://ctx-spend.s3.us-west-2.amazonaws.com/0/abc123").is_none());
    assert!(CTX.parse("https://evil.example/0/abc123").is_none());
}

#[cfg_attr(windows, ignore = "dw_fs::PrivateCacheDir is Unix-only: Windows keeps logos in memory")]
#[tokio::test]
async fn a_logo_is_found_on_disk_by_the_address_an_order_kept_without_the_network() {
    let root = dw_testutil::private_tempdir();
    let cache_dir = root.path().join("gift-card-logos");
    let body = picture(48, 48, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();

    let first_run = Logos::new(server.host);
    assert_eq!(first_run.address("45"), None);
    first_run.remember(HashMap::from([("45".to_owned(), url)]));
    let kept = first_run.address("45").unwrap();
    assert_eq!(first_run.on_disk(&kept, &cache_dir).await, None, "not downloaded yet, and never from here");
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
    let shown = first_run.logo_cached(&client(), "45", Some(&cache_dir), || true).await;
    assert!(shown.is_some());

    let after_restart = Logos::new(server.host);
    assert_eq!(after_restart.on_disk(&kept, &cache_dir).await, shown);
    assert_eq!(after_restart.on_disk("https://elsewhere.example/image/45.png", &cache_dir).await, None);
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_logo_downloaded_after_it_was_missing_on_disk_is_found() {
    let root = dw_testutil::private_tempdir();
    let cache_dir = root.path().join("gift-card-logos");
    let body = picture(48, 48, ImageFormat::Png);
    let server = serve(png_head(body.len()), body);
    let url = Url::parse(&format!("{}/image/45.png", server.base)).unwrap();
    let logos = Logos::new(server.host);
    logos.remember(HashMap::from([("45".to_owned(), url.clone())]));
    assert_eq!(logos.on_disk(url.as_str(), &cache_dir).await, None);
    let shown = logos.logo_cached(&client(), "45", Some(&cache_dir), || true).await;
    assert!(shown.is_some());
    assert_eq!(logos.on_disk(url.as_str(), &cache_dir).await, shown, "in the same run");
}

#[tokio::test]
async fn a_merchants_logo_address_is_found_by_the_name_an_order_kept() {
    let root = dw_testutil::private_tempdir();
    let dir = root.path().join("gift-card-logos");
    let url = |name: &str| Url::parse(&format!("https://piggy.cards/image/{name}.png")).unwrap();
    let logos = Logos::with_names(PIGGY, "names-test.json");
    assert_eq!(logos.address_named("Regal", &dir).await, None);
    logos.remember_names(vec![
        ("Regal".into(), url("regal")),
        ("Forever 21".into(), url("forever")),
        ("Dick's Sporting Goods".into(), url("dicks")),
        ("Twins".into(), url("one")),
        ("TWINS".into(), url("two")),
        ("Acme Gift Card".into(), url("one")),
        ("Acme gift card".into(), url("two")),
        ("Acme".into(), url("acme")),
        ("Target eGift Card $50".into(), url("target")),
        ("Bath & Body Works".into(), url("bath")),
        ("Xbox Live $25".into(), url("xbox")),
        ("Elsewhere".into(), Url::parse("https://elsewhere.example/image/1.png").unwrap()),
        ("!".into(), url("nameless")),
    ], &dir).await;
    let found = async |logos: &Logos, name: &str| logos.address_named(name, &dir).await;
    for (name, address) in [
        ("Regal", Some("regal")),
        ("REGAL eGift Card $25", Some("regal")),
        ("Regal 25 USD", Some("regal")),
        ("Forever 21", Some("forever")),
        ("Forever 21 $50", Some("forever")),
        ("Dick’s Sporting Goods", Some("dicks")),
        ("Regal Princess", None),
        ("Forever", None),
        ("Twins", None),
        ("Acme $5", Some("acme")),
        ("Acme Gift Card", None),
        ("Xbox Live $50", Some("xbox")),
        ("Target eGift Card $25", Some("target")),
        ("Regal digital gift card 5 USD (Instant Delivery)", Some("regal")),
        ("Bath &amp; Body Works", Some("bath")),
        ("Elsewhere", None),
        ("25", None),
        ("", None),
        ("?", None),
    ] {
        assert_eq!(found(&logos, name).await, address.map(|a| url(a).to_string()), "{name}");
    }

    // A name the next catalog no longer has stays; one it has moves with it.
    logos.remember_names(vec![("Regal".into(), url("moved"))], &dir).await;
    assert_eq!(found(&logos, "Regal").await, Some(url("moved").to_string()));
    assert_eq!(found(&logos, "Forever 21").await, Some(url("forever").to_string()));
    logos.remember_names(vec![("Regal".into(), url("a")), ("Regal".into(), url("b"))], &dir).await;
    assert_eq!(found(&logos, "Regal").await, None);

    if cfg!(unix) {
        let after_restart = Logos::with_names(PIGGY, "names-test.json");
        assert_eq!(found(&after_restart, "Forever 21").await, Some(url("forever").to_string()));
        assert_eq!(found(&after_restart, "Regal").await, None);
        std::fs::write(dir.join("names-test.json"), "damaged").unwrap();
        let damaged = Logos::with_names(PIGGY, "names-test.json");
        assert_eq!(found(&damaged, "Forever 21").await, None);
        damaged.remember_names(vec![("Regal".into(), url("regal"))], &dir).await;
        let repaired = Logos::with_names(PIGGY, "names-test.json");
        assert_eq!(found(&repaired, "Regal").await, Some(url("regal").to_string()));
    }
}
