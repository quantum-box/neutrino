//! Stickers. The pictures are in the apps, so the message only says which one it is.

use serde::{Deserialize, Serialize};

pub const STICKER: &str = "sticker";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Sticker {
    /// A newer app may have more of them than this one, so any plain name will do.
    pub id: String,
}

impl Sticker {
    pub fn read(text: &str) -> Option<Self> {
        let s: Self = serde_json::from_str(text).ok()?;
        ((1..=32).contains(&s.id.len()) && s.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')).then_some(s)
    }
}

pub fn is_valid(kind: &str, text: &str) -> bool {
    kind != STICKER || Sticker::read(text).is_some()
}
