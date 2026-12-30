//! Hands a secret to one device, or to whoever holds the recovery code. The keys to receive it are
//! computed from the signing keys, so there is nothing more to keep.

use crate::{Code, DeviceList, Error, Key, Result, hex, sha256, verify};
use openmls_rust_crypto::RustCrypto;
use openmls_traits::{
    crypto::OpenMlsCrypto,
    signatures::Signer,
    types::{HashType, HpkeAeadType, HpkeCiphertext, HpkeConfig, HpkeKdfType, HpkeKemType, HpkeKeyPair},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

fn suite() -> HpkeConfig {
    HpkeConfig(HpkeKemType::DhKem25519, HpkeKdfType::HkdfSha256, HpkeAeadType::ChaCha20Poly1305)
}

/// Where someone can be sent a secret, signed with the key it belongs to.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Mailbox {
    #[serde(with = "crate::hex")]
    pub owner: Vec<u8>,
    #[serde(with = "crate::hex")]
    pub public: Vec<u8>,
    #[serde(with = "crate::hex")]
    signature: Vec<u8>,
}

fn mailbox_bytes(account: &str, owner: &[u8], public: &[u8]) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&("mailbox-v1", account, owner, public))?)
}

impl Mailbox {
    pub fn verify(&self, account: &str) -> Result<()> {
        verify(&self.owner, &mailbox_bytes(account, &self.owner, &self.public)?, &self.signature)
    }
}

/// Where whoever has the recovery code can be sent a secret. A new code has a higher number.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CodeBox {
    pub n: i64,
    #[serde(with = "crate::hex")]
    pub public: Vec<u8>,
    /// What finds the account by its code alone: the hash of `Code::finder`.
    pub find: String,
    /// The device that made it. Other devices accept it for that.
    #[serde(with = "crate::hex")]
    pub by: Vec<u8>,
    #[serde(with = "crate::hex")]
    signature: Vec<u8>,
    /// By the person's key. The server accepts it for that, so that a stolen phone cannot replace it.
    #[serde(with = "crate::hex")]
    approval: Vec<u8>,
}

impl CodeBox {
    pub(crate) fn new(account: &str, n: i64, code: &Code, device: &Key, person: &Key) -> Result<Self> {
        let mut made = Self {
            n, public: code.receiver(account)?.public, find: hex::encode(&sha256(code.finder()?.as_bytes())?),
            by: device.public().into(), signature: vec![], approval: vec![],
        };
        let bytes = made.signed_bytes(account)?;
        made.signature = device.pair.sign(&bytes).map_err(|_| Error::Crypto)?;
        made.approval = person.pair.sign(&bytes).map_err(|_| Error::Crypto)?;
        Ok(made)
    }

    fn signed_bytes(&self, account: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("code-box-v1", account, self.n, &self.public, &self.find, &self.by))?)
    }

    /// Both signatures. Whether the device may still speak for the person depends on the list:
    /// one it made before it was removed is no longer to be used.
    pub fn verify(&self, account: &str, list: &DeviceList) -> Result<()> {
        if !list.knows(&self.by) {
            return Err(Error::NotListed);
        }
        let bytes = self.signed_bytes(account)?;
        verify(&self.by, &bytes, &self.signature)?;
        verify(&list.person, &bytes, &self.approval)
    }
}

fn receiver(secret: &[u8], label: &str, account: &str) -> Result<HpkeKeyPair> {
    let crypto = RustCrypto::default();
    let prk = crypto.hkdf_extract(HashType::Sha2_256, label.as_bytes(), secret).map_err(|_| Error::Crypto)?;
    let seed = crypto.hkdf_expand(HashType::Sha2_256, prk.as_slice(), format!("receive:{account}").as_bytes(), 32).map_err(|_| Error::Crypto)?;
    crypto.derive_hpke_keypair(suite(), seed.as_slice()).map_err(|_| Error::Crypto)
}

impl Code {
    fn receiver(&self, account: &str) -> Result<HpkeKeyPair> {
        receiver(self.bytes(), "code-box-v1", account)
    }

    /// Shows the server that someone has the code, without helping it to open anything.
    pub fn finder(&self) -> Result<String> {
        Ok(hex::encode(&sha256(&[b"find-by-code-v1", self.bytes()].concat())?))
    }

    pub fn receive(&self, account: &str, parcel: &Parcel) -> Result<Zeroizing<Vec<u8>>> {
        parcel.open(account, &self.receiver(account)?)
    }
}

/// A secret on its way to one mailbox. `about` says what it is for, and is not hidden.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Parcel {
    /// The public key it is sealed for.
    #[serde(with = "crate::hex")]
    pub to: Vec<u8>,
    #[serde(with = "crate::hex")]
    pub by: Vec<u8>,
    pub about: String,
    #[serde(with = "crate::hex")]
    key: Vec<u8>,
    #[serde(with = "crate::hex")]
    sealed: Vec<u8>,
    #[serde(with = "crate::hex")]
    signature: Vec<u8>,
}

impl Parcel {
    fn info(account: &str, to: &[u8], by: &[u8], about: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("parcel-v1", account, to, by, about))?)
    }

    fn signed_bytes(&self, account: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("parcel-signed-v1", account, &self.to, &self.by, &self.about, &self.key, &self.sealed))?)
    }

    /// Whether a device that is on the list now has sent this.
    pub fn verify(&self, account: &str, list: &DeviceList) -> Result<()> {
        if !list.is_active(&self.by) {
            return Err(Error::NotListed);
        }
        self.is_signed(account)
    }

    /// Whether whoever it names has sent it, which alone says nothing about who that is.
    pub fn is_signed(&self, account: &str) -> Result<()> {
        verify(&self.by, &self.signed_bytes(account)?, &self.signature)
    }

    fn open(&self, account: &str, mine: &HpkeKeyPair) -> Result<Zeroizing<Vec<u8>>> {
        let info = Self::info(account, &mine.public, &self.by, &self.about)?;
        let sealed = HpkeCiphertext { kem_output: self.key.clone().into(), ciphertext: self.sealed.clone().into() };
        Ok(Zeroizing::new(RustCrypto::default().hpke_open(suite(), &sealed, &mine.private, &info, b"").map_err(|_| Error::Crypto)?))
    }
}

impl Key {
    fn receiver(&self, account: &str) -> Result<HpkeKeyPair> {
        receiver(&self.secret, "mailbox-v1", account)
    }

    pub fn mailbox(&self, account: &str) -> Result<Mailbox> {
        let public = self.receiver(account)?.public;
        let signature = self.pair.sign(&mailbox_bytes(account, self.public(), &public)?).map_err(|_| Error::Crypto)?;
        Ok(Mailbox { owner: self.public().into(), public, signature })
    }

    pub fn send(&self, account: &str, to: &Mailbox, about: &str, secret: &[u8]) -> Result<Parcel> {
        to.verify(account)?;
        self.seal_for(account, &to.public, about, secret)
    }

    /// Check the box with `CodeBox::verify` first.
    pub fn send_to_code(&self, account: &str, to: &CodeBox, about: &str, secret: &[u8]) -> Result<Parcel> {
        self.seal_for(account, &to.public, about, secret)
    }

    fn seal_for(&self, account: &str, public: &[u8], about: &str, secret: &[u8]) -> Result<Parcel> {
        let info = Parcel::info(account, public, self.public(), about)?;
        let sealed = RustCrypto::default().hpke_seal(suite(), public, &info, b"", secret).map_err(|_| Error::Crypto)?;
        let mut parcel = Parcel {
            to: public.into(), by: self.public().into(), about: about.into(),
            key: sealed.kem_output.as_slice().into(), sealed: sealed.ciphertext.as_slice().into(), signature: vec![],
        };
        parcel.signature = self.pair.sign(&parcel.signed_bytes(account)?).map_err(|_| Error::Crypto)?;
        Ok(parcel)
    }

    /// Check with `Parcel::verify` who sent it. This only opens it.
    pub fn receive(&self, account: &str, parcel: &Parcel) -> Result<Zeroizing<Vec<u8>>> {
        parcel.open(account, &self.receiver(account)?)
    }
}
