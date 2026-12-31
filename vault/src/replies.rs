//! What people do about something that was said: answer it, react to it, or take it back.
//!
//! - All of them name the message by its sender and its id. What stands there is looked up on this
//!   device, so nobody can put words in somebody else's mouth by quoting them.
//! - The last reaction of a person counts, whichever of their devices it came from.
//! - Only whoever said something can take it back. The words are then erased on every device that
//!   hears of it. What somebody has copied, photographed or reported stays with them.

use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const REPLY: &str = "reply";
pub const REACT: &str = "react";
/// Takes a message back. What it was about becomes `UNSENT`.
pub const UNSEND: &str = "unsend";
/// Only on devices and in what one of them says again. Nobody can send this by itself.
pub const UNSENT: &str = "unsent";

/// What can be taken back. A poll or a plan is cancelled instead.
const TAKEN_BACK: &str = "'', 'reply', 'photo', 'sticker'";
/// Of what was said before. All of it is one tap away.
const MOST_QUOTED: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The id of the message, and who sent it.
    pub to: String,
    pub of: String,
    pub text: String,
}

#[derive(Deserialize)]
struct React {
    to: String,
    of: String,
    /// `None` takes the last one back.
    emoji: Option<String>,
}

#[derive(Deserialize)]
struct Unsend {
    to: String,
}

impl Reply {
    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str::<Self>(text).ok().filter(|r| !r.text.trim().is_empty())
    }
}

/// A newer app may offer others than this one, so anything short that is no word will do.
fn is_emoji(e: &str) -> bool {
    (1..=10).contains(&e.chars().count()) && !e.is_ascii() && !e.chars().any(|c| c.is_alphanumeric() || c.is_control() || c.is_whitespace())
}

pub fn is_valid(kind: &str, text: &str) -> bool {
    match kind {
        REPLY => Reply::read(text).is_some(),
        REACT => serde_json::from_str::<React>(text).is_ok_and(|r| r.emoji.is_none_or(|e| is_emoji(&e))),
        UNSEND => serde_json::from_str::<Unsend>(text).is_ok(),
        _ => kind != UNSENT,
    }
}

/// Whether this person said it, here, and can still take it back.
pub fn is_mine(db: &Connection, room: &str, unsend: &str) -> Result<bool> {
    let Ok(u) = serde_json::from_str::<Unsend>(unsend) else { return Ok(false) };
    Ok(db.query_row(
        // Also if it is back already: whoever tries again did not hear the answer.
        &format!("SELECT EXISTS(SELECT 1 FROM opened JOIN me ON sender = me.account WHERE room = ? AND id = ? AND kind IN ({TAKEN_BACK}, '{UNSENT}'))"),
        [room, &u.to], |r| r.get(0),
    )?)
}

/// What a reply is about, as this device knows it. Without a place if it does not.
pub fn quote(db: &Connection, room: &str, reply: &Reply) -> Result<Value> {
    let known: Option<(i64, String, String)> = db.query_row(
        "SELECT seq, kind, text FROM opened WHERE room = ? AND id = ? AND sender = ? ORDER BY seq LIMIT 1",
        params![room, reply.to, reply.of], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional()?;
    let Some((seq, kind, text)) = known else { return Ok(json!({ "to": reply.to, "of": reply.of, "seq": null, "kind": "unknown", "body": "" })) };
    let title = || serde_json::from_str::<Value>(&text).ok().and_then(|v| v["title"].as_str().map(String::from));
    // The words on a sticker that somebody has made.
    let name = if kind == "sticker" { title() } else { None };
    let (kind, body) = match kind.as_str() {
        "" => (kind, text),
        REPLY => (String::new(), Reply::read(&text).map(|r| r.text).unwrap_or_default()),
        "sticker" => (kind, crate::stickers::Sticker::read(&text).map(|s| s.id).unwrap_or_default()),
        "poll" | "plan" => (kind, title().unwrap_or_default()),
        "photo" | UNSENT => (kind, String::new()),
        _ => ("unknown".into(), String::new()),
    };
    let short: String = body.chars().filter(|c| *c != '\0').take(MOST_QUOTED).collect();
    Ok(json!({ "to": reply.to, "of": reply.of, "seq": seq, "kind": kind, "body": short, "title": name }))
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub who: Vec<String>,
}

/// All reactions of a room, by the sender and the id of what they are about.
/// Those that came first stand first, on every device alike.
pub fn reactions(db: &Connection, room: &str) -> Result<HashMap<(String, String), Vec<Reaction>>> {
    let mut q = db.prepare_cached("SELECT sender, text FROM opened WHERE room = ? AND kind = 'react' ORDER BY seq")?;
    let rows = q.query_map([room], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut last: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
    for (who, text) in rows {
        let Ok(r) = serde_json::from_str::<React>(&text) else { continue };
        if r.emoji.as_ref().is_some_and(|e| !is_emoji(e)) {
            continue;
        }
        let here = last.entry((r.of, r.to)).or_default();
        here.retain(|(w, _)| *w != who);
        here.extend(r.emoji.map(|e| (who, e)));
    }
    let mut all = HashMap::new();
    for (what, given) in last {
        let mut kinds: Vec<Reaction> = vec![];
        for (who, emoji) in given {
            match kinds.iter_mut().find(|k| k.emoji == emoji) {
                Some(k) => k.who.push(who),
                None => kinds.push(Reaction { emoji, who: vec![who] }),
            }
        }
        if !kinds.is_empty() {
            all.insert(what, kinds);
        }
    }
    Ok(all)
}

/// Erases what was taken back. Safe to repeat, and needed whenever something new was read: what
/// comes from another device, or was sent again, may still have the words.
pub fn settle(db: &Connection) -> Result<()> {
    let sql = format!(
        "FROM opened u JOIN opened o ON o.room = u.room AND o.sender = u.sender AND o.seq < u.seq AND o.id = iif(json_valid(u.text), u.text ->> '$.to', NULL)
         WHERE u.kind = '{UNSEND}' AND o.kind IN ({TAKEN_BACK})"
    );
    // Notifications write to the same file, so it is only held if there is something to write.
    if db.query_row(&format!("SELECT EXISTS(SELECT 1 {sql})"), [], |r| r.get(0))? {
        db.execute(&format!("UPDATE opened SET kind = '{UNSENT}', text = '' WHERE rowid IN (SELECT o.rowid {sql})"), [])?;
    }
    Ok(())
}
