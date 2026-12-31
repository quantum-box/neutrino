//! Finds what was said, on this device alone: the server cannot read any of it.

use crate::{Result, Vault, replies::{REPLY, Reply}};
use rusqlite::params;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

/// Around what was found.
const BEFORE: usize = 12;
const MOST: usize = 120;

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Hit {
    pub room_id: String,
    pub seq: i64,
    pub sender_id: String,
    pub created_at: i64,
    /// The part of it where the first word stands.
    pub body: String,
}

/// Without regard to case, width, accents, and hiragana or katakana. With each letter goes the
/// place where it stands in the text.
fn plain(text: &str) -> Vec<(char, usize)> {
    let mut all = vec![];
    for (at, c) in text.chars().enumerate() {
        for c in std::iter::once(c).nfkd().flat_map(char::to_lowercase) {
            match c {
                // Accents. The marks that make が of か are letters of their own here.
                '\u{300}'..='\u{36f}' => {}
                '\u{30a1}'..='\u{30f6}' => all.push((char::from_u32(c as u32 - 0x60).unwrap_or(c), at)),
                c => all.push((c, at)),
            }
        }
    }
    all
}

fn find(text: &[(char, usize)], word: &[char]) -> Option<usize> {
    text.windows(word.len()).position(|w| w.iter().map(|(c, _)| c).eq(word)).map(|n| text[n].1)
}

fn part(text: &str, at: usize) -> String {
    let from = at.saturating_sub(BEFORE);
    let mut part: String = text.chars().skip(from).take(MOST).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    if from > 0 {
        part.insert(0, '…');
    }
    if text.chars().nth(from + MOST).is_some() {
        part.push('…');
    }
    part
}

impl Vault {
    /// The newest texts, polls and plans with all of these words. `without`: rooms to leave out.
    pub fn search(&self, words: &str, without: &[String], limit: usize) -> Result<Vec<Hit>> {
        let words: Vec<Vec<char>> = words.split_whitespace().map(|w| plain(w).into_iter().map(|(c, _)| c).collect()).filter(|w: &Vec<char>| !w.is_empty()).collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let mut q = self.0.prepare("SELECT room, seq, sender, at, kind, text FROM opened WHERE kind IN ('', 'reply', 'poll', 'plan') ORDER BY at DESC, seq DESC")?;
        let mut rows = q.query(params![])?;
        let mut hits = vec![];
        while let Some(r) = rows.next()? {
            let room: String = r.get(0)?;
            if without.contains(&room) {
                continue;
            }
            let (kind, text): (String, String) = (r.get(4)?, r.get(5)?);
            let said = match kind.as_str() {
                "" => Some(text),
                REPLY => Reply::read(&text).map(|r| r.text),
                _ => serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v["title"].as_str().map(String::from)),
            };
            let Some(said) = said else { continue };
            let letters = plain(&said);
            let places: Option<Vec<usize>> = words.iter().map(|w| find(&letters, w)).collect();
            if let Some(places) = places {
                hits.push(Hit { room_id: room, seq: r.get(1)?, sender_id: r.get(2)?, created_at: r.get(3)?, body: part(&said, places[0]) });
                if hits.len() == limit {
                    break;
                }
            }
        }
        Ok(hits)
    }
}
