//! Everything a device keeps about one account: messages, what is still to be sent, drafts and
//! the last known home screen. One encrypted file, and every step is saved whole or not at all.

pub mod audit;
pub mod calls;
pub mod cards;
pub mod desk;
pub mod ffi;
pub mod history;
pub mod photos;
pub mod replies;
pub mod resend;
pub mod search;
pub mod stickers;
pub mod talk;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params, types::Value as Cell};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};

use calls::CALL;
use cards::Card;
use photos::{PHOTO, Photo};
use replies::{REPLY, Reply};
use stickers::{STICKER, Sticker};

use e2ee::{device::Device, server::Server};

// The app links this library alone. This keeps the functions of `keys` in it.
pub use keys::ffi::{keys_call, keys_free};

#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Damaged, or closed with another key.
    #[error("the file cannot be read with this key")]
    Unreadable,
    #[error("made by a newer version of the app")]
    Newer,
    #[error("storage: {0}")]
    Storage(rusqlite::Error),
    #[error("format: {0}")]
    Json(#[from] serde_json::Error),
    /// An old copy of the file, or one that the app has not finished opening. Nothing was touched.
    #[error("the app has to open it first")]
    Old,
    #[error("not open")]
    Closed,
    /// It left this device, but nobody can tell whether it arrived.
    #[error("it may have arrived")]
    Unsure,
    #[error("that plan was cancelled")]
    Cancelled,
    #[error(transparent)]
    Talk(e2ee::Error),
}

impl From<e2ee::Error> for Error {
    fn from(e: e2ee::Error) -> Self {
        match e {
            e2ee::Error::Db(e) => e.into(),
            e => Self::Talk(e),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::{Error::*, ErrorCode::{DatabaseCorrupt, NotADatabase, ReadOnly}};
        // Garbled text is damage too. After it was found, SQLCipher only says "read-only".
        if matches!(e, FromSqlConversionFailure(..) | InvalidColumnType(..) | Utf8Error(..)) {
            return Self::Unreadable;
        }
        match e.sqlite_error_code() {
            Some(NotADatabase | DatabaseCorrupt | ReadOnly) => Self::Unreadable,
            _ => Self::Storage(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

const VERSION: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE state (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  -- Changed at every start, and also kept outside. A copy from a backup has an old one.
  stamp TEXT NOT NULL,
  -- True while the keys in here may be old ones that were used already. They have to go first.
  anew INTEGER NOT NULL DEFAULT 0,
  home TEXT
);
CREATE TABLE outgoing (
  n INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  room TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  -- Waits for the person to decide, not for the network.
  held INTEGER NOT NULL DEFAULT 0,
  -- Empty for a text, or `sticker` or `reply`.
  kind TEXT NOT NULL DEFAULT ''
);
CREATE TABLE drafts (room TEXT PRIMARY KEY, text TEXT NOT NULL);
";

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub id: String,
    pub room_id: String,
    pub body: String,
    pub created_at: i64,
    pub held: bool,
    /// Empty for a text, or `sticker` or `reply`.
    pub kind: String,
}

#[derive(Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    New,
    Same,
    /// An older copy of the file was put back, for example from a backup.
    Restored,
}

pub struct Vault(Connection);

impl Vault {
    /// `known` are the stamps this device remembers outside the file, `next` the one to use from
    /// now on. Remember `next` as well before calling, and only `next` afterwards.
    pub fn open(path: &Path, key: &[u8; 32], known: &[String], next: &str) -> Result<(Self, Found)> {
        let mut db = Self::connect(path, key, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let found = match version {
            // The first version kept messages that were not encrypted on the way. It was never released.
            0 | 1 => {
                if version == 1 {
                    tx.execute_batch("DROP TABLE state; DROP TABLE messages; DROP TABLE outgoing; DROP TABLE drafts;")?;
                }
                tx.execute_batch(SCHEMA)?;
                Device::<Server>::tables(&tx)?;
                tx.pragma_update(None, "user_version", VERSION)?;
                tx.execute("INSERT INTO state (one, stamp) VALUES (1, ?)", [next])?;
                Found::New
            }
            VERSION => {
                let stamp: String = tx.query_row("SELECT stamp FROM state", [], |r| r.get(0))?;
                let same = known.contains(&stamp);
                if !same {
                    // Some of this may have been sent or thrown away since the copy was made.
                    tx.execute("UPDATE outgoing SET held = 1", [])?;
                    tx.execute("UPDATE state SET anew = 1", [])?;
                }
                tx.execute("UPDATE state SET stamp = ?", [next])?;
                if same { Found::Same } else { Found::Restored }
            }
            _ => return Err(Error::Newer),
        };
        // Files from before there were stickers.
        if !tx.column_exists(None, "outgoing", "kind")? {
            tx.execute_batch("ALTER TABLE outgoing ADD COLUMN kind TEXT NOT NULL DEFAULT ''")?;
        }
        tx.execute_batch(history::TABLES)?;
        tx.execute_batch(resend::TABLES)?;
        tx.execute_batch(stickers::TABLES)?;
        tx.execute_batch("CREATE INDEX IF NOT EXISTS opened_unsend ON opened(room) WHERE kind = 'unsend'")?;
        // For a while, on test devices only, this had no `id`.
        if tx.table_exists(None, "ledger_faults")? && !tx.column_exists(None, "ledger_faults", "id")? {
            tx.execute_batch("DROP TABLE ledger_faults")?;
        }
        tx.execute_batch(audit::TABLES)?;
        Device::<Server>::tables(&tx)?;
        // Files from before places were written down.
        tx.execute("INSERT INTO spans SELECT id, coalesce((SELECT MIN(seq) FROM opened WHERE room = id), cursor), cursor FROM rooms WHERE cursor IS NOT NULL AND NOT EXISTS(SELECT 1 FROM spans WHERE room = id)", [])?;
        tx.commit()?;
        Ok((Self(db), found))
    }

    /// For reading next to the app, which may be running. It changes none of the marks, so the app
    /// still notices an old copy, whose keys must not be used here either.
    fn beside(path: &Path, key: &[u8; 32], known: &[String]) -> Result<Self> {
        let db = Self::connect(path, key, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_secs(5))?;
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != VERSION {
            return Err(Error::Old);
        }
        let (stamp, anew): (String, bool) = db.query_row("SELECT stamp, anew FROM state", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if anew || !known.contains(&stamp) {
            return Err(Error::Old);
        }
        // The app may have been updated and not opened since.
        Device::<Server>::tables(&db)?;
        Ok(Self(db))
    }

    /// The message, photo, sticker, call, poll or plan at this place, if it is one from somebody else.
    fn ringing(&self, room: &str, n: i64, me: &str) -> Result<Option<Value>> {
        at_one_moment(&self.0, || {
            let line = self.newest(room, 1, "'gap'", "", false, &cards::all(&self.0, room)?, Some(n));
            Ok(line?.pop().filter(|m| ["", PHOTO, STICKER, CALL, cards::POLL, cards::PLAN].contains(&m["kind"].as_str().unwrap_or("?")) && m["sender_id"] != me))
        })
    }

    fn connect(path: &Path, key: &[u8; 32], flags: OpenFlags) -> Result<Connection> {
        let db = Connection::open_with_flags(path, flags)?;
        db.busy_timeout(Duration::from_secs(20))?;
        let key = zeroize::Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", keys::hex::encode(key)));
        db.execute_batch(&key)?;
        // Without SQLCipher the key would be ignored and everything saved in the open.
        let cipher: Option<String> = db.query_row("PRAGMA cipher_version", [], |r| r.get(0)).optional()?;
        if cipher.is_none_or(|v| v.is_empty()) {
            return Err(Error::Unreadable);
        }
        db.execute_batch("PRAGMA secure_delete = ON; PRAGMA synchronous = FULL;")?;
        db.pragma_update(None, "fullfsync", !cfg!(debug_assertions))?;
        Ok(db)
    }

    /// Looks at every page, on a connection of its own. Not everything that cannot be done with a
    /// file means that it is damaged.
    pub fn is_damaged(path: &Path, key: &[u8; 32]) -> bool {
        let look = || -> Result<bool> {
            let db = Self::connect(path, key, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            let bad_pages = db.prepare("PRAGMA cipher_integrity_check")?.exists([])?;
            Ok(bad_pages || db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok")
        };
        matches!(look(), Ok(true) | Err(Error::Unreadable))
    }

    /// Takes over whatever can still be read of a damaged file with the same key. What was to be
    /// sent waits for the person.
    pub fn salvage(&mut self, broken: &Path, key: &[u8; 32]) -> Result<()> {
        let tx = self.0.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // The order in which texts were written is kept.
        let mut any = false;
        rescue(broken, key, "outgoing", "n, id, room, body, created_at, kind", |row| {
            any = true;
            tx.execute("INSERT OR IGNORE INTO outgoing (n, id, room, body, created_at, kind, held) VALUES (?, ?, ?, ?, ?, ?, 1)", row)
        })?;
        if !any {
            // It may be from before there were stickers. Then it does not say what kind they are.
            rescue(broken, key, "outgoing", "n, id, room, body, created_at", |row| {
                tx.execute("INSERT OR IGNORE INTO outgoing (n, id, room, body, created_at, held) VALUES (?, ?, ?, ?, ?, 1)", row)
            })?;
        }
        rescue(broken, key, "drafts", "room, text", |row| tx.execute("INSERT OR IGNORE INTO drafts (room, text) VALUES (?, ?)", row))?;
        rescue(broken, key, "stickers", "id, title, picture, plain, at", |row| {
            tx.execute("INSERT OR IGNORE INTO stickers (id, title, picture, plain, at) SELECT ?1, ?2, ?3, ?4, ?5 WHERE typeof(?1) = 'text' AND typeof(?2) = 'text' AND typeof(?3) = 'blob' AND typeof(?5) = 'integer'", row)
        })?;
        rescue(broken, key, "opened", "room, seq, id, sender, text, missing, kind, origin, at", |row| {
            tx.execute("INSERT OR IGNORE INTO opened (room, seq, id, sender, text, missing, kind, origin, at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", row)
        })?;
        // What is known about each room, but never its keys. The device then enters it anew.
        // Its count goes on, or the others would take what it says for something old.
        rescue(broken, key, "rooms", "id, cursor, before, epoch, record, left, sent, void", |row| {
            tx.execute(
                "INSERT OR IGNORE INTO rooms (id, before, epoch, record, left, sent, void) SELECT ?1, coalesce(?2, ?3), ?4, ?5, ?6, CAST(?7 AS INTEGER), CAST(?8 AS INTEGER) WHERE typeof(?1) = 'text' AND json_valid(?5)",
                row,
            )
        })?;
        rescue(broken, key, "spans", "room, lo, hi", |row| tx.execute("INSERT OR IGNORE INTO spans SELECT ?1, ?2, ?3 WHERE typeof(?1) = 'text' AND typeof(?2) = 'integer' AND typeof(?3) = 'integer'", row))?;
        rescue(broken, key, "erased", "room, upto", |row| tx.execute("INSERT OR IGNORE INTO erased VALUES (?, ?)", row))?;
        // What was waiting has a number already and will go out under another one.
        let mut waiting = BTreeMap::new();
        rescue(broken, key, "outbox", "n, room, body, held", |row| {
            let [n, room, body, held]: [Cell; 4] = tx.query_row("SELECT ?, ?, ?, ?", row, |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?;
            if let (Cell::Integer(n), Cell::Text(room), Cell::Text(body), Cell::Integer(0)) = (n, room, body, held) {
                let void = serde_json::from_str::<Value>(&body).ok().and_then(|b| b["void"].as_i64()).unwrap_or(0);
                waiting.insert(n, (room, 1 + void)); // Rows can come twice.
            }
            Ok(0)
        })?;
        for (room, void) in waiting.into_values() {
            tx.execute("UPDATE rooms SET void = void + ? WHERE id = ?", params![void, room])?;
        }
        Ok(tx.commit()?)
    }

    /// The newest `limit` messages of a room, oldest first, and whether there are more before them.
    pub fn page(&self, room: &str, limit: i64) -> Result<(Vec<Value>, bool)> {
        self.page_from(room, limit, None)
    }

    /// The same, and at least everything from the place `from` on, with a little before it.
    pub fn page_from(&self, room: &str, limit: i64, from: Option<i64>) -> Result<(Vec<Value>, bool)> {
        let limit = match from {
            Some(from) => limit.max(20 + self.0.query_row("SELECT COUNT(*) FROM opened WHERE room = ? AND seq >= ?", params![room, from], |r| r.get::<_, i64>(0))?),
            None => limit,
        };
        let mut reactions = Default::default();
        let mut found = at_one_moment(&self.0, || {
            let cards = cards::all(&self.0, room)?;
            reactions = replies::reactions(&self.0, room)?;
            self.newest(room, limit.saturating_add(1), "'title_again', 'vote', 'react', 'unsend', 'plan_set', 'card_cancel', 'ask_again', 'again', 'task_done', 'call_end'", "", true, &cards, None)
        })?;
        let more = found.len() as i64 > limit;
        found.truncate(limit as usize);
        found.reverse();
        for m in &mut found {
            let what = (m["sender_id"].as_str().unwrap_or("").to_string(), m["client_id"].as_str().unwrap_or("").to_string());
            // Nothing is left to react to in what was taken back.
            if m["kind"] != replies::UNSENT && let Some(given) = reactions.get(&what) {
                m["reactions"] = json!(given);
            }
        }
        Ok((found, more))
    }

    /// What the list of chats shows: the last thing that somebody said or did.
    /// `me`: my own goodbye says nothing any more once I am back.
    pub fn last(&self, room: &str, me: &str) -> Result<Option<Value>> {
        let without = "'title_again', 'vote', 'react', 'unsend', 'plan_set', 'card_cancel', 'ask_again', 'again', 'task_done', 'answer', 'shown', 'card_again', 'people', 'added', 'gap', 'call_end'";
        at_one_moment(&self.0, || Ok(self.newest(room, 1, without, me, false, &cards::all(&self.0, room)?, None)?.pop()))
    }

    /// What was agreed on there, as far as this device knows. Empty once the person has left.
    pub fn plans(&self, room: &str) -> Result<Vec<Card>> {
        let left: Option<bool> = self.0.query_row("SELECT left FROM rooms WHERE id = ?", [room], |r| r.get(0)).optional()?;
        if left != Some(false) {
            return Ok(vec![]);
        }
        Ok(cards::all(&self.0, room)?.into_values().filter(|c| c.at.is_some() && !c.cancelled && !c.unsure).collect())
    }

    /// The same for all rooms.
    pub fn all_plans(&self) -> Result<Value> {
        let mut query = self.0.prepare("SELECT id FROM rooms")?;
        let ids = query.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Value::Object(ids.into_iter().map(|id| Ok((id.clone(), json!(self.plans(&id)?)))).collect::<Result<_>>()?))
    }

    /// What the person still has to do, by the room where it was said.
    pub fn all_tasks(&self) -> Result<Value> {
        let mut query = self.0.prepare("SELECT DISTINCT room FROM opened WHERE kind = 'answer'")?;
        let ids = query.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Value::Object(ids.into_iter().map(|id| Ok((id.clone(), json!(desk::read(&self.0, &id)?.tasks)))).collect::<Result<_>>()?))
    }

    /// When anything last happened there, also what `last` leaves out.
    pub fn since(&self, room: &str) -> Result<Option<i64>> {
        Ok(self.0.query_row("SELECT MAX(at) FROM opened WHERE room = ?", [room], |r| r.get(0))?)
    }

    /// Together with `Device::forget_room`.
    pub fn forget(&self, room: &str) -> Result<()> {
        self.0.execute("DELETE FROM outgoing WHERE room = ?", [room])?;
        self.0.execute("DELETE FROM drafts WHERE room = ?", [room])?;
        Ok(())
    }

    pub fn unread(&self, room: &str, me: &str, read: i64) -> Result<i64> {
        Ok(self.0.query_row("SELECT COUNT(*) FROM opened WHERE room = ? AND seq > ? AND kind IN ('', 'reply', 'photo', 'sticker', 'call', 'poll', 'plan') AND sender <> ?", params![room, read, me], |r| r.get(0))?)
    }

    /// `losses`: something without a line of its own gets one, `lost`, if messages are missing before it.
    /// `at`: only what is in this place.
    #[allow(clippy::too_many_arguments)]
    fn newest(&self, room: &str, limit: i64, without: &str, gone: &str, losses: bool, cards: &BTreeMap<i64, Card>, at: Option<i64>) -> Result<Vec<Value>> {
        // Of what was said again, only what this device did not know has a place of its own.
        let places = cards.keys().map(i64::to_string).collect::<Vec<_>>().join(", ");
        let answers = desk::read(&self.0, room)?.answers;
        let answered = answers.keys().map(i64::to_string).collect::<Vec<_>>().join(", ");
        let mut query = self.0.prepare(&format!(
            "SELECT seq, id, sender, text, missing, kind, at FROM opened WHERE room = ?1 AND (?4 AND missing > 0 OR kind NOT IN ({without}) AND (kind <> 'card_again' OR seq IN ({places})) AND (kind <> 'answer' OR seq IN ({answered}))) AND NOT (kind = 'leave' AND sender = ?2) AND (?5 IS NULL OR seq = ?5) ORDER BY seq DESC LIMIT ?3",
        ))?;
        query
            .query_map(params![room, gone, limit, losses, at], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?))
            })?
            .map(|row| {
                let (seq, id, sender, text, missing, kind, at) = row?;
                let card = cards.get(&seq);
                let kind = if card.is_none() && matches!(kind.as_str(), cards::POLL | cards::PLAN) { "unknown".into() } else { kind };
                let hidden = without.contains(&format!("'{kind}'")) || (card.is_none() && kind == cards::AGAIN) || (kind == desk::ANSWER && !answers.contains_key(&seq));
                let (kind, text) = if hidden { ("lost".into(), String::new()) } else { (kind, text) };
                // Its key is no text for anybody to copy, report or show to the AI.
                let photo = if kind == PHOTO { Photo::read(&text) } else { None };
                let sticker = if kind == STICKER { Sticker::read(&text) } else { None };
                let reply = if kind == REPLY { Reply::read(&text) } else { None };
                let call = if kind == CALL { self.call_line(room, seq, &sender, &text)? } else { None };
                let (kind, text) = match (kind.as_str(), &photo) {
                    (PHOTO, None) => ("unknown".into(), String::new()),
                    (STICKER, _) if sticker.is_none() => ("unknown".into(), String::new()),
                    (CALL, _) if call.is_none() => ("unknown".into(), String::new()),
                    (PHOTO | STICKER | CALL, _) => (kind, String::new()),
                    // For everything else it is a text like any other.
                    (REPLY, _) => reply.as_ref().map_or_else(|| ("unknown".into(), String::new()), |r| (String::new(), r.text.clone())),
                    _ => (kind, text),
                };
                let reply = reply.map(|r| replies::quote(&self.0, room, &r)).transpose()?;
                let hole = if kind == "gap" { resend::hole_at(&self.0, room, seq)? } else { None };
                let again: bool = self.0.query_row("SELECT EXISTS(SELECT 1 FROM wanted WHERE room = ? AND seq = ? AND state = 1)", params![room, seq], |r| r.get(0))?;
                Ok(json!({
                    "hole": hole, "again": again, "seq": seq, "room_id": room, "sender_id": whole(sender)?, "client_id": whole(id)?, "body": whole(text)?,
                    "created_at": at, "kind": kind, "missing": missing, "card": card, "answer": answers.get(&seq), "photo": photo, "sticker": sticker.as_ref().map(|s| &s.id),
                    // One that somebody has made: the words on it, and where its picture is.
                    "drawn": sticker.as_ref().and_then(|s| s.picture.as_ref().map(|p| json!({ "title": s.title.as_deref().unwrap_or_default(), "picture": p }))), "call": call, "reply": reply,
                }))
            })
            .collect()
    }

    pub fn home(&self) -> Result<Option<String>> {
        Ok(self.0.query_row("SELECT home FROM state", [], |r| r.get(0))?)
    }

    pub fn keep_home(&self, home: &str) -> Result<()> {
        self.0.execute("UPDATE state SET home = ?", [home])?;
        Ok(())
    }

    // ---- not sent yet ----

    /// The kinds that wait for a connection. Everything else goes out at once or not at all.
    pub const WAITS: [&str; 3] = ["", STICKER, REPLY];

    /// Saves what the person sent, before anything goes out. The draft it was typed as goes with it.
    pub fn queue(&mut self, id: &str, room: &str, body: &str, at: i64) -> Result<()> {
        self.queue_as(id, room, "", body, at)
    }

    /// The same for a reply, and for a sticker, which leaves the draft alone.
    pub fn queue_as(&mut self, id: &str, room: &str, kind: &str, body: &str, at: i64) -> Result<()> {
        if !Self::WAITS.contains(&kind) || !stickers::is_valid(kind, body) || !replies::is_valid(kind, body) {
            return Err(e2ee::Error::NotAllowed("this cannot wait").into());
        }
        let tx = self.0.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO outgoing (id, room, body, created_at, kind) VALUES (?, ?, ?, ?, ?)", params![id, room, body.replace('\0', ""), at, kind])?;
        if kind != STICKER {
            tx.execute("DELETE FROM drafts WHERE room = ?", [room])?;
        }
        Ok(tx.commit()?)
    }

    pub fn outgoing(&self) -> Result<Vec<Outgoing>> {
        let mut query = self.0.prepare_cached("SELECT id, room, body, created_at, held, kind FROM outgoing ORDER BY n")?;
        let rows = query.query_map([], |r| {
            Ok(Outgoing { id: r.get(0)?, room_id: r.get(1)?, body: r.get(2)?, created_at: r.get(3)?, held: r.get(4)?, kind: r.get(5)? })
        })?;
        rows.map(|item| {
            let item = item?;
            Ok(Outgoing { body: whole(item.body)?, ..item })
        })
        .collect()
    }

    /// Whatever has arrived in its room is not waiting any more, and what was taken back is erased.
    pub fn settle(&self) -> Result<()> {
        replies::settle(&self.0)?;
        self.0.execute(
            "DELETE FROM outgoing WHERE EXISTS (SELECT 1 FROM opened o JOIN me ON o.sender = me.account WHERE o.room = outgoing.room AND o.id = outgoing.id)",
            [],
        )?;
        Ok(())
    }

    /// The person wants it sent after all, as of now. It becomes a new message, because the old
    /// one may have been sealed already.
    pub fn renew(&self, id: &str, new: &str, at: i64) -> Result<()> {
        self.0.execute("UPDATE outgoing SET held = 0, id = ?, created_at = ? WHERE id = ?", params![new, at, id])?;
        Ok(())
    }

    pub fn hold(&self, id: &str) -> Result<()> {
        self.0.execute("UPDATE outgoing SET held = 1 WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn discard(&self, id: &str) -> Result<()> {
        self.0.execute("DELETE FROM outgoing WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn draft(&self, room: &str, text: &str) -> Result<()> {
        let text = &text.replace('\0', "");
        if text.is_empty() {
            self.0.execute("DELETE FROM drafts WHERE room = ?", [room])?;
        } else {
            self.0.execute("INSERT INTO drafts (room, text) VALUES (?1, ?2) ON CONFLICT DO UPDATE SET text = ?2", [room, text])?;
        }
        Ok(())
    }

    pub fn drafts(&self) -> Result<Value> {
        let mut query = self.0.prepare("SELECT room, text FROM drafts")?;
        let rows = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let all = rows.map(|row| row.map_err(Error::from).and_then(|(room, text)| Ok((room, Value::from(whole(text)?)))));
        Ok(Value::Object(all.collect::<Result<_>>()?))
    }
}

/// Several reads that belong together: the notification extension may save something in between.
fn at_one_moment<T>(db: &Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let _held = db.unchecked_transaction()?;
    f()
}

/// Reads whatever rows of a damaged file can still be read, from both ends. After one bad page
/// the connection fails at everything, so each time a new one goes on behind the bad row.
fn rescue(
    broken: &Path,
    key: &[u8; 32],
    table: &str,
    columns: &str,
    mut keep: impl FnMut(rusqlite::ParamsFromIter<Vec<Cell>>) -> rusqlite::Result<usize>,
) -> Result<()> {
    let count = columns.split(',').count();
    for (side, order, start) in [(">", "ASC", i64::MIN), ("<", "DESC", i64::MAX)] {
        let sql = format!("SELECT rowid, {columns} FROM {table} NOT INDEXED WHERE rowid {side} ? ORDER BY rowid {order}");
        let mut last = start;
        'again: loop {
            let Ok(old) = Vault::connect(broken, key, OpenFlags::SQLITE_OPEN_READ_WRITE) else { break };
            let Ok(mut query) = old.prepare(&sql) else { break };
            let Ok(mut rows) = query.query([last]) else { break };
            while let Ok(Some(row)) = rows.next() {
                let Ok(id) = row.get(0) else { break 'again };
                last = id;
                let cells: rusqlite::Result<Vec<Cell>> = (1..=count).map(|n| row.get(n)).collect();
                match cells {
                    Ok(cells) if !cells.iter().any(|c| matches!(c, Cell::Text(t) if t.contains('\0'))) => {
                        keep(rusqlite::params_from_iter(cells))?;
                    }
                    _ => continue 'again,
                }
            }
            break;
        }
    }
    Ok(())
}

/// No text has a NUL: they are removed before saving. One that does was damaged.
fn whole(text: String) -> Result<String> {
    if text.contains('\0') { Err(Error::Unreadable) } else { Ok(text) }
}
