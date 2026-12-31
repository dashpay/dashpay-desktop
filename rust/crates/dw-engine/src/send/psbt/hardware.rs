use std::str::FromStr;
use std::sync::Arc;

use dashcore::Address;
use dw_hw::{Account, AccountPath};
use dw_psbt::PartiallySignedTransaction as Psbt;
use dw_vault::{GrantKind, VaultError};
use key_wallet::bip32::{ChildNumber, DerivationPath, ExtendedPubKey};

use super::{PsbtFailure, check_held_inputs, coins_of, ownership};
use crate::coins::{CoinFence, own_funds_address_info};
use crate::multiwallet::watch_only_wallet_id;
use crate::send::SpendOwner;
use crate::{EngineError, HardwareError, NetworkSession, WalletId};

#[cfg(test)]
fn one_input_payment(fee: u64) -> (Psbt, dashcore::Transaction, dashcore::ScriptBuf) {
    use dashcore::{Network, OutPoint, Transaction, TxIn, TxOut};
    let secret = secp256k1::SecretKey::from_secret_bytes([42; 32]).unwrap();
    let public = dashcore::PublicKey::new(secp256k1::PublicKey::from_secret_key(&secret));
    let script = Address::p2pkh(&public, Network::Testnet).script_pubkey();
    let parent = Transaction {
        version: 2,
        lock_time: 0,
        input: vec![TxIn::default()],
        output: vec![TxOut {
            value: 3_000_000,
            script_pubkey: script.clone(),
        }],
        special_transaction_payload: None,
    };
    let mut tx = parent.clone();
    tx.input[0].previous_output = OutPoint::new(parent.txid(), 0);
    tx.output[0].value -= fee;
    let mut psbt = Psbt::from_unsigned_tx(tx.clone()).unwrap();
    psbt.inputs[0].non_witness_utxo = Some(parent);
    (psbt, tx, script)
}

/// The edge of #2225 (5): a fee whose rate is within bounds at a 107-byte
/// scriptSig and over them at 106. A device that does not grind for low R
/// returns either about as often, so the check before signing refuses it,
/// and the final check refuses it at a 106-byte signature.
#[test]
fn trezor_refuses_before_signing_a_fee_only_a_long_signature_keeps_in_bounds() {
    use dashcore::Network;
    use secp256k1::{Message, PublicKey, SecretKey};
    let (psbt, tx, script) = one_input_payment(1_920_000);
    assert!(matches!(
        check_fee(&psbt, &dw_psbt::analyze(&psbt, Network::Testnet)),
        Err(EngineError::Psbt(PsbtFailure::FeeRateTooHigh { .. }))
    ));
    let secret = SecretKey::from_secret_bytes([42; 32]).unwrap();
    let public = dashcore::PublicKey::new(PublicKey::from_secret_key(&secret));
    let mut tx = tx;
    let mut lengths = std::collections::BTreeSet::new();
    for lock_time in 0..64 {
        tx.lock_time = lock_time;
        let mut psbt = psbt.clone();
        psbt.unsigned_tx.lock_time = lock_time;
        let hash = dashcore::sighash::SighashCache::new(&tx)
            .legacy_signature_hash(0, &script, 1)
            .unwrap();
        let signature = secret.sign_ecdsa(Message::from_digest(*hash.as_byte_array()));
        let mut signed = tx.clone();
        signed.input[0].script_sig = dashcore::blockdata::script::Builder::new()
            .push_slice(dashcore::ecdsa::Signature::sighash_all(signature).serialize())
            .push_key(&public)
            .into_script();
        let len = signed.input[0].script_sig.len();
        assert_eq!(super::check_final_fee(&psbt, &signed).is_ok(), len == 107);
        lengths.insert(len);
        if lengths.contains(&106) && lengths.contains(&107) {
            return;
        }
    }
    panic!("missing signature lengths: {lengths:?}");
}

/// #2225 (5): the highest fee the check before signing accepts passes the
/// final check at every scriptSig length from 104 to 107 bytes (shorter
/// ones are rarer than one in eight million), and one duff more is refused
/// before signing.
#[test]
fn trezor_fee_accepted_before_signing_passes_after_at_every_signature_length() {
    use dashcore::Network;
    let accepts = |fee| {
        let (psbt, _, _) = one_input_payment(fee);
        check_fee(&psbt, &dw_psbt::analyze(&psbt, Network::Testnet)).is_ok()
    };
    let mut fee = 1_920_000;
    while !accepts(fee) {
        fee -= 1;
    }
    assert!(!accepts(fee + 1));
    let (psbt, tx, _) = one_input_payment(fee);
    for len in 104..=107 {
        let mut signed = tx.clone();
        signed.input[0].script_sig = dashcore::ScriptBuf::from(vec![0; len]);
        assert!(super::check_final_fee(&psbt, &signed).is_ok(), "{len}");
    }
}

/// How many bytes shorter than [`dw_psbt::estimated_size`]'s 106-byte
/// P2PKH scriptSig (a 70-byte DER signature) a device's may be, for the
/// fee-rate check before signing. A device does not grind for low R: its
/// DER signature is 71 bytes about half the time and 70 nearly all the
/// rest; R or S a byte short makes it 69 about once in 250, and 68 about
/// once in 40,000. Shorter ones are rarer than one in eight million.
const SHORTER_DEVICE_SIGNATURE: usize = 2;

/// The spend claim of a payment a hardware wallet signed: one per payment,
/// whatever its signatures ([`SpendOwner::Device`]).
pub(super) fn device_claim(psbt: &Psbt) -> SpendOwner {
    SpendOwner::Device(dw_psbt::unsigned_txid(psbt))
}

pub(super) fn check_fee(psbt: &Psbt, analysis: &dw_psbt::Analysis) -> Result<(), EngineError> {
    let fee = analysis.fee.ok_or(PsbtFailure::FeeUnknown)?;
    if fee > super::super::MAX_TX_FEE {
        return Err(PsbtFailure::AbsurdFee { fee }.into());
    }
    // The rate at the shortest signatures, so what passes here passes
    // `check_final_fee` after the device signed (#2225).
    let min_signed_size = analysis
        .estimated_size
        .saturating_sub(SHORTER_DEVICE_SIGNATURE.saturating_mul(psbt.inputs.len()));
    super::check_fee_rate(fee.saturating_mul(1000) / min_signed_size.max(1) as u64)
}

/// `paths` of the wallet's own addresses as the device of `account` knows them.
pub(super) fn device_paths(account: &Account, paths: dw_psbt::KeyPaths) -> dw_psbt::KeyPaths {
    paths
        .into_iter()
        .map(|(input, path)| (input, account.path().on_device(path, account.network())))
        .collect()
}

impl NetworkSession {
    /// Reads an account of the connected Trezor and has its first address
    /// confirmed on it, for [`Self::import_trezor_account`]. `path` is the
    /// account's, such as `m/44'/5'/1'`; `None` is the first Dash account.
    /// Returns the account's key and the address.
    pub async fn trezor_account(
        self: &Arc<Self>,
        operation_id: String,
        path: Option<String>,
    ) -> Result<(String, String), EngineError> {
        let path = match path {
            Some(text) => text.parse()?,
            None => AccountPath::first(self.network.core_network())?,
        };
        let operation = self.trezor_prompts.start(operation_id)?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            this.pending_trezor.lock().unwrap().take();
            let network = this.network.core_network();
            let epoch = this.vault.epoch();
            let (account, address) = this
                .hardware_request(epoch, operation, move |interaction| {
                    dw_hw::pair(network, &path, interaction)
                })
                .await?;
            let xpub = account.key().to_string();
            *this.pending_trezor.lock().unwrap() = Some((account, std::time::Instant::now()));
            Ok((xpub, address.to_string()))
        })
        .await
    }

    async fn hardware_request<Value: Send + 'static>(
        self: &Arc<Self>,
        epoch: u64,
        operation: Arc<crate::trezor::Operation>,
        action: impl FnOnce(dw_hw::Interaction<'_>) -> Result<Value, HardwareError> + Send + 'static,
    ) -> Result<Value, EngineError> {
        let this = Arc::clone(self);
        let worker = Arc::clone(&operation);
        let result = tokio::task::spawn_blocking(move || {
            let cancelled =
                || worker.cancelled() || this.gate.is_closed() || this.vault.epoch() != epoch;
            action(dw_hw::Interaction {
                cancelled: &cancelled,
                prompt: &|kind, deadline| worker.ask(kind, deadline, &cancelled),
            })
        })
        .await?;
        if self.vault.epoch() != epoch || self.gate.is_closed() {
            return Err(VaultError::Locked.into());
        }
        operation.check_active()?;
        Ok(result?)
    }

    pub(super) async fn hardware_account(&self, id: WalletId) -> Result<Account, EngineError> {
        self.refuse_while_restored()?;
        self.device_account(id).await
    }

    /// The account `id` watches, where its device keeps it.
    pub(crate) async fn device_account(&self, id: WalletId) -> Result<Account, EngineError> {
        let key = self.device_account_key(id).await?;
        let path = match self.trezor_path(id).await? {
            Some(path) => path,
            None => AccountPath::first(key.network)?,
        };
        Ok(Account::new(path, key)?)
    }

    /// Where a paired Trezor keeps the account of `id`; `None` for the first
    /// Dash account.
    pub(crate) async fn trezor_path(
        &self,
        id: WalletId,
    ) -> Result<Option<AccountPath>, EngineError> {
        let stored = self
            .appdb_op(move |db| {
                db.setting(&id.to_string(), crate::multiwallet::TREZOR_PATH_SETTING)
            })
            .await?;
        Ok(stored.map(|text| text.parse()).transpose()?)
    }

    pub(crate) async fn device_account_key(
        &self,
        id: WalletId,
    ) -> Result<ExtendedPubKey, EngineError> {
        self.require_wallet(&id)?;
        if self.vault.has_wallet_secret(&id.0) {
            return Err(HardwareError::Unsupported.into());
        }
        let manager = self.manager()?;
        let wallets = manager.wallet_manager_arc();
        let wallets = wallets.read().await;
        let key = wallets
            .get_wallet(&id.0)
            .and_then(|wallet| {
                wallet
                    .accounts
                    .standard_bip44_accounts
                    .get(&key_wallet::ChildIndex::ZERO)
            })
            .ok_or(HardwareError::Unsupported)?
            .account_xpub;
        let network = self.network.core_network();
        if key.network != network || watch_only_wallet_id(&key, network) != id {
            return Err(HardwareError::Mismatch.into());
        }
        Ok(key)
    }

    /// `text` as an address of the wallet, and its path on the device of
    /// `account`.
    pub(in crate::send) async fn hardware_address(
        &self,
        id: WalletId,
        account: &Account,
        text: String,
    ) -> Result<(Address, DerivationPath), EngineError> {
        let address = Address::from_str(&text)
            .ok()
            .and_then(|parsed| parsed.require_network(self.network.core_network()).ok())
            .ok_or_else(|| EngineError::InvalidAddress(text.clone()))?;
        let wallet = self.wallet(&id).await?;
        let state = crate::wallet_read::info_of(&wallet).await?;
        let path = own_funds_address_info(&state.core_wallet, &address)
            .ok_or(EngineError::AddressNotMine(text))?
            .path;
        Ok((address, account.path().on_device(path, account.network())))
    }

    pub async fn trezor_verify_address(
        self: &Arc<Self>,
        id: WalletId,
        address: String,
        operation_id: String,
    ) -> Result<(), EngineError> {
        let operation = self.trezor_prompts.start(operation_id)?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let epoch = this.vault.epoch();
            let account = this.device_account(id).await?;
            let (address, path) = this.hardware_address(id, &account, address).await?;
            this.hardware_request(epoch, operation, move |interaction| {
                dw_hw::verify_address(&account, &path, &address, interaction)
            })
            .await?;
            this.require_wallet(&id)?;
            Ok(())
        })
        .await
    }

    pub async fn trezor_sign_message(
        self: &Arc<Self>,
        id: WalletId,
        address: String,
        message: Vec<u8>,
        grant_id: String,
        operation_id: String,
    ) -> Result<String, EngineError> {
        let operation = self.trezor_prompts.start(operation_id)?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let account = this.hardware_account(id).await?;
            let epoch = this.vault.epoch();
            this.vault
                .check_grant(&grant_id, GrantKind::SignMessage, Some(&id.0))?;
            dw_hw::validate_message(&message)?;
            let (address, path) = this.hardware_address(id, &account, address).await?;
            operation.check_active()?;
            this.vault
                .redeem_grant(&grant_id, GrantKind::SignMessage, Some(&id.0))?;
            let signature = this
                .hardware_request(epoch, operation, move |interaction| {
                    dw_hw::sign_message(&account, &path, &address, &message, interaction)
                })
                .await?;
            this.require_wallet(&id)?;
            Ok(signature)
        })
        .await
    }

    /// Checks that every input of `psbt` is a spendable coin of `id`'s send
    /// account that nothing holds but this payment's own [`device_claim`],
    /// under the coin fence it returns.
    pub(super) async fn hardware_coins(
        &self,
        id: WalletId,
        psbt: &Psbt,
    ) -> Result<CoinFence, EngineError> {
        let wallet = self.wallet(&id).await?;
        let fence = self.coin_fence(id).await?;
        self.replay_guard(id, 0).await?;
        let claim = device_claim(psbt);
        let snapshot = self
            .coin_snapshot_exempt(&fence, &wallet, Some(claim), None)
            .await?;
        let state = crate::wallet_read::info_of(&wallet).await?;
        let excluded = self.hub.recovery_exclusions(id, &state.core_wallet);
        let unresolved = self.leases.unresolved_lock_inputs(id);
        let device_held = self.spends.held_by_other_devices(&id, claim);
        if let Some(input) =
            (psbt.unsigned_tx.input.iter()).find(|i| device_held.contains(&i.previous_output))
        {
            return Err(PsbtFailure::CoinHeld(format!(
                "input {} is held: another payment signed on the hardware wallet spends it (broadcast that payment, or restart the app to release it)",
                input.previous_output
            ))
            .into());
        }
        let coins = coins_of(&psbt.unsigned_tx);
        check_held_inputs(&coins, &snapshot, &excluded, &unresolved)?;
        for (index, input) in psbt.unsigned_tx.input.iter().enumerate() {
            let spent = dw_psbt::spent_output(psbt, index).ok_or(PsbtFailure::FeeUnknown)?;
            if !snapshot.coins.iter().any(|coin| {
                coin.send_account
                    && coin.utxo.outpoint == input.previous_output
                    && coin.utxo.value() == spent.value
                    && coin.utxo.address.script_pubkey() == spent.script_pubkey
                    && coin.utxo.is_spendable(snapshot.height)
            }) {
                return Err(
                    super::super::SendFailure::OutpointUnavailable(input.previous_output).into(),
                );
            }
        }
        Ok(fence)
    }

    /// Signs `psbt` on the paired hardware wallet. The fee rate is checked
    /// before signing at the shortest signature a device returns
    /// ([`check_fee`]) and again on the result. Once signed, the payment's
    /// coins are held ([`SpendOwner::Device`]) until the wallet sees them
    /// spent or the session closes: another payment over them is refused,
    /// this one may be signed again and broadcast.
    pub async fn trezor_sign_psbt(
        self: &Arc<Self>,
        id: WalletId,
        psbt: Psbt,
        grant_id: String,
        operation_id: String,
    ) -> Result<Psbt, EngineError> {
        self.sign_device_payment(id, psbt, grant_id, operation_id, dw_hw::sign)
            .await
    }

    pub(in crate::send) async fn sign_device_payment(
        self: &Arc<Self>,
        id: WalletId,
        psbt: Psbt,
        grant_id: String,
        operation_id: String,
        sign: impl FnOnce(
            &Account,
            Psbt,
            &dw_psbt::KeyPaths,
            Option<(usize, DerivationPath)>,
            dw_hw::Interaction<'_>,
        ) -> Result<Psbt, HardwareError>
        + Send
        + 'static,
    ) -> Result<Psbt, EngineError> {
        let operation = self.trezor_prompts.start(operation_id)?;
        let this = Arc::clone(self);
        self.on_runtime(async move {
            let _op = this.enter().await?;
            let account = this.hardware_account(id).await?;
            let network = account.network();
            let epoch = this.vault.epoch();
            let kind = this.psbt_grant_kind(&id, &grant_id, &psbt)?;
            this.vault.check_grant(&grant_id, kind, Some(&id.0))?;
            dw_hw::validate_shape(&psbt)?;
            check_fee(&psbt, &dw_psbt::analyze(&psbt, network))?;
            let wallet = this.wallet(&id).await?;
            let (owned, change) = {
                let state = crate::wallet_read::info_of(&wallet).await?;
                let info = &state.core_wallet;
                let change =
                    psbt.unsigned_tx
                        .output
                        .iter()
                        .enumerate()
                        .find_map(|(index, output)| {
                            let address =
                                Address::from_script(&output.script_pubkey, network).ok()?;
                            let path = own_funds_address_info(info, &address)?.path;
                            (path.as_ref().get(3)
                                == Some(&ChildNumber::Normal(key_wallet::ChildIndex::new_const(1))))
                            .then(|| (index, account.path().on_device(path, network)))
                        });
                (ownership(info, &psbt, network), change)
            };
            let outflow = owned.outflow(&psbt).ok_or(PsbtFailure::FeeUnknown);
            let paths = device_paths(&account, owned.paths);
            dw_hw::validate_payment(&account, &psbt, &paths, change.clone())?;
            let outflow = outflow?;
            this.hardware_coins(id, &psbt).await?;
            operation.check_active()?;
            let max_duffs = this
                .vault
                .redeem_grant(&grant_id, kind, Some(&id.0))?
                .max_duffs()
                .unwrap_or(0);
            if outflow > max_duffs {
                return Err(PsbtFailure::GrantExceeded { max_duffs }.into());
            }
            let signed = this
                .hardware_request(epoch, Arc::clone(&operation), move |interaction| {
                    sign(&account, psbt, &paths, change, interaction)
                })
                .await?;
            let tx = dw_psbt::extract(&signed).map_err(PsbtFailure::from)?;
            super::check_final_fee(&signed, &tx)?;
            let _fence = this.hardware_coins(id, &signed).await?;
            if this.vault.epoch() != epoch || this.gate.is_closed() {
                return Err(VaultError::Locked.into());
            }
            operation.check_active()?;
            // Held as a software send holds its inputs once signed (#2225),
            // read and taken under one fence.
            this.spends.reserve(
                id,
                device_claim(&signed),
                tx.input.iter().map(|i| i.previous_output),
            );
            Ok(signed)
        })
        .await
    }
}
