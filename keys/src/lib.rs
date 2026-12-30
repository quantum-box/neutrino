//! Keys of a person and their devices: the signed device list, what a device remembers about
//! each person, and the way back after losing every phone. Not reviewed by a cryptographer.

mod bot;
pub mod ffi;
pub mod ledger;
mod list;
mod pass;
mod recovery;

pub use bot::{Bot, Owner, bot_account, is_bot};
pub use list::{DeviceList, Entry};
pub use pass::{CodeBox, Mailbox, Parcel};
pub use recovery::{Code, open, seal, open_with, seal_with};

use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::RustCrypto;
use openmls_traits::{crypto::OpenMlsCrypto, signatures::Signer, types::{HashType, SignatureScheme}};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("format: {0}")]
    Json(#[from] serde_json::Error),
    #[error("cryptography failed")]
    Crypto,
    #[error("the device list is not properly signed")]
    BadList,
    /// Not the list of the person who was asked for.
    #[error("the device list belongs to someone else")]
    WrongPerson,
    #[error("the server returned an older device list for {0}")]
    Old(String),
    #[error("the server returned two contradicting device lists for {0}")]
    Split(String),
    #[error("the key of {0} has changed")]
    Changed(String),
    #[error("the recovery code is mistyped")]
    BadCode,
    #[error("this recovery code opens nothing here")]
    WrongCode,
    /// The code is right, but what was left for it comes from a device that does not count any more.
    #[error("nothing that counts was left for this recovery code")]
    NothingLeft,
    #[error("this device is not on the list")]
    NotListed,
}

pub type Result<T> = std::result::Result<T, Error>;

const SCHEME: SignatureScheme = SignatureScheme::ED25519;

/// A signing key: a person's or a device's.
pub struct Key {
    secret: Zeroizing<Vec<u8>>,
    pub pair: SignatureKeyPair,
}

impl Key {
    pub fn generate() -> Result<Self> {
        let (secret, public) = RustCrypto::default().signature_key_gen(SCHEME).map_err(|_| Error::Crypto)?;
        Self::from_bytes(&[secret, public].concat())
    }

    /// Secret half first, then the public half. Refused if the two do not belong together.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 64 {
            return Err(Error::Crypto);
        }
        let (secret, public) = bytes.split_at(32);
        let key = Self { secret: Zeroizing::new(secret.into()), pair: SignatureKeyPair::from_raw(SCHEME, secret.into(), public.into()) };
        verify(public, b"pair", &key.pair.sign(b"pair").map_err(|_| Error::Crypto)?)?;
        Ok(key)
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new([&self.secret[..], self.public()].concat())
    }

    pub fn public(&self) -> &[u8] {
        self.pair.public()
    }

    pub fn sign_swap(&self, account: &str, old: &str, new: &str) -> Result<Vec<u8>> {
        self.pair.sign(&swap_bytes(account, old, new)?).map_err(|_| Error::Crypto)
    }

    /// Allows a new number or Apple account to take the place of the old one.
    pub fn sign_login(&self, account: &str, ticket: &str) -> Result<Vec<u8>> {
        self.pair.sign(&login_bytes(account, ticket)?).map_err(|_| Error::Crypto)
    }

    /// Proves to the server that whoever signs in holds this device's key.
    pub fn sign_in(&self, ticket: &str) -> Result<Vec<u8>> {
        self.pair.sign(&sign_in_bytes(ticket, self.public())?).map_err(|_| Error::Crypto)
    }
}

fn sign_in_bytes(ticket: &str, device: &[u8]) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&("sign-in-v1", ticket, device))?)
}

pub fn verify_sign_in(device: &[u8], ticket: &str, signature: &[u8]) -> Result<()> {
    verify(device, &sign_in_bytes(ticket, device)?, signature)
}

/// Only the person's key may replace the package that brings it back. A single device cannot.
pub fn verify_swap(person: &[u8], account: &str, old: &str, new: &str, signature: &[u8]) -> Result<()> {
    verify(person, &swap_bytes(account, old, new)?, signature)
}

/// Only the person's key may move the account to another number. A stolen phone cannot.
pub fn verify_login(person: &[u8], account: &str, ticket: &str, signature: &[u8]) -> Result<()> {
    verify(person, &login_bytes(account, ticket)?, signature)
}

fn login_bytes(account: &str, ticket: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&("swap-login-v1", account, ticket))?)
}

fn swap_bytes(account: &str, old: &str, new: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&("swap-sealed-v1", account, old, new))?)
}

fn verify(public: &[u8], data: &[u8], signature: &[u8]) -> Result<()> {
    RustCrypto::default().verify_signature(SCHEME, data, public, signature).map_err(|_| Error::Crypto)
}

pub fn sha256(data: &[u8]) -> Result<Vec<u8>> {
    RustCrypto::default().hash(HashType::Sha2_256, data).map_err(|_| Error::Crypto)
}

/// What a device remembers about a person, to notice when a server shows it something else.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Pin {
    #[serde(with = "hex")]
    pub person: Vec<u8>,
    pub version: u64,
    #[serde(with = "hex")]
    pub mark: Vec<u8>,
}

/// Accepts a list from the server only if it is well signed, is this account's, and continues what
/// was seen before. Returns what to remember from now on.
pub fn check(account: &str, known: Option<&Pin>, list: &DeviceList) -> Result<Pin> {
    if list.account != account {
        return Err(Error::WrongPerson);
    }
    // Before anything that its owner could be asked about: this is no change, but false.
    list.names_its_key()?;
    if let Some(known) = known {
        if known.person != list.person {
            return Err(Error::Changed(account.into()));
        }
        if list.version() < known.version {
            return Err(Error::Old(account.into()));
        }
        if list.mark(known.version)?[..] != known.mark[..] {
            return Err(Error::Split(account.into()));
        }
    }
    list.verify()?;
    Ok(Pin { person: list.person.clone(), version: list.version(), mark: list.mark(list.version())?.to_vec() })
}

/// Goes into a person's QR code and link. Whoever reads it can tell if the server swaps the key.
pub fn fingerprint(account: &str, person: &[u8]) -> Result<Vec<u8>> {
    sha256(&serde_json::to_vec(&("person-v1", account, person))?)
}

pub mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn decode(text: &str) -> Option<Vec<u8>> {
        if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
    }

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        decode(&String::deserialize(d)?).ok_or_else(|| D::Error::custom("not hexadecimal"))
    }
}
