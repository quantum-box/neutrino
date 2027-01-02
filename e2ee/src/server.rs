//! The delivery service: puts sealed envelopes in one order and hands them out. Holds no keys.
//! A SQLite file stands in for the network, so that several processes can use it at once.

use crate::{Result, identity::DeviceList};
use openmls::prelude::{ContentType, MlsMessageIn, tls_codec::Deserialize};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{path::Path, time::Duration};

pub struct Server(pub Connection);

#[derive(Debug, PartialEq, Eq)]
pub enum Posted {
    /// Its place in the room's order. Posting the same id again returns the same place.
    Accepted(i64),
    /// The room has moved on. The sender must catch up and seal it again.
    Stale,
    /// The device is not on its owner's current list, or its owner is not in the room.
    Refused,
}

pub struct Envelope {
    pub seq: i64,
    pub id: String,
    pub bytes: Vec<u8>,
    /// When the server got it, in milliseconds. Only for show.
    pub at: i64,
    /// Who brought it and whether it rang, as the server says. For what this device cannot open.
    pub sender: String,
    pub notify: bool,
}

pub struct Outgoing<'a> {
    pub room: &'a str,
    pub id: &'a str,
    pub account: &'a str,
    pub device: &'a [u8],
    pub bytes: &'a [u8],
    /// With a change: everyone who is in the room afterwards.
    pub people: Option<&'a [String]>,
    /// For each device being added: its key, and the welcome for all of them.
    pub welcome: Option<(&'a [Vec<u8>], &'a [u8])>,
    /// With a change: the public facts that go with it. Stored together, so that they never lack.
    pub info: Option<&'a [u8]>,
    /// Whether to ring the phones. Visible to the server.
    pub notify: bool,
    /// The number of a call that begins with this. Visible to the server, as with everything else
    /// that the devices tell each other about the call.
    pub call: Option<&'a str>,
}

/// What a device needs from the delivery service. The tests use the stand-in below; the app speaks
/// to the real one. Nothing it answers is trusted: `Device` checks everything itself.
pub trait Service {
    fn put_list(&mut self, list: &DeviceList) -> Result<bool>;
    fn list(&self, account: &str) -> Result<Option<DeviceList>>;
    fn put_package(&self, account: &str, device: &[u8], bytes: &[u8], expires: i64) -> Result<()>;
    fn take_package(&self, device: &[u8]) -> Result<Option<Vec<u8>>>;
    fn packages_left(&self, device: &[u8], until: i64) -> Result<usize>;
    fn create_room(&mut self, room: &str, account: &str, device: &[u8]) -> Result<bool>;
    fn post(&mut self, o: &Outgoing<'_>) -> Result<Posted>;
    fn after(&self, room: &str, seq: i64) -> Result<Vec<Envelope>>;
    fn welcomes(&self, device: &[u8]) -> Result<Vec<(i64, String, i64, Vec<u8>)>>;
    fn drop_welcome(&self, id: i64) -> Result<()>;
    fn epoch(&self, room: &str) -> Result<Option<i64>>;
    fn put_info(&self, room: &str, account: &str, device: &[u8], epoch: i64, info: &[u8]) -> Result<()>;
    fn info_epoch(&self, room: &str) -> Result<Option<i64>>;
    fn info(&self, room: &str) -> Result<Option<(i64, Vec<u8>)>>;
}

/// The stand-in already has all of these.
impl Service for Server {
    fn put_list(&mut self, list: &DeviceList) -> Result<bool> {
        Server::put_list(self, list)
    }
    fn list(&self, account: &str) -> Result<Option<DeviceList>> {
        Server::list(self, account)
    }
    fn put_package(&self, account: &str, device: &[u8], bytes: &[u8], expires: i64) -> Result<()> {
        Server::put_package(self, account, device, bytes, expires)
    }
    fn take_package(&self, device: &[u8]) -> Result<Option<Vec<u8>>> {
        Server::take_package(self, device)
    }
    fn packages_left(&self, device: &[u8], until: i64) -> Result<usize> {
        Server::packages_left(self, device, until)
    }
    fn create_room(&mut self, room: &str, account: &str, device: &[u8]) -> Result<bool> {
        Server::create_room(self, room, account, device)
    }
    fn post(&mut self, o: &Outgoing<'_>) -> Result<Posted> {
        Server::post(self, o)
    }
    fn after(&self, room: &str, seq: i64) -> Result<Vec<Envelope>> {
        Server::after(self, room, seq)
    }
    fn welcomes(&self, device: &[u8]) -> Result<Vec<(i64, String, i64, Vec<u8>)>> {
        Server::welcomes(self, device)
    }
    fn drop_welcome(&self, id: i64) -> Result<()> {
        Server::drop_welcome(self, id)
    }
    fn epoch(&self, room: &str) -> Result<Option<i64>> {
        Server::epoch(self, room)
    }
    fn put_info(&self, room: &str, account: &str, device: &[u8], epoch: i64, info: &[u8]) -> Result<()> {
        Server::put_info(self, room, account, device, epoch, info)
    }
    fn info_epoch(&self, room: &str) -> Result<Option<i64>> {
        Server::info_epoch(self, room)
    }
    fn info(&self, room: &str) -> Result<Option<(i64, Vec<u8>)>> {
        Server::info(self, room)
    }
}

impl Server {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        c.busy_timeout(Duration::from_secs(20))?;
        c.execute_batch(
            "PRAGMA synchronous = OFF; -- a stand-in; nothing here needs to survive a power cut
             CREATE TABLE IF NOT EXISTS lists(account TEXT PRIMARY KEY, list TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS packages(id INTEGER PRIMARY KEY, account TEXT, device BLOB, bytes BLOB, expires INTEGER);
             CREATE TABLE IF NOT EXISTS rooms(id TEXT PRIMARY KEY, creator TEXT, device BLOB, epoch INTEGER NOT NULL, info BLOB, info_epoch INTEGER);
             CREATE TABLE IF NOT EXISTS people(room TEXT, account TEXT, PRIMARY KEY(room, account));
             CREATE TABLE IF NOT EXISTS log(room TEXT, seq INTEGER, id TEXT, bytes BLOB, notify INTEGER,
                PRIMARY KEY(room, seq), UNIQUE(room, id));
             CREATE TABLE IF NOT EXISTS welcomes(id INTEGER PRIMARY KEY AUTOINCREMENT, device BLOB, room TEXT, seq INTEGER, bytes BLOB);",
        )?;
        Ok(Self(c))
    }

    /// False if this does not continue the list the server has: read that one and decide again.
    pub fn put_list(&mut self, list: &DeviceList) -> Result<bool> {
        list.verify()?;
        let tx = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old: Option<String> = tx.query_row("SELECT list FROM lists WHERE account = ?1", [&list.account], |r| r.get(0)).optional()?;
        if let Some(old) = old
            && !list.extends(&serde_json::from_str(&old)?)
        {
            return Ok(false);
        }
        tx.execute("INSERT OR REPLACE INTO lists VALUES(?1, ?2)", params![list.account, serde_json::to_string(list)?])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn list(&self, account: &str) -> Result<Option<DeviceList>> {
        let s: Option<String> = self.0.query_row("SELECT list FROM lists WHERE account = ?1", [account], |r| r.get(0)).optional()?;
        Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub fn put_package(&self, account: &str, device: &[u8], bytes: &[u8], expires: i64) -> Result<()> {
        self.0.execute("INSERT INTO packages(account, device, bytes, expires) VALUES(?1, ?2, ?3, ?4)", params![account, device, bytes, expires])?;
        Ok(())
    }

    /// Each package is handed out once, and not after it has expired.
    pub fn take_package(&self, device: &[u8]) -> Result<Option<Vec<u8>>> {
        self.0.execute("DELETE FROM packages WHERE device = ?1 AND expires <= ?2", params![device, crate::now()])?;
        Ok(self.0.query_row(
            "DELETE FROM packages WHERE id = (SELECT min(id) FROM packages WHERE device = ?1) RETURNING bytes",
            [device], |r| r.get(0),
        ).optional()?)
    }

    /// How many will still be good at that time.
    pub fn packages_left(&self, device: &[u8], until: i64) -> Result<usize> {
        Ok(self.0.query_row("SELECT count(*) FROM packages WHERE device = ?1 AND expires > ?2", params![device, until], |r| r.get::<_, i64>(0))? as usize)
    }

    fn listed(&self, account: &str, device: &[u8]) -> Result<bool> {
        Ok(self.list(account)?.is_some_and(|l| l.is_active(device)))
    }

    fn allowed(&self, room: &str, account: &str, device: &[u8]) -> Result<bool> {
        let here = self.0.query_row("SELECT 1 FROM people WHERE room = ?1 AND account = ?2", [room, account], |_| Ok(())).optional()?;
        Ok(here.is_some() && self.listed(account, device)?)
    }

    /// False if someone else made it first: whoever came second joins that room. The maker may ask
    /// again after a crash. If the maker's device is gone before it made anything, the name is free.
    /// Once there are keys, the maker's other devices come back into that room instead: two rooms
    /// under one name could be mistaken for each other.
    pub fn create_room(&mut self, room: &str, account: &str, device: &[u8]) -> Result<bool> {
        if !self.listed(account, device)? {
            return Err(crate::Error::Refused);
        }
        let made: Option<(String, Vec<u8>, i64)> = self.0
            .query_row("SELECT creator, device, epoch FROM rooms WHERE id = ?1", [room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if let Some((a, d, epoch)) = &made {
            if d == device {
                return Ok(true);
            }
            if *epoch > 0 || self.listed(a, d)? {
                return Ok(false);
            }
        }
        let tx = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let gone = made.map(|(_, d, _)| d);
        let won = tx.execute(
            "INSERT INTO rooms(id, creator, device, epoch) VALUES(?1, ?2, ?3, 0)
             ON CONFLICT(id) DO UPDATE SET creator = ?2, device = ?3
             WHERE device = ?4 AND epoch = 0 AND info IS NULL AND NOT EXISTS(SELECT 1 FROM log WHERE room = ?1)",
            params![room, account, device, gone],
        )? == 1;
        if won {
            tx.execute("DELETE FROM people WHERE room = ?1", [room])?;
            tx.execute("INSERT INTO people VALUES(?1, ?2)", [room, account])?;
            tx.commit()?;
        }
        Ok(won)
    }

    pub fn post(&mut self, o: &Outgoing<'_>) -> Result<Posted> {
        let message = MlsMessageIn::tls_deserialize_exact(o.bytes)?.try_into_protocol_message()?;
        let (epoch, commit) = (message.epoch().as_u64() as i64, message.content_type() == ContentType::Commit);
        let allowed = self.allowed(o.room, o.account, o.device)?;
        let mut invited = vec![];
        if let (Some(people), Some((devices, _))) = (o.people, o.welcome) {
            for a in people {
                let list = self.list(a)?;
                invited.extend(devices.iter().filter(|d| list.as_ref().is_some_and(|l| l.is_active(d))));
            }
        }
        let tx = self.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done: Option<i64> = tx
            .query_row("SELECT seq FROM log WHERE room = ?1 AND id = ?2", [o.room, o.id], |r| r.get(0))
            .optional()?;
        if let Some(seq) = done {
            return Ok(Posted::Accepted(seq));
        }
        if !allowed {
            return Ok(Posted::Refused);
        }
        // Whoever changes the room is still in it afterwards. Anything else is a mistake.
        if o.people.is_some_and(|p| !commit || !p.iter().any(|a| a == o.account)) {
            return Ok(Posted::Refused);
        }
        let now: i64 = tx.query_row("SELECT epoch FROM rooms WHERE id = ?1", [o.room], |r| r.get(0))?;
        if epoch != now {
            return Ok(Posted::Stale);
        }
        let seq: i64 = tx.query_row("SELECT coalesce(max(seq), 0) + 1 FROM log WHERE room = ?1", [o.room], |r| r.get(0))?;
        tx.execute("INSERT INTO log VALUES(?1, ?2, ?3, ?4, ?5)", params![o.room, seq, o.id, o.bytes, o.notify])?;
        if commit {
            tx.execute("UPDATE rooms SET epoch = epoch + 1 WHERE id = ?1", [o.room])?;
            if let Some(info) = o.info {
                tx.execute("UPDATE rooms SET info = ?2, info_epoch = epoch WHERE id = ?1", params![o.room, info])?;
            }
            if let Some(people) = o.people {
                tx.execute("DELETE FROM people WHERE room = ?1", [o.room])?;
                for a in people {
                    tx.execute("INSERT OR IGNORE INTO people VALUES(?1, ?2)", [o.room, a])?;
                }
            }
            if let Some((_, bytes)) = o.welcome {
                for d in invited {
                    tx.execute("INSERT INTO welcomes(device, room, seq, bytes) VALUES(?1, ?2, ?3, ?4)", params![d, o.room, seq, bytes])?;
                }
            }
        }
        tx.commit()?;
        Ok(Posted::Accepted(seq))
    }

    pub fn after(&self, room: &str, seq: i64) -> Result<Vec<Envelope>> {
        let mut q = self.0.prepare_cached("SELECT seq, id, bytes FROM log WHERE room = ?1 AND seq > ?2 ORDER BY seq LIMIT 500")?;
        let rows = q.query_map(params![room, seq], |r| Ok(Envelope { seq: r.get(0)?, id: r.get(1)?, bytes: r.get(2)?, at: 0, sender: String::new(), notify: false }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn welcomes(&self, device: &[u8]) -> Result<Vec<(i64, String, i64, Vec<u8>)>> {
        let mut q = self.0.prepare_cached("SELECT id, room, seq, bytes FROM welcomes WHERE device = ?1 ORDER BY id")?;
        let rows = q.query_map([device], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn drop_welcome(&self, id: i64) -> Result<()> {
        self.0.execute("DELETE FROM welcomes WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn epoch(&self, room: &str) -> Result<Option<i64>> {
        Ok(self.0.query_row("SELECT epoch FROM rooms WHERE id = ?1", [room], |r| r.get(0)).optional()?)
    }

    /// Public facts about the room's current keys, which an approved device needs to come back in.
    pub fn put_info(&self, room: &str, account: &str, device: &[u8], epoch: i64, info: &[u8]) -> Result<()> {
        if self.allowed(room, account, device)? {
            self.0.execute("UPDATE rooms SET info = ?3, info_epoch = ?2 WHERE id = ?1 AND epoch = ?2", params![room, epoch, info])?;
        }
        Ok(())
    }

    pub fn info_epoch(&self, room: &str) -> Result<Option<i64>> {
        Ok(self.0.query_row("SELECT info_epoch FROM rooms WHERE id = ?1", [room], |r| r.get(0)).optional()?.flatten())
    }

    pub fn info(&self, room: &str) -> Result<Option<(i64, Vec<u8>)>> {
        Ok(self.0.query_row("SELECT epoch, info FROM rooms WHERE id = ?1 AND info_epoch = epoch", [room], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }
}
