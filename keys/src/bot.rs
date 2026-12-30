//! A bot: one device that belongs to a person's account. It makes its keys itself and shows a code,
//! which its owner reads from the screen. So both know each other without believing the server.

use crate::{DeviceList, Error, Key, Result, check, fingerprint, hex, list::Entry, open_with, seal_with, sha256};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// All in capitals, which makes the QR code smaller.
const MARK: &str = "MUSUBI-BOT:";
const LENGTH: usize = 32 + 32 + 64 + 32;

/// Who the bot listens to.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Owner {
    pub account: String,
    #[serde(with = "hex")]
    pub person: Vec<u8>,
}

/// What its code says. Whoever reads it can become its owner, once.
pub struct Bot {
    pub list: DeviceList,
    secret: Zeroizing<[u8; 32]>,
}

/// The account number of the bot with this key, written as the server writes numbers. It follows
/// from the key, so nobody can name somebody else's account or another key for this one.
pub fn bot_account(person: &[u8]) -> Result<String> {
    let mut id = sha256(&serde_json::to_vec(&("bot-v1", person))?)?;
    // Version 8, which the server does not give to people.
    (id[6], id[8]) = (id[6] & 0x0f | 0x80, id[8] & 0x3f | 0x80);
    let h = hex::encode(&id[..16]);
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// By its number alone, whatever the server says.
pub fn is_bot(account: &str) -> bool {
    account.len() == 36 && account.as_bytes()[14] == b'8'
}

impl Bot {
    /// A new bot and the key of its only device. The person's key that signs for it is not kept
    /// anywhere, so nobody can ever add another device, not even whoever copies its files.
    pub fn generate() -> Result<(Self, Key)> {
        let mut secret = Zeroizing::new([0; 32]);
        getrandom::fill(&mut secret[..]).map_err(|_| Error::Crypto)?;
        let (person, device) = (Key::generate()?, Key::generate()?);
        let list = DeviceList::new(&bot_account(person.public())?, person.public()).with(&person.pair, device.public(), false)?;
        Ok((Self { list, secret }, device))
    }

    /// For its screen, as text and as a QR code.
    pub fn show(&self) -> Result<Zeroizing<String>> {
        let entry = self.list.entries.first().ok_or(Error::BadList)?;
        let all = Zeroizing::new([&*self.list.person, &entry.device, &entry.signature, &self.secret[..]].concat());
        Ok(Zeroizing::new(format!("{MARK}{}", hex::encode(&all).to_uppercase())))
    }

    pub fn read(code: &str) -> Result<Self> {
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
        let all = Zeroizing::new(code.strip_prefix(MARK).and_then(hex::decode).filter(|b| b.len() == LENGTH).ok_or(Error::BadCode)?);
        let (person, rest) = all.split_at(32);
        let (device, rest) = rest.split_at(32);
        let (signature, secret) = rest.split_at(64);
        let mut list = DeviceList::new(&bot_account(person)?, person);
        list.entries.push(Entry { device: device.into(), removed: false, by: None, signature: signature.into() });
        check(&list.account, None, &list).map_err(|_| Error::BadCode)?;
        Ok(Self { list, secret: Zeroizing::new(secret.try_into().map_err(|_| Error::BadCode)?) })
    }

    fn about(&self) -> Result<Vec<u8>> {
        Ok([&b"bot-owner-v1:"[..], self.list.account.as_bytes(), &fingerprint(&self.list.account, &self.list.person)?].concat())
    }

    /// Tells the bot who its owner is. The server passes it on and cannot make one of its own.
    pub fn greet(&self, owner: &Owner) -> Result<Vec<u8>> {
        seal_with(&self.secret, &self.about()?, &serde_json::to_vec(owner)?)
    }

    pub fn meet(&self, greeting: &[u8]) -> Result<Owner> {
        Ok(serde_json::from_slice(&open_with(&self.secret, &self.about()?, greeting)?)?)
    }
}
