//! Photos. Each one is sealed on the device with a key of its own and left at the server as a file.
//! The message in the chat says which file it is, and has the key. So whoever can read the message
//! can see the photo, and nobody else, the server included.

use crate::{Error, Result};
use e2ee::Error as Trouble;
use keys::{hex, open_with, seal_with, sha256};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const PHOTO: &str = "photo";

/// Files are filled up to a multiple of this, so that their size says little about the photo.
const STEP: usize = 64 << 10;
/// The server takes 4 MB with everything around it.
pub const MOST: usize = (4 << 20) - STEP - 4;
const LARGEST_SIDE: i64 = 10_000;

/// What the message in the chat says.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    /// The name of the file, chosen by the sender's device.
    pub file: String,
    #[serde(with = "hex")]
    pub key: Vec<u8>,
    /// Of the sealed file. Without it, the server and the sender together could show each person
    /// another photo: the seal alone does not rule out one file that opens with two keys.
    #[serde(with = "hex")]
    pub hash: Vec<u8>,
    /// Its size in pixels, to keep its place while it is on its way.
    pub w: i64,
    pub h: i64,
}

impl Photo {
    /// `None` if nobody could show it.
    pub fn read(text: &str) -> Option<Self> {
        let p: Self = serde_json::from_str(text).ok()?;
        // The name becomes part of an address and of a path on this device.
        let name = p.file.len() == 32 && p.file.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let side = |n| (1..=LARGEST_SIDE).contains(&n);
        (name && p.key.len() == 32 && p.hash.len() == 32 && side(p.w) && side(p.h)).then_some(p)
    }
}

pub fn is_valid(kind: &str, text: &str) -> bool {
    kind != PHOTO || Photo::read(text).is_some()
}

fn about(file: &str) -> Vec<u8> {
    format!("photo-v1:{file}").into_bytes()
}

fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0xd8, 0xff])
}

/// Only for stickers, which can be seen through. The apps take none for a photo.
pub(crate) fn is_png(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// The message for the chat, and the file for the server. `jpeg` is a PNG for a sticker.
pub fn seal(jpeg: &[u8], w: i64, h: i64) -> Result<(Photo, Vec<u8>)> {
    if !(is_jpeg(jpeg) || is_png(jpeg)) || jpeg.len() > MOST {
        return Err(Trouble::NotAllowed("not a photo that can be sent").into());
    }
    let (mut name, mut key) = ([0; 16], Zeroizing::new([0; 32]));
    getrandom::fill(&mut name).and_then(|()| getrandom::fill(&mut key[..])).map_err(|_| Trouble::Crypto)?;
    let file = hex::encode(&name);
    let full = (4 + jpeg.len()).next_multiple_of(STEP);
    let mut data = Zeroizing::new(Vec::with_capacity(full));
    data.extend((jpeg.len() as u32).to_be_bytes());
    data.extend(jpeg);
    data.resize(full, 0);
    let sealed = seal_with(&key, &about(&file), &data).map_err(|_| Trouble::Crypto)?;
    let hash = sha256(&sealed).map_err(|_| Trouble::Crypto)?;
    Ok((Photo { file, key: key.to_vec(), hash, w, h }, sealed))
}

/// The photo in a file from the server, if it is the one that the message means.
pub fn open(photo: &Photo, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let wrong = || Error::Talk(Trouble::NotAllowed("not the photo that was sent"));
    if sha256(sealed).map_err(|_| Trouble::Crypto)? != photo.hash {
        return Err(wrong());
    }
    let key = photo.key[..].try_into().map_err(|_| wrong())?;
    let data = Zeroizing::new(open_with(key, &about(&photo.file), sealed).map_err(|_| wrong())?);
    let (len, rest) = data.split_first_chunk::<4>().ok_or_else(wrong)?;
    let jpeg = rest.get(..u32::from_be_bytes(*len) as usize).filter(|j| is_jpeg(j) || is_png(j)).ok_or_else(wrong)?;
    Ok(Zeroizing::new(jpeg.to_vec()))
}
