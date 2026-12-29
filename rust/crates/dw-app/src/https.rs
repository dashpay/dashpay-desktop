//! The app's HTTPS clients (reqwest 0.13, rustls).
//!
//! reqwest verifies servers through the OS (rustls-platform-verifier). On
//! Android that needs a JNI initialisation with the app's context and the
//! verifier's own Java classes in the APK; without them the first request
//! panics ("Expect rustls-platform-verifier to be initialized") and the call
//! never answers. Android takes the bundled Mozilla roots (webpki-roots)
//! instead; desktop and iOS keep the OS verifier.

use reqwest::ClientBuilder;

/// A client builder with the app's TLS.
pub(crate) fn client_builder() -> ClientBuilder {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder = match bundled_roots() {
        Some(tls) => builder.tls_backend_preconfigured(tls),
        None => builder,
    };
    builder
}

#[cfg(target_os = "android")]
fn bundled_roots() -> Option<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Some(config)
}

#[cfg(test)]
mod tests {
    /// How an HTTP client is made without [`super::client_builder`], as whole
    /// paths: a call, or the function itself handed to a helper.
    const BARE: &[&str] = &[
        "Client::builder",
        "Client::new",
        "Client::default",
        "ClientBuilder::new",
        "ClientBuilder::default",
        "reqwest::get",
        "reqwest::blocking",
    ];

    /// An alias hides the builder from [`BARE`]; only counted in a file that
    /// uses reqwest.
    const ALIASED: &[&str] = &["Client as", "ClientBuilder as"];

    /// The code of a Rust file without its comments, strings and character
    /// literals, with no space around `::`.
    fn code_of(text: &str) -> String {
        let b = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'/' if b.get(i + 1) == Some(&b'/') => {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    let mut depth = 0;
                    while i < b.len() {
                        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                            depth += 1;
                            i += 2;
                        } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                            depth -= 1;
                            i += 2;
                            if depth == 0 {
                                break;
                            }
                        } else {
                            i += 1;
                        }
                    }
                    out.push(' ');
                }
                b'r' if matches!(b.get(i + 1), Some(b'"' | b'#'))
                    && !out.ends_with(|c: char| c.is_alphanumeric() || c == '_') =>
                {
                    let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
                    if b.get(i + 1 + hashes) != Some(&b'"') {
                        out.push('r');
                        i += 1;
                        continue;
                    }
                    let close = format!("\"{}", "#".repeat(hashes));
                    let body = i + 2 + hashes;
                    i = text[body..]
                        .find(&close)
                        .map_or(b.len(), |e| body + e + close.len());
                    out.push_str("\"\"");
                }
                b'"' => {
                    i += 1;
                    while i < b.len() && b[i] != b'"' {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                    i += 1;
                    out.push_str("\"\"");
                }
                b'\'' if b.get(i + 2) == Some(&b'\'') || b.get(i + 1) == Some(&b'\\') => {
                    i += 1;
                    while i < b.len() && b[i] != b'\'' {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                    i += 1;
                    out.push_str("' '");
                }
                c => {
                    out.push(c as char);
                    i += 1;
                }
            }
        }
        let mut code = out;
        while code.contains(" ::")
            || code.contains(":: ")
            || code.contains("\n::")
            || code.contains("::\n")
        {
            code = code
                .replace(" ::", "::")
                .replace(":: ", "::")
                .replace("\n::", "::")
                .replace("::\n", "::");
        }
        code
    }

    /// Whether `word` stands whole in `code`: no identifier character on
    /// either side (a `WalletConnectClient::new` is not a `Client::new`).
    fn has_word(code: &str, word: &str) -> bool {
        let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        code.match_indices(word).any(|(at, _)| {
            !ident(code[..at].chars().next_back()) && !ident(code[at + word.len()..].chars().next())
        })
    }

    /// The ways `text` makes a client without [`super::client_builder`].
    fn bare_clients(text: &str) -> Vec<&'static str> {
        let code = code_of(text);
        let reqwest = has_word(&code, "reqwest");
        BARE.iter()
            .chain(ALIASED.iter().filter(|_| reqwest))
            .copied()
            .filter(|word| has_word(&code, word))
            .collect()
    }

    #[test]
    fn the_scan_reads_code_not_comments_strings_or_longer_names() {
        for quiet in [
            "let (c, e) = WalletConnectClient::new(cfg, None);",
            "// a bare reqwest::Client::builder() would panic on Android",
            "/* Client::new() */ fn f() {}",
            "let s = \"reqwest::get(url)\";",
            "let s = r#\"Client::builder()\"#;",
            "use dapi::DapiClient as Dapi;",
            "let b = crate::https::client_builder().build();",
        ] {
            assert_eq!(bare_clients(quiet), Vec::<&str>::new(), "{quiet}");
        }
        for (loud, how) in [
            (
                "let c = reqwest::Client::builder().build();",
                "Client::builder",
            ),
            (
                "let make = reqwest::Client::builder; make()",
                "Client::builder",
            ),
            (
                "urls.map(|_| ()).map(|_| reqwest::Client::new())",
                "Client::new",
            ),
            (
                "let b = reqwest::ClientBuilder :: default ();",
                "ClientBuilder::default",
            ),
            (
                "let r = reqwest::blocking::Client::new();",
                "reqwest::blocking",
            ),
            ("use reqwest::{ClientBuilder as Http};", "ClientBuilder as"),
            ("let x = '\"'; let c = reqwest::get(u);", "reqwest::get"),
        ] {
            assert!(
                bare_clients(loud).contains(&how),
                "{loud}: {:?}",
                bare_clients(loud)
            );
        }
    }

    /// What may make its own client, and why it never verifies through the OS on a phone.
    const ALLOWED: &[(&str, &str)] = &[
        ("dw-app/src/https.rs", "the app's own builder"),
        (
            "dw-app/src/updates.rs",
            "the update feed: every client here runs behind tauri-plugin-updater, which a phone build never registers (`build_has_updater`)",
        ),
        (
            "dw-engine/src/",
            "reqwest 0.12 with `rustls-tls` (webpki roots) on Android, checked below: no OS verifier",
        ),
        ("dw-testutil/", "test support, never linked into the app"),
    ];

    /// Every HTTP client in the workspace's crates (the ones an Android build
    /// links are among them) takes [`super::client_builder`]: a bare reqwest
    /// 0.13 builder verifies through the OS, which panics on Android's first
    /// request. [`ALLOWED`] says why each exception is safe; tests are left out.
    #[test]
    fn phone_reachable_clients_take_the_app_tls() {
        fn walk(crates: &std::path::Path, dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if !matches!(name.as_str(), "tests" | "target" | "benches" | "examples") {
                        walk(crates, &path, found);
                    }
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                    continue;
                }
                let at = path
                    .strip_prefix(crates)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if ALLOWED.iter().any(|(prefix, _)| at.starts_with(prefix)) {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                if !bare_clients(&text).is_empty() {
                    found.push(at);
                }
            }
        }
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let mut found = Vec::new();
        walk(crates, crates, &mut found);
        assert!(found.is_empty(), "a bare HTTP client: {found:?}");
        let engine = std::fs::read_to_string(crates.join("dw-engine/Cargo.toml")).unwrap();
        engine_reqwest_is_rustls_on_android(&engine).unwrap();
    }

    /// dw-engine's exception holds only while the reqwest an Android build gets is 0.12 with
    /// rustls and its own roots: it is declared under exactly two headers, one for Android and
    /// one for every other target, never where Android would get it as well.
    fn engine_reqwest_is_rustls_on_android(manifest: &str) -> Result<(), String> {
        const ANDROID: &str = "[target.'cfg(target_os = \"android\")'.dependencies]";
        const ELSEWHERE: &str = "[target.'cfg(not(target_os = \"android\"))'.dependencies]";
        let mut header = "";
        let mut android = None;
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') {
                header = line;
                if line.contains("reqwest") {
                    return Err(format!("reqwest as a table: {line}"));
                }
                continue;
            }
            if !(line.starts_with("reqwest") || line.contains("package = \"reqwest\"")) {
                continue;
            }
            match header {
                ANDROID => android = Some(line),
                ELSEWHERE => {}
                _ => return Err(format!("reqwest under {header:?} reaches Android: {line}")),
            }
        }
        let android = android.ok_or("no Android reqwest")?;
        if android.contains("\"0.12\"") && android.contains("rustls-tls") {
            Ok(())
        } else {
            Err(format!("dw-engine's Android reqwest changed: {android}"))
        }
    }

    #[test]
    fn a_reqwest_android_also_gets_is_caught() {
        let ok = "[dependencies]\nurl = \"2\"\n\n[target.'cfg(not(target_os = \"android\"))'.dependencies]\nreqwest = { version = \"0.12\", features = [\"default-tls\"] }\n[target.'cfg(target_os = \"android\")'.dependencies]\nreqwest = { version = \"0.12\", default-features = false, features = [\"rustls-tls\"] }\n";
        assert_eq!(engine_reqwest_is_rustls_on_android(ok), Ok(()));
        for added in [
            "[dependencies]\nreqwest = \"0.13\"\n",
            "[target.'cfg(unix)'.dependencies]\nreqwest = \"0.13\"\n",
            "[dependencies]\nhttp = { package = \"reqwest\", version = \"0.13\" }\n",
            "[dependencies.reqwest]\nversion = \"0.13\"\n",
        ] {
            assert!(
                engine_reqwest_is_rustls_on_android(&format!("{ok}{added}")).is_err(),
                "{added}"
            );
        }
    }
}
