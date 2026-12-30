//! The person's own copy of their conversations: one log at the server, sealed with a key that only
//! their devices and their recovery code have. Every device reads it to the end and adds what it
//! lacks. Whoever takes a device off, gets a new code or removes a chat writes the log anew under
//! another key, which works only after reading the old one to its end.

use crate::{Error, Result, Vault, talk::Talk};
use base64::{Engine, prelude::BASE64_STANDARD};
use e2ee::{Error as Trouble, device::new_id, remote::Wire};
use keys::{CodeBox, DeviceList, Mailbox, Parcel, hex, open_with, seal_with, sha256};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use zeroize::Zeroizing;

pub const TABLES: &str = "
CREATE TABLE IF NOT EXISTS history(
  one INTEGER PRIMARY KEY CHECK (one = 1),
  -- Where this device stands in the log. mark covers everything up to n, so nothing can be swapped.
  log TEXT NOT NULL, gen INTEGER NOT NULL, n INTEGER NOT NULL, mark BLOB NOT NULL, key BLOB NOT NULL,
  -- For whom it was made: how long the device list was, and the number of the recovery code.
  version INTEGER NOT NULL, code_n INTEGER NOT NULL,
  -- False if only the recovery code vouches for it. Then the person is asked who is in each room.
  trusted INTEGER NOT NULL
);
-- What is in the log, so that only the rest is added. value: for things that grow.
CREATE TABLE IF NOT EXISTS logged(item TEXT PRIMARY KEY, value INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
-- Keys of people that came with the log. The app takes one only for somebody it does not know.
CREATE TABLE IF NOT EXISTS people_keys(account TEXT PRIMARY KEY, person TEXT NOT NULL);
-- The same for keys that the person has compared. These come first, and the highest count wins.
CREATE TABLE IF NOT EXISTS sure_keys(account TEXT PRIMARY KEY, person TEXT NOT NULL, count INTEGER NOT NULL);
-- Since when this device waits for the key of the log.
-- The newest box for the recovery code that this device made or saw. An older one is never used again.
CREATE TABLE IF NOT EXISTS code_seen(one INTEGER PRIMARY KEY CHECK (one = 1), n INTEGER NOT NULL, public BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS history_wait(one INTEGER PRIMARY KEY CHECK (one = 1), since INTEGER NOT NULL);
";

const MOST_BYTES: usize = 200_000;
/// How long a new device waits for the key before it goes into the rooms without the history.
const PATIENCE: i64 = 120_000;
/// Lines that only mean something on the device that wrote them.
const OWN_LINES: &str = "'gap', 'added', 'ask_again', 'again'";

/// Honest devices count one further each time. A stolen one could otherwise write a number that nobody
/// can go beyond, and what it says would stand for good.
const STEP: i64 = 1_000_000;

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Entry {
    Row { room: String, seq: i64, id: String, by: String, kind: String, text: String, origin: i64, at: i64, #[serde(default, skip_serializing_if = "std::ops::Not::not")] again: bool },
    /// Someone else let this person in there.
    Came { room: String, seq: i64, by: String, at: i64 },
    Span { room: String, lo: i64, hi: i64 },
    Gone { room: String, upto: i64 },
    /// Without a record if only the recovery code vouches for it.
    Room { id: String, epoch: i64, #[serde(default)] record: Option<String>, left: bool },
    /// Nobody saw this person come. See `came` in the device's tables.
    Since { room: String, account: String, seq: i64 },
    /// `count`: which comparison by this person it comes from. The last one counts, and any counts
    /// more than a key that a device only came across, which has 0.
    Key { account: String, person: String, #[serde(default, skip_serializing_if = "is_zero")] count: i64 },
}

/// Signed with every parcel.
#[derive(Serialize, Deserialize)]
struct About {
    log: String,
    gen_: i64,
    version: u64,
    #[serde(with = "hex")]
    mark: Vec<u8>,
    code_n: i64,
    /// Passed on by means of the recovery code.
    #[serde(default)]
    by_code: bool,
}

struct Place {
    log: String,
    gen_: i64,
    n: i64,
    mark: Vec<u8>,
    key: Zeroizing<[u8; 32]>,
    version: u64,
    code_n: i64,
    trusted: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    /// There is a log, and nobody has handed this device its key yet.
    Waiting,
    /// The server shows less than it did, or something that was not written by this person's devices.
    Wrong,
}

fn wrong() -> Error {
    Error::Talk(Trouble::NotAllowed("the history is not the one this device knows"))
}

fn about_chunk(account: &str, log: &str, gen_: i64, n: i64, mark: &[u8]) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&("history-chunk-v1", account, log, gen_, n, hex::encode(mark)))?)
}

fn next_mark(mark: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    sha256(&[mark, sealed].concat()).map(|m| m.to_vec()).map_err(|_| Trouble::Crypto.into())
}

fn place(db: &Connection) -> Result<Option<Place>> {
    let row = db.query_row("SELECT log, gen, n, mark, key, version, code_n, trusted FROM history", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Vec<u8>>(4)?, r.get::<_, i64>(5)?, r.get(6)?, r.get(7)?))
    }).optional()?;
    row.map(|(log, gen_, n, mark, key, version, code_n, trusted)| {
        let key = Zeroizing::new(key);
        Ok(Place { log, gen_, n, mark, key: Zeroizing::new(key[..].try_into().map_err(|_| Error::Unreadable)?), version: version as u64, code_n, trusted })
    }).transpose()
}

fn put_place(db: &Connection, p: &Place) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO history VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?)", params![p.log, p.gen_, p.n, p.mark, &p.key[..], p.version as i64, p.code_n, p.trusted])?;
    Ok(())
}

/// The places read in a room, with those that touch each other joined.
pub fn merged(db: &Connection, room: &str) -> Result<Vec<(i64, i64)>> {
    let mut q = db.prepare_cached("SELECT lo, hi FROM spans WHERE room = ? ORDER BY lo")?;
    let mut all: Vec<(i64, i64)> = vec![];
    for row in q.query_map([room], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (lo, hi) = row?;
        match all.last_mut() {
            Some(last) if lo <= last.1 + 1 => last.1 = last.1.max(hi),
            _ => all.push((lo, hi)),
        }
    }
    Ok(all)
}

/// The places between them that this person should have read: not those from before they were in the
/// room, after they had left it, or in what they removed.
pub fn holes(db: &Connection, room: &str) -> Result<Vec<(i64, i64)>> {
    let gone: i64 = db.query_row("SELECT upto FROM erased WHERE room = ?", [room], |r| r.get(0)).optional()?.unwrap_or(0);
    let spans = merged(db, room)?;
    let mut found = vec![];
    for (this, next) in spans.iter().zip(spans.iter().skip(1)) {
        // After a goodbye, or after others took this person out, nothing there was for them, unless
        // they came back right away: then another span begins behind it.
        let out: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM opened, me WHERE room = ?1 AND seq BETWEEN ?2 AND ?3 AND (kind = 'leave' AND sender = me.account
             OR kind = 'people' AND EXISTS(SELECT 1 FROM json_each(text, '$.out') o WHERE o.value = me.account))
             AND NOT EXISTS(SELECT 1 FROM spans s WHERE s.room = ?1 AND s.lo > opened.seq AND s.lo <= ?3))",
            params![room, this.0, this.1], |r| r.get(0),
        )?;
        // A chat can be removed only after leaving, so what follows it was not for them either.
        // Unless something is there from after coming back.
        let since: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM opened WHERE room = ? AND seq > ? AND seq <= ? AND kind <> 'gap')", params![room, gone, this.1], |r| r.get(0))?;
        let out = out || gone > 0 && this.0 <= gone && !since;
        let (lo, hi) = (this.1 + 1, next.0 - 1);
        if !out && lo <= hi {
            found.push((lo, hi));
        }
    }
    Ok(found)
}

/// Works out again where something is missing, after another device has helped out.
pub fn settle_lines(db: &Connection, room: &str) -> Result<()> {
    let spans = merged(db, room)?;
    let holes = holes(db, room)?;
    for (lo, hi) in &spans {
        db.execute("DELETE FROM opened WHERE room = ?1 AND kind = 'gap' AND seq BETWEEN ?2 AND ?3", params![room, lo, hi])?;
        // Being let in counts only where nothing before it is known.
        db.execute("DELETE FROM opened WHERE room = ?1 AND kind = 'added' AND seq > ?2 AND seq <= ?3", params![room, lo, hi])?;
    }
    for (lo, hi) in holes {
        db.execute("DELETE FROM opened WHERE room = ?1 AND kind = 'gap' AND seq BETWEEN ?2 AND ?3", params![room, lo, hi])?;
        // The last place there that is still empty. Some of it may have been sent again.
        let mut q = db.prepare_cached("SELECT seq FROM opened WHERE room = ?1 AND seq BETWEEN ?2 AND ?3 ORDER BY seq DESC")?;
        let mut free = hi;
        for taken in q.query_map(params![room, lo, hi], |r| r.get::<_, i64>(0))? {
            if taken? != free {
                break;
            }
            free -= 1;
        }
        if free < lo {
            continue;
        }
        db.execute(
            "INSERT OR IGNORE INTO opened(room, seq, id, sender, text, missing, kind, at) SELECT ?1, ?2, 'gap:' || ?2, account, '', 0, 'gap', coalesce((SELECT MAX(at) FROM opened WHERE room = ?1 AND seq < ?2), 0) FROM me",
            params![room, free],
        )?;
    }
    Ok(())
}

/// All of one moment, or it could say that a place was read without what stands there.
/// Everything here that the log does not have yet. `anew`: everything.
fn lacking(db: &Connection, pins: &HashMap<String, Vec<u8>>, sure: &HashMap<String, i64>, anew: bool) -> Result<Vec<Entry>> {
    let mut all = vec![];
    let mut q = db.prepare("SELECT room, upto FROM erased WHERE ?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'gone:' || room AND value >= upto)")?;
    for e in q.query_map([anew], |r| Ok(Entry::Gone { room: r.get(0)?, upto: r.get(1)? }))? {
        all.push(e?);
    }
    // What the device could not follow says nothing about when it happened, so that stays here.
    let mut q = db.prepare(&format!(
        "SELECT room, seq, id, sender, kind, text, origin, at, EXISTS(SELECT 1 FROM wanted w WHERE w.room = o.room AND w.seq = o.seq AND w.state = 1) FROM opened o
         WHERE kind NOT IN ({OWN_LINES}) AND NOT (kind = 'people' AND sender = '')
         AND (?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'row:' || o.room || ':' || o.seq)) ORDER BY room, seq",
    ))?;
    for e in q.query_map([anew], |r| Ok(Entry::Row { room: r.get(0)?, seq: r.get(1)?, id: r.get(2)?, by: r.get(3)?, kind: r.get(4)?, text: r.get(5)?, origin: r.get(6)?, at: r.get(7)?, again: r.get(8)? }))? {
        all.push(e?);
    }
    let mut q = db.prepare("SELECT room, seq, sender, at FROM opened o WHERE kind = 'added' AND (?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'came:' || o.room || ':' || o.seq))")?;
    for e in q.query_map([anew], |r| Ok(Entry::Came { room: r.get(0)?, seq: r.get(1)?, by: r.get(2)?, at: r.get(3)? }))? {
        all.push(e?);
    }
    let mut q = db.prepare("SELECT room, lo, hi FROM spans WHERE ?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'span:' || room || ':' || lo AND value >= hi)")?;
    for e in q.query_map([anew], |r| Ok(Entry::Span { room: r.get(0)?, lo: r.get(1)?, hi: r.get(2)? }))? {
        all.push(e?);
    }
    let mut q = db.prepare("SELECT room, account, seq FROM came WHERE ?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'since:' || room || ':' || account AND value >= seq)")?;
    for e in q.query_map([anew], |r| Ok(Entry::Since { room: r.get(0)?, account: r.get(1)?, seq: r.get(2)? }))? {
        all.push(e?);
    }
    let mut q = db.prepare("SELECT id, epoch, record, left FROM rooms WHERE (record IS NOT NULL OR left) AND epoch IS NOT NULL AND (?1 OR NOT EXISTS(SELECT 1 FROM logged WHERE item = 'room:' || id AND value >= 4 * epoch + 2 * (record IS NOT NULL) + left))")?;
    for e in q.query_map([anew], |r| Ok(Entry::Room { id: r.get(0)?, epoch: r.get(1)?, record: r.get(2)?, left: r.get(3)? }))? {
        all.push(e?);
    }
    let known = |query: &str| -> Result<BTreeMap<String, (String, i64)>> {
        Ok(db.prepare(query)?.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?.collect::<rusqlite::Result<_>>()?)
    };
    // The last comparison counts, wherever it was made. What was only seen here replaces nothing.
    let mut keys = known("SELECT account, person, 0 FROM people_keys")?;
    keys.extend(known("SELECT account, person, count FROM sure_keys")?);
    for (account, key) in pins {
        let count = sure.get(account).copied().unwrap_or(0).max(0);
        if keys.get(account).is_none_or(|(_, before)| count > *before) {
            keys.insert(account.clone(), (hex::encode(key), count));
        }
    }
    for (account, (person, count)) in keys {
        let e = Entry::Key { account, person, count };
        let (item, value) = item(&e);
        if anew && let Entry::Key { account, person, count } = &e {
            // Whoever starts from nothing only gets there as the others did.
            all.extend((1..).map(|n| n * STEP).take_while(|n| n < count).map(|n| Entry::Key { account: account.clone(), person: person.clone(), count: n }));
        }
        if anew || !db.query_row("SELECT EXISTS(SELECT 1 FROM logged WHERE item = ? AND value >= ?)", params![item, value], |r| r.get::<_, bool>(0))? {
            all.push(e);
        }
    }
    Ok(all)
}

/// Under which name an entry is noted once it is in the log, and how far it goes.
fn item(e: &Entry) -> (String, i64) {
    match e {
        Entry::Row { room, seq, .. } => (format!("row:{room}:{seq}"), 0),
        Entry::Came { room, seq, .. } => (format!("came:{room}:{seq}"), 0),
        Entry::Span { room, lo, hi } => (format!("span:{room}:{lo}"), *hi),
        Entry::Gone { room, upto } => (format!("gone:{room}"), *upto),
        Entry::Room { id, epoch, left, record } => (format!("room:{id}"), epoch.saturating_mul(4).saturating_add(2 * i64::from(record.is_some()) + i64::from(*left))),
        Entry::Since { room, account, seq } => (format!("since:{room}:{account}"), *seq),
        // Only a later comparison is written, so two devices do not go on correcting each other.
        Entry::Key { account, count, .. } => (format!("key:{account}"), *count),
    }
}

fn is_logged(db: &Connection, e: &Entry) -> Result<()> {
    if let Entry::Key { account, person, count: count @ 1.. } = e {
        let before: i64 = db.query_row("SELECT coalesce((SELECT count FROM sure_keys WHERE account = ?), 0)", [account], |r| r.get(0))?;
        if count.saturating_sub(before) > STEP {
            return Ok(());
        }
        // Also what was written here, so that every device ends with the same. Of two alike, the later.
        db.execute("INSERT INTO sure_keys VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET person = ?2, count = ?3 WHERE ?3 >= count", params![account, person, count])?;
    }
    let (item, value) = item(e);
    db.execute("INSERT INTO logged VALUES (?1, ?2) ON CONFLICT DO UPDATE SET value = max(value, ?2)", params![item, value])?;
    Ok(())
}

/// Adds what the log says and this device does not know. What it knows stays as it is.
fn take(db: &Connection, e: &Entry, trusted: bool) -> Result<()> {
    let gone = |room: &str| db.query_row("SELECT coalesce((SELECT upto FROM erased WHERE room = ?), 0)", [room], |r| r.get::<_, i64>(0));
    match e {
        Entry::Gone { room, upto } => {
            db.execute("DELETE FROM opened WHERE room = ? AND seq <= ?", params![room, upto])?;
            db.execute("INSERT INTO erased VALUES (?1, ?2) ON CONFLICT DO UPDATE SET upto = max(upto, ?2)", params![room, upto])?;
        }
        Entry::Row { room, seq, id, by, kind, text, origin, at, again } if *seq > gone(room)? => {
            db.execute(&format!("DELETE FROM opened WHERE room = ? AND seq = ? AND (kind IN ({OWN_LINES}) OR kind = 'people' AND sender = '')"), params![room, seq])?;
            let new = db.execute(
                "INSERT OR IGNORE INTO opened(room, seq, id, sender, text, missing, kind, origin, at) VALUES (?, ?, ?, ?, ?, 0, ?, ?, ?)",
                params![room, seq, id, by, text.replace('\0', ""), kind, origin, at],
            )?;
            if *again && new == 1 {
                db.execute("INSERT INTO wanted VALUES (?1, ?2, ?3, ?4, ?5, 1, 1) ON CONFLICT DO UPDATE SET state = 1", params![room, seq, id, by, at])?;
            }
        }
        Entry::Came { room, seq, by, at } if *seq > gone(room)? => {
            db.execute("INSERT OR IGNORE INTO opened(room, seq, id, sender, text, missing, kind, at) VALUES (?1, ?2, 'added:' || ?2, ?3, '', 0, 'added', ?4)", params![room, seq, by, at])?;
        }
        Entry::Row { .. } | Entry::Came { .. } => {}
        Entry::Span { room, lo, hi } if lo <= hi => {
            db.execute("INSERT INTO spans VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET hi = max(hi, ?3)", params![room, lo, hi])?;
        }
        Entry::Span { .. } => {}
        Entry::Room { id, epoch, record, left } => {
            if record.as_ref().is_some_and(|r| serde_json::from_str::<Value>(r).is_err()) {
                return Ok(());
            }
            // Only for a room that this device is not in: it knows better about the others.
            let record = record.as_ref().filter(|_| trusted);
            db.execute(
                "INSERT INTO rooms(id, epoch, record, left) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET left = iif(epoch = ?2, max(left, ?4), ?4), epoch = ?2, record = coalesce(?3, record)
                 WHERE cursor IS NULL AND (coalesce(epoch, -1) < ?2 OR epoch = ?2 AND record IS NULL AND ?3 IS NOT NULL) AND NOT EXISTS(SELECT 1 FROM changes WHERE room = ?1)",
                params![id, epoch, record, left],
            )?;
        }
        Entry::Since { room, account, seq } => {
            db.execute(
                "INSERT INTO came SELECT ?1, ?2, ?3 WHERE NOT EXISTS(SELECT 1 FROM rooms WHERE id = ?1 AND cursor IS NOT NULL) ON CONFLICT DO UPDATE SET seq = max(seq, ?3)",
                params![room, account, seq],
            )?;
        }
        // Noted in `is_logged`.
        Entry::Key { count: 1.., .. } => {}
        Entry::Key { account, person, .. } => {
            db.execute("INSERT OR IGNORE INTO people_keys VALUES (?, ?)", params![account, person])?;
        }
    }
    Ok(())
}

/// Where reading ended, for rooms this device has yet to enter. What follows is then known to be missing.
fn seed(db: &Connection) -> Result<()> {
    db.execute("UPDATE rooms SET before = max(coalesce(before, 0), (SELECT MAX(hi) FROM spans WHERE room = id)) WHERE cursor IS NULL AND EXISTS(SELECT 1 FROM spans WHERE room = id)", [])?;
    let mut q = db.prepare("SELECT DISTINCT room FROM spans")?;
    let rooms = q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for room in rooms {
        settle_lines(db, &room)?;
    }
    Ok(())
}

fn parts(entries: Vec<Entry>) -> Result<Vec<Vec<Entry>>> {
    let (mut all, mut size) = (vec![vec![]], 0);
    for e in entries {
        let len = serde_json::to_vec(&e)?.len();
        if size > 0 && size + len > MOST_BYTES {
            all.push(vec![]);
            size = 0;
        }
        size += len;
        all.last_mut().expect("never empty").push(e);
    }
    all.retain(|p| !p.is_empty());
    Ok(all)
}

struct There {
    log: Option<(String, i64, i64)>,
    boxes: Vec<Mailbox>,
    code: Option<CodeBox>,
    /// The number of the newest box known, even if the server does not show that one.
    code_n: i64,
    have: Vec<String>,
    parcel: Option<Parcel>,
}

impl<W: Wire> Talk<W> {
    fn there(&self, list: &DeviceList) -> Result<There> {
        let account = &self.device.account;
        let mine = self.key.mailbox(account).map_err(|_| Trouble::Crypto)?;
        let v = self.device.server.request("GET", &format!("/v1/history?to={}", hex::encode(&mine.public)), None)?;
        let texts = |v: &Value| v.as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect::<Vec<_>>();
        let boxes = texts(&v["boxes"]).iter().filter_map(|b| serde_json::from_str::<Mailbox>(b).ok())
            .filter(|b| list.is_active(&b.owner) && b.verify(account).is_ok()).collect::<Vec<_>>();
        if !boxes.contains(&mine) {
            self.device.server.request("PUT", "/v1/history/mailbox", Some(json!({ "mailbox": serde_json::to_string(&mine)? })))?;
        }
        let shown = v["code"].as_str().and_then(|c| serde_json::from_str::<CodeBox>(c).ok()).filter(|c| c.verify(account, list).is_ok());
        for c in [&shown, &self.code].into_iter().flatten() {
            self.vault.0.execute("INSERT INTO code_seen VALUES (1, ?1, ?2) ON CONFLICT DO UPDATE SET n = ?1, public = ?2 WHERE ?1 > n", params![c.n, c.public])?;
        }
        let seen: Option<(i64, Vec<u8>)> = self.vault.0.query_row("SELECT n, public FROM code_seen", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        Ok(There {
            log: v["log"].as_str().and_then(|l| Some((l.into(), v["gen"].as_i64()?, v["n"].as_i64()?))),
            boxes: boxes.into_iter().chain([mine]).fold(vec![], |mut all, b| { if !all.contains(&b) { all.push(b) } all }),
            // One from before could be opened with a code that no longer counts.
            code: shown.filter(|c| seen.as_ref().is_some_and(|(n, public)| c.n == *n && c.public == *public)),
            code_n: seen.map_or(0, |s| s.0),
            have: texts(&v["have"]),
            parcel: v["parcel"].as_str().and_then(|p| serde_json::from_str(p).ok()),
        })
    }

    /// The number of the newest box for a recovery code that this device has checked itself.
    pub(crate) fn code_seen(&self) -> Result<i64> {
        Ok(self.vault.0.query_row("SELECT n FROM code_seen", [], |r| r.get(0)).optional()?.unwrap_or(0))
    }

    /// Opens the log with the key that was sent to this device.
    fn open_log(&self, list: &DeviceList, log: &str, parcel: &Parcel) -> Result<Place> {
        let account = &self.device.account;
        let about: About = serde_json::from_str(&parcel.about)?;
        // Its own hand: either it wrote this log and did not hear that it was accepted, or the
        // recovery code passed it on. Nobody else can sign so.
        let own = parcel.by == self.device.key;
        let good = parcel.is_signed(account).is_ok() && about.log == log && list.version() >= about.version
            && (own || list.vouches(&parcel.by, about.version)
                // Nobody could have meant this device before it was there.
                && list.was_active(&self.device.key, about.version)) && list.mark(about.version).is_ok_and(|m| m[..] == about.mark[..]);
        if !good {
            return Err(wrong());
        }
        let key = self.key.receive(account, parcel).map_err(|_| wrong())?;
        Ok(Place { log: log.into(), gen_: about.gen_, n: 0, mark: vec![], key: Zeroizing::new(key[..].try_into().map_err(|_| wrong())?), version: about.version, code_n: about.code_n, trusted: !(own && about.by_code) })
    }

    /// Reads the log to its end, before this device goes into any room.
    pub(crate) fn read_history(&mut self, list: &DeviceList, now: i64) -> Result<State> {
        if !self.keeps_history || !list.is_active(&self.device.key) {
            return Ok(State::Ready);
        }
        let there = self.there(list)?;
        let mut known = place(&self.vault.0)?;
        let Some((log, gen_, end)) = &there.log else {
            return Ok(if known.is_some() { State::Wrong } else { State::Ready });
        };
        if known.as_ref().is_some_and(|k| *gen_ < k.gen_ || (*gen_ == k.gen_ && (*log != k.log || *end < k.n))) {
            return Ok(State::Wrong);
        }
        if known.as_ref().is_none_or(|k| k.log != *log) {
            // Nor is one taken from a device that others have removed since. Whoever is left writes the log anew.
            let removed = |p: &&Parcel| list.was_thrown_out(&p.by);
            let Some(parcel) = there.parcel.as_ref().filter(|p| !removed(p)) else {
                self.vault.0.execute("INSERT OR IGNORE INTO history_wait VALUES (1, ?)", [now])?;
                return Ok(State::Waiting);
            };
            let mut new = match self.open_log(list, log, parcel) {
                Ok(p) if p.gen_ == *gen_ => p,
                Ok(_) | Err(Error::Talk(_) | Error::Json(_)) => return Ok(State::Wrong),
                Err(e) => return Err(e),
            };
            if let Some(k) = &known
                && !list.is_active(&parcel.by) && new.version < k.version
            {
                // Honest devices write with the list they have now. Whoever took a device that then
                // signed itself out could otherwise go on writing in its name for ever.
                self.vault.0.execute("INSERT OR IGNORE INTO history_wait VALUES (1, ?)", [now])?;
                return Ok(State::Waiting);
            }
            // One from before cannot say less than what this device had seen.
            new.trusted &= known.as_ref().is_none_or(|k| k.trusted);
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("DELETE FROM logged", [])?;
            tx.execute("DELETE FROM history_wait", [])?;
            put_place(&tx, &new)?;
            tx.commit()?;
            known = Some(new);
        }
        let mut at = known.expect("just opened");
        let mut read = false;
        while at.n < *end {
            let v = self.device.server.request("GET", &format!("/v1/history/{log}/chunks?after={}", at.n), None)?;
            let chunks = v.as_array().filter(|c| !c.is_empty()).ok_or_else(wrong)?;
            for c in chunks {
                let sealed = c["bytes"].as_str().and_then(|b| BASE64_STANDARD.decode(b).ok()).ok_or_else(wrong)?;
                if c["n"].as_i64() != Some(at.n + 1) {
                    return Ok(State::Wrong);
                }
                let Ok(data) = open_with(&at.key, &about_chunk(&self.device.account, log, at.gen_, at.n + 1, &at.mark)?, &sealed) else { return Ok(State::Wrong) };
                let entries: Vec<Value> = serde_json::from_slice(&data)?;
                (at.n, at.mark) = (at.n + 1, next_mark(&at.mark, &sealed)?);
                let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
                // Entries of a kind that only a newer app knows are left out.
                for e in entries.into_iter().filter_map(|e| serde_json::from_value::<Entry>(e).ok()) {
                    take(&tx, &e, at.trusted)?;
                    is_logged(&tx, &e)?;
                }
                put_place(&tx, &at)?;
                tx.commit()?;
                read = true;
            }
        }
        if read {
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            seed(&tx)?;
            tx.commit()?;
        }
        Ok(State::Ready)
    }

    /// Whether every other device of this person can read the log without this one.
    pub(crate) fn is_handed_over(&self, list: &DeviceList) -> Result<bool> {
        let there = self.there(list)?;
        Ok(list.active().filter(|d| *d != self.device.key).all(|d| there.boxes.iter().any(|b| b.owner == d && there.have.contains(&hex::encode(&b.public)))))
    }

    /// Whether to wait a little longer for the key before entering rooms without knowing them.
    pub(crate) fn may_wait(&self, now: i64) -> Result<bool> {
        let since: Option<i64> = self.vault.0.query_row("SELECT since FROM history_wait", [], |r| r.get(0)).optional()?;
        Ok(since.is_some_and(|s| (0..PATIENCE).contains(&(now - s))) && self.device.rooms()?.is_empty())
    }

    /// Adds what this device knows and the log does not. Also passes the key on to the person's new devices.
    pub(crate) fn write_history(&mut self, list: &DeviceList, now: i64) -> Result<State> {
        for _ in 0..5 {
            let state = self.read_history(list, now)?;
            if state == State::Waiting && let Some(k) = place(&self.vault.0)? && k.version < list.last_removal() {
                // A device that is gone has replaced the log, and nobody has its key. This one knows
                // the log from before, so it goes on from there.
                let there = self.there(list)?;
                if let Some((log, gen_, n)) = there.log.clone()
                    && self.write_anew(list, &there, Some(&Place { log, gen_, n, ..k }))? { return Ok(State::Ready) }
                continue;
            }
            if state != State::Ready || !self.keeps_history || !list.is_active(&self.device.key) {
                return Ok(state);
            }
            let there = self.there(list)?;
            let at = place(&self.vault.0)?;
            let Some(at) = at else {
                if self.write_anew(list, &there, None)? { return Ok(State::Ready) }
                continue;
            };
            if there.log.as_ref().is_none_or(|(log, _, n)| *log != at.log || *n != at.n) {
                continue;
            }
            let erased: bool = self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM erased WHERE NOT EXISTS(SELECT 1 FROM logged WHERE item = 'gone:' || room AND value >= upto))", [], |r| r.get(0))?;
            // Whoever was taken off, or has the old code, must not read what comes now.
            if at.version < list.last_removal() || there.code_n > at.code_n || erased {
                if self.write_anew(list, &there, Some(&at))? { return Ok(State::Ready) }
                continue;
            }
            let parcels = self.parcels(list, &there, &at, |to| !there.have.contains(&hex::encode(to)))?;
            if !parcels.is_empty() {
                self.device.server.request("PUT", &format!("/v1/history/{}/parcels", at.log), Some(json!({ "parcels": parcels })))?;
            }
            let entries = crate::at_one_moment(&self.vault.0, || lacking(&self.vault.0, &self.device.pins, &self.sure, false))?;
            if self.append(at, parts(entries)?)? {
                return Ok(State::Ready);
            }
        }
        Ok(State::Ready) // Others are writing. There is always a next time.
    }

    /// False if another device was faster.
    fn append(&mut self, mut at: Place, parts: Vec<Vec<Entry>>) -> Result<bool> {
        for part in parts {
            let Some(mark) = self.post_chunk(&at, &part)? else { return Ok(false) };
            (at.n, at.mark) = (at.n + 1, mark);
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for e in &part {
                is_logged(&tx, e)?;
            }
            put_place(&tx, &at)?;
            tx.commit()?;
        }
        Ok(true)
    }

    fn post_chunk(&self, at: &Place, part: &[Entry]) -> Result<Option<Vec<u8>>> {
        let sealed = seal_with(&at.key, &about_chunk(&self.device.account, &at.log, at.gen_, at.n + 1, &at.mark)?, &serde_json::to_vec(part)?).map_err(|_| Trouble::Crypto)?;
        match self.device.server.request("POST", &format!("/v1/history/{}/chunks", at.log), Some(json!({ "n": at.n + 1, "bytes": BASE64_STANDARD.encode(&sealed) }))) {
            Err(Trouble::Server(409, _)) => Ok(None),
            r => r.map(|_| Some(next_mark(&at.mark, &sealed)))?.transpose(),
        }
    }

    fn parcels(&self, list: &DeviceList, there: &There, at: &Place, wants: impl Fn(&[u8]) -> bool) -> Result<Vec<String>> {
        let account = &self.device.account;
        let about = serde_json::to_string(&About { log: at.log.clone(), gen_: at.gen_, version: list.version(), mark: list.mark(list.version()).map_err(|_| Trouble::Crypto)?.to_vec(), code_n: at.code_n, by_code: false })?;
        let mut all = vec![];
        for b in there.boxes.iter().filter(|b| wants(&b.public)) {
            all.push(serde_json::to_string(&self.key.send(account, b, &about, &at.key[..]).map_err(|_| Trouble::Crypto)?)?);
        }
        if let Some(c) = there.code.as_ref().filter(|c| c.n == at.code_n && wants(&c.public)) {
            all.push(serde_json::to_string(&self.key.send_to_code(account, c, &about, &at.key[..]).map_err(|_| Trouble::Crypto)?)?);
        }
        Ok(all)
    }

    /// Writes everything into a new log under a new key. `old` must have been read to its end.
    fn write_anew(&mut self, list: &DeviceList, there: &There, old: Option<&Place>) -> Result<bool> {
        let mut key = Zeroizing::new([0; 32]);
        getrandom::fill(&mut key[..]).map_err(|_| Trouble::Crypto)?;
        let first = Place {
            log: new_id(), gen_: old.map_or(0, |o| o.gen_).saturating_add(1), n: 0, mark: vec![], key, version: list.version(),
            code_n: there.code_n.max(old.map_or(0, |o| o.code_n)), trusted: old.is_none_or(|o| o.trusted),
        };
        let entries = crate::at_one_moment(&self.vault.0, || lacking(&self.vault.0, &self.device.pins, &self.sure, true))?;
        let http = |method: &str, path: String, body: Value| self.device.server.request(method, &path, Some(body));
        http("POST", format!("/v1/history/{}", first.log), json!({}))?;
        let mut at = Place { log: first.log.clone(), mark: vec![], key: first.key.clone(), ..first };
        for part in &parts(entries.clone())? {
            let Some(mark) = self.post_chunk(&at, part)? else { return Ok(false) };
            (at.n, at.mark) = (at.n + 1, mark);
        }
        let parcels = self.parcels(list, there, &at, |_| true)?;
        let switch = json!({ "from": old.map(|o| &o.log), "n": old.map_or(0, |o| o.n), "gen": at.gen_, "parcels": parcels });
        match http("POST", format!("/v1/history/{}/switch", at.log), switch) {
            Err(Trouble::Server(409, _)) => return Ok(false),
            r => r?,
        };
        let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM logged", [])?;
        for e in &entries {
            is_logged(&tx, e)?;
        }
        put_place(&tx, &at)?;
        tx.commit()?;
        Ok(true)
    }

    /// The person gives up a log that cannot be read, and begins one with what this device has.
    pub fn begin_history_anew(&mut self, mine: &str) -> Result<()> {
        let list: DeviceList = serde_json::from_str(mine)?;
        let there = self.there(&list)?;
        let old = there.log.as_ref().map(|(log, gen_, n)| Place { log: log.clone(), gen_: *gen_, n: *n, mark: vec![], key: Zeroizing::new([0; 32]), version: 0, code_n: 0, trusted: true });
        self.vault.0.execute("DELETE FROM history", [])?;
        if self.write_anew(&list, &there, old.as_ref())? { Ok(()) } else { Err(Trouble::Busy.into()) }
    }
}

impl Vault {
    /// Keys of people that came with the history, each with the number of its comparison.
    pub fn people_keys(&self) -> Result<Value> {
        let mut q = self.0.prepare("SELECT account, person, 0 FROM people_keys WHERE account NOT IN (SELECT account FROM sure_keys) UNION ALL SELECT account, person, count FROM sure_keys")?;
        let all = q.query_map([], |r| Ok((r.get::<_, String>(0)?, json!({ "person": r.get::<_, String>(1)?, "count": r.get::<_, i64>(2)? }))))?.collect::<rusqlite::Result<_>>()?;
        Ok(Value::Object(all))
    }
}
