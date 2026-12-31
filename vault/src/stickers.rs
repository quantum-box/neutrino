//! Stickers. The pictures of most are in the apps, so the message only says which one it is. Those
//! that somebody has made go with it as a file, sealed like a photo.

use crate::{Result, Vault, photos::Photo};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const STICKER: &str = "sticker";
/// The `id` of all that somebody has made. An app from before there were any does not know it, and says so.
pub const OWN: &str = "own";
const MOST_TITLE: usize = 20;
const LARGEST_SIDE: i64 = 1024;
/// Of each picture that is kept here.
const MOST_BYTES: usize = 2 << 20;

pub(crate) const TABLES: &str = "
CREATE TABLE IF NOT EXISTS stickers (
  id TEXT PRIMARY KEY,
  -- The words on it. May be empty.
  title TEXT NOT NULL,
  picture BLOB NOT NULL,
  -- The same before the words were put on it, to make others by. Unknown for one that was taken from a chat.
  plain BLOB,
  at INTEGER NOT NULL
);
-- What is being made, in the app's own words: the talk with the AI, and the set. What is not fetched yet can only be opened with a key in here.
CREATE TABLE IF NOT EXISTS sticker_work (name TEXT PRIMARY KEY CHECK (name IN ('talk', 'set')), text TEXT NOT NULL);
";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Sticker {
    /// A newer app may have more of them than this one, so any plain name will do.
    pub id: String,
    /// What somebody has written on one of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Photo>,
}

fn is_title(title: &str) -> bool {
    title.chars().count() <= MOST_TITLE && !title.chars().any(char::is_control)
}

impl Sticker {
    pub fn read(text: &str) -> Option<Self> {
        let s: Self = serde_json::from_str(text).ok()?;
        if s.id == OWN {
            let picture = Photo::read(&serde_json::to_string(s.picture.as_ref()?).ok()?)?;
            return (picture.w <= LARGEST_SIDE && picture.h <= LARGEST_SIDE && s.title.as_deref().is_none_or(is_title)).then_some(s);
        }
        let name = (1..=32).contains(&s.id.len()) && s.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        name.then_some(Self { title: None, picture: None, ..s })
    }
}

pub fn is_valid(kind: &str, text: &str) -> bool {
    kind != STICKER || Sticker::read(text).is_some()
}

/// One that the person has made, without its pictures.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Kept {
    pub id: String,
    pub title: String,
}

impl Vault {
    /// The newest first.
    pub fn stickers(&self) -> Result<Vec<Kept>> {
        let mut q = self.0.prepare_cached("SELECT id, title FROM stickers ORDER BY at DESC, rowid DESC")?;
        Ok(q.query_map([], |r| Ok(Kept { id: r.get(0)?, title: r.get(1)? }))?.collect::<rusqlite::Result<_>>()?)
    }

    /// `plain`: without the words, if that is known.
    pub fn sticker(&self, id: &str, plain: bool) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let sql = if plain { "SELECT coalesce(plain, picture) FROM stickers WHERE id = ?" } else { "SELECT picture FROM stickers WHERE id = ?" };
        Ok(self.0.query_row(sql, [id], |r| r.get(0)).optional()?.map(Zeroizing::new))
    }

    pub fn keep_sticker(&self, id: &str, title: &str, picture: &[u8], plain: Option<&[u8]>, at: i64) -> Result<()> {
        let fits = |p: &[u8]| crate::photos::is_png(p) && p.len() <= MOST_BYTES;
        if !(1..=64).contains(&id.len()) || !is_title(title) || !fits(picture) || !plain.is_none_or(fits) {
            return Err(e2ee::Error::NotAllowed("not a sticker that can be kept").into());
        }
        self.0.execute("INSERT OR REPLACE INTO stickers (id, title, picture, plain, at) VALUES (?, ?, ?, ?, ?)", params![id, title, picture, plain, at])?;
        Ok(())
    }

    pub fn drop_sticker(&self, id: &str) -> Result<()> {
        self.0.execute("DELETE FROM stickers WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn sticker_work(&self, name: &str) -> Result<Option<String>> {
        Ok(self.0.query_row("SELECT text FROM sticker_work WHERE name = ?", [name], |r| r.get(0)).optional()?)
    }

    pub fn keep_sticker_work(&self, name: &str, text: Option<&str>) -> Result<()> {
        match text {
            Some(text) => self.0.execute("INSERT OR REPLACE INTO sticker_work (name, text) VALUES (?, ?)", [name, text])?,
            None => self.0.execute("DELETE FROM sticker_work WHERE name = ?", [name])?,
        };
        Ok(())
    }
}
