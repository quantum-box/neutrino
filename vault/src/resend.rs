//! What was said while no device of this person could read it. Only whoever said it can say it again,
//! and only the device that asked can open the answer: others in the room may have come later.

use crate::{Result, history, talk::Talk};
use e2ee::{Error as Trouble, device::new_id, remote::Wire, server::Service};
use keys::{DeviceList, Mailbox, Parcel};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const TABLES: &str = "
-- What the server says was sent there, for places this device could not read.
-- state: 0 waits, 1 was sent again, 2 will not come.
CREATE TABLE IF NOT EXISTS wanted(room TEXT, seq INTEGER, id TEXT, sender TEXT, at INTEGER, notify INTEGER, state INTEGER, PRIMARY KEY(room, seq));
-- request: empty while another device of this person may still fill it in.
CREATE TABLE IF NOT EXISTS asked(room TEXT, lo INTEGER, hi INTEGER, since INTEGER, request TEXT NOT NULL DEFAULT '', PRIMARY KEY(room, lo, hi));
-- Requests and answers of others that were dealt with.
CREATE TABLE IF NOT EXISTS seen_again(room TEXT, id TEXT, PRIMARY KEY(room, id));
";

pub const ASK: &str = "ask_again";
pub const AGAIN: &str = "again";

/// How long the person's other devices have to fill it in, by way of the history.
const OTHERS_FIRST: i64 = 600_000;
const MOST: usize = 100_000;
const MOST_PLACES: i64 = 20_000;

#[derive(Serialize, Deserialize)]
struct Ask {
    lo: i64,
    hi: i64,
    to: Mailbox,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    /// The request, by its id.
    re: String,
    last: bool,
    /// False if this device had not read all of it itself. Then another one of the same person may know more.
    #[serde(default = "yes")]
    whole: bool,
    parcel: Parcel,
}

#[derive(Serialize, Deserialize)]
struct Item {
    seq: i64,
    id: String,
    kind: String,
    text: String,
}

fn yes() -> bool {
    true
}

fn about(room: &str, request: &str) -> String {
    format!("again-v1:{room}:{request}")
}

/// Whether someone who is here now was here then as well, as far as this device saw.
fn was_here(db: &Connection, room: &str, who: &str, seq: i64) -> rusqlite::Result<bool> {
    // Of two people, neither came later.
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM spans WHERE room = ?1 AND ?3 BETWEEN lo AND hi)
         AND (instr(?1, '-') OR NOT EXISTS(SELECT 1 FROM came WHERE room = ?1 AND account = ?2 AND seq > ?3))
         AND NOT EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND seq > ?3 AND kind IN ('people', 'added') AND json_valid(text) AND EXISTS(SELECT 1 FROM json_each(text, '$.in') i WHERE i.value = ?2))",
        params![room, who, seq], |r| r.get(0),
    )
}

/// The requests to which nobody has anything more to say, and which are still open.
fn finished(db: &Connection, room: &str) -> Result<Vec<(i64, i64)>> {
    let mut q = db.prepare("SELECT lo, hi FROM asked WHERE room = ?1 AND request <> '' AND NOT EXISTS(SELECT 1 FROM wanted WHERE room = ?1 AND seq BETWEEN lo AND hi AND (state = 0 OR state = 2 AND notify))
         AND NOT EXISTS(SELECT 1 FROM spans s WHERE s.room = ?1 AND s.lo <= asked.lo AND s.hi >= asked.hi)")?;
    Ok(q.query_map([room], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

fn close(db: &Connection, room: &str) -> Result<()> {
    for (lo, hi) in finished(db, room)? {
        // Now it counts as read, for the person's other devices too.
        db.execute("INSERT INTO spans VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET hi = max(hi, ?3)", params![room, lo, hi])?;
        history::settle_lines(db, room)?;
    }
    Ok(())
}

impl<W: Wire> Talk<W> {
    /// Asks, answers and takes in answers, in one room.
    /// `may_send`: whether everybody there is proven to be who they are. What has arrived is taken in
    /// all the same.
    pub(crate) fn resend(&mut self, room: &str, list: &DeviceList, closed: &[String], now: i64, may_send: bool) -> Result<()> {
        if !self.device.is_inside(room)? || self.device.is_cut_off(room)? {
            return Ok(());
        }
        self.take_answers(room)?;
        let people = self.device.people(room)?;
        let senders: Vec<String> = self.vault.0.prepare("SELECT DISTINCT sender FROM wanted WHERE room = ? AND state = 0")?.query_map([room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        // They will not answer any more. If they have, it is still taken in.
        let gone: Vec<&String> = senders.iter().filter(|s| closed.contains(s) || !people.contains(s)).collect();
        // Notifications write to the same file, so it is only held if there is something to write.
        if !gone.is_empty() || !finished(&self.vault.0, room)?.is_empty() {
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for gone in gone {
                tx.execute("UPDATE wanted SET state = 2 WHERE room = ? AND sender = ? AND state = 0", [room, gone])?;
            }
            close(&tx, room)?;
            tx.commit()?;
        }
        if !may_send {
            // With nobody left to ask, this only writes down what is lost.
            if self.unproven(&people)?.iter().all(|p| closed.contains(p)) && people.iter().all(|p| *p == self.device.account || closed.contains(p)) {
                self.ask(room, list, closed, now)?;
            }
            return Ok(());
        }
        self.ask(room, list, closed, now)?;
        self.answer(room)
    }

    fn ask(&mut self, room: &str, list: &DeviceList, closed: &[String], now: i64) -> Result<()> {
        for (lo, hi) in history::holes(&self.vault.0, room)? {
            let db = &self.vault.0;
            // What comes in between makes a hole smaller, which is nothing new to ask.
            let known: Option<(i64, i64, i64, String)> = db.query_row(
                "SELECT lo, hi, since, request FROM asked WHERE room = ?1 AND lo <= ?2 AND hi >= ?3 ORDER BY request = '' LIMIT 1",
                params![room, lo, hi], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            ).optional()?;
            let since = match known {
                Some((lo, hi, _, request)) if !request.is_empty() => {
                    self.ask_after_all(room, lo, hi, &request)?;
                    continue;
                }
                Some((.., since, _)) => since,
                None => {
                    db.execute("INSERT INTO asked(room, lo, hi, since) VALUES (?, ?, ?, ?)", params![room, lo, hi, now])?;
                    now
                }
            };
            if list.active().count() > 1 && (0..OTHERS_FIRST).contains(&(now - since)) {
                continue;
            }
            let me = self.device.account.clone();
            let here = self.device.people(room)?;
            let mut there = vec![];
            // Places that the server says nothing about. It has all of them, so they count as lost.
            let mut silent = vec![];
            let mut from = lo - 1;
            'read: while from < hi && (silent.len() as i64) < MOST_PLACES {
                let batch = self.device.server.after(room, from)?;
                if batch.is_empty() {
                    break;
                }
                for e in batch {
                    if e.seq > hi {
                        break 'read;
                    }
                    if e.seq <= from {
                        continue;
                    }
                    silent.extend((from + 1..e.seq).take(MOST_PLACES as usize));
                    from = e.seq;
                    there.push((e.seq, e.id, e.sender, e.at, e.notify));
                }
            }
            if from < hi {
                silent.extend((from + 1..hi).take(MOST_PLACES as usize));
                silent.push(hi);
            }
            let request = new_id();
            let to = self.key.mailbox(&me).map_err(|_| Trouble::Crypto)?;
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for (seq, id, sender, at, notify) in &there {
                // Nobody is left to say these again.
                let state = if *sender == me || closed.contains(sender) || !here.contains(sender) { 2 } else { 0 };
                tx.execute("INSERT OR IGNORE INTO wanted VALUES (?, ?, ?, ?, ?, ?, ?)", params![room, seq, id, sender, at, notify, state])?;
            }
            for seq in silent {
                tx.execute("INSERT OR IGNORE INTO wanted VALUES (?, ?, '', '', 0, 1, 2)", params![room, seq])?;
            }
            tx.execute("INSERT INTO asked VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET request = ?5", params![room, lo, hi, since, request])?;
            close(&tx, room)?;
            tx.commit()?;
            let anyone: bool = self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM wanted WHERE room = ? AND seq BETWEEN ? AND ? AND state = 0)", params![room, lo, hi], |r| r.get(0))?;
            if anyone {
                // Stored before it leaves, so it goes out even if this is interrupted here.
                self.device.send_as(room, &request, ASK, &serde_json::to_string(&Ask { lo, hi, to })?)?;
            }
        }
        Ok(())
    }

    /// A request that never got as far as being stored, or was held back since, goes out now.
    fn ask_after_all(&mut self, room: &str, lo: i64, hi: i64, request: &str) -> Result<()> {
        let db = &self.vault.0;
        let (waits, there, held): (bool, bool, bool) = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM wanted WHERE room = ?1 AND seq BETWEEN ?2 AND ?3 AND state = 0),
             EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND id = ?4) OR EXISTS(SELECT 1 FROM outbox WHERE id = ?4 AND held = 0),
             EXISTS(SELECT 1 FROM outbox WHERE id = ?4)",
            params![room, lo, hi, request], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if !waits || there {
            return Ok(());
        }
        let id = if held { new_id() } else { request.to_owned() };
        db.execute("UPDATE asked SET request = ?4 WHERE room = ?1 AND lo = ?2 AND hi = ?3", params![room, lo, hi, id])?;
        let to = self.key.mailbox(&self.device.account).map_err(|_| Trouble::Crypto)?;
        self.device.send_as(room, &id, ASK, &serde_json::to_string(&Ask { lo, hi, to })?)?;
        Ok(())
    }

    fn answer(&mut self, room: &str) -> Result<()> {
        if self.history != history::State::Ready {
            return Ok(()); // This device may not know yet what was said here.
        }
        let me = self.device.account.clone();
        let requests: Vec<(i64, String, String, String)> = self.vault.0
            .prepare("SELECT seq, id, sender, text FROM opened o WHERE room = ?1 AND kind = 'ask_again' AND sender <> ?2 AND NOT EXISTS(SELECT 1 FROM seen_again s WHERE s.room = ?1 AND s.id = o.id) ORDER BY seq")?
            .query_map([room, &me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
        for (_, id, who, text) in requests {
            let handled = |t: &Self| t.vault.0.execute("INSERT OR IGNORE INTO seen_again VALUES (?, ?)", [room, &id]).map(|_| ());
            let ask: Option<Ask> = serde_json::from_str(&text).ok();
            let theirs = self.device.known_list(&who)?;
            let Some(ask) = ask.filter(|a| a.lo <= a.hi && theirs.is_some_and(|l| l.is_active(&a.to.owner)) && a.to.verify(&who).is_ok()) else {
                handled(self)?;
                continue;
            };
            // Another device of mine may have done it.
            let said: bool = self.vault.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND kind = 'again' AND sender = ?2 AND json_valid(text) AND text ->> '$.re' = ?3 AND text ->> '$.last' AND coalesce(text ->> '$.whole', 1))",
                [room, &me, &id], |r| r.get(0),
            )?;
            if said || !self.device.people(room)?.contains(&who) {
                handled(self)?;
                continue;
            }
            // What is missing here may come from this person's other devices in a moment.
            let filling: bool = history::holes(&self.vault.0, room)?.into_iter().filter(|h| h.0 <= ask.hi && h.1 >= ask.lo).try_fold(false, |any, (lo, hi)| {
                self.vault.0.query_row("SELECT NOT EXISTS(SELECT 1 FROM asked WHERE room = ? AND lo <= ? AND hi >= ? AND request <> '')", params![room, lo, hi], |r| r.get::<_, bool>(0)).map(|b| any || b)
            })?;
            if filling {
                continue;
            }
            let mut whole = history::merged(&self.vault.0, room)?.iter().any(|s| s.0 <= ask.lo && s.1 >= ask.hi);
            let mine: Vec<Item> = self.vault.0
                .prepare("SELECT seq, id, kind, text FROM opened WHERE room = ? AND sender = ? AND seq BETWEEN ? AND ? AND kind NOT IN ('people', 'added', 'gap', 'ask_again', 'again', 'card_again', 'title_again', 'unknown') ORDER BY seq")?
                .query_map(params![room, me, ask.lo, ask.hi], |r| Ok(Item { seq: r.get(0)?, id: r.get(1)?, kind: r.get(2)?, text: r.get(3)? }))?.collect::<rusqlite::Result<_>>()?;
            let mut parts: Vec<Vec<Item>> = vec![vec![]];
            let mut size = 0;
            for item in mine {
                if !was_here(&self.vault.0, room, &who, item.seq)? {
                    whole = false; // Another device of mine may know better.
                    continue;
                }
                let len = item.text.len() + 200;
                if size > 0 && size + len > MOST {
                    parts.push(vec![]);
                    size = 0;
                }
                size += len;
                parts.last_mut().expect("never empty").push(item);
            }
            let count = parts.len();
            for (n, part) in parts.into_iter().enumerate() {
                let parcel = self.key.send(&who, &ask.to, &about(room, &id), &serde_json::to_vec(&part)?).map_err(|_| Trouble::Crypto)?;
                let text = serde_json::to_string(&Answer { re: id.clone(), last: n + 1 == count, whole, parcel })?;
                self.device.send_as(room, &new_id(), AGAIN, &text)?;
            }
            handled(self)?;
        }
        Ok(())
    }

    fn take_answers(&mut self, room: &str) -> Result<()> {
        let me = self.device.account.clone();
        let answers: Vec<(String, String, String)> = self.vault.0
            .prepare("SELECT id, sender, text FROM opened o WHERE room = ?1 AND kind = 'again' AND sender <> ?2 AND NOT EXISTS(SELECT 1 FROM seen_again s WHERE s.room = ?1 AND s.id = o.id) ORDER BY seq")?
            .query_map([room, &me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, who, text) in answers {
            let answer: Option<Answer> = serde_json::from_str(&text).ok();
            let tx = self.vault.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("INSERT OR IGNORE INTO seen_again VALUES (?, ?)", [room, &id])?;
            let asked: Option<(i64, i64)> = match &answer {
                Some(a) => tx.query_row("SELECT lo, hi FROM asked WHERE room = ? AND request = ?", [room, &a.re], |r| Ok((r.get(0)?, r.get(1)?))).optional()?,
                None => None,
            };
            if let (Some(a), Some((lo, hi))) = (answer, asked) {
                let items = self.key.receive(&me, &a.parcel).ok().filter(|_| a.parcel.about == about(room, &a.re)).and_then(|d| serde_json::from_slice::<Vec<Item>>(&d).ok());
                for i in items.into_iter().flatten().filter(|i| (lo..=hi).contains(&i.seq)) {
                    // Only what the server says this same person sent there.
                    let at: Option<i64> = tx.query_row("SELECT at FROM wanted WHERE room = ? AND seq = ? AND id = ? AND sender = ? AND state IN (0, 2)", params![room, i.seq, i.id, who], |r| r.get(0)).optional()?;
                    let Some(at) = at.filter(|_| ["", "reply", "react", "unsend", "unsent", "title", "leave", "photo", "sticker", "poll", "plan", "vote", "plan_set", "card_cancel", "shown", "call", "call_end"].contains(&i.kind.as_str())) else { continue };
                    tx.execute("DELETE FROM opened WHERE room = ? AND seq = ? AND kind IN ('gap', 'added')", params![room, i.seq])?;
                    let origin = if i.kind == "title" { i.seq } else { 0 };
                    let new = tx.execute(
                        "INSERT OR IGNORE INTO opened(room, seq, id, sender, text, missing, kind, origin, at) VALUES (?, ?, ?, ?, ?, 0, ?, ?, ?)",
                        params![room, i.seq, i.id, who, i.text.replace('\0', ""), i.kind, origin, at],
                    )?;
                    if new == 1 {
                        tx.execute("UPDATE wanted SET state = 1 WHERE room = ? AND seq = ?", params![room, i.seq])?;
                    }
                }
                if a.last {
                    tx.execute("UPDATE wanted SET state = 2 WHERE room = ? AND sender = ? AND seq BETWEEN ? AND ? AND state = 0", params![room, who, lo, hi])?;
                }
                history::settle_lines(&tx, room)?;
                close(&tx, room)?;
            }
            tx.commit()?;
        }
        Ok(())
    }
}

/// What to show where something is missing: who will say it again, and how much will not come.
pub fn hole_at(db: &Connection, room: &str, seq: i64) -> Result<Option<Value>> {
    let place: Option<(i64, i64)> = db.query_row("SELECT lo, hi FROM asked WHERE room = ? AND ? BETWEEN lo AND hi AND request <> '' LIMIT 1", params![room, seq], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((lo, hi)) = place else { return Ok(None) };
    let mut q = db.prepare("SELECT sender, COUNT(*) FROM wanted WHERE room = ? AND seq BETWEEN ? AND ? AND state = 0 AND notify GROUP BY sender ORDER BY MIN(seq)")?;
    let waits = q.query_map(params![room, lo, hi], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
    let lost: i64 = db.query_row("SELECT COUNT(*) FROM wanted WHERE room = ? AND seq BETWEEN ? AND ? AND state = 2 AND notify", params![room, lo, hi], |r| r.get(0))?;
    Ok(Some(json!({ "waits": waits.iter().map(|w| w.1).sum::<i64>(), "from": waits.iter().map(|w| &w.0).collect::<Vec<_>>(), "lost": lost })))
}
