//! How far the wallets of an earlier version were scanned.
//!
//! Earlier versions stored no block that a wallet was scanned to
//! ([`crate::scanned_block`]). The first start of one that does notes the height
//! of each such open wallet, once, for a check in a later version. Nothing reads
//! the height yet. A wallet that comes later, new, imported or restored, has none.

use std::path::Path;

use dw_appdb::{AppDb, GLOBAL_SCOPE, local_scope};

use crate::{EngineError, WalletId};

/// The height as `<version>:<height>`, a setting of the wallet on this
/// installation.
pub(crate) const KEY: &str = "scanned_before";
const VERSION: u32 = 1;

/// Set for the network with the heights, in one write.
pub(crate) const NOTED: &str = "scanned_before.noted";

/// Notes the heights of the `open` wallets, unless a start before did. One that has
/// a block by now gets none, as it was scanned on since, nor does one whose height
/// does not read.
pub(crate) fn note(db: &AppDb, wallet_db: &Path, open: &[WalletId]) -> Result<(), EngineError> {
    if db.setting(GLOBAL_SCOPE, NOTED)?.is_some() {
        return Ok(());
    }
    let mut heights = Vec::new();
    for wallet in open {
        let scope = local_scope(&wallet.to_string());
        if db.setting(&scope, crate::scanned_block::KEY)?.is_some() {
            continue;
        }
        let (scanned, birth) = match crate::store::stored_heights(wallet_db, &wallet.0) {
            Ok(heights) => heights,
            Err(error) => {
                tracing::warn!(%wallet, %error, "how far it was scanned before does not read");
                continue;
            }
        };
        if let Some(height) = scanned.filter(|h| *h >= birth.unwrap_or(0).max(1)) {
            heights.push((scope, format!("{VERSION}:{height}")));
        }
    }
    let mut writes = vec![(GLOBAL_SCOPE, NOTED, Some("1"))];
    writes.extend((heights.iter()).map(|(scope, height)| (&**scope, KEY, Some(&**height))));
    Ok(db.set_scoped_settings_durable(&writes)?)
}
