//! Profiles and avatars.

use dw_engine::platform::{
    AvatarCandidate, AvatarChange, AvatarImage, AvatarSize, AvatarSource, CropRect,
    ProfileBaseline, ProfileEdit, ProfileLimits, TipKind,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use crate::dto::platform::DashPayProfile;
use crate::dto::mirror_enum;

/// Character limits from the DashPay contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DashPayProfileLimits {
    pub display_name_max: u32,
    pub public_message_max: u32,
}

impl From<ProfileLimits> for DashPayProfileLimits {
    fn from(l: ProfileLimits) -> Self {
        let ProfileLimits {
            display_name_max,
            public_message_max,
        } = l;
        DashPayProfileLimits {
            display_name_max,
            public_message_max,
        }
    }
}

/// What `dashpayUpdateProfile` does to the avatar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AvatarChangeArgs {
    Keep,
    Remove,
    /// A candidate from `dashpayPrepareAvatar`.
    Set { candidate: String },
}

impl From<AvatarChangeArgs> for AvatarChange {
    fn from(c: AvatarChangeArgs) -> Self {
        match c {
            AvatarChangeArgs::Keep => AvatarChange::Keep,
            AvatarChangeArgs::Remove => AvatarChange::Remove,
            AvatarChangeArgs::Set { candidate } => AvatarChange::Set { candidate },
        }
    }
}

/// The whole new profile; `null` clears a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEditArgs {
    pub display_name: Option<String>,
    pub public_message: Option<String>,
    pub avatar: AvatarChangeArgs,
    /// What the edit was made against; without one it replaces whatever
    /// Platform holds. A profile changed since is `profile.conflict`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub baseline: Option<ProfileBaselineArgs>,
}

/// The profile an edit was made against: what `dashpayProfile` showed
/// (`null`: no profile).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileBaselineArgs {
    pub profile: Option<DashPayProfile>,
}

impl From<ProfileEditArgs> for ProfileEdit {
    fn from(e: ProfileEditArgs) -> Self {
        let ProfileEditArgs {
            display_name,
            public_message,
            avatar,
            baseline,
        } = e;
        ProfileEdit {
            display_name,
            public_message,
            avatar: avatar.into(),
            baseline: baseline.map(|b| ProfileBaseline {
                profile: b.profile.map(Into::into),
            }),
        }
    }
}

/// Pixels of the source image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CropArgs {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl From<CropArgs> for CropRect {
    fn from(c: CropArgs) -> Self {
        let CropArgs {
            x,
            y,
            width,
            height,
        } = c;
        CropRect {
            x,
            y,
            width,
            height,
        }
    }
}

/// Where a new avatar comes from. `Debug` shows a file's size and hides a
/// Gravatar e-mail address.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AvatarSourceArgs {
    /// Image bytes (base64); the engine bounds their size and re-encodes them.
    File {
        #[ts(type = "string")]
        #[serde(with = "crate::dto::base64")]
        bytes: Vec<u8>,
        crop: Option<CropArgs>,
    },
    Url {
        url: String,
    },
    Gravatar {
        email: String,
    },
}

impl std::fmt::Debug for AvatarSourceArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File { bytes, crop } => f
                .debug_struct("File")
                .field("bytes", &bytes.len())
                .field("crop", crop)
                .finish(),
            Self::Url { url } => f.debug_struct("Url").field("url", url).finish(),
            Self::Gravatar { .. } => f.write_str("Gravatar { .. }"),
        }
    }
}

impl From<AvatarSourceArgs> for AvatarSource {
    fn from(s: AvatarSourceArgs) -> Self {
        match s {
            AvatarSourceArgs::File { bytes, crop } => AvatarSource::File {
                bytes,
                crop: crop.map(Into::into),
            },
            AvatarSourceArgs::Url { url } => AvatarSource::Url { url },
            AvatarSourceArgs::Gravatar { email } => AvatarSource::Gravatar { email },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum AvatarSizeName {
    /// 128 px.
    Small,
    /// 256 px.
    Large,
}

mirror_enum!(AvatarSize => AvatarSizeName { Small, Large });
mirror_enum!(AvatarSizeName => AvatarSize { Small, Large });

/// An engine-re-encoded PNG thumbnail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AvatarThumbnail {
    /// PNG bytes (base64).
    #[ts(type = "string")]
    #[serde(with = "crate::dto::base64")]
    pub png: Vec<u8>,
    pub size: AvatarSizeName,
}

impl From<AvatarImage> for AvatarThumbnail {
    fn from(i: AvatarImage) -> Self {
        let AvatarImage { png, size } = i;
        AvatarThumbnail {
            png,
            size: size.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AvatarCandidateInfo {
    /// Pass it to `dashpayUploadAvatar` or as `avatar.candidate` of an edit.
    pub id: String,
    pub preview: AvatarThumbnail,
    /// Set for `url` and `gravatar` sources, and after an upload.
    pub url: Option<String>,
    /// A `file` source needs `dashpayUploadAvatar` before it can be published.
    pub needs_upload: bool,
}

impl From<AvatarCandidate> for AvatarCandidateInfo {
    fn from(c: AvatarCandidate) -> Self {
        let AvatarCandidate {
            id,
            preview,
            url,
            needs_upload,
        } = c;
        AvatarCandidateInfo {
            id,
            preview: preview.into(),
            url,
            needs_upload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TipAddresses {
    pub revision: String,
    pub core: Option<String>,
    pub platform: Option<String>,
    pub shielded: Option<String>,
}

impl From<dw_engine::platform::TipAddresses> for TipAddresses {
    fn from(a: dw_engine::platform::TipAddresses) -> Self {
        Self {
            revision: a.revision,
            core: a.core,
            platform: a.platform,
            shielded: a.shielded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TipKindName {
    Core,
    Platform,
    Shielded,
}
mirror_enum!(TipKindName => TipKind { Core, Platform, Shielded });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TipChange {
    pub revision: String,
    pub kind: TipKindName,
    pub address: Option<String>,
}
impl From<TipChange> for dw_engine::platform::TipChange {
    fn from(a: TipChange) -> Self {
        Self {
            revision: a.revision,
            kind: a.kind.into(),
            address: a.address,
        }
    }
}
