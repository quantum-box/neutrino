//! Who a device belongs to. Friends trust a person's key, which introduces the first device. From
//! then on devices approve and remove each other, so no phone needs to hold the person's key.

use crate::{bot_account, is_bot, Error, Result};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::RustCrypto;
use openmls_traits::{crypto::OpenMlsCrypto, signatures::Signer, types::{HashType, SignatureScheme}};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub device: Vec<u8>,
    pub removed: bool,
    /// The device that decided this, or nothing for the person's own key.
    pub by: Option<Vec<u8>>,
    pub(crate) signature: Vec<u8>,
}

/// Every approval and removal, in order. Each entry signs all before it, so a list can only grow:
/// nothing can be taken back, and a removed device cannot add to it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct DeviceList {
    pub account: String,
    pub person: Vec<u8>,
    pub entries: Vec<Entry>,
}

impl DeviceList {
    pub fn new(account: &str, person: &[u8]) -> Self {
        Self { account: account.into(), person: person.into(), entries: vec![] }
    }

    /// The list with one more entry, signed by the person's key or by one of the devices.
    pub fn with(&self, key: &SignatureKeyPair, device: &[u8], removed: bool) -> Result<Self> {
        let by = (key.public() != self.person).then(|| key.public().to_vec());
        let mut entry = Entry { device: device.into(), removed, by, signature: vec![] };
        entry.signature = key.sign(&self.signed_bytes(&self.entries, &entry)?).map_err(|_| Error::Crypto)?;
        let mut list = self.clone();
        list.entries.push(entry);
        Ok(list)
    }

    fn signed_bytes(&self, before: &[Entry], e: &Entry) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&("device-list-v1", &self.account, &self.person, before, &e.device, e.removed, &e.by))?)
    }

    /// The number of a bot follows from its key.
    pub(crate) fn names_its_key(&self) -> Result<()> {
        if is_bot(&self.account) && self.account != bot_account(&self.person)? { Err(Error::BadList) } else { Ok(()) }
    }

    pub fn verify(&self) -> Result<()> {
        self.names_its_key()?;
        let mut active: BTreeMap<&[u8], bool> = BTreeMap::new();
        for (i, e) in self.entries.iter().enumerate() {
            let signer = match &e.by {
                None => &self.person,
                Some(d) if active.get(&**d) == Some(&true) => d,
                Some(_) => return Err(Error::BadList),
            };
            RustCrypto::default()
                .verify_signature(SignatureScheme::ED25519, &self.signed_bytes(&self.entries[..i], e)?, signer, &e.signature)
                .map_err(|_| Error::BadList)?;
            // A device joins once and leaves once. To return, it needs new keys.
            if !matches!((active.get(&*e.device), e.removed), (None, false) | (Some(true), true)) {
                return Err(Error::BadList);
            }
            active.insert(&e.device, !e.removed);
        }
        Ok(())
    }

    pub fn version(&self) -> u64 {
        self.entries.len() as u64
    }

    /// A fingerprint of the first `version` entries. Two different lists of the same length differ in it.
    pub fn mark(&self, version: u64) -> Result<[u8; 32]> {
        let entries = self.entries.get(..version as usize).ok_or(Error::Old(self.account.clone()))?;
        let bytes = serde_json::to_vec(&("device-list-mark-v1", &self.account, &self.person, entries))?;
        let hash = RustCrypto::default().hash(HashType::Sha2_256, &bytes).map_err(|_| Error::Crypto)?;
        hash.try_into().map_err(|_| Error::Crypto)
    }

    pub fn extends(&self, older: &Self) -> bool {
        self.account == older.account && self.person == older.person && self.entries.starts_with(&older.entries)
    }

    pub fn knows(&self, device: &[u8]) -> bool {
        self.entries.iter().any(|e| e.device == device)
    }

    /// Whether it was on the list when that had this many entries.
    pub fn was_active(&self, device: &[u8], version: u64) -> bool {
        self.entries.iter().take(version as usize).any(|e| !e.removed && e.device == device) && self.removed_at(device).is_none_or(|at| at > version)
    }

    /// Whether others took it off. Whoever has it could still sign with an older version, so
    /// nothing of it counts any more. One that left by itself was in good hands.
    pub fn was_thrown_out(&self, device: &[u8]) -> bool {
        self.entries.iter().any(|e| e.removed && e.device == device && e.by.as_deref() != Some(device))
    }

    /// Whether what it signed then can be relied on now.
    pub fn vouches(&self, device: &[u8], version: u64) -> bool {
        self.was_active(device, version) && !self.was_thrown_out(device)
    }

    /// The version in which this device was removed.
    pub fn removed_at(&self, device: &[u8]) -> Option<u64> {
        self.entries.iter().position(|e| e.removed && e.device == device).map(|i| i as u64 + 1)
    }

    pub fn last_removal(&self) -> u64 {
        self.entries.iter().rposition(|e| e.removed).map_or(0, |i| i as u64 + 1)
    }

    pub fn active(&self) -> impl Iterator<Item = &[u8]> {
        self.entries.iter().filter(|e| !e.removed && self.removed_at(&e.device).is_none()).map(|e| &*e.device)
    }

    pub fn is_active(&self, device: &[u8]) -> bool {
        self.active().any(|d| d == device)
    }
}
