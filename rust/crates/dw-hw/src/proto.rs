use prost::Message;

#[derive(Clone, Copy, PartialEq, Message)]
pub struct Empty {}

#[derive(Clone, PartialEq, Message)]
pub struct Initialize {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub session_id: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Features {
    #[prost(string, optional, tag = "1")]
    pub vendor: Option<String>,
    #[prost(uint32, required, tag = "2")]
    pub major_version: u32,
    #[prost(uint32, required, tag = "3")]
    pub minor_version: u32,
    #[prost(uint32, required, tag = "4")]
    pub patch_version: u32,
    #[prost(bool, optional, tag = "5")]
    pub bootloader_mode: Option<bool>,
    #[prost(bool, optional, tag = "7")]
    pub pin_protection: Option<bool>,
    #[prost(bool, optional, tag = "8")]
    pub passphrase_protection: Option<bool>,
    #[prost(bool, optional, tag = "12")]
    pub initialized: Option<bool>,
    #[prost(bool, optional, tag = "16")]
    pub unlocked: Option<bool>,
    #[prost(uint32, optional, tag = "19")]
    pub backup_availability: Option<u32>,
    #[prost(string, optional, tag = "21")]
    pub model: Option<String>,
    #[prost(string, optional, tag = "25")]
    pub fw_vendor: Option<String>,
    #[prost(bool, optional, tag = "27")]
    pub unfinished_backup: Option<bool>,
    #[prost(bool, optional, tag = "28")]
    pub no_backup: Option<bool>,
    #[prost(uint32, optional, tag = "29")]
    pub recovery_status: Option<u32>,
    #[prost(uint32, repeated, packed = "false", tag = "30")]
    pub capabilities: Vec<u32>,
    #[prost(bytes = "vec", optional, tag = "35")]
    pub session_id: Option<Vec<u8>>,
    #[prost(uint32, optional, tag = "37")]
    pub safety_checks: Option<u32>,
    #[prost(string, optional, tag = "44")]
    pub internal_model: Option<String>,
    #[prost(bool, optional, tag = "56")]
    pub firmware_corrupted: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Failure {
    #[prost(uint32, optional, tag = "1")]
    pub code: Option<u32>,
    #[prost(string, optional, tag = "2")]
    pub message: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Message)]
pub struct PinMatrixRequest {
    #[prost(uint32, optional, tag = "1")]
    pub kind: Option<u32>,
}

#[derive(Clone, PartialEq, Message, zeroize::ZeroizeOnDrop)]
#[prost(skip_debug)]
pub struct HostAck {
    #[prost(string, required, tag = "1")]
    pub value: String,
}

#[derive(Clone, Copy, PartialEq, Message)]
pub struct PassphraseAck {
    #[prost(bool, required, tag = "3")]
    pub on_device: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct GetPublicKey {
    #[prost(uint32, repeated, packed = "false", tag = "1")]
    pub address_n: Vec<u32>,
    #[prost(string, required, tag = "4")]
    pub coin_name: String,
    #[prost(bool, required, tag = "6")]
    pub ignore_xpub_magic: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct PublicKey {
    #[prost(string, required, tag = "2")]
    pub xpub: String,
    #[prost(uint32, optional, tag = "3")]
    pub root_fingerprint: Option<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GetAddress {
    #[prost(uint32, repeated, packed = "false", tag = "1")]
    pub address_n: Vec<u32>,
    #[prost(string, required, tag = "2")]
    pub coin_name: String,
    #[prost(bool, required, tag = "3")]
    pub show_display: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct Address {
    #[prost(string, required, tag = "1")]
    pub address: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SignMessage {
    #[prost(uint32, repeated, packed = "false", tag = "1")]
    pub address_n: Vec<u32>,
    #[prost(bytes = "vec", required, tag = "2")]
    pub message: Vec<u8>,
    #[prost(string, required, tag = "3")]
    pub coin_name: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct MessageSignature {
    #[prost(string, required, tag = "1")]
    pub address: String,
    #[prost(bytes = "vec", required, tag = "2")]
    pub signature: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SignTx {
    #[prost(uint32, required, tag = "1")]
    pub outputs_count: u32,
    #[prost(uint32, required, tag = "2")]
    pub inputs_count: u32,
    #[prost(string, required, tag = "3")]
    pub coin_name: String,
    #[prost(uint32, required, tag = "4")]
    pub version: u32,
    #[prost(uint32, required, tag = "5")]
    pub lock_time: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct TxRequest {
    #[prost(uint32, optional, tag = "1")]
    pub request_type: Option<u32>,
    #[prost(message, optional, tag = "2")]
    pub details: Option<Details>,
    #[prost(message, optional, tag = "3")]
    pub serialized: Option<Serialized>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Details {
    #[prost(uint32, optional, tag = "1")]
    pub request_index: Option<u32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub tx_hash: Option<Vec<u8>>,
    #[prost(uint32, optional, tag = "3")]
    pub extra_data_len: Option<u32>,
    #[prost(uint32, optional, tag = "4")]
    pub extra_data_offset: Option<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Serialized {
    #[prost(uint32, optional, tag = "1")]
    pub signature_index: Option<u32>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub signature: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub serialized_tx: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TxAck {
    #[prost(message, required, tag = "1")]
    pub tx: Transaction,
}

#[derive(Clone, PartialEq, Message)]
pub struct Transaction {
    #[prost(uint32, optional, tag = "1")]
    pub version: Option<u32>,
    #[prost(message, repeated, tag = "2")]
    pub inputs: Vec<Input>,
    #[prost(message, repeated, tag = "3")]
    pub bin_outputs: Vec<BinaryOutput>,
    #[prost(uint32, optional, tag = "4")]
    pub lock_time: Option<u32>,
    #[prost(message, repeated, tag = "5")]
    pub outputs: Vec<Output>,
    #[prost(uint32, optional, tag = "6")]
    pub inputs_cnt: Option<u32>,
    #[prost(uint32, optional, tag = "7")]
    pub outputs_cnt: Option<u32>,
    #[prost(bytes = "vec", optional, tag = "8")]
    pub extra_data: Option<Vec<u8>>,
    #[prost(uint32, optional, tag = "9")]
    pub extra_data_len: Option<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Input {
    #[prost(uint32, repeated, packed = "false", tag = "1")]
    pub address_n: Vec<u32>,
    #[prost(bytes = "vec", required, tag = "2")]
    pub prev_hash: Vec<u8>,
    #[prost(uint32, required, tag = "3")]
    pub prev_index: u32,
    #[prost(bytes = "vec", optional, tag = "4")]
    pub script_sig: Option<Vec<u8>>,
    #[prost(uint32, required, tag = "5")]
    pub sequence: u32,
    #[prost(uint64, optional, tag = "8")]
    pub amount: Option<u64>,
}

#[derive(Clone, PartialEq, Message)]
pub struct BinaryOutput {
    #[prost(uint64, required, tag = "1")]
    pub amount: u64,
    #[prost(bytes = "vec", required, tag = "2")]
    pub script_pubkey: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Output {
    #[prost(string, optional, tag = "1")]
    pub address: Option<String>,
    #[prost(uint32, repeated, packed = "false", tag = "2")]
    pub address_n: Vec<u32>,
    #[prost(uint64, required, tag = "3")]
    pub amount: u64,
    #[prost(uint32, required, tag = "4")]
    pub script_type: u32,
}
