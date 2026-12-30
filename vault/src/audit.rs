//! Holds the server to its public record of everybody's keys: see `keys::ledger`. Nothing is sent to
//! somebody whose key is not in there, and whatever does not fit is kept until the person has seen it.

use crate::{Error, Result, Vault, talk::Talk};
use e2ee::{Error as Trouble, remote::Wire};
use keys::{DeviceList, ledger::{Answer, Fault, Head, Question}};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const TABLES: &str = "
-- head: the newest state of the record that was proven to go on from all before. made: when that
-- was, as the server says. at: when everything that was due was last answered.
CREATE TABLE IF NOT EXISTS ledger(one INTEGER PRIMARY KEY CHECK (one = 1), head TEXT NOT NULL, made INTEGER NOT NULL, at INTEGER NOT NULL DEFAULT 0);
-- When this device first wanted to look.
CREATE TABLE IF NOT EXISTS ledger_began(one INTEGER PRIMARY KEY CHECK (one = 1), at INTEGER NOT NULL);
-- Whose list was found in the record, how long it was, and in which state of the record.
CREATE TABLE IF NOT EXISTS ledger_people(account TEXT PRIMARY KEY, person BLOB NOT NULL, version INTEGER NOT NULL, state INTEGER NOT NULL, at INTEGER NOT NULL);
-- The same for the ID by which the app shows them.
CREATE TABLE IF NOT EXISTS ledger_names(account TEXT PRIMARY KEY, name TEXT NOT NULL, version INTEGER NOT NULL, state INTEGER NOT NULL, at INTEGER NOT NULL);
-- Everybody that this person could write to at some time, with a key from the record. The server alone
-- says who is a friend and who is in which room, so whoever disappears from there is watched further.
CREATE TABLE IF NOT EXISTS ledger_watched(account TEXT PRIMARY KEY);
-- The ID of somebody who is gone, which may belong to somebody else since. How far that was
-- followed. The server's word that somebody is gone must not end the watch over what they had.
CREATE TABLE IF NOT EXISTS ledger_over(account TEXT PRIMARY KEY, state INTEGER NOT NULL, at INTEGER NOT NULL);
-- Whom nothing can be sent to at the moment, because their key could not be found.
CREATE TABLE IF NOT EXISTS ledger_late(account TEXT PRIMARY KEY);
-- What the record has proven to be wrong, one row for each piece of evidence, which is in `person`.
-- own: a key under this person's name, or an owner of their ID, that is not them.
-- person: this key of a friend is not in it, or no longer. swap: a friend had this key before, and
-- another one came in its place. split: the record is not the same for everybody.
CREATE TABLE IF NOT EXISTS ledger_faults(id INTEGER PRIMARY KEY, kind TEXT NOT NULL, account TEXT NOT NULL, person BLOB NOT NULL, at INTEGER NOT NULL, read INTEGER NOT NULL DEFAULT 0, UNIQUE(kind, account, person));
";

const MINUTE: i64 = 60_000;
/// The person's own name costs little to look up. The sooner a false key is seen, the better.
const OWN_AGAIN: i64 = 10 * MINUTE;
const FRIENDS_AGAIN: i64 = 6 * 60 * MINUTE;
/// A proof counts for this long. Otherwise a server could give one and then no further answers.
const GOOD_FOR: i64 = 7 * 24 * 60 * MINUTE;
/// The server says at least this often how things stand. Clocks may differ as much.
const BEAT: i64 = 60 * MINUTE;
/// The server takes 200 people and 50 states at once.
const AT_ONCE: usize = 100;
const HEARD_AT_ONCE: usize = 50;

struct Row {
    person: Vec<u8>,
    version: u64,
    state: u64,
    at: i64,
}

struct Name {
    name: String,
    version: u64,
    state: u64,
    at: i64,
}

impl Vault {
    fn ledger_row(&self, account: &str) -> Result<Option<Row>> {
        Ok(self.0.query_row("SELECT person, version, state, at FROM ledger_people WHERE account = ?", [account], |r| {
            Ok(Row { person: r.get(0)?, version: r.get::<_, i64>(1)? as u64, state: r.get::<_, i64>(2)? as u64, at: r.get(3)? })
        }).optional()?)
    }

    fn ledger_name(&self, account: &str) -> Result<Option<Name>> {
        Ok(self.0.query_row("SELECT name, version, state, at FROM ledger_names WHERE account = ?", [account], |r| {
            Ok(Name { name: r.get(0)?, version: r.get::<_, i64>(1)? as u64, state: r.get::<_, i64>(2)? as u64, at: r.get(3)? })
        }).optional()?)
    }

    pub(crate) fn ledger_head(&self) -> Result<Option<Head>> {
        let text: Option<String> = self.0.query_row("SELECT head FROM ledger", [], |r| r.get(0)).optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    fn fault(&self, kind: &str, account: &str, evidence: &[u8], now: i64) -> Result<()> {
        self.0.execute("INSERT OR IGNORE INTO ledger_faults(kind, account, person, at) VALUES (?, ?, ?, ?)", params![kind, account, evidence, now])?;
        Ok(())
    }

    /// For the app: how the record stands and what is wrong with it.
    pub fn ledger(&self) -> Result<Value> {
        let (made, at): (i64, i64) = self.0.query_row("SELECT made, at FROM ledger", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or_default();
        let began: Option<i64> = self.0.query_row("SELECT at FROM ledger_began", [], |r| r.get(0)).optional()?;
        let mut q = self.0.prepare("SELECT id, kind, account, at, read, person FROM ledger_faults ORDER BY at, id")?;
        type Found = (i64, String, String, i64, bool, Vec<u8>);
        let all: Vec<Found> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut faults = vec![];
        for (id, kind, account, at, read, person) in all {
            // A false key that has been replaced by the right one is no reason to doubt that.
            if kind != "person" || self.key_of(&account)?.is_none_or(|k| k == person) {
                faults.push(json!({ "id": id, "kind": kind, "account": account, "at": at, "read": read }));
            }
        }
        let late: Vec<String> = self.0.prepare("SELECT account FROM ledger_late ORDER BY account")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(json!({ "made": made, "at": at, "since": if at > 0 { Some(at) } else { began }, "faults": faults, "late": late }))
    }

    fn key_of(&self, account: &str) -> Result<Option<Vec<u8>>> {
        let list: Option<String> = self.0.query_row("SELECT list FROM lists WHERE account = ?", [account], |r| r.get(0)).optional()?;
        Ok(list.map(|l| serde_json::from_str::<DeviceList>(&l)).transpose()?.map(|l| l.person))
    }

    /// The person has read about these. They stay on record.
    pub fn ledger_read(&self, ids: &[i64]) -> Result<()> {
        for id in ids {
            self.0.execute("UPDATE ledger_faults SET read = 1 WHERE id = ?", [id])?;
        }
        Ok(())
    }
}

impl<W: Wire> Talk<W> {
    /// Whoever of these nothing may be sent to yet, because their key was not found in the record.
    pub(crate) fn unproven(&self, people: &[String]) -> Result<Vec<String>> {
        let mut all = vec![];
        for p in people {
            if *p != self.device.account && !self.is_proven(p)? {
                all.push(p.clone());
            }
        }
        Ok(all)
    }

    fn is_over(&self, account: &str) -> bool {
        self.device.server.closed().iter().any(|c| c == account)
    }

    fn time(&self) -> i64 {
        if self.now > 0 { self.now } else { e2ee::now() * 1000 }
    }

    fn is_proven(&self, account: &str) -> Result<bool> {
        // The number of a bot follows from its key. And nothing is better than having compared it.
        if keys::is_bot(account) || self.device.sure.contains(account) {
            return Ok(true);
        }
        // Whoever's account is over is taken out of the room before anything is said there.
        if self.is_over(account) {
            return Ok(false);
        }
        let Some(list) = self.device.known_list(account)? else { return Ok(false) };
        // Once the record is known to be a false one, nothing more can be found in it. The person is
        // told, and what was proven before that still holds.
        let good = self.good()?;
        if self.is_faulty(account, &list.person)? || !self.vault.ledger_row(account)?.is_some_and(|r| r.person == list.person && good(r.at)) {
            return Ok(false);
        }
        match self.name_of(account) {
            Some(name) => Ok(self.vault.ledger_name(account)?.is_some_and(|r| r.name == name && good(r.at))),
            // The program of a bot knows nobody by an ID. An app does, and does not write to
            // somebody that it could not show.
            None => Ok(self.names.is_empty()),
        }
    }

    /// Whether something that was found at that time still counts.
    fn good(&self) -> Result<impl Fn(i64) -> bool + use<W>> {
        let over: bool = self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM ledger_faults WHERE kind = 'split' AND account = ?)", [&self.device.account], |r| r.get(0))?;
        let now = self.time();
        Ok(move |at: i64| over || (now - at).abs() <= GOOD_FOR)
    }

    /// The ID that has to be this account's.
    fn name_of(&self, account: &str) -> Option<&str> {
        self.names.get(account).map(String::as_str).filter(|n| !n.is_empty() && !keys::is_bot(account))
    }

    /// Which ID to ask about, how far it was followed, under which version, and when. The app does
    /// not show whoever is gone, so that is the one they were last found by.
    fn name_to_ask(&self, account: &str) -> Result<Option<Name>> {
        let known = self.vault.ledger_name(account)?;
        if self.gone.contains(account) {
            let Some(mut known) = known else { return Ok(None) };
            let later: Option<(i64, i64)> = self.vault.0.query_row("SELECT state, at FROM ledger_over WHERE account = ?", [account], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if let Some((state, at)) = later.filter(|l| l.0 as u64 > known.state) {
                (known.state, known.at) = (state as u64, at);
            }
            return Ok(Some(known));
        }
        let Some(name) = self.name_of(account).filter(|n| !n.starts_with('~')) else { return Ok(None) };
        // Never looked for is long ago.
        Ok(Some(known.filter(|k| k.name == name).unwrap_or(Name { name: name.into(), version: 0, state: 0, at: i64::MIN / 2 })))
    }

    /// Whether what this device once relied on can still be followed, now that they are gone.
    fn is_followed(&self, account: &str) -> Result<bool> {
        let good = self.good()?;
        Ok(self.vault.ledger_row(account)?.is_none_or(|r| good(r.at)) && self.name_to_ask(account)?.is_none_or(|n| good(n.at)))
    }

    pub(crate) fn is_faulty(&self, account: &str, person: &[u8]) -> Result<bool> {
        Ok(self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM ledger_faults WHERE kind = 'person' AND account = ? AND person = ?)", params![account, person], |r| r.get(0))?)
    }

    /// Whether the key by which this person is known has turned out to be a false one.
    pub(crate) fn is_exposed(&self, account: &str) -> Result<bool> {
        let known = self.device.known_list(account)?.map(|l| l.person);
        known.map_or(Ok(false), |k| Ok(!self.device.sure.contains(account) && self.is_faulty(account, &k)?))
    }

    /// Lets messages out to exactly those who are proven now.
    pub(crate) fn open_gate(&mut self) -> Result<()> {
        let mut gate = BTreeMap::new();
        for account in self.device.known_people()? {
            if self.is_proven(&account)?
                && let Some(list) = self.device.known_list(&account)?
            {
                gate.insert(account, list.person);
            }
        }
        self.device.gate = Some(gate);
        Ok(())
    }

    /// Before a message to somebody. An error means that nothing may go out now.
    pub(crate) fn prove(&mut self, room: &str) -> Result<()> {
        let people = self.device.people(room)?;
        self.prove_all(&people)
    }

    pub(crate) fn prove_all(&mut self, people: &[String]) -> Result<()> {
        let missing = self.unproven(people)?;
        for some in missing.chunks(AT_ONCE) {
            self.look_up(some, None, self.time())?;
        }
        self.open_gate()?;
        let Some(who) = self.unproven(people)?.into_iter().next() else {
            let me = &self.device.account;
            return self.watch(people.iter().filter(|p| *p != me && !keys::is_bot(p)));
        };
        let person = self.device.known_list(&who)?.map(|l| l.person).unwrap_or_default();
        Err(if self.is_faulty(&who, &person)? { Trouble::KeyChanged(who) } else { Trouble::Unproven(who) }.into())
    }

    fn watch<'a>(&self, people: impl Iterator<Item = &'a String>) -> Result<()> {
        for account in people {
            self.vault.0.execute("INSERT OR IGNORE INTO ledger_watched SELECT account FROM ledger_people WHERE account = ?", [account])?;
        }
        Ok(())
    }

    /// Looks up whoever is due. `mine` is this person's own list, which the app has checked.
    pub(crate) fn audit(&mut self, mine: &DeviceList, now: i64) -> Result<()> {
        let anew = !self.audited;
        self.vault.0.execute("INSERT OR IGNORE INTO ledger_began VALUES (1, ?)", [now])?;
        // A clock that was wrong for a while must not put this off for long.
        let due = |at: i64, wait: i64| anew || now - at >= wait || at > now;
        let me = self.device.account.clone();
        let own = self.vault.ledger_row(&me)?.is_none_or(|r| r.person != mine.person || r.version < mine.version() || due(r.at, OWN_AGAIN));
        let close = self.close_ones(true)?;
        // Also whoever was found just before the last time was cut short.
        self.watch(close.iter().filter(|a| !self.gone.contains(*a)))?;
        self.unanswered.retain(|_, at| !due(*at, FRIENDS_AGAIN));
        let mut people = vec![];
        for account in self.device.known_people()?.into_iter().filter(|a| *a != me) {
            // Somebody whom the server need not speak of is not asked about every time.
            if !close.contains(&account) && self.unanswered.contains_key(&account) {
                continue;
            }
            let list = self.device.known_list(&account)?;
            let person = self.device.pins.get(&account).or(list.as_ref().map(|l| &l.person));
            let row = self.vault.ledger_row(&account)?;
            let name = self.name_to_ask(&account)?;
            if row.is_none_or(|r| Some(&r.person) != person || list.as_ref().is_some_and(|l| l.version() > r.version) || due(r.at, FRIENDS_AGAIN))
                || name.is_some_and(|n| due(n.at, FRIENDS_AGAIN))
            {
                people.push(account);
            }
        }
        // What everybody agrees on needs no question, and the rest not one for every message.
        self.vault.0.execute("DELETE FROM heard WHERE head IN (SELECT head FROM ledger)", [])?;
        let heard: bool = self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM heard)", [], |r| r.get(0))?;
        let heard = heard && due(self.compared, MINUTE);
        if own || !people.is_empty() || heard {
            let mut done = self.look_up(&people[..people.len().min(AT_ONCE)], own.then_some(mine), now)?;
            for some in people.chunks(AT_ONCE).skip(1) {
                done &= self.look_up(some, None, now)?;
            }
            self.audited = true;
            if done {
                self.vault.0.execute("UPDATE ledger SET at = min(?, made + ?)", [now, BEAT])?;
            }
        }
        self.open_gate()?;
        let mut late = vec![];
        let close = self.close_ones(false)?;
        self.nameless.retain(|a, _| close.contains(a));
        // Not whoever was only asked to be a friend. The server may forget about them.
        self.watch(close.iter().filter(|a| !self.gone.contains(*a)))?;
        for account in close {
            if self.gone.contains(&account) {
                if !self.is_followed(&account)? && !self.is_exposed(&account)? {
                    late.push(account);
                }
            } else if self.name_of(&account).is_none() && !self.names.is_empty() {
                // The app hears of somebody new a moment later than this.
                if now - *self.nameless.entry(account.clone()).or_insert(now) >= MINUTE {
                    late.push(account);
                }
            } else if !self.is_proven(&account)? && !self.is_exposed(&account)? {
                late.push(account);
            }
        }
        self.vault.0.execute("DELETE FROM ledger_late", [])?;
        for account in late {
            self.vault.0.execute("INSERT INTO ledger_late VALUES (?)", [account])?;
        }
        Ok(())
    }

    /// The people that this person can write to: friends whose keys are known, and those in the same
    /// rooms, and whoever was one of them once and is gone. The server knows of all their rooms for good, so
    /// it can answer. About anybody else it need not say anything.
    fn close_ones(&mut self, anew: bool) -> Result<BTreeSet<String>> {
        let known = self.device.known_people()?;
        let mut all: BTreeSet<String> = self.friends.iter().filter(|f| known.contains(*f)).cloned().collect();
        // By what this device knows. The server's list is used up while the rooms are read.
        for room in self.device.rooms()? {
            if self.device.is_inside(&room)? {
                all.extend(self.device.people(&room)?);
            }
        }
        all.retain(|a| !self.is_over(a));
        if anew {
            let watched: Vec<String> = self.vault.0.prepare("SELECT account FROM ledger_watched")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            self.gone = watched.into_iter().chain(self.device.server.closed()).filter(|a| !all.contains(a)).collect();
        }
        for account in &self.gone {
            if self.vault.ledger_row(account)?.is_some() {
                all.insert(account.clone());
            }
        }
        all.retain(|a| *a != self.device.account && !keys::is_bot(a) && !self.device.sure.contains(a));
        Ok(all)
    }

    /// True if the server has answered everything that it must. What it answered may be wrong all the
    /// same: that is written down for good, and does not mean that nobody has looked.
    fn look_up(&mut self, people: &[String], mine: Option<&DeviceList>, now: i64) -> Result<bool> {
        let before = self.vault.ledger_head()?;
        let me = self.device.account.clone();
        let mut from = BTreeMap::new();
        let mut names = BTreeMap::new();
        for p in people {
            // Under another key than last time, this is somebody new.
            let person = self.device.pins.get(p).cloned().or(self.device.known_list(p)?.map(|l| l.person));
            let row = self.vault.ledger_row(p)?.filter(|r| Some(&r.person) == person.as_ref());
            from.insert(p.clone(), row.map_or((0, 0), |r| (r.state, r.version)));
            if let Some(n) = self.name_to_ask(p)? {
                names.insert(p.clone(), (n.name, (n.state, n.version)));
            }
        }
        let own_name = mine.and_then(|_| self.name_of(&me)).map(String::from);
        type Heard = (String, Vec<u8>, String);
        let heard: Vec<Heard> = {
            let mut q = self.vault.0.prepare("SELECT account, device, head FROM heard LIMIT ?")?;
            q.query_map([HEARD_AT_ONCE as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        // Anybody can write anything there, but only the server can sign it.
        let said: Vec<(&Heard, Option<Head>)> = heard.iter().map(|h| (h, serde_json::from_str(&h.2).ok().filter(Head::is_signed))).collect();
        let question = Question {
            from: before.as_ref().map_or(0, |h| h.n),
            heard: said.iter().filter_map(|(_, h)| Some(h.as_ref()?.n)).collect(),
            own: mine.is_some(),
            people: from.iter().map(|(p, (state, _))| (p.clone(), *state)).collect(),
            names: names.values().map(|(name, (state, _))| (name.clone(), *state)).collect(),
            own_name: own_name.clone(),
        };
        let answer = self.device.server.request("POST", "/v1/ledger", Some(serde_json::to_value(&question)?))?;
        let odd = || Error::Talk(Trouble::Server(200, "an answer that makes no sense".into()));
        let answer: Answer = serde_json::from_value(answer).map_err(|_| odd())?;
        let made = answer.at().filter(|_| answer.head.is_signed()).ok_or_else(odd)?;
        let goes_on = |old: &Head| answer.ways.get(&old.n).is_some_and(|way| old.leads_to(&answer.head, way));

        if let Some(b) = before.as_ref().filter(|b| !goes_on(b)) {
            // It is not the record that this device has relied on. Nothing in it counts.
            self.vault.fault("split", &me, &b.log.0, now)?;
            return Ok(false);
        }
        for ((account, device, text), head) in &said {
            // Under another key it may be anybody's, for instance made up by whoever sent it.
            if let Some(h) = head.as_ref().filter(|h| h.key == answer.head.key && !goes_on(h)) {
                self.vault.fault("split", account, &h.log.0, now)?;
            }
            // They may have told something newer in the meantime.
            self.vault.0.execute("DELETE FROM heard WHERE account = ? AND device = ? AND head = ?", params![account, device, text])?;
        }
        self.compared = now;
        let head = serde_json::to_string(&answer.head)?;
        self.vault.0.execute("INSERT INTO ledger(one, head, made) VALUES (1, ?1, ?2) ON CONFLICT(one) DO UPDATE SET head = ?1, made = ?2", params![head, made])?;
        self.device.seen = Some(head);
        // A state from long ago says nothing about today, however often it is shown.
        let at = now.min(made + BEAT);
        let mut done = made <= now + BEAT;
        let n = answer.head.n;

        if let Some(mine) = mine {
            // Another device of theirs may have made the list longer since the app looked.
            let shown = answer.people.get(&me).map(|s| &s.list).filter(|l| l.extends(mine) && l.verify().is_ok());
            let mine = shown.unwrap_or(mine);
            match answer.check_own(mine) {
                Ok(odd) => {
                    for leaf in odd {
                        self.vault.fault("own", &me, &leaf.0, now)?;
                    }
                    self.found(mine, n, at)?;
                }
                Err(_) => done = false,
            }
        }
        if let Some(name) = own_name {
            let since = self.vault.ledger_name(&me)?.filter(|r| r.name == name).map_or(0, |r| r.version);
            match answer.check_own_name(&name, &me, since) {
                Ok((since, odd)) => {
                    for leaf in odd {
                        self.vault.fault("own", &me, &leaf.0, now)?;
                    }
                    self.found_name(&me, &name, since, n, at)?;
                }
                Err(_) => done = false,
            }
        }
        let close = self.close_ones(false)?;
        for (account, (state, version)) in from {
            let must = close.contains(&account);
            let Some(list) = answer.people.get(&account).map(|s| &s.list).filter(|l| l.account == account) else {
                self.unanswered.insert(account, now);
                done &= !must;
                continue;
            };
            self.unanswered.remove(&account);
            // The key of an account never changes. Before anything else, because this device may not
            // even accept the new one.
            if let Some(old) = self.vault.ledger_row(&account)?.filter(|r| r.person != list.person)
                && answer.has_now(list)
            {
                self.vault.fault("swap", &account, &old.person, now)?;
            }
            // Another key than the one they are known by is for the app to ask about.
            if let Err(e) = self.device.learn(list) {
                match e {
                    Trouble::Db(_) => return Err(e.into()),
                    _ => {
                        // Anybody can show a list. It is only an answer if the record has it.
                        done &= !must || answer.has_now(list);
                        continue;
                    }
                }
            }
            match answer.check_friend(list, state, version) {
                Ok(()) => self.found(list, n, at)?,
                Err(Fault::False) => self.vault.fault("person", &account, &list.person, now)?,
                Err(_) => done &= !must,
            }
            if let Some((name, (state, version))) = names.get(&account) {
                match answer.check_name(name, &account, *state, *version) {
                    Ok(version) => self.found_name(&account, name, version, n, at)?,
                    Err(Fault::False) => self.vault.fault("person", &account, &list.person, now)?,
                    Err(Fault::Moved) if self.gone.contains(&account) => {
                        self.vault.0.execute("INSERT OR REPLACE INTO ledger_over VALUES (?, ?, ?)", params![account, n as i64, at])?;
                    }
                    Err(_) => done &= !must,
                }
            }
        }
        Ok(done)
    }

    fn found(&self, list: &DeviceList, state: u64, at: i64) -> Result<()> {
        self.vault.0.execute(
            "INSERT OR REPLACE INTO ledger_people(account, person, version, state, at) VALUES (?, ?, ?, ?, ?)",
            params![list.account, list.person, list.version() as i64, state as i64, at],
        )?;
        Ok(())
    }

    fn found_name(&self, account: &str, name: &str, version: u64, state: u64, at: i64) -> Result<()> {
        self.vault.0.execute(
            "INSERT OR REPLACE INTO ledger_names(account, name, version, state, at) VALUES (?, ?, ?, ?, ?)",
            params![account, name, version as i64, state as i64, at],
        )?;
        Ok(())
    }
}

/// For the log of a bot, which has no screen.
pub fn describe(state: &Value) -> Vec<String> {
    let faults = state["faults"].as_array().into_iter().flatten().filter(|f| f["read"] == false);
    faults.map(|f| format!("{} {}", f["kind"].as_str().unwrap_or_default(), f["account"].as_str().unwrap_or_default())).collect()
}
