//! Command-line options of the desktop app.
//!
//! Parsed by hand: the set is small, and the app must ignore the arguments
//! the WebKitGTK and WebView2 runtimes add on some platforms instead of
//! refusing to start.

use std::path::PathBuf;

use dw_engine::DashNetwork;

use crate::dto::ThemeName;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    /// Data root; `None` = the platform app-data directory.
    pub data_dir: Option<PathBuf>,
    /// The network `openNetwork` opens when it names none: `--network`, or
    /// else the saved choice (`dw_engine::network_choice`, read once the
    /// data root is known), or else mainnet.
    pub network: DashNetwork,
    /// `--network` was given: it wins over the saved choice.
    pub network_given: bool,
    /// Render the four gate screens, write every `data-testid` box to this
    /// file and exit (DASHPAY §2.1 G-01). This and the next two are set only
    /// in a build with the `selftest` feature; elsewhere their options are
    /// unknown (E0-13 D17).
    pub selftest: Option<PathBuf>,
    /// Pause this long on each self-test screen after announcing it on
    /// stderr (`dw-app: selftest-screen <theme>/<screen>`), so a harness can
    /// capture the window.
    pub selftest_pause_ms: u32,
    /// The vault passphrase, first line of this file, for `selftest_unlock`:
    /// the self-test then records the unlocked screens and the lock screen
    /// of an encrypted vault. The renderer never sees the passphrase.
    pub selftest_passphrase_file: Option<PathBuf>,
    /// Append what happens to deep links to this file: `received <source>
    /// <scheme>` from the shell, `routed …` from the renderer
    /// (`selftest_link_routed`). The CI link jobs read it (U-01).
    pub selftest_link_trace: Option<PathBuf>,
    /// Links among the arguments (`dash:`, `pay:`, `dashwallet:`,
    /// `dashpay:`), as the OS passes a clicked link. The shell takes them
    /// into its queue at start-up (`shell::links`).
    pub links: Vec<String>,
    /// `--sync` (`Some(true)`) or `--no-sync` (`Some(false)`); see
    /// [`LaunchOptions::starts_spv`].
    pub sync: Option<bool>,
    pub spv_peers: Vec<String>,
    pub dapi_addresses: Vec<String>,
    /// The trusted quorum service, instead of the network's default.
    pub quorum_url: Option<String>,
    /// A PEM CA certificate the SDK trusts for DAPI TLS (E0-02).
    pub ca_cert_path: Option<PathBuf>,
    /// The protocol version the SDK starts at (E0-02).
    pub initial_protocol_version: Option<u32>,
    /// The chain has no Platform (a plain dashd regtest): no DashPay bring-up
    /// or Platform sync when SPV starts (as `dwcli --no-platform`).
    pub no_platform: bool,
    /// dashd's RPC URL (`http://user:password@host:port`), where governance
    /// looks up masternodes' ProRegTxs on regtest, which has no DAPI (MG-02
    /// D80, as `dwcli --collateral-rpc`; MG-09 D28). Regtest only; a launch
    /// flag only, never a renderer setting.
    pub collateral_rpc: Option<String>,
    /// Force an appearance instead of following the system.
    pub theme: Option<ThemeName>,
    /// The window's inner size in logical pixels, instead of the configured
    /// 1280×820. The gate compares element boxes across engines at one
    /// viewport, and the CI runners' desktops are smaller than the default.
    pub window_size: Option<(u32, u32)>,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            data_dir: None,
            network: DashNetwork::Mainnet,
            network_given: false,
            selftest: None,
            selftest_pause_ms: 0,
            selftest_passphrase_file: None,
            selftest_link_trace: None,
            links: Vec::new(),
            sync: None,
            spv_peers: Vec::new(),
            dapi_addresses: Vec::new(),
            quorum_url: None,
            ca_cert_path: None,
            initial_protocol_version: None,
            no_platform: false,
            collateral_rpc: None,
            theme: None,
            window_size: None,
        }
    }
}

pub const USAGE: &str = "\
usage: dashpay-desktop [options] [link]
  an option's value follows it as the next argument or after =: --datadir=<dir>
  link                   a dash:, pay:, dashwallet: or dashpay: link to open
  --datadir <dir>        data root (default: the platform app-data directory)
  --network <name>       mainnet | testnet | regtest | devnet-<name> (default: the
                         network chosen in the app, else mainnet)
  --sync                 start SPV after opening the network (the default on
                         mainnet and testnet)
  --no-sync              do not start SPV (tests, CI)
  --spv-peer <ip:port>   connect SPV to this peer only (repeatable)
  --dapi <url>           DAPI endpoint (repeatable)
  --quorum-url <url>     trusted quorum service
  --ca-cert <file>       PEM CA certificate to trust for DAPI TLS (a devnet gateway)
  --protocol-version <n> Platform protocol version to start at
  --no-platform          the chain has no Platform (a plain dashd regtest)
  --collateral-rpc <url> regtest: dashd's RPC, for governance's masternode collaterals
  --theme light|dark     force an appearance
  --window-size <WxH>    the requested inner size in logical pixels, reduced to fit the work area (default 1280x820)
  --build-facts          print this build's version and Shielded spends per network
                         as JSON, then exit
  --help                 print this text";

/// The self-test's options: a build with the `selftest` feature only.
#[cfg(feature = "selftest")]
const SELFTEST_USAGE: &str = "
  --selftest <file>      render the gate screens, write element boxes to <file>, exit
  --selftest-pause <ms>  pause on each self-test screen (for screenshots)
  --selftest-passphrase-file <file>
                         the self-test unlocks the vault with this file's first line
  --selftest-link-trace <file>
                         append each deep link's scheme and route to <file>
                         (else to $DW_SELFTEST_LINK_TRACE)";

/// The link trace's file when no `--selftest-link-trace` names one, for a
/// launch the OS starts to open a link.
#[cfg(feature = "selftest")]
pub const LINK_TRACE_ENV: &str = "DW_SELFTEST_LINK_TRACE";

/// The environment, after every option.
const ENV_USAGE: &str = "
environment:
  DW_LOG=<filter>        log to stderr too, and add <filter> to what the log
                         file keeps (<datadir>/logs/app.log), where it can
                         then show single payments; the file's own entry for a
                         longer name wins, and lines it never writes stay out;
                         EnvFilter syntax (e.g. info,dw_engine=debug)";

/// [`USAGE`], plus the self-test's options in a `selftest` build, then the
/// environment.
pub fn usage() -> String {
    #[cfg(feature = "selftest")]
    return format!("{USAGE}{SELFTEST_USAGE}{ENV_USAGE}");
    #[cfg(not(feature = "selftest"))]
    format!("{USAGE}{ENV_USAGE}")
}

impl LaunchOptions {
    /// Whether opening the launch network starts SPV: `--sync` or
    /// `--no-sync` when given, else on for mainnet and testnet (release 0.1:
    /// sync on by default) and off for the developer networks, whose
    /// launches name their peers and pass `--sync` (the self-test and E2E
    /// jobs open regtest without it).
    pub fn starts_spv(&self) -> bool {
        self.starts_spv_on(&self.network)
    }

    /// [`Self::starts_spv`] for opening `network`, which a switch may have
    /// made the window's network instead of the launch's.
    pub fn starts_spv_on(&self, network: &DashNetwork) -> bool {
        self.sync.unwrap_or(matches!(
            network,
            DashNetwork::Mainnet | DashNetwork::Testnet
        ))
    }

    /// The window stays on the launch network: `--network` named it, or a
    /// flag that belongs to one network was given (its SPV peers, DAPI
    /// endpoints, quorum service, CA, protocol version, `--no-platform`,
    /// `--collateral-rpc`), which a switch would otherwise carry over to
    /// the other network. The choice is then saved for a later start only.
    pub fn pinned(&self) -> bool {
        let LaunchOptions {
            network_given,
            spv_peers,
            dapi_addresses,
            quorum_url,
            ca_cert_path,
            initial_protocol_version,
            no_platform,
            collateral_rpc,
            ..
        } = self;
        *network_given
            || !spv_peers.is_empty()
            || !dapi_addresses.is_empty()
            || quorum_url.is_some()
            || ca_cert_path.is_some()
            || initial_protocol_version.is_some()
            || *no_platform
            || collateral_rpc.is_some()
    }

    /// Opens the saved network choice of `root` unless `--network` was
    /// given.
    pub fn apply_network_choice(&mut self, root: &std::path::Path) {
        if self.network_given {
            return;
        }
        if let Some(choice) = dw_engine::network_choice::read_network_choice(root) {
            self.network = choice.network();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseOutcome {
    /// Boxed: on Windows, `PathBuf` makes the options large.
    Run(Box<LaunchOptions>),
    Help,
    BuildFacts,
}

/// What `--build-facts` prints: the stamped version and, per network,
/// whether this build spends from Shielded (`ShieldedStatus.spendsAvailable`).
/// The release jobs read it from the built binary (#1951).
pub fn build_facts() -> serde_json::Value {
    let spends = |n: DashNetwork| n.shielded_spends_released();
    serde_json::json!({
        "buildVersion": dw_engine::BUILD_VERSION,
        "shieldedSpends": {
            "mainnet": spends(DashNetwork::Mainnet),
            "testnet": spends(DashNetwork::Testnet),
            "regtest": spends(DashNetwork::Regtest),
            "devnet": spends(DashNetwork::Devnet { name: String::new() }),
        },
    })
}

fn parse_network(s: &str) -> Result<DashNetwork, String> {
    crate::dto::parse_network(s).map_err(|_| {
        "--network: unknown network (mainnet, testnet, regtest or devnet-<name> \
         with a lower-case name)"
            .to_owned()
    })
}

/// How an unknown `--` option reads in an error: its name, when that is
/// letters, digits and `-` only, else a placeholder. No error quotes an
/// argument's value or text that is not a plain option name: the OS may
/// pass a link (a bearer secret, DP5-01 D30) after an option or inside one.
fn option_name(arg: &str) -> &str {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    let plain = name.len() <= 64
        && name[2..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if plain { name } else { "(not shown)" }
}

/// The options that take no value: `--name=value` is an error for them.
const FLAGS: &[&str] = &[
    "--help",
    "--build-facts",
    "--sync",
    "--no-sync",
    "--no-platform",
];

/// Parses the arguments after the program name. Unknown arguments that do
/// not start with `--` are ignored (runtimes add some); unknown `--` options
/// are errors. A value option takes its value as the next argument or after
/// the first `=` (`--datadir=<dir>`): Microsoft Edge WebDriver hands a
/// WebView2 app its arguments only as `--name=value` switches. An option
/// without a value refuses one. No error quotes a value (D30).
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParseOutcome, String> {
    let mut opts = LaunchOptions::default();
    let mut it = args.into_iter();
    let mut parse_options = true;
    while let Some(arg) = it.next() {
        if parse_options && arg == "--" {
            parse_options = false;
            continue;
        }
        if !parse_options {
            if crate::shell::links::link_scheme(&arg).is_some() {
                opts.links.push(arg);
            }
            continue;
        }
        if crate::shell::links::link_scheme(&arg).is_some() {
            opts.links.push(arg);
            parse_options = false;
            continue;
        }
        let (arg, mut inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => {
                (name.to_owned(), Some(value.to_owned()))
            }
            _ => (arg, None),
        };
        if inline.is_some() && FLAGS.contains(&arg.as_str()) {
            return Err(format!("{arg} takes no value"));
        }
        let mut value = |name: &str| {
            inline
                .take()
                .or_else(|| it.next())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(ParseOutcome::Help),
            "--build-facts" => return Ok(ParseOutcome::BuildFacts),
            "--datadir" => opts.data_dir = Some(PathBuf::from(value("--datadir")?)),
            "--network" => {
                opts.network = parse_network(&value("--network")?)?;
                opts.network_given = true;
            }
            "--sync" => opts.sync = Some(true),
            "--no-sync" => opts.sync = Some(false),
            "--spv-peer" => opts.spv_peers.push(value("--spv-peer")?),
            "--dapi" => opts.dapi_addresses.push(value("--dapi")?),
            "--quorum-url" => opts.quorum_url = Some(value("--quorum-url")?),
            "--ca-cert" => opts.ca_cert_path = Some(PathBuf::from(value("--ca-cert")?)),
            "--protocol-version" => {
                let v = value("--protocol-version")?;
                opts.initial_protocol_version = Some(
                    v.parse()
                        .map_err(|_| "--protocol-version: not a number".to_owned())?,
                );
            }
            "--no-platform" => opts.no_platform = true,
            "--collateral-rpc" => opts.collateral_rpc = Some(value("--collateral-rpc")?),
            // Without the `selftest` feature these are unknown options (E0-13 D17).
            #[cfg(feature = "selftest")]
            "--selftest" => opts.selftest = Some(PathBuf::from(value("--selftest")?)),
            #[cfg(feature = "selftest")]
            "--selftest-pause" => {
                let v = value("--selftest-pause")?;
                opts.selftest_pause_ms = v
                    .parse()
                    .map_err(|_| "--selftest-pause: not a number".to_owned())?;
            }
            #[cfg(feature = "selftest")]
            "--selftest-passphrase-file" => {
                opts.selftest_passphrase_file =
                    Some(PathBuf::from(value("--selftest-passphrase-file")?))
            }
            #[cfg(feature = "selftest")]
            "--selftest-link-trace" => {
                opts.selftest_link_trace = Some(PathBuf::from(value("--selftest-link-trace")?))
            }
            "--theme" => {
                opts.theme = Some(match value("--theme")?.as_str() {
                    "light" => ThemeName::Light,
                    "dark" => ThemeName::Dark,
                    _ => return Err("--theme: expected light or dark".into()),
                })
            }
            "--window-size" => {
                let v = value("--window-size")?;
                let size = v
                    .split_once('x')
                    .and_then(|(w, h)| w.parse().ok().zip(h.parse().ok()))
                    .filter(|&(w, h)| w > 0 && h > 0);
                opts.window_size =
                    Some(size.ok_or_else(|| "--window-size: expected WxH".to_owned())?);
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown option {}", option_name(other)));
            }
            _ => {}
        }
    }
    if opts.collateral_rpc.is_some() && opts.network != DashNetwork::Regtest {
        return Err("--collateral-rpc: regtest only".into());
    }
    Ok(ParseOutcome::Run(Box::new(opts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> LaunchOptions {
        match parse(args.iter().map(|s| s.to_string())).unwrap() {
            ParseOutcome::Run(o) => *o,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn defaults_to_mainnet_with_engine() {
        assert_eq!(run(&[]), LaunchOptions::default());
    }

    #[test]
    fn parses_every_option() {
        let o = run(&[
            "--datadir",
            "/tmp/dw",
            "--network",
            "devnet-paloma",
            "--sync",
            "--spv-peer",
            "127.0.0.1:19899",
            "--dapi",
            "https://127.0.0.1:2443",
            "--quorum-url",
            "https://127.0.0.1:22444",
            "--ca-cert",
            "/tmp/gw.pem",
            "--protocol-version",
            "9",
            "--no-platform",
            "--theme",
            "dark",
            "--window-size",
            "1000x620",
        ]);
        assert_eq!(o.data_dir, Some(PathBuf::from("/tmp/dw")));
        assert_eq!(
            o.network,
            DashNetwork::Devnet {
                name: "paloma".into()
            }
        );
        assert!(o.network_given && o.starts_spv() && o.no_platform);
        assert_eq!(o.spv_peers, ["127.0.0.1:19899"]);
        assert_eq!(o.dapi_addresses, ["https://127.0.0.1:2443"]);
        assert_eq!(o.quorum_url.as_deref(), Some("https://127.0.0.1:22444"));
        assert_eq!(o.ca_cert_path, Some(PathBuf::from("/tmp/gw.pem")));
        assert_eq!(o.initial_protocol_version, Some(9));
        assert_eq!(o.theme, Some(ThemeName::Dark));
        assert_eq!(o.window_size, Some((1000, 620)));
    }

    #[test]
    fn spv_starts_by_default_on_mainnet_and_testnet_only() {
        assert!(run(&[]).starts_spv());
        assert!(run(&["--network", "testnet"]).starts_spv());
        assert!(!run(&["--no-sync"]).starts_spv());
        assert!(!run(&["--network", "testnet", "--no-sync"]).starts_spv());
        // The developer networks keep `--sync` (the self-test and E2E jobs
        // open regtest without it).
        assert!(!run(&["--network", "regtest"]).starts_spv());
        assert!(run(&["--network", "regtest", "--sync"]).starts_spv());
        assert!(!run(&["--network", "devnet-paloma"]).starts_spv());
        // The last of the two wins.
        assert!(run(&["--no-sync", "--sync"]).starts_spv());
    }

    #[test]
    fn network_flags_pin_the_window() {
        assert!(!run(&[]).pinned());
        assert!(!run(&["--no-sync", "--theme", "dark"]).pinned());
        assert!(run(&["--network", "testnet"]).pinned());
        for flags in [
            &["--spv-peer", "127.0.0.1:9999"][..],
            &["--dapi", "https://127.0.0.1:1"],
            &["--quorum-url", "https://127.0.0.1:1"],
            &["--ca-cert", "/tmp/gw.pem"],
            &["--protocol-version", "9"],
            &["--no-platform"],
        ] {
            assert!(run(flags).pinned(), "{flags:?}");
        }
        // `--collateral-rpc` parses only beside `--network regtest`.
        let collateral = LaunchOptions {
            collateral_rpc: Some("http://dw:dw@127.0.0.1:19898".into()),
            ..LaunchOptions::default()
        };
        assert!(collateral.pinned());
    }

    #[test]
    fn spv_starts_by_the_network_opened() {
        let o = run(&[]);
        assert!(o.starts_spv_on(&DashNetwork::Testnet));
        assert!(!o.starts_spv_on(&DashNetwork::Regtest));
        assert!(!run(&["--no-sync"]).starts_spv_on(&DashNetwork::Testnet));
    }

    #[test]
    fn the_saved_network_opens_unless_a_flag_names_one() {
        let root = tempfile::tempdir().unwrap();
        let choose = |c| dw_engine::network_choice::write_network_choice(root.path(), c).unwrap();
        choose(dw_engine::network_choice::NetworkChoice::Testnet);
        let mut o = run(&[]);
        o.apply_network_choice(root.path());
        assert_eq!(o.network, DashNetwork::Testnet);
        assert!(o.starts_spv());
        let mut o = run(&["--network", "mainnet"]);
        o.apply_network_choice(root.path());
        assert_eq!(o.network, DashNetwork::Mainnet);
        let mut o = run(&[]);
        o.apply_network_choice(&root.path().join("missing"));
        assert_eq!(o.network, DashNetwork::Mainnet);
    }

    #[test]
    fn takes_a_collateral_rpc_on_regtest_only() {
        let url = "http://dw:dw@127.0.0.1:19898";
        let o = run(&["--network", "regtest", "--collateral-rpc", url]);
        assert_eq!(o.collateral_rpc.as_deref(), Some(url));
        for network in ["mainnet", "testnet", "devnet-paloma"] {
            let refused = parse(["--network", network, "--collateral-rpc", url].map(String::from));
            assert_eq!(refused, Err("--collateral-rpc: regtest only".into()));
        }
        // Mainnet by default: refused without --network as well.
        assert!(parse(["--collateral-rpc", url].map(String::from)).is_err());
    }

    #[cfg(feature = "selftest")]
    #[test]
    fn parses_the_selftest_options() {
        let o = run(&[
            "--selftest",
            "/tmp/boxes.json",
            "--selftest-pause",
            "1500",
            "--selftest-passphrase-file",
            "/tmp/pass",
            "--selftest-link-trace",
            "/tmp/links",
        ]);
        assert_eq!(o.selftest, Some(PathBuf::from("/tmp/boxes.json")));
        assert_eq!(o.selftest_link_trace, Some(PathBuf::from("/tmp/links")));
        assert_eq!(o.selftest_pause_ms, 1500);
        assert_eq!(o.selftest_passphrase_file, Some(PathBuf::from("/tmp/pass")));
        assert!(usage().contains("--selftest-passphrase-file"));
    }

    /// A build without the `selftest` feature (every release and packaged
    /// build) refuses the self-test's options (E0-13 D17).
    #[cfg(not(feature = "selftest"))]
    #[test]
    fn a_build_without_the_selftest_feature_refuses_its_options() {
        for args in [
            ["--selftest", "/tmp/boxes.json"],
            ["--selftest-pause", "1500"],
            ["--selftest-passphrase-file", "/tmp/pass"],
            ["--selftest-link-trace", "/tmp/links"],
        ] {
            let e = parse(args.iter().map(|s| s.to_string())).unwrap_err();
            assert_eq!(e, format!("unknown option {}", args[0]));
        }
        assert!(!usage().contains("--selftest"));
    }

    #[test]
    fn rejects_bad_input() {
        let err = |a: &[&str]| parse(a.iter().map(|s| s.to_string())).unwrap_err();
        assert!(err(&["--network", "moon"]).contains("unknown network"));
        assert!(err(&["--network", "devnet-Paloma"]).contains("devnet"));
        assert!(err(&["--datadir"]).contains("needs a value"));
        assert!(err(&["--protocol-version", "nine"]).contains("not a number"));
        assert!(err(&["--bogus"]).contains("unknown option"));
        assert_eq!(err(&["--bogus=1"]), "unknown option --bogus");
        // D30: no value, and no option name that is not plain, is quoted.
        for (arg, value) in [
            (
                &["--bad=dashpay://invite?pk=cFirst\ncSuffix"][..],
                "cSuffix",
            ),
            (&["--dashpay://invite?pk=cFirst"], "cFirst"),
            (&["--theme", "dash:yPlanted"], "Planted"),
            (&["--window-size", "dash:yPlanted"], "Planted"),
            (&["--protocol-version", "dash:yPlanted"], "Planted"),
            (&["--network", "dashpay://invite?pk=cPlanted"], "Planted"),
        ] {
            let e = err(arg);
            assert!(!e.contains(value) && !e.contains("dash"), "{e}");
        }
        // No build of the app runs on fixture data (U-07): the fixture backend
        // exists only in the renderer's browser harness.
        assert!(err(&["--fixture"]).contains("unknown option"));
        for bad in ["1000", "0x620", "1000x", "ax620"] {
            assert!(
                err(&["--window-size", bad]).contains("expected WxH"),
                "{bad}"
            );
        }
    }

    /// `--name=value` sets a value option as its two-argument form does, with
    /// the same checks: Microsoft Edge WebDriver hands a WebView2 app its
    /// arguments only as `--name=value` switches.
    #[test]
    fn value_options_take_name_equals_value() {
        let spaced = run(&[
            "--datadir",
            "C:\\dw",
            "--network",
            "regtest",
            "--sync",
            "--spv-peer",
            "127.0.0.1:19899",
            "--dapi",
            "https://127.0.0.1:1",
            "--quorum-url",
            "https://127.0.0.1:22444",
            "--ca-cert",
            "/tmp/gw.pem",
            "--protocol-version",
            "9",
            "--no-platform",
            "--collateral-rpc",
            "http://u:p@127.0.0.1:19898",
            "--theme",
            "light",
            "--window-size",
            "1280x800",
        ]);
        let joined = run(&[
            "--datadir=C:\\dw",
            "--network=regtest",
            "--sync",
            "--spv-peer=127.0.0.1:19899",
            "--dapi=https://127.0.0.1:1",
            "--quorum-url=https://127.0.0.1:22444",
            "--ca-cert=/tmp/gw.pem",
            "--protocol-version=9",
            "--no-platform",
            "--collateral-rpc=http://u:p@127.0.0.1:19898",
            "--theme=light",
            "--window-size=1280x800",
        ]);
        assert_eq!(joined, spaced);
        // Split at the first `=` only: the value keeps the rest, and its case.
        assert_eq!(
            run(&["--dapi=https://h:1/?a=b"]).dapi_addresses,
            vec!["https://h:1/?a=b".to_owned()]
        );
        assert_eq!(
            run(&["--datadir=C:\\Users\\Runner=X"]).data_dir,
            Some(PathBuf::from("C:\\Users\\Runner=X"))
        );
    }

    #[test]
    fn name_equals_value_is_checked_as_the_spaced_form_is() {
        let err = |a: &[&str]| parse(a.iter().map(|s| s.to_string())).unwrap_err();
        assert!(err(&["--network=moon"]).contains("unknown network"));
        assert!(err(&["--theme=blue"]).contains("expected light or dark"));
        assert!(err(&["--window-size=0x5"]).contains("expected WxH"));
        assert!(err(&["--protocol-version=nine"]).contains("not a number"));
        assert!(err(&["--collateral-rpc=http://x", "--network=testnet"]).contains("regtest only"));
        // An empty value is no value, in either form.
        for name in ["--datadir", "--network", "--dapi", "--theme"] {
            assert!(
                err(&[&format!("{name}=")]).contains("needs a value"),
                "{name}="
            );
            assert!(err(&[name, ""]).contains("needs a value"), "{name} \"\"");
            assert!(
                err(&[name, "", "--help"]).contains("needs a value"),
                "{name} \"\" --help"
            );
        }
        // Options that take no value refuse one.
        for flag in [
            "--help=x",
            "--sync=1",
            "--no-sync=0",
            "--no-platform=1",
            "--help=",
            "--build-facts=1",
        ] {
            let e = err(&[flag]);
            assert!(e.contains("takes no value"), "{flag}: {e}");
            assert!(!e.contains('='), "{e}");
        }
        // Unknown names stay unknown, with or without a value.
        assert_eq!(err(&["--bogus=1"]), "unknown option --bogus");
        assert_eq!(err(&["--fixture=x"]), "unknown option --fixture");
        assert_eq!(err(&["--datadirx=C:\\dw"]), "unknown option --datadirx");
        assert_eq!(err(&["--Datadir=C:\\dw"]), "unknown option --Datadir");
        // D30: the value is never quoted.
        let e = err(&["--network=dashpay://invite?pk=cPlanted"]);
        assert!(!e.contains("Planted") && !e.contains("dash"), "{e}");
    }

    /// The OS hands a link over as one argument that starts with its scheme
    /// (the Windows `"%1"`, a `.desktop` `%u`, `open`): one with `=` and `--`
    /// in it is still a link, never an option.
    #[test]
    fn a_link_with_equals_and_dashes_is_a_link_not_an_option() {
        let link = "dash:yPlanted?label=--datadir=C:\\x&message=--network=mainnet";
        let o = run(&[link]);
        assert_eq!(o.links, vec![link.to_owned()]);
        assert_eq!(o.data_dir, None);
        assert!(!o.network_given);
    }

    #[test]
    fn a_link_cannot_enable_options_with_or_without_separator() {
        let link = r#"dash:yPlanted?label=\" --datadir \\\\host\share --dapi https://x"#;
        for args in [
            vec![
                "--",
                link,
                "--datadir",
                r"\host\share",
                "--dapi",
                "https://x",
            ],
            vec![link, "--datadir", r"\host\share", "--dapi", "https://x"],
        ] {
            let o = run(&args);
            assert_eq!(o.links, [link]);
            assert_eq!(o.data_dir, None);
            assert!(o.dapi_addresses.is_empty());
        }
    }

    #[test]
    fn options_before_a_link_still_work() {
        let link = "DASH:yPlanted?label=--datadir";
        let o = run(&[
            "--network",
            "testnet",
            "--datadir",
            "/tmp/dw",
            link,
            "--sync",
        ]);
        assert_eq!(o.network, DashNetwork::Testnet);
        assert_eq!(o.data_dir, Some(PathBuf::from("/tmp/dw")));
        assert_eq!(o.links, [link]);
        assert_eq!(o.sync, None);
    }

    #[test]
    fn double_dash_ends_option_parsing() {
        let o = run(&["--", "--network", "testnet", "file.txt"]);
        assert_eq!(o.network, DashNetwork::Mainnet);
        assert_eq!(o.links, Vec::<String>::new());
    }

    #[test]
    fn ignores_runtime_positional_arguments() {
        assert_eq!(run(&["-psn_0_12345", "file.txt"]), LaunchOptions::default());
        assert_eq!(parse(["--help".to_string()]).unwrap(), ParseOutcome::Help);
    }

    /// #1951: dw-app links dw-engine as a shipped build does, so these are
    /// the release answers. Mainnet and testnet spend from Shielded; a build
    /// that turns either off fails here and in the release jobs' check.
    #[test]
    fn build_facts_say_mainnet_and_testnet_spend_from_shielded() {
        assert_eq!(
            parse([
                "--build-facts".to_string(),
                "--network".into(),
                "regtest".into()
            ])
            .unwrap(),
            ParseOutcome::BuildFacts
        );
        let facts = build_facts();
        assert_eq!(facts["buildVersion"], dw_engine::BUILD_VERSION);
        assert_eq!(
            facts["shieldedSpends"],
            serde_json::json!({
                "mainnet": true,
                "testnet": true,
                "regtest": false,
                "devnet": false,
            })
        );
    }

    #[test]
    fn links_among_the_arguments_are_kept_in_order() {
        let o = run(&[
            "--network",
            "testnet",
            "dash:yXabc?amount=1",
            "file.txt",
            "DashPay://user?id=x&username=bob",
            "https://example.com",
        ]);
        assert_eq!(o.network, DashNetwork::Testnet);
        assert_eq!(
            o.links,
            ["dash:yXabc?amount=1", "DashPay://user?id=x&username=bob"]
        );
    }
}
