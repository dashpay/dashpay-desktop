//! Experimental and network-gated engine features that Settings can override
//! on any network. Each feature has a network default and an optional explicit
//! override (`true` to enable, `false` to disable) stored per network in
//! `<data root>/settings.json` and pushed into [`crate::NetworkSession`].

use std::collections::BTreeMap;

use key_wallet::Network;

use crate::DashNetwork;

/// An engine feature whose availability varies by network or can be overridden
/// from Settings ▸ Advanced ▸ Experimental features.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExperimentalFeature {
    /// ProRegTx and ProUpRegTx sends (off on mainnet by default).
    ProtxSending,
    /// Shared masternode transactions (off on mainnet by default).
    SharedMasternodeSends,
    /// CoinJoin denomination promotion and demotion (off on mainnet by default).
    CoinJoinConversions,
    /// Platform address sends, moves, funding and receive addresses (on by default).
    PlatformAddressSends,
    /// Transfer identity credits to Platform addresses (off on mainnet by default).
    IdentityToPlatformAddresses,
    /// DashPay registration funded from Platform addresses (off on mainnet by default).
    PlatformRegistration,
    /// DashPay registration funded from Shielded balance (on by default).
    ShieldedRegistration,
    /// Contact payments from Platform balance (off on mainnet by default).
    PlatformContactPayment,
    /// Recovering remaining credits from refused Shielded transfers (off on mainnet by default).
    ///
    /// Needs a fix before the recovery is switched on on mainnet: a recovered
    /// payment to someone is recorded settled, and `platform/shield_used.rs`
    /// then expects a note it never made, so an equal later payment can stay
    /// "Not confirmed" although it arrived.
    ShieldedRemainderRecover,
    /// Spending from the Shielded pool (on on mainnet & testnet; off on devnet & regtest).
    ShieldedSpends,
}

impl ExperimentalFeature {
    /// Every engine feature that Settings can override, in stable display order.
    pub const ALL: &'static [Self] = &[
        Self::ProtxSending,
        Self::SharedMasternodeSends,
        Self::CoinJoinConversions,
        Self::PlatformAddressSends,
        Self::IdentityToPlatformAddresses,
        Self::PlatformRegistration,
        Self::ShieldedRegistration,
        Self::PlatformContactPayment,
        Self::ShieldedRemainderRecover,
        Self::ShieldedSpends,
    ];

    /// The `camelCase` key stored in `UiSettings.experimentalOverrides`.
    pub const fn key(self) -> &'static str {
        match self {
            Self::ProtxSending => "protxSending",
            Self::SharedMasternodeSends => "sharedMasternodeSends",
            Self::CoinJoinConversions => "coinjoinConversions",
            Self::PlatformAddressSends => "platformAddressSends",
            Self::IdentityToPlatformAddresses => "identityToPlatformAddresses",
            Self::PlatformRegistration => "platformRegistration",
            Self::ShieldedRegistration => "shieldedRegistration",
            Self::PlatformContactPayment => "platformContactPayment",
            Self::ShieldedRemainderRecover => "shieldedRemainderRecover",
            Self::ShieldedSpends => "shieldedSpends",
        }
    }

    /// Parses a `camelCase` settings key into an engine feature, if known.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "protxSending" => Some(Self::ProtxSending),
            "sharedMasternodeSends" => Some(Self::SharedMasternodeSends),
            "coinjoinConversions" => Some(Self::CoinJoinConversions),
            "platformAddressSends" => Some(Self::PlatformAddressSends),
            "identityToPlatformAddresses" => Some(Self::IdentityToPlatformAddresses),
            "platformRegistration" => Some(Self::PlatformRegistration),
            "shieldedRegistration" => Some(Self::ShieldedRegistration),
            "platformContactPayment" => Some(Self::PlatformContactPayment),
            "shieldedRemainderRecover" => Some(Self::ShieldedRemainderRecover),
            "shieldedSpends" => Some(Self::ShieldedSpends),
            _ => None,
        }
    }

    /// The build's default availability of this feature on `network`.
    pub fn default_for(self, network: &DashNetwork) -> bool {
        self.default_for_core(network.core_network())
    }

    /// The build's default availability of this feature on core `network`.
    pub fn default_for_core(self, network: Network) -> bool {
        match self {
            Self::ProtxSending
            | Self::SharedMasternodeSends
            | Self::CoinJoinConversions
            | Self::IdentityToPlatformAddresses
            | Self::PlatformRegistration
            | Self::PlatformContactPayment
            | Self::ShieldedRemainderRecover => network != Network::Mainnet,
            Self::PlatformAddressSends => {
                network != Network::Mainnet || crate::platform::ADDRESS_SENDS_ON_MAINNET
            }
            Self::ShieldedRegistration => true,
            Self::ShieldedSpends => crate::platform::release_keyset_spends(network),
        }
    }
}

/// Active experimental feature overrides for one [`crate::NetworkSession`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExperimentalOverrides(BTreeMap<ExperimentalFeature, bool>);

impl ExperimentalOverrides {
    /// Builds overrides from the raw `camelCase` map stored in `settings.json`,
    /// ignoring unknown keys (such as app-layer features or future versions).
    pub fn from_key_map(map: &BTreeMap<String, bool>) -> Self {
        let parsed = map
            .iter()
            .filter_map(|(k, &v)| ExperimentalFeature::from_key(k).map(|f| (f, v)))
            .collect();
        Self(parsed)
    }

    /// Explicit override for `feature`, if any.
    pub fn get(&self, feature: ExperimentalFeature) -> Option<bool> {
        self.0.get(&feature).copied()
    }

    /// Sets an explicit override for `feature`.
    pub fn set(&mut self, feature: ExperimentalFeature, enabled: bool) {
        self.0.insert(feature, enabled);
    }

    /// Removes any explicit override for `feature`, restoring the network default.
    pub fn clear(&mut self, feature: ExperimentalFeature) {
        self.0.remove(&feature);
    }

    /// Effective state of `feature` on `network`.
    pub fn is_enabled(&self, feature: ExperimentalFeature, network: &DashNetwork) -> bool {
        self.get(feature)
            .unwrap_or_else(|| feature.default_for(network))
    }

    /// Effective state of `feature` on core `network`.
    pub fn is_enabled_core(&self, feature: ExperimentalFeature, network: Network) -> bool {
        self.get(feature)
            .unwrap_or_else(|| feature.default_for_core(network))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_round_trips_for_every_feature() {
        for &feature in ExperimentalFeature::ALL {
            assert_eq!(ExperimentalFeature::from_key(feature.key()), Some(feature));
        }
        assert_eq!(ExperimentalFeature::from_key("unknownFeature"), None);
    }

    #[test]
    fn defaults_match_network_policy() {
        assert!(!ExperimentalFeature::ProtxSending.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::ProtxSending.default_for(&DashNetwork::Testnet));
        assert!(!ExperimentalFeature::SharedMasternodeSends.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::SharedMasternodeSends.default_for(&DashNetwork::Testnet));
        assert!(!ExperimentalFeature::CoinJoinConversions.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::CoinJoinConversions.default_for(&DashNetwork::Testnet));
        assert!(ExperimentalFeature::PlatformAddressSends.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::PlatformAddressSends.default_for(&DashNetwork::Testnet));
        assert!(
            !ExperimentalFeature::IdentityToPlatformAddresses.default_for(&DashNetwork::Mainnet)
        );
        assert!(
            ExperimentalFeature::IdentityToPlatformAddresses.default_for(&DashNetwork::Testnet)
        );
        assert!(!ExperimentalFeature::PlatformRegistration.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::PlatformRegistration.default_for(&DashNetwork::Testnet));
        assert!(ExperimentalFeature::ShieldedRegistration.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::ShieldedRegistration.default_for(&DashNetwork::Testnet));
        assert!(!ExperimentalFeature::PlatformContactPayment.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::PlatformContactPayment.default_for(&DashNetwork::Testnet));
        assert!(!ExperimentalFeature::ShieldedRemainderRecover.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::ShieldedRemainderRecover.default_for(&DashNetwork::Testnet));
        assert!(ExperimentalFeature::ShieldedSpends.default_for(&DashNetwork::Mainnet));
        assert!(ExperimentalFeature::ShieldedSpends.default_for(&DashNetwork::Testnet));
        assert!(!ExperimentalFeature::ShieldedSpends.default_for(&DashNetwork::Regtest));
        assert!(
            !ExperimentalFeature::ShieldedSpends
                .default_for(&DashNetwork::Devnet { name: "dev".into() })
        );
    }

    #[test]
    fn overrides_beat_defaults_in_both_directions() {
        let mut overrides = ExperimentalOverrides::default();
        assert!(!overrides.is_enabled(ExperimentalFeature::ProtxSending, &DashNetwork::Mainnet));
        overrides.set(ExperimentalFeature::ProtxSending, true);
        assert!(overrides.is_enabled(ExperimentalFeature::ProtxSending, &DashNetwork::Mainnet));
        overrides.set(ExperimentalFeature::ProtxSending, false);
        assert!(!overrides.is_enabled(ExperimentalFeature::ProtxSending, &DashNetwork::Testnet));
        overrides.clear(ExperimentalFeature::ProtxSending);
        assert!(overrides.is_enabled(ExperimentalFeature::ProtxSending, &DashNetwork::Testnet));
    }

    #[test]
    fn from_key_map_ignores_unknown_keys() {
        let map = BTreeMap::from([
            ("protxSending".into(), true),
            ("ctxRequestPay".into(), true),
            ("futureFeature".into(), false),
        ]);
        let overrides = ExperimentalOverrides::from_key_map(&map);
        assert_eq!(overrides.get(ExperimentalFeature::ProtxSending), Some(true));
        assert_eq!(
            overrides.get(ExperimentalFeature::CoinJoinConversions),
            None
        );
    }

    #[test]
    fn session_overrides_drive_engine_gates() {
        let f = crate::platform::lease::session_tests::fixture(false);
        let s = &f.session;
        let net = s.network().core_network();
        crate::platform::shielded_pool::force_keyset_spends(s, false);
        assert!(!crate::platform::shielded_pool::session_keyset_spends(s));
        assert!(crate::platform::platform_moves::address_sends_open_for(s, net).is_ok());
        assert!(crate::platform::registration_platform::require_enabled(s).is_ok());
        assert!(crate::platform::contact_payout::refuse_on_mainnet(s).is_ok());

        let mut overrides = ExperimentalOverrides::default();
        overrides.set(ExperimentalFeature::ShieldedSpends, true);
        overrides.set(ExperimentalFeature::PlatformAddressSends, false);
        overrides.set(ExperimentalFeature::PlatformRegistration, false);
        overrides.set(ExperimentalFeature::PlatformContactPayment, false);
        s.set_experimental_overrides(overrides);

        assert!(crate::platform::shielded_pool::session_keyset_spends(s));
        assert!(crate::platform::platform_moves::address_sends_open_for(s, net).is_err());
        assert!(crate::platform::registration_platform::require_enabled(s).is_err());
        assert!(crate::platform::contact_payout::refuse_on_mainnet(s).is_err());

        crate::platform::shielded_pool::force_keyset_spends(s, true);
        let mut disable_spends = ExperimentalOverrides::default();
        disable_spends.set(ExperimentalFeature::ShieldedSpends, false);
        s.set_experimental_overrides(disable_spends);
        assert!(!crate::platform::shielded_pool::session_keyset_spends(s));

        s.set_experimental_overrides(ExperimentalOverrides::default());
        assert!(crate::platform::shielded_pool::session_keyset_spends(s));
        assert!(crate::platform::platform_moves::address_sends_open_for(s, net).is_ok());
        assert!(crate::platform::registration_platform::require_enabled(s).is_ok());
        assert!(crate::platform::contact_payout::refuse_on_mainnet(s).is_ok());
    }
}
