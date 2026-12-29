//! Home's last Shielded and Platform figures per wallet, in duffs: what a
//! cold start counts while those pools are read again (the engine has no
//! Shielded figure until its account is bound). Kept in the wallet's
//! `local:` scope of the app database, inside the app's data folder: per
//! network, out of the platform backups like the rest of it, not carried by
//! a `.dwbackup`, and deleted with the wallet.

use std::sync::Arc;

use dw_appdb::{AppDb, AppDbError, local_scope};
use serde::{Deserialize, Serialize};

use crate::{EngineError, NetworkSession, WalletId};

/// The `local:` setting that holds them.
pub const HOME_POOLS_SETTING: &str = "home.last_pools";

/// The last figure of each pool, `None` where there is none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomePools {
    pub shielded: Option<u64>,
    pub platform: Option<u64>,
}

/// `wallet`'s figures; none when unset or unreadable.
pub(crate) fn read(db: &AppDb, wallet: &str) -> Result<HomePools, AppDbError> {
    let raw = db.setting(&local_scope(wallet), HOME_POOLS_SETTING)?;
    Ok(raw
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default())
}

/// Replaces `wallet`'s figures; none at all deletes the setting.
pub(crate) fn write(db: &AppDb, wallet: &str, pools: HomePools) -> Result<(), AppDbError> {
    let value = (pools != HomePools::default())
        .then(|| serde_json::to_string(&pools).expect("two optional integers serialize"));
    db.set_setting(&local_scope(wallet), HOME_POOLS_SETTING, value.as_deref())
}

/// Deletes every wallet's figures on this network.
pub(crate) fn clear_all(db: &AppDb) -> Result<(), AppDbError> {
    for (wallet, _) in db.local_settings_of_key(HOME_POOLS_SETTING)? {
        db.set_setting(&local_scope(&wallet), HOME_POOLS_SETTING, None)?;
    }
    Ok(())
}

impl NetworkSession {
    /// Home's last Shielded and Platform figures for `wallet_id`.
    pub async fn home_pools(
        self: &Arc<Self>,
        wallet_id: WalletId,
    ) -> Result<HomePools, EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            let id = wallet_id.to_string();
            this.appdb_op(move |db| read(db, &id)).await
        })
        .await
    }

    /// Keeps Home's last Shielded and Platform figures for `wallet_id`.
    pub async fn set_home_pools(
        self: &Arc<Self>,
        wallet_id: WalletId,
        pools: HomePools,
    ) -> Result<(), EngineError> {
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.wallet(&wallet_id).await?;
            let id = wallet_id.to_string();
            this.appdb_op(move |db| write(db, &id, pools)).await
        })
        .await
    }

    /// Forgets every wallet's figures on this network (the PIN that guarded
    /// them is gone).
    pub async fn clear_home_pools(&self) -> Result<(), EngineError> {
        let _op = self.enter().await?;
        self.appdb_op(clear_all).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const W2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    #[test]
    fn figures_are_kept_per_wallet_and_go_with_it() {
        let db = AppDb::open_in_memory().unwrap();
        assert_eq!(read(&db, W1).unwrap(), HomePools::default());
        write(
            &db,
            W1,
            HomePools {
                shielded: Some(125_000_000),
                platform: None,
            },
        )
        .unwrap();
        write(
            &db,
            W2,
            HomePools {
                shielded: None,
                platform: Some(40_000_000),
            },
        )
        .unwrap();
        assert_eq!(
            read(&db, W1).unwrap(),
            HomePools {
                shielded: Some(125_000_000),
                platform: None
            }
        );
        db.delete_wallet(W1).unwrap();
        assert_eq!(read(&db, W1).unwrap(), HomePools::default());
        assert_eq!(read(&db, W2).unwrap().platform, Some(40_000_000));
    }

    #[test]
    fn nothing_to_keep_deletes_the_setting_and_clear_all_forgets_every_wallet() {
        let db = AppDb::open_in_memory().unwrap();
        write(
            &db,
            W1,
            HomePools {
                shielded: Some(1),
                platform: Some(2),
            },
        )
        .unwrap();
        write(&db, W1, HomePools::default()).unwrap();
        assert!(
            db.setting(&local_scope(W1), HOME_POOLS_SETTING)
                .unwrap()
                .is_none()
        );
        write(
            &db,
            W1,
            HomePools {
                shielded: Some(1),
                platform: None,
            },
        )
        .unwrap();
        write(
            &db,
            W2,
            HomePools {
                shielded: Some(3),
                platform: None,
            },
        )
        .unwrap();
        clear_all(&db).unwrap();
        assert_eq!(read(&db, W1).unwrap(), HomePools::default());
        assert_eq!(read(&db, W2).unwrap(), HomePools::default());
    }

    #[test]
    fn a_damaged_value_reads_as_none() {
        let db = AppDb::open_in_memory().unwrap();
        db.set_setting(&local_scope(W1), HOME_POOLS_SETTING, Some("not json"))
            .unwrap();
        assert_eq!(read(&db, W1).unwrap(), HomePools::default());
    }
}
