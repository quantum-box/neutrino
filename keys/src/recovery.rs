//! The way back after losing every phone: the person's key, sealed with a code that only they have.

use crate::{Error, Key, Result, sha256};
use openmls_rust_crypto::RustCrypto;
use openmls_traits::{crypto::OpenMlsCrypto, types::{AeadType, HashType}};
use zeroize::Zeroizing;

/// No I, L, O or U: they are misread when written down.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const AEAD: AeadType = AeadType::ChaCha20Poly1305;
const NONCE: usize = 12;

/// 128 random bits. Kept in the owner's keychain or on paper, never on the server.
pub struct Code(Zeroizing<[u8; 16]>);

impl Code {
    pub fn generate() -> Result<Self> {
        let mut bytes = Zeroizing::new([0; 16]);
        getrandom::fill(&mut bytes[..]).map_err(|_| Error::Crypto)?;
        Ok(Self(bytes))
    }

    /// Seven groups of four, with 12 bits to notice a slip of the pen.
    pub fn show(&self) -> Result<String> {
        let mut n = u128::from_be_bytes(*self.0);
        let mut letters = [0u8; 28];
        let check = self.check()?;
        letters[27] = LETTERS[(check & 31) as usize];
        letters[26] = LETTERS[(check >> 5 & 31) as usize];
        // The first 128 bits, then two spare bits that carry the rest of the check.
        letters[25] = LETTERS[((n & 7) << 2) as usize | (check >> 10 & 3) as usize];
        n >>= 3;
        for i in (0..25).rev() {
            letters[i] = LETTERS[(n & 31) as usize];
            n >>= 5;
        }
        Ok(letters.chunks(4).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect::<Vec<_>>().join("-"))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0[..]
    }

    fn check(&self) -> Result<u16> {
        let hash = sha256(&[b"recovery-code-v1", &self.0[..]].concat())?;
        Ok(u16::from_be_bytes([hash[0], hash[1]]) & 0xfff)
    }

    /// Forgives case, spaces, dashes and the usual mix-ups.
    pub fn read(text: &str) -> Result<Self> {
        let mut values = Zeroizing::new(vec![]);
        for c in text.chars().filter(|c| c.is_alphanumeric()) {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            values.push(LETTERS.iter().position(|l| *l as char == c).ok_or(Error::BadCode)? as u128);
        }
        if values.len() != 28 {
            return Err(Error::BadCode);
        }
        let n = values[..25].iter().fold(0, |n, v| n << 5 | v) << 3 | values[25] >> 2;
        let code = Self(Zeroizing::new(n.to_be_bytes()));
        let check = (values[25] & 3) << 10 | values[26] << 5 | values[27];
        if u128::from(code.check()?) == check { Ok(code) } else { Err(Error::BadCode) }
    }

    fn key(&self, account: &str) -> Result<Zeroizing<Vec<u8>>> {
        let crypto = RustCrypto::default();
        let prk = crypto.hkdf_extract(HashType::Sha2_256, b"recovery-v1", &self.0[..]).map_err(|_| Error::Crypto)?;
        let info = format!("person-key:{account}");
        let key = crypto.hkdf_expand(HashType::Sha2_256, prk.as_slice(), info.as_bytes(), 32).map_err(|_| Error::Crypto)?;
        Ok(Zeroizing::new(key.as_slice().to_vec()))
    }
}

fn about(account: &str) -> Vec<u8> {
    format!("sealed-person-key-v1:{account}").into_bytes()
}

pub fn seal(code: &Code, account: &str, person: &Key) -> Result<Vec<u8>> {
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|_| Error::Crypto)?;
    let sealed = RustCrypto::default()
        .aead_encrypt(AEAD, &code.key(account)?, &person.to_bytes(), &nonce, &about(account))
        .map_err(|_| Error::Crypto)?;
    Ok([&nonce[..], &sealed].concat())
}

/// The person's key, if it is the one that this list is built on.
pub fn open(code: &Code, account: &str, person: &[u8], sealed: &[u8]) -> Result<Key> {
    let (nonce, sealed) = sealed.split_at_checked(NONCE).ok_or(Error::WrongCode)?;
    let bytes = RustCrypto::default()
        .aead_decrypt(AEAD, &code.key(account)?, sealed, nonce, &about(account))
        .map_err(|_| Error::WrongCode)?;
    let key = Key::from_bytes(&Zeroizing::new(bytes))?;
    if key.public() == person { Ok(key) } else { Err(Error::WrongPerson) }
}

/// Seals something with a key that the person's own devices share. `about` ties it to its place.
pub fn seal_with(key: &[u8; 32], about: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|_| Error::Crypto)?;
    let sealed = RustCrypto::default().aead_encrypt(AEAD, key, data, &nonce, about).map_err(|_| Error::Crypto)?;
    Ok([&nonce[..], &sealed].concat())
}

pub fn open_with(key: &[u8; 32], about: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    let (nonce, sealed) = sealed.split_at_checked(NONCE).ok_or(Error::Crypto)?;
    RustCrypto::default().aead_decrypt(AEAD, key, sealed, nonce, about).map_err(|_| Error::Crypto)
}
