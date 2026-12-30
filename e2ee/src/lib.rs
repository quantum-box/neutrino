//! Step 1 prototype of the encrypted chat. Test data only: not reviewed by a cryptographer.

pub mod device;
pub mod ffi;
pub mod identity;
pub mod remote;
pub mod server;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("file: {0}")]
    File(#[from] std::io::Error),
    #[error("format: {0}")]
    Json(#[from] serde_json::Error),
    #[error("envelope: {0}")]
    Envelope(#[from] openmls::prelude::tls_codec::Error),
    #[error("not a room message")]
    NotAMessage(#[from] openmls::framing::errors::ProtocolMessageError),
    #[error("MLS: {0}")]
    Mls(String),
    #[error("cryptography failed")]
    Crypto,
    #[error("the device list is not properly signed")]
    BadList,
    #[error("the server returned an older device list for {0}")]
    OldList(String),
    #[error("the server returned two contradicting device lists for {0}")]
    SplitList(String),
    /// Stop sending and ask the person to check with their friend.
    #[error("the key of {0} has changed")]
    KeyChanged(String),
    /// Nothing may be sealed for them before it is certain that this is their key. See `Device::gate`.
    #[error("the key of {0} was not found in the public record")]
    Unproven(String),
    #[error("{0} has no device list")]
    NoList(String),
    #[error("a device was never approved by its owner")]
    Unapproved,
    #[error("this change is not allowed: {0}")]
    NotAllowed(&'static str),
    #[error("the server skipped an envelope")]
    Gap,
    #[error("the server refused this device")]
    Refused,
    #[error("not in this room")]
    NotInRoom,
    #[error("no key package left for a device")]
    NoPackage,
    /// The person must say that these people belong here. See `Device::confirm`.
    #[error("not known on this device: {}", .0.join(", "))]
    Unconfirmed(Vec<String>),
    #[error("no longer in this room")]
    Evicted,
    /// A change could not be accepted, so nothing after it can be read. See `Device::come_back`.
    #[error("cut off from this room")]
    CutOff,
    /// Written for people who have changed since. See `Device::unsent`.
    #[error("held back, because the room was entered anew")]
    Held,
    #[error("too many attempts")]
    Busy,
    /// Internal: this person's list has to be fetched, at least up to this version with this
    /// fingerprint. That happens outside, never while the file is locked.
    #[error("the device list of {0} is needed")]
    NeedList(String, u64, [u8; 32]),
    /// No answer (0), or one that says no. Nothing is decided by it: try again later.
    #[error("the server answered {0}: {1}")]
    Server(u16, String),
    /// Only tests cause this, in place of being killed.
    #[error("stopped by a test")]
    Stopped,
}

impl Error {
    /// The answer may be different later, for instance once the server shows a newer device list.
    /// Nothing may be skipped or thrown away because of one of these.
    pub fn may_pass(&self) -> bool {
        use Error::*;
        matches!(self, Db(_) | NoList(_) | OldList(_) | SplitList(_) | BadList | KeyChanged(_) | Unproven(_) | Unapproved | Gap | Server(..) | NeedList(..))
    }
}

impl From<keys::Error> for Error {
    fn from(e: keys::Error) -> Self {
        match e {
            keys::Error::Json(e) => Self::Json(e),
            keys::Error::Old(account) => Self::OldList(account),
            keys::Error::Split(account) => Self::SplitList(account),
            keys::Error::Changed(account) => Self::KeyChanged(account),
            keys::Error::Crypto => Self::Crypto,
            _ => Self::BadList,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Seconds since 1970.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
