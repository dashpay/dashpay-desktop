use std::io::Write as _;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
use rusqlite::Connection;
use zip::write::SimpleFileOptions;
use zip::{AesMode, CompressionMethod, ZipWriter};

use super::*;

const SCHEMA: &str = r#"
CREATE TABLE merchant (deeplink TEXT, plusCode TEXT, addDate TEXT, updateDate TEXT, paymentMethod TEXT, merchantId TEXT,
  id INTEGER PRIMARY KEY AUTOINCREMENT, active INTEGER DEFAULT 1, name TEXT, address1 TEXT, address2 TEXT, address3 TEXT,
  address4 TEXT, latitude REAL, longitude REAL, website TEXT, phone TEXT, territory TEXT, city TEXT, source TEXT,
  sourceId TEXT, logoLocation TEXT, googleMaps TEXT, coverImage TEXT, type TEXT, redeemType TEXT,
  savingsPercentage INTEGER, denominationsType TEXT);
CREATE VIRTUAL TABLE merchant_fts USING FTS4(name TEXT NOT NULL, content=merchant);
CREATE TABLE atm (postcode TEXT, manufacturer TEXT, id INTEGER PRIMARY KEY AUTOINCREMENT, active INTEGER DEFAULT 1,
  name TEXT, address1 TEXT, address2 TEXT, address3 TEXT, address4 TEXT, latitude REAL, longitude REAL, website TEXT,
  phone TEXT, territory TEXT, city TEXT, source TEXT, sourceId TEXT, logoLocation TEXT, googleMaps TEXT, coverImage TEXT,
  type TEXT);
CREATE VIRTUAL TABLE atm_fts USING FTS4(name TEXT NOT NULL, manufacturer TEXT NOT NULL, content=atm);
CREATE TABLE gift_card_providers (id INTEGER PRIMARY KEY, merchantId TEXT NOT NULL, provider TEXT NOT NULL,
  redeemType TEXT NOT NULL, savingsPercentage INTEGER NOT NULL, active INTEGER NOT NULL,
  denominationsType TEXT NOT NULL, sourceId INTEGER NOT NULL);
"#;

const TS: u64 = 1_796_229_932_317;
const PW: &str = "60446d68";

fn private_dir() -> tempfile::TempDir {
    dw_testutil::private_tempdir()
}

/// merchantId, name, paymentMethod, type, redeemType, savingsPercentage, address1, city,
/// territory, latitude, longitude, website, phone, logoLocation.
type MerchantRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    i64,
    &'static str,
    &'static str,
    &'static str,
    f64,
    f64,
    &'static str,
    &'static str,
    &'static str,
);

/// A small directory: two coffee chains near Times Square, a shop that takes
/// Dash directly in Caracas, an online store and three ATMs.
fn build_db(path: &Path, with_atm: bool) {
    let c = Connection::open(path).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    let schema = if with_atm {
        SCHEMA.to_owned()
    } else {
        SCHEMA
            .replace("CREATE TABLE atm (", "CREATE TABLE atm_old (")
            .replace("content=atm", "content=atm_old")
    };
    c.execute_batch(&schema).unwrap();
    let m = "INSERT INTO merchant (merchantId, name, paymentMethod, type, redeemType, savingsPercentage, address1, city, territory, latitude, longitude, website, phone, logoLocation, denominationsType, source) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)";
    let rows: &[MerchantRow] = &[
        (
            "bean",
            "Bean Co",
            "gift card",
            "physical",
            "barcode",
            200,
            "1 Broadway",
            "New York",
            "New York",
            40.7580,
            -73.9855,
            "https://bean.example",
            "+1 212 555 0100",
            "https://ctx-spend.s3.us-west-2.amazonaws.com/0/bean",
        ),
        (
            "bean",
            "Bean Co",
            "gift card",
            "physical",
            "barcode",
            200,
            "500 Main St",
            "Newark",
            "New Jersey",
            40.7357,
            -74.1724,
            "",
            "",
            "",
        ),
        (
            "brew",
            "Brewhouse",
            "gift card",
            "physical",
            "barcode",
            0,
            "7 Times Sq",
            "New York",
            "New York",
            40.7590,
            -73.9850,
            "",
            "",
            "",
        ),
        (
            "pana",
            "Panahogar",
            "dash",
            "physical",
            "none",
            0,
            "Av. Sucre",
            "Caracas",
            "Miranda",
            10.4967,
            -66.8343,
            "https://www.facebook.com/panahogar",
            "58 212 735",
            "https://storage.googleapis.com/dash-wallet-firebase.appspot.com/explore/icons/p.png",
        ),
        (
            "cloud",
            "Cloudzy,",
            "dash",
            "online",
            "none",
            0,
            "",
            "",
            "",
            0.0,
            0.0,
            "cloudzy.example",
            "",
            "",
        ),
        (
            "cloud",
            "Cloudzy",
            "dash",
            "online",
            "none",
            0,
            "",
            "",
            "",
            0.0,
            0.0,
            "",
            "+1 800 555 0199",
            "",
        ),
        (
            "url",
            "Link Only",
            "gift card",
            "online",
            "url",
            900,
            "",
            "",
            "",
            0.0,
            0.0,
            "",
            "",
            "",
        ),
    ];
    for r in rows {
        c.execute(
            m,
            rusqlite::params![
                r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7, r.8, r.9, r.10, r.11, r.12, r.13,
                "min-max", "CTX"
            ],
        )
        .unwrap();
    }
    c.execute("INSERT INTO merchant (merchantId, name, paymentMethod, type, active, latitude, longitude) VALUES ('gone', 'Gone Shop', 'dash', 'physical', 0, 40.75, -73.98)", []).unwrap();
    c.execute_batch("INSERT INTO merchant_fts(docid, name) SELECT id, name FROM merchant;")
        .unwrap();
    c.execute_batch(
        "INSERT INTO gift_card_providers VALUES (1,'bean','CTX','barcode',280,1,'min-max','bean');
         INSERT INTO gift_card_providers VALUES (2,'bean','PiggyCards','barcode',150,1,'fixed','21');",
    )
    .unwrap();
    if with_atm {
        let a = "INSERT INTO atm (name, manufacturer, address1, city, territory, postcode, latitude, longitude, type, website) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)";
        c.execute(
            a,
            rusqlite::params![
                "Corner Deli",
                "Coinflip",
                "1069 Springfield Ave\nIrvington, NJ 07111\nUnited States",
                "Irvington",
                "New Jersey",
                "",
                40.7256,
                -74.2320,
                "Buy Only",
                "https://atm.example"
            ],
        )
        .unwrap();
        c.execute(
            a,
            rusqlite::params![
                "Midtown Kiosk",
                "Bcash",
                "5 W 42nd St",
                "New York",
                "New York",
                "10036",
                40.7540,
                -73.9810,
                "Buy and Sell",
                ""
            ],
        )
        .unwrap();
        c.execute(
            a,
            rusqlite::params![
                "Athens Metro",
                "Bcash",
                "Dimitrakopoulou 84",
                "Athens",
                "Athens",
                "",
                37.9637,
                23.7229,
                "Sell Only",
                ""
            ],
        )
        .unwrap();
        c.execute_batch("INSERT INTO atm_fts(docid, name, manufacturer) SELECT id, name, manufacturer FROM atm;").unwrap();
    }
}

struct Built {
    archive: PathBuf,
    meta: RemoteMeta,
}

fn archive(dir: &Path, comment: &str, password: &str, with_atm: bool) -> Built {
    let db = dir.join("explore.db.src");
    let _ = std::fs::remove_file(&db);
    build_db(&db, with_atm);
    let bytes = std::fs::read(&db).unwrap();
    let path = dir.join("archive.zip");
    let mut w = ZipWriter::new(File::create(&path).unwrap());
    w.set_comment(comment).unwrap();
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .with_aes_encryption(AesMode::Aes256, password);
    w.start_file("explore.db", opts).unwrap();
    w.write_all(&bytes).unwrap();
    w.finish().unwrap();
    let zipped = std::fs::read(&path).unwrap();
    let md5: [u8; 16] = Md5::digest(&zipped).into();
    Built {
        archive: path,
        meta: RemoteMeta {
            timestamp: TS,
            checksum: PW.into(),
            size: zipped.len() as u64,
            md5: Some(md5),
        },
    }
}

fn good(dir: &Path) -> Built {
    archive(dir, &format!("{TS}#{PW}"), PW, true)
}

fn installed_store() -> (tempfile::TempDir, Store) {
    let tmp = private_dir();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    let b = good(tmp.path());
    store.install(&b.archive, &b.meta, 1_800_000_000).unwrap();
    (tmp, store)
}

#[test]
fn parses_the_published_metadata() {
    let json =
        br#"{"name":"explore/explore-v4.db","size":"14016561","md5Hash":"pgldZwCIYIpuMoKRv3BdGQ==",
        "metadata":{"Data-Checksum":"60446d68","Data-Timestamp":"1796229932317"}}"#;
    let m = parse_metadata(json).unwrap();
    assert_eq!(m.timestamp, 1_796_229_932_317);
    assert_eq!(m.checksum, "60446d68");
    assert_eq!(m.size, 14_016_561);
    assert_eq!(m.md5.unwrap()[0], 0xa6);
    let no_meta = br#"{"size":"10"}"#;
    assert_eq!(parse_metadata(no_meta), Err(SyncError::BadMetadata));
    let bad_sum = br#"{"size":"10","metadata":{"Data-Checksum":"a/../b","Data-Timestamp":"1"}}"#;
    assert_eq!(parse_metadata(bad_sum), Err(SyncError::BadMetadata));
    let huge = br#"{"size":"999999999999","metadata":{"Data-Checksum":"ab","Data-Timestamp":"1"}}"#;
    assert_eq!(parse_metadata(huge), Err(SyncError::TooLarge));
}

#[test]
fn urls_name_the_bucket_object() {
    let (meta, media) = ExploreNet::Testnet.urls(OBJECT_BASE);
    assert_eq!(
        meta,
        "https://firebasestorage.googleapis.com/v0/b/dash-wallet-firebase.appspot.com/o/explore%2Fexplore-v4-testnet.db"
    );
    assert_eq!(media, format!("{meta}?alt=media"));
}

#[test]
fn installs_a_verified_archive_and_compares_timestamps() {
    let (_tmp, store) = installed_store();
    let info = store.installed().unwrap();
    assert_eq!(info.timestamp, TS);
    assert_eq!(info.synced_at, 1_800_000_000);
    assert_eq!(info.merchants, 7);
    assert_eq!(info.atms, 3);
    let same = RemoteMeta {
        timestamp: TS,
        checksum: PW.into(),
        size: 1,
        md5: None,
    };
    assert!(store.is_current(&same));
    assert!(!store.is_current(&RemoteMeta {
        timestamp: TS + 1,
        ..same.clone()
    }));
    assert!(store.is_current(&RemoteMeta {
        timestamp: TS - 1,
        ..same
    }));
    // Out of WAL mode: a read-only connection opens it with no -shm.
    let c = Connection::open(store.dir.join("mainnet.db")).unwrap();
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    assert!(!store.download_path().exists());
}

#[test]
fn a_merchant_with_no_payment_method_is_sold_by_gift_card_in_the_filter_as_in_its_summary() {
    let (_tmp, store) = installed_store();
    let c = Connection::open(store.dir.join("mainnet.db")).unwrap();
    c.execute_batch(
        "INSERT INTO merchant (merchantId, name, paymentMethod, type, address1, city, territory, latitude, longitude)
           VALUES ('blank', 'Blank Method Shop', NULL, 'physical', '2 Broadway', 'New York', 'New York', 40.7570, -73.9860);
         INSERT INTO merchant_fts(docid, name) SELECT id, name FROM merchant WHERE merchantId = 'blank';",
    )
    .unwrap();
    drop(c);
    let mut q = query(MerchantScope::All, None);
    q.payment = PaymentFilter::GiftCard;
    let gift = store.merchants(&q).unwrap();
    let blank = gift
        .items
        .iter()
        .find(|m| m.name == "Blank Method Shop")
        .expect("listed under the gift card filter");
    assert_eq!(blank.payment, PaymentMethod::GiftCard);
    q.payment = PaymentFilter::Dash;
    assert!(
        !store
            .merchants(&q)
            .unwrap()
            .items
            .iter()
            .any(|m| m.name == "Blank Method Shop")
    );
}

#[test]
fn refuses_a_checksum_that_does_not_match() {
    let tmp = private_dir();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    // The comment names another checksum than the metadata.
    let b = archive(tmp.path(), &format!("{TS}#deadbeef"), PW, true);
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Checksum)
    );
    // The comment matches but the archive was sealed with another password.
    let b = archive(tmp.path(), &format!("{TS}#{PW}"), "other", true);
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Checksum)
    );
    // The comment's timestamp is not the metadata's.
    let b = archive(tmp.path(), &format!("{}#{PW}", TS + 5), PW, true);
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Checksum)
    );
    assert!(store.installed().is_none());
}

#[test]
fn refuses_a_truncated_download() {
    let tmp = private_dir();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    let b = good(tmp.path());
    let bytes = std::fs::read(&b.archive).unwrap();
    std::fs::write(&b.archive, &bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Truncated)
    );
    assert!(!b.archive.exists(), "a failed download is removed");
}

#[test]
fn refuses_an_oversized_or_altered_download() {
    let tmp = private_dir();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    let b = good(tmp.path());
    let mut bytes = std::fs::read(&b.archive).unwrap();
    bytes.push(0);
    std::fs::write(&b.archive, &bytes).unwrap();
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::TooLarge)
    );

    let b = good(tmp.path());
    let mut bytes = std::fs::read(&b.archive).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&b.archive, &bytes).unwrap();
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Corrupt)
    );

    // Without an MD5 the archive's own authentication code still catches it.
    let b = good(tmp.path());
    let mut bytes = std::fs::read(&b.archive).unwrap();
    bytes[mid] ^= 0xff;
    std::fs::write(&b.archive, &bytes).unwrap();
    let meta = RemoteMeta {
        md5: None,
        ..b.meta
    };
    assert_eq!(store.install(&b.archive, &meta, 1), Err(SyncError::Corrupt));
    assert!(store.installed().is_none());
}

#[test]
fn refuses_a_database_without_the_tables_it_reads() {
    let tmp = private_dir();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    let b = archive(tmp.path(), &format!("{TS}#{PW}"), PW, false);
    assert_eq!(
        store.install(&b.archive, &b.meta, 1),
        Err(SyncError::Schema)
    );
    assert!(store.installed().is_none());
}

#[test]
fn a_failed_update_keeps_the_installed_database() {
    let (tmp, store) = installed_store();
    let mut b = good(tmp.path());
    b.meta.timestamp = TS + 10;
    assert_eq!(
        store.install(&b.archive, &b.meta, 2),
        Err(SyncError::Checksum)
    );
    assert_eq!(store.installed().unwrap().timestamp, TS);
    assert!(
        store
            .merchants(&query(MerchantScope::All, None))
            .unwrap()
            .total
            > 0
    );
    store.remove().unwrap();
    assert!(store.installed().is_none());
    assert!(matches!(
        store.merchants(&query(MerchantScope::All, None)),
        Err(QueryError::NotInstalled)
    ));
}

#[test]
fn an_update_replaces_a_database_that_is_open_for_reading() {
    let (tmp, store) = installed_store();
    let all = || store.merchants(&query(MerchantScope::All, None)).unwrap();
    assert!(all().total > 0);
    let newer = TS + 10;
    let mut b = archive(tmp.path(), &format!("{newer}#{PW}"), PW, true);
    b.meta.timestamp = newer;
    let info = store.install(&b.archive, &b.meta, 3).unwrap();
    assert_eq!(info.timestamp, newer);
    assert_eq!(store.installed().unwrap(), info);
    assert!(all().total > 0);
    let left: Vec<_> = std::fs::read_dir(&store.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".tmp") || n.contains(".db."))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

fn query(scope: MerchantScope, at: Option<Coord>) -> MerchantQuery {
    MerchantQuery {
        text: String::new(),
        scope,
        payment: PaymentFilter::Any,
        at,
        radius_km: None,
        bounds: None,
        territory: None,
        sort: ExploreSort::Distance,
        offset: 0,
        limit: 20,
    }
}

const TIMES_SQ: Coord = Coord {
    lat: 40.7580,
    lon: -73.9855,
};

#[test]
fn nearby_groups_brands_at_their_nearest_location() {
    let (_tmp, store) = installed_store();
    let page = store
        .merchants(&query(MerchantScope::Nearby, Some(TIMES_SQ)))
        .unwrap();
    let names: Vec<_> = page.items.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Bean Co", "Brewhouse"]);
    assert_eq!(page.total, 2);
    let bean = &page.items[0];
    assert_eq!(bean.locations, 2);
    assert_eq!(bean.discount_bps, 280, "the best provider's discount");
    assert!(bean.has_logo);
    let near = bean.nearest.as_ref().unwrap();
    assert_eq!(near.city.as_deref(), Some("New York"));
    assert!(near.distance_km.unwrap() < 0.1);
    // A small radius leaves out what is farther.
    let mut q = query(
        MerchantScope::Nearby,
        Some(Coord {
            lat: 40.7357,
            lon: -74.1724,
        }),
    );
    q.radius_km = Some(2.0);
    let page = store.merchants(&q).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        page.items[0].nearest.as_ref().unwrap().city.as_deref(),
        Some("Newark")
    );
    // Nearby without a place is refused rather than guessed.
    assert!(matches!(
        store.merchants(&query(MerchantScope::Nearby, None)),
        Err(QueryError::Invalid(_))
    ));
}

#[test]
fn searching_nearby_lists_every_matching_location_not_just_the_closest() {
    let (_tmp, store) = installed_store();
    // Both Bean Co locations (New York and Newark) are within 32 km of Times Square.
    let mut q = query(MerchantScope::Nearby, Some(TIMES_SQ));
    q.text = "bean".into();
    let page = store.merchants(&q).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.items.len(), 2);
    assert_ne!(page.items[0].row_id, page.items[1].row_id);
    assert_eq!(
        page.items
            .iter()
            .map(|m| m.nearest.as_ref().unwrap().city.as_deref())
            .collect::<Vec<_>>(),
        [Some("New York"), Some("Newark")]
    );
    // Payment filter (gift card) and discount/name sorts keep every matching location nearest first.
    q.payment = PaymentFilter::GiftCard;
    q.sort = ExploreSort::Discount;
    let gift_page = store.merchants(&q).unwrap();
    assert_eq!(gift_page.total, 2);
    assert_eq!(
        gift_page
            .items
            .iter()
            .map(|m| m.nearest.as_ref().unwrap().city.as_deref())
            .collect::<Vec<_>>(),
        [Some("New York"), Some("Newark")]
    );
    // A tight radius still excludes the farther location.
    q.radius_km = Some(2.0);
    let tight = store.merchants(&q).unwrap();
    assert_eq!(tight.total, 1);
    assert_eq!(
        tight.items[0].nearest.as_ref().unwrap().city.as_deref(),
        Some("New York")
    );
    // Searching All without map bounds stays grouped by brand (1 row).
    let mut all_q = query(MerchantScope::All, Some(TIMES_SQ));
    all_q.text = "bean".into();
    let all_page = store.merchants(&all_q).unwrap();
    assert_eq!(all_page.total, 1);
    assert_eq!(all_page.items.len(), 1);
}

#[test]
fn map_bounds_explore_other_regions_on_nearby_all_and_atms() {
    let (_tmp, store) = installed_store();
    let caracas = Bounds {
        south: 10.0,
        north: 11.0,
        west: -67.5,
        east: -66.0,
    };
    // From Times Square, panning the map to Caracas finds Panahogar on both Nearby and All.
    for scope in [MerchantScope::Nearby, MerchantScope::All] {
        let mut q = query(scope, Some(TIMES_SQ));
        q.bounds = Some(caracas);
        let page = store.merchants(&q).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "Panahogar");
        assert!(page.items[0].nearest.as_ref().unwrap().distance_km.unwrap() > 3000.0);
    }
    // Searching inside map bounds on All lists every matching location in the viewport,
    // ordered from the viewport's centre (Newark first when centred on Newark).
    let mut q = query(MerchantScope::All, Some(TIMES_SQ));
    q.text = "bean".into();
    q.bounds = Some(Bounds {
        south: 40.70,
        north: 40.77,
        west: -74.35,
        east: -73.95,
    });
    let page = store.merchants(&q).unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.items
            .iter()
            .map(|m| m.nearest.as_ref().unwrap().city.as_deref())
            .collect::<Vec<_>>(),
        [Some("Newark"), Some("New York")]
    );
    // Bounds covering (0, 0) never pull in unlocated online rows.
    let mut world = query(MerchantScope::All, Some(TIMES_SQ));
    world.bounds = Some(Bounds {
        south: -90.0,
        north: 90.0,
        west: -180.0,
        east: 180.0,
    });
    let world_page = store.merchants(&world).unwrap();
    assert!(!world_page.items.iter().any(|m| m.name == "Cloudzy"));
    // Invalid bounds are rejected.
    let mut bad = query(MerchantScope::Nearby, Some(TIMES_SQ));
    bad.bounds = Some(Bounds {
        south: 50.0,
        north: 40.0,
        west: -74.0,
        east: -73.0,
    });
    assert!(matches!(store.merchants(&bad), Err(QueryError::Invalid(_))));
    // ATMs also follow map bounds to another region (Athens from Times Square).
    let athens = store
        .atms(&AtmQuery {
            text: String::new(),
            filter: AtmFilter::Any,
            at: Some(TIMES_SQ),
            radius_km: Some(32.0),
            bounds: Some(Bounds {
                south: 37.5,
                north: 38.5,
                west: 23.0,
                east: 24.5,
            }),
            sort: ExploreSort::Distance,
            offset: 0,
            limit: 10,
        })
        .unwrap();
    assert_eq!(athens.total, 1);
    assert_eq!(athens.items[0].name, "Athens Metro");
    // Antimeridian bounds work across +/-180 longitude.
    let c = Connection::open(store.dir.join("mainnet.db")).unwrap();
    c.execute_batch(
        "INSERT INTO merchant (merchantId, name, paymentMethod, type, address1, city, territory, latitude, longitude)
           VALUES ('fiji', 'Island Coffee', 'gift card', 'physical', '1 Reef Rd', 'Suva', 'Central', -18.14, 178.44),
                  ('tonga', 'Island Coffee', 'gift card', 'physical', '2 Coral Rd', 'Nuku', 'Tongatapu', -21.14, -175.20);
         INSERT INTO merchant_fts(docid, name) SELECT id, name FROM merchant WHERE merchantId IN ('fiji', 'tonga');",
    )
    .unwrap();
    drop(c);
    let mut pac = query(MerchantScope::Nearby, Some(TIMES_SQ));
    pac.text = "island".into();
    pac.bounds = Some(Bounds {
        south: -25.0,
        north: -15.0,
        west: 175.0,
        east: -170.0,
    });
    let pac_page = store.merchants(&pac).unwrap();
    assert_eq!(pac_page.total, 2);
    // Ordered from the wrapped bounds centre (-20, -177.5): Nuku (-175.20) is closer than Suva (178.44).
    let pac_cities: Vec<&str> = pac_page
        .items
        .iter()
        .filter_map(|m| m.nearest.as_ref()?.city.as_deref())
        .collect();
    assert_eq!(pac_cities, ["Nuku", "Suva"]);
    // Nearby with bounds succeeds without a reference point (`at: None`) and omits distance_km.
    let mut no_at = query(MerchantScope::Nearby, None);
    no_at.bounds = Some(Bounds {
        south: 10.0,
        north: 11.0,
        west: -67.5,
        east: -66.5,
    });
    let no_at_page = store.merchants(&no_at).unwrap();
    assert_eq!(no_at_page.total, 1);
    assert_eq!(no_at_page.items[0].name, "Panahogar");
    assert_eq!(
        no_at_page.items[0].nearest.as_ref().unwrap().distance_km,
        None
    );
    // Nearby radius search also wraps across +/-180 longitude.
    let c = Connection::open(store.dir.join("mainnet.db")).unwrap();
    c.execute_batch(
        "INSERT INTO merchant (merchantId, name, paymentMethod, type, address1, city, territory, latitude, longitude)
           VALUES ('dateline', 'Dateline Cafe', 'gift card', 'physical', '1 West Ave', 'Taveuni', 'Northern', -16.85, -179.90);
         INSERT INTO merchant_fts(docid, name) SELECT id, name FROM merchant WHERE merchantId = 'dateline';",
    )
    .unwrap();
    drop(c);
    let mut near_dl = query(
        MerchantScope::Nearby,
        Some(Coord {
            lat: -16.85,
            lon: 179.95,
        }),
    );
    near_dl.radius_km = Some(30.0);
    near_dl.text = "dateline".into();
    let dl_page = store.merchants(&near_dl).unwrap();
    assert_eq!(dl_page.total, 1);
    assert_eq!(dl_page.items[0].name, "Dateline Cafe");
}

#[test]
fn online_all_payment_and_text_filters() {
    let (_tmp, store) = installed_store();
    let online = store
        .merchants(&query(MerchantScope::Online, None))
        .unwrap();
    assert_eq!(
        online
            .items
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["Cloudzy"],
        "url-only and inactive rows are left out"
    );
    assert_eq!(online.items[0].kind, MerchantKind::Online);
    assert!(online.items[0].nearest.is_none());
    let cloud = store
        .contact(RowKind::Merchant, online.items[0].row_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        cloud.phone.as_deref(),
        Some("+1 800 555 0199"),
        "an online row takes the brand's phone"
    );
    assert_eq!(cloud.website.as_deref(), Some("cloudzy.example"));
    assert!(cloud.coord.is_none());
    let clouds: Vec<_> = (1..=64)
        .filter_map(|id| store.contact(RowKind::Merchant, id).unwrap())
        .filter(|c| c.name.starts_with("Cloudzy"))
        .collect();
    assert_eq!(clouds.len(), 2, "both online rows of the brand");
    for c in &clouds {
        assert_eq!(c.phone.as_deref(), Some("+1 800 555 0199"), "{}", c.name);
        assert_eq!(c.website.as_deref(), Some("cloudzy.example"), "{}", c.name);
    }

    let all = store.merchants(&query(MerchantScope::All, None)).unwrap();
    assert_eq!(all.total, 4);
    assert_eq!(
        all.items
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["Bean Co", "Brewhouse", "Cloudzy", "Panahogar"]
    );

    let mut q = query(MerchantScope::All, None);
    q.payment = PaymentFilter::Dash;
    let dash = store.merchants(&q).unwrap();
    assert!(dash.items.iter().all(|m| m.payment == PaymentMethod::Dash));
    assert_eq!(dash.total, 2);
    q.payment = PaymentFilter::GiftCard;
    let gift = store.merchants(&q).unwrap();
    assert!(
        gift.items
            .iter()
            .all(|m| m.payment == PaymentMethod::GiftCard)
    );
    assert_eq!(
        gift.total + dash.total,
        all.total,
        "every merchant is paid in Dash or sold by gift card, as its summary says"
    );

    q.payment = PaymentFilter::Any;
    q.text = "bre".into();
    assert_eq!(store.merchants(&q).unwrap().items[0].name, "Brewhouse");
    q.text = "\"*:)".into();
    assert_eq!(
        store.merchants(&q).unwrap().total,
        0,
        "punctuation alone matches nothing"
    );
    q.text = "bean co".into();
    assert_eq!(store.merchants(&q).unwrap().total, 1);

    let mut q = query(MerchantScope::All, None);
    q.sort = ExploreSort::Discount;
    assert_eq!(store.merchants(&q).unwrap().items[0].name, "Bean Co");
    q.sort = ExploreSort::Name;
    q.territory = Some("Miranda".into());
    assert_eq!(
        store
            .merchants(&q)
            .unwrap()
            .items
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["Panahogar"]
    );

    let mut q = query(MerchantScope::All, None);
    q.limit = 2;
    q.offset = 2;
    let page = store.merchants(&q).unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.total, 4);
    q.limit = 0;
    assert!(matches!(store.merchants(&q), Err(QueryError::Invalid(_))));
    let mut q = query(
        MerchantScope::All,
        Some(Coord {
            lat: 91.0,
            lon: 0.0,
        }),
    );
    assert!(matches!(store.merchants(&q), Err(QueryError::Invalid(_))));
    q.at = None;
    q.radius_km = Some(0.0);
    assert!(matches!(store.merchants(&q), Err(QueryError::Invalid(_))));
}

#[test]
fn merchant_detail_lists_providers_and_locations() {
    let (_tmp, store) = installed_store();
    let d = store
        .merchant(
            "bean",
            Some(Coord {
                lat: 40.73,
                lon: -74.17,
            }),
        )
        .unwrap()
        .unwrap();
    assert_eq!(d.summary.name, "Bean Co");
    assert_eq!(d.website.as_deref(), Some("https://bean.example"));
    assert_eq!(d.phone.as_deref(), Some("+1 212 555 0100"));
    assert_eq!(
        d.providers
            .iter()
            .map(|p| (p.provider.as_str(), p.discount_bps))
            .collect::<Vec<_>>(),
        [("CTX", 280), ("PiggyCards", 150)]
    );
    assert_eq!(d.locations.len(), 2);
    assert_eq!(
        d.locations[0].city.as_deref(),
        Some("Newark"),
        "nearest first"
    );
    assert!(store.merchant("nope", None).unwrap().is_none());
    assert!(
        store.merchant("gone", None).unwrap().is_none(),
        "inactive rows are not shown"
    );
    assert_eq!(
        store.logo_url("pana").unwrap().as_deref(),
        Some("https://storage.googleapis.com/dash-wallet-firebase.appspot.com/explore/icons/p.png")
    );
    let contact = store
        .contact(RowKind::Merchant, d.locations[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(contact.name, "Bean Co");
    assert!(contact.coord.is_some());
    assert!(store.contact(RowKind::Merchant, 9999).unwrap().is_none());
    let newark = d
        .locations
        .iter()
        .find(|l| l.city.as_deref() == Some("Newark"))
        .unwrap();
    assert_eq!(
        store
            .contact(RowKind::Merchant, newark.id)
            .unwrap()
            .unwrap()
            .website
            .as_deref(),
        Some("https://bean.example")
    );
    assert_eq!(
        store.territories().unwrap(),
        ["Miranda", "New Jersey", "New York"]
    );
}

#[test]
fn atms_filter_by_kind_distance_and_text() {
    let (_tmp, store) = installed_store();
    let mut q = AtmQuery {
        text: String::new(),
        filter: AtmFilter::Any,
        at: Some(TIMES_SQ),
        radius_km: None,
        bounds: None,
        sort: ExploreSort::Distance,
        offset: 0,
        limit: 10,
    };
    let all = store.atms(&q).unwrap();
    assert_eq!(
        all.items
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        ["Midtown Kiosk", "Corner Deli", "Athens Metro"]
    );
    assert_eq!(
        all.items[1].address,
        ["1069 Springfield Ave", "Irvington, NJ 07111"],
        "the trailing country line is dropped"
    );
    assert!(all.items[1].has_website);
    q.filter = AtmFilter::Sell;
    let sell = store.atms(&q).unwrap();
    assert_eq!(
        sell.items.iter().map(|a| a.kind).collect::<Vec<_>>(),
        [AtmKind::BuyAndSell, AtmKind::Sell]
    );
    q.filter = AtmFilter::Buy;
    q.radius_km = Some(50.0);
    assert_eq!(store.atms(&q).unwrap().total, 2);
    q.text = "bcash".into();
    q.filter = AtmFilter::Any;
    q.radius_km = None;
    assert_eq!(
        store.atms(&q).unwrap().total,
        2,
        "the manufacturer is searched too"
    );
}

#[test]
fn places_from_cities_and_postcodes() {
    let (_tmp, store) = installed_store();
    let p = store.places("new y").unwrap();
    assert_eq!(p[0].label, "New York");
    assert!((p[0].coord.lat - 40.75).abs() < 0.1);
    let zip = store.places("07111").unwrap();
    assert_eq!(zip[0].label, "Irvington, New Jersey");
    assert!(store.places("x").unwrap().is_empty());
    assert!(store.places("%").unwrap().is_empty());
}

#[test]
fn distance_is_great_circle() {
    let nyc = Coord {
        lat: 40.7128,
        lon: -74.0060,
    };
    let london = Coord {
        lat: 51.5074,
        lon: -0.1278,
    };
    let d = nyc.km_to(london);
    assert!((d - 5570.0).abs() < 20.0, "{d}");
}

/// The published archive end to end: `DW_EXPLORE_ARCHIVE` (the downloaded
/// object) and `DW_EXPLORE_META` (its metadata JSON). Opt-in: it needs both files.
#[test]
#[ignore]
fn installs_the_published_archive() {
    let (Ok(archive), Ok(meta)) = (
        std::env::var("DW_EXPLORE_ARCHIVE"),
        std::env::var("DW_EXPLORE_META"),
    ) else {
        return;
    };
    let tmp = private_dir();
    let copy = tmp.path().join("download.zip");
    std::fs::copy(&archive, &copy).unwrap();
    let meta = parse_metadata(&std::fs::read(meta).unwrap()).unwrap();
    let store = Store::new(tmp.path().join("explore"), ExploreNet::Mainnet);
    store.prepare_dir().unwrap();
    let started = std::time::Instant::now();
    let info = store.install(&copy, &meta, 0).unwrap();
    eprintln!("installed {info:?} in {:?}", started.elapsed());
    let started = std::time::Instant::now();
    let page = store
        .merchants(&query(MerchantScope::Nearby, Some(TIMES_SQ)))
        .unwrap();
    eprintln!(
        "nearby: {} brands, first {:?} in {:?}",
        page.total,
        page.items.first().map(|m| &m.name),
        started.elapsed()
    );
    let all = store.merchants(&query(MerchantScope::All, None)).unwrap();
    let online = store
        .merchants(&query(MerchantScope::Online, None))
        .unwrap();
    let atms = store
        .atms(&AtmQuery {
            text: String::new(),
            filter: AtmFilter::Any,
            at: Some(TIMES_SQ),
            radius_km: None,
            bounds: None,
            sort: ExploreSort::Distance,
            offset: 0,
            limit: 5,
        })
        .unwrap();
    eprintln!(
        "all {} online {} atms {} nearest atm {:?}",
        all.total,
        online.total,
        atms.total,
        atms.items.first().map(|a| (&a.name, a.distance_km))
    );
    eprintln!("places: {:?}", store.places("Chicago").unwrap().first());
    assert!(info.merchants > 1000 && info.atms > 100);
}
