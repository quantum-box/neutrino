//! One phone, tablet or computer. Everything it knows is in one SQLite file, and every step is one
//! transaction that starts by locking the file. So the app and its notification extension can
//! share the file, and being killed at any moment loses nothing and never uses a key twice.
//! For the same reason no group is ever kept in memory between steps.

use crate::{
    Error, Result,
    identity::{Badge, DeviceList},
    now,
    server::{Envelope, Outgoing, Posted, Server, Service},
};
use openmls::prelude::{tls_codec::Deserialize, *};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::RustCrypto;
use openmls_sqlite_storage::{Codec, SqliteStorageProvider};
use openmls_traits::OpenMlsProvider;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{os::unix::fs::MetadataExt, collections::{BTreeMap, BTreeSet}, path::Path, time::Duration};

const SUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
const PADDING: usize = 256;
const PACKAGES: usize = 20;
const ATTEMPTS: usize = 50;
const DAY: i64 = 24 * 60 * 60;
/// How long a package at the server can be used. Once inside a room, age no longer matters.
const PACKAGE_LIFE: i64 = 84 * DAY;
/// A device that takes part in a room gets new keys there at least this often.
const RENEWAL: i64 = 30 * DAY;
/// An invitation that cannot be judged yet is looked at this many times at once, then every hour,
/// and thrown away after a week if at least a day's worth of those hourly looks failed too.
const LOOKS: i64 = 20;
const LAST_LOOK: i64 = LOOKS + 24;
const PATIENCE: i64 = 7 * DAY;
/// Marks our own record inside the room's shared state (a number set aside for private use).
const RECORD: u16 = 0xF0A1;

#[derive(Default)]
pub struct Json;

impl Codec for Json {
    type Error = serde_json::Error;
    fn to_vec<T: Serialize>(value: &T) -> std::result::Result<Vec<u8>, Self::Error> {
        serde_json::to_vec(value)
    }
    fn from_slice<T: DeserializeOwned>(slice: &[u8]) -> std::result::Result<T, Self::Error> {
        serde_json::from_slice(slice)
    }
}

struct Provider<'a> {
    crypto: RustCrypto,
    storage: SqliteStorageProvider<Json, &'a Connection>,
}

impl<'a> Provider<'a> {
    fn new(c: &'a Connection) -> Self {
        Self { crypto: RustCrypto::default(), storage: SqliteStorageProvider::new(c) }
    }
}

impl<'a> OpenMlsProvider for Provider<'a> {
    type CryptoProvider = RustCrypto;
    type RandProvider = RustCrypto;
    type StorageProvider = SqliteStorageProvider<Json, &'a Connection>;
    fn storage(&self) -> &Self::StorageProvider {
        &self.storage
    }
    fn crypto(&self) -> &RustCrypto {
        &self.crypto
    }
    fn rand(&self) -> &RustCrypto {
        &self.crypto
    }
}

fn mls<E: std::fmt::Display>(e: E) -> Error {
    Error::Mls(e.to_string())
}

/// Whoever sees that the file is damaged can do something about it, so that must not get lost.
fn from_file(e: &(dyn std::error::Error + 'static)) -> Error {
    let mut cause = Some(e);
    while let Some(c) = cause {
        if let Some(rusqlite::Error::SqliteFailure(code, text)) = c.downcast_ref() {
            return Error::Db(rusqlite::Error::SqliteFailure(*code, text.clone()));
        }
        cause = c.source();
    }
    mls(e)
}

/// What is inside a sealed message.
#[derive(Serialize, serde::Deserialize)]
struct Body {
    id: String,
    /// Counts this device's messages in this room, so that a missing one is noticed.
    n: i64,
    text: String,
    /// One of the words below. Empty for an ordinary message.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    kind: String,
    /// Of a repeated group name: the place of the message it was first said in.
    #[serde(default, skip_serializing_if = "is_zero")]
    of: i64,
    /// How many before this one were taken back, so that nobody looks for them.
    #[serde(default, skip_serializing_if = "is_zero")]
    void: i64,
    /// The newest state of the public record of keys that the sender knows, signed by the server.
    /// If the server shows people different records, they find out this way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seen: Option<String>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Names the group.
pub const TITLE: &str = "title";
/// Says the name again, for devices that came later. Not worth a line in the chat.
pub const TITLE_AGAIN: &str = "title_again";
/// The sender leaves. The others remove them as soon as they hear of it, and before anything else is sealed.
pub const LEAVE: &str = "leave";
/// What others may send. Anything else comes from a newer app and is kept as `unknown`.
/// Photos, stickers, polls and plans mean nothing to this part. See `vault::photos`, `vault::stickers`, `vault::cards` and,
/// for replies, reactions and what was taken back, `vault::replies`.
/// `ask_again` and `again` are how devices ask for what they missed, see `vault::resend`, and the
/// three from `answer` on are about the AI, see `vault::desk`. For calls, see `vault::calls`.
const KINDS: [&str; 22] = ["", "reply", "react", "unsend", TITLE, TITLE_AGAIN, LEAVE, "photo", "sticker", "poll", "plan", "vote", "plan_set", "card_cancel", "card_again", "ask_again", "again", "answer", "task_done", "shown", "call", "call_end"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub seq: i64,
    pub id: String,
    pub from: String,
    pub text: String,
    /// Messages from the same device that the server never delivered before this one.
    pub missing: i64,
}

/// The message is stored in any case, so never send it again. `waiting` says why it has not left yet.
#[derive(Debug)]
pub struct Sent {
    pub id: String,
    pub waiting: Option<Error>,
}

#[derive(Serialize, serde::Deserialize, Clone, Copy, Default, PartialEq, Eq)]
struct Seen {
    /// The newest version of their device list that anyone in the room has acted on. Only grows.
    /// A device removed in that version or before can never enter again, while someone catching up
    /// can still follow what it did earlier.
    version: u64,
    /// Fingerprint of the list up to there. A removed device can still sign a different list of the
    /// same length, so the length alone proves nothing.
    mark: [u8; 32],
    /// Whether they belong to the room. Someone whose only phone broke still does.
    here: bool,
}

/// Part of what all members agree on, for each person who is or was in the room.
type Record = BTreeMap<String, Seen>;

impl Seen {
    fn of(list: &DeviceList) -> Result<Self> {
        Ok(Self { version: list.version(), mark: list.mark(list.version())?, here: true })
    }
}

fn here(r: &Record) -> impl Iterator<Item = &String> {
    r.iter().filter(|(_, s)| s.here).map(|(a, _)| a)
}

fn record(x: &Extensions<GroupContext>) -> Result<Record> {
    match x.unknown(RECORD) {
        Some(UnknownExtension(bytes)) if x.iter().count() == 2 && x.required_capabilities() == Some(&required()) => Ok(serde_json::from_slice(bytes)?),
        _ => Err(Error::NotAllowed("a room without its record")),
    }
}

fn recorded(r: &Record) -> Result<Extensions<GroupContext>> {
    Extensions::from_vec(vec![
        Extension::RequiredCapabilities(required()),
        Extension::Unknown(RECORD, UnknownExtension(serde_json::to_vec(r)?)),
    ])
    .map_err(mls)
}

/// Nobody can be in a room without understanding the record.
fn required() -> RequiredCapabilitiesExtension {
    RequiredCapabilitiesExtension::new(&[ExtensionType::Unknown(RECORD)], &[], &[CredentialType::Basic])
}

fn abilities() -> Capabilities {
    Capabilities::builder().ciphersuites(vec![SUITE]).extensions(vec![ExtensionType::Unknown(RECORD)]).credentials(vec![CredentialType::Basic]).build()
}

/// For a change, the state of the room it applies to.
fn change_epoch(bytes: &[u8]) -> Option<GroupEpoch> {
    let m = MlsMessageIn::tls_deserialize_exact(bytes).ok()?.try_into_protocol_message().ok()?;
    (m.content_type() == ContentType::Commit).then(|| m.epoch())
}

fn went_backwards(old: &Record, new: &Record) -> bool {
    old.iter().any(|(a, v)| new.get(a).is_none_or(|n| n.version < v.version || (n.version == v.version && n.mark != v.mark)))
}

/// They may share a file with the app's own tables.
const TABLES: &str = "
CREATE TABLE me(account TEXT, device TEXT, person BLOB, setup TEXT);
CREATE TABLE lists(account TEXT PRIMARY KEY, list TEXT NOT NULL);
CREATE TABLE friends(account TEXT PRIMARY KEY);
CREATE TABLE confirmed(room TEXT, account TEXT, PRIMARY KEY(room, account));
-- accepted: those confirmed earlier, so that opening the same chat does not ask again.
CREATE TABLE accepted(room TEXT, account TEXT, PRIMARY KEY(room, account));
CREATE TABLE expected(room TEXT PRIMARY KEY, people TEXT);
CREATE TABLE invitations(room TEXT PRIMARY KEY, who TEXT);
CREATE TABLE looks(welcome INTEGER PRIMARY KEY, n INTEGER, first INTEGER, next INTEGER);
-- cursor: the last envelope dealt with, or NULL while coming back.
-- before: the cursor when coming back began. cut_off: a change was refused.
-- epoch, record: the newest state we accepted. They outlive the keys, so that nobody can
-- show us an older or different room when we enter again. renewed: when we last got new keys.
-- turned_away: the server did not let us come back, so stop trying until asked.
-- left: the person left. tell: a device came in that cannot know the group's name.
-- void: messages taken back since the last one that was stored.
CREATE TABLE rooms(id TEXT PRIMARY KEY, cursor INTEGER, sent INTEGER NOT NULL DEFAULT 0, before INTEGER, cut_off INTEGER NOT NULL DEFAULT 0,
epoch INTEGER, record TEXT, renewed INTEGER NOT NULL DEFAULT 0, turned_away INTEGER NOT NULL DEFAULT 0,
left INTEGER NOT NULL DEFAULT 0, tell INTEGER NOT NULL DEFAULT 0, void INTEGER NOT NULL DEFAULT 0);
-- kind: what the sender said it is, or one that only this device writes: people, added, gap, unknown.
-- origin: for names of the group, where it was first said. The highest one counts. at: when the server got it.
CREATE TABLE opened(room TEXT, seq INTEGER, id TEXT, sender TEXT, text TEXT, missing INTEGER, kind TEXT NOT NULL DEFAULT '',
origin INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(room, seq), UNIQUE(room, id));
CREATE TABLE refused(room TEXT, seq INTEGER, why TEXT, PRIMARY KEY(room, seq));
CREATE TABLE counts(room TEXT, device BLOB, n INTEGER, returned INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(room, device));
CREATE TABLE outbox(n INTEGER PRIMARY KEY AUTOINCREMENT, room TEXT, id TEXT UNIQUE, body TEXT, epoch INTEGER, sealed BLOB, held INTEGER NOT NULL DEFAULT 0);
-- people: everyone in the room after an ordinary change. NULL marks a return, which is sent differently.
-- Said that they leave, but are still in the shared state.
CREATE TABLE leaving(room TEXT, account TEXT, PRIMARY KEY(room, account));
CREATE TABLE changes(room TEXT PRIMARY KEY, id TEXT, bytes BLOB, devices TEXT, welcome BLOB, people TEXT, info BLOB);
";

/// Added later, so an existing file may lack them.
const LATER: &str = "
-- The person said no. This device only goes in to say goodbye, and tries until that has arrived.
CREATE TABLE IF NOT EXISTS declined(room TEXT PRIMARY KEY);
-- What `invitations` asks here is only whether this device may come in too. Its owner is listed in the room already.
CREATE TABLE IF NOT EXISTS own(room TEXT PRIMARY KEY);
-- Which places in a room were read, by any device of this person that has told us. Both ends count.
CREATE TABLE IF NOT EXISTS spans(room TEXT, lo INTEGER, hi INTEGER, PRIMARY KEY(room, lo));
-- The person has removed what was said there, up to this place.
CREATE TABLE IF NOT EXISTS erased(room TEXT PRIMARY KEY, upto INTEGER NOT NULL);
-- Nobody of ours saw these people come. Before this place they may not have been there.
CREATE TABLE IF NOT EXISTS came(room TEXT, account TEXT, seq INTEGER NOT NULL, PRIMARY KEY(room, account));
-- `pins`, for the notification extension. No row: not known yet, which is not the same as nobody.
CREATE TABLE IF NOT EXISTS pins(one INTEGER PRIMARY KEY CHECK (one = 1), people TEXT NOT NULL);
-- Which state of the public record of keys somebody has told us of, until that was compared.
CREATE TABLE IF NOT EXISTS heard(account TEXT, device BLOB, head TEXT NOT NULL, PRIMARY KEY(account, device));
";

/// What goes out: its id, the bytes, whether it rings, and the number of the call that begins with it.
type Sealed = (String, Vec<u8>, bool, Option<String>);
/// The kinds that count as unread and make a phone ring: a message, a reply, a photo, a sticker, a call, a new poll and a new plan.
const RINGS: [&str; 7] = ["", "reply", "photo", "sticker", "call", "poll", "plan"];

/// Called at named points. True stands for being killed there.
pub type Hook = Box<dyn FnMut(&str) -> bool + Send>;

pub struct Device<S = Server> {
    db: Connection,
    pub server: S,
    pub account: String,
    pub key: Vec<u8>,
    /// The keys the app knows people by, some of them compared in person. A list with another one is refused.
    pub pins: std::collections::HashMap<String, Vec<u8>>,
    /// Whose key in `pins` the person has compared. The others came from the server at first.
    pub sure: BTreeSet<String>,
    /// The people that messages may be sealed for, each with the key that was found in the public
    /// record. None if nobody checks that. A bot is let through: its number follows from its key.
    pub gate: Option<BTreeMap<String, Vec<u8>>>,
    /// Told to the others with every message: see `Body::seen`.
    pub seen: Option<String>,
    /// Rooms that the last `sync` could not read to their end.
    pub behind: BTreeSet<String>,
    /// Ids of messages that waited too long. Neither they nor anything after them in their room goes
    /// out until they were taken back.
    pub too_old: BTreeSet<String>,
    /// The server said that it has them, but they have not come back with the room yet.
    accepted: BTreeSet<String>,
    /// Whose list was just fetched for the step that is being repeated.
    fetched: std::cell::RefCell<BTreeSet<String>>,
    /// Plays an attacker's modified app in tests. Does not exist in release builds.
    #[cfg(debug_assertions)]
    pub modified: bool,
    /// Tests only: seconds that packages stay good.
    #[cfg(debug_assertions)]
    pub package_life: Option<i64>,
    #[cfg(debug_assertions)]
    pub hook: std::cell::RefCell<Option<Hook>>,
}

pub fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("the system generator works");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .padding_size(PADDING)
        .use_ratchet_tree_extension(true)
        .build()
}

fn group_id(room: &str) -> GroupId {
    GroupId::from_slice(room.as_bytes())
}

fn load(p: &Provider<'_>, room: &str) -> Result<MlsGroup> {
    MlsGroup::load(p.storage(), &group_id(room))?.ok_or(Error::NotInRoom)
}

fn names(group: &MlsGroup) -> Result<Vec<(String, Vec<u8>)>> {
    group.members().map(|m| Ok((badge(&m.credential)?.account, m.signature_key))).collect()
}

fn badge(c: &Credential) -> Result<Badge> {
    Ok(serde_json::from_slice(c.serialized_content())?)
}

impl<S: Service> Device<S> {
    /// A person's first device, and the person's own key. The key belongs in the recovery package
    /// (step 6), not on the device: whoever holds it can approve devices. It stays on the device only
    /// until `finish_setup`. If anything stops the setup, simply call this again.
    pub fn first(path: &Path, server: S, account: &str) -> Result<(Self, SignatureKeyPair)> {
        if !path.exists() {
            let person = SignatureKeyPair::new(SUITE.signature_algorithm()).map_err(|_| Error::Crypto)?;
            Self::make(path, account, person.public(), Some(&person))?;
        }
        let mut d = Self::open(path, server)?;
        let Some(person) = d.setup_key()? else { return Err(Error::NotAllowed("this device is already set up")) };
        let key = d.key.clone();
        d.approve(&person, &key)?;
        d.restock()?;
        Ok((d, person))
    }

    /// Sets up a device for `account`, whose public key is `person`. Approving it is separate.
    pub fn create(path: &Path, server: S, account: &str, person: &[u8]) -> Result<Self> {
        if !Self::make(path, account, person, None)? {
            return Err(Error::NotAllowed("this file already holds a device"));
        }
        Self::open(path, server)
    }

    /// Prepares the file under another name first, so that it is complete or does not exist.
    /// False if there already is one.
    fn make(path: &Path, account: &str, person: &[u8], setup: Option<&SignatureKeyPair>) -> Result<bool> {
        let mut draft = path.as_os_str().to_owned();
        draft.push(format!(".{}", new_id()));
        let mut db = Self::prepare(Connection::open(Path::new(&draft))?)?;
        SqliteStorageProvider::<Json, &mut Connection>::new(&mut db).run_migrations().map_err(mls)?;
        db.execute_batch(TABLES)?;
        db.execute_batch(LATER)?;
        let device = SignatureKeyPair::new(SUITE.signature_algorithm()).map_err(|_| Error::Crypto)?;
        let setup = setup.map(serde_json::to_string).transpose()?;
        db.execute("INSERT INTO me VALUES(?1, ?2, ?3, ?4)", params![account, serde_json::to_string(&device)?, person, setup])?;
        drop(db);
        let made = std::fs::hard_link(&draft, path);
        let _ = std::fs::remove_file(&draft); // If this fails, `open` does it.
        match made {
            Ok(()) => Ok(true),
            Err(_) if path.exists() => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Whatever an interrupted setup left behind holds keys, and may even be a second name of this file.
    /// Another process may be setting up right now, so other drafts are left alone while they are new.
    fn remove_drafts(path: &Path) -> Result<()> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return Ok(()) };
        for f in std::fs::read_dir(if folder.as_os_str().is_empty() { Path::new(".") } else { folder })? {
            let f = f?;
            let other = f.file_name();
            let Some(rest) = other.to_str().and_then(|o| o.strip_prefix(name)?.strip_prefix('.')) else { continue };
            if rest.len() < 32 || !rest.bytes().take(32).all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let Ok(facts) = f.metadata() else { continue }; // Gone in the meantime.
            let old = facts.modified()?.elapsed().is_ok_and(|age| age > Duration::from_secs(3600));
            if old || facts.ino() == std::fs::metadata(path)?.ino() {
                let _ = std::fs::remove_file(f.path());
            }
        }
        Ok(())
    }

    fn setup_key(&self) -> Result<Option<SignatureKeyPair>> {
        let s: Option<String> = self.db.query_row("SELECT setup FROM me", [], |r| r.get(0))?;
        Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub fn is_set_up(&self) -> Result<bool> {
        Ok(self.setup_key()?.is_none())
    }

    /// Call once the owner's key is safely in the recovery package. This device then forgets it.
    pub fn finish_setup(&mut self) -> Result<()> {
        self.db.execute("UPDATE me SET setup = NULL", [])?;
        Ok(())
    }

    pub fn open(path: &Path, server: S) -> Result<Self> {
        // The notification extension may run before the app was ever set up. It must not leave an
        // empty file behind, which would look like a device.
        let db = Self::prepare(Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?)?;
        let (account, device): (String, String) = db.query_row("SELECT account, device FROM me", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let device: SignatureKeyPair = serde_json::from_str(&device)?;
        Self::remove_drafts(path)?;
        Ok(Self::around(db, server, account, &device))
    }

    fn around(db: Connection, server: S, account: String, device: &SignatureKeyPair) -> Self {
        Self {
            db, server, account, key: device.to_public_vec(), pins: Default::default(), sure: Default::default(), gate: None, seen: None, behind: Default::default(), too_old: Default::default(), accepted: Default::default(), fetched: Default::default(),
            #[cfg(debug_assertions)] modified: false,
            #[cfg(debug_assertions)] package_life: None,
            #[cfg(debug_assertions)] hook: std::cell::RefCell::new(None),
        }
    }

    /// For a second program next to the app, on a file that the app has prepared and that is not an
    /// old copy. It writes nothing here. None if the app has not said yet by which keys it knows people.
    /// Only `follow` is meant to be used on it, with a `remote::GetOnly`.
    pub fn beside(db: Connection, server: S) -> Result<Option<Self>> {
        if !db.table_exists(None, "pins")? {
            return Ok(None);
        }
        let Some(pins) = db.query_row("SELECT people FROM pins", [], |r| r.get::<_, String>(0)).optional()? else { return Ok(None) };
        let pins: BTreeMap<String, String> = serde_json::from_str(&pins)?;
        let (account, device): (String, String) = db.query_row("SELECT account, device FROM me", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut d = Self::around(db, server, account, &serde_json::from_str(&device)?);
        for (who, key) in pins {
            d.pins.insert(who, keys::hex::decode(&key).ok_or(Error::Crypto)?);
        }
        Ok(Some(d))
    }

    /// Saves `pins` for whoever works beside this program, so that both judge people alike.
    pub fn keep_pins(&self) -> Result<()> {
        let pins: BTreeMap<&String, String> = self.pins.iter().map(|(a, k)| (a, keys::hex::encode(k))).collect();
        self.db.execute("INSERT INTO pins VALUES(1, ?1) ON CONFLICT DO UPDATE SET people = ?1 WHERE people <> ?1", [serde_json::to_string(&pins)?])?;
        Ok(())
    }

    /// Uses a file that is already open, and prepares it if needed. The keys come from outside.
    /// `fresh` is false if this may be an older copy of the file. Its keys must not be used again:
    /// others could read two messages sealed alike. The same goes for keys of another device.
    pub fn over(mut db: Connection, server: S, account: &str, person: &[u8], device: &SignatureKeyPair, fresh: bool) -> Result<Self> {
        SqliteStorageProvider::<Json, &mut Connection>::new(&mut db).run_migrations().map_err(|e| from_file(&e))?;
        let d = Self::around(db, server, account.into(), device);
        d.writing(|| {
            Self::tables(&d.db)?;
            if !d.db.query_row("SELECT EXISTS(SELECT 1 FROM me)", [], |r| r.get(0))? {
                d.db.execute("INSERT INTO me VALUES(?1, ?2, ?3, NULL)", params![account, serde_json::to_string(device)?, person])?;
                return Ok(());
            }
            let (owner, before): (String, String) = d.db.query_row("SELECT account, device FROM me", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if owner != account {
                return Err(Error::NotAllowed("this file belongs to someone else"));
            }
            if !fresh || serde_json::from_str::<SignatureKeyPair>(&before)?.public() != device.public() {
                d.leave_keys_behind()?;
            }
            d.db.execute("UPDATE me SET device = ?1, person = ?2", params![serde_json::to_string(device)?, person])?;
            Ok(())
        })?;
        Ok(d)
    }

    /// The tables in a shared file, if they are not there yet.
    pub fn tables(db: &Connection) -> Result<()> {
        if !db.table_exists(None, "me")? {
            db.execute_batch(TABLES)?;
        }
        // For a while, on test devices only, this had no `device`. What it holds is only a queue.
        if db.table_exists(None, "heard")? && !db.column_exists(None, "heard", "device")? {
            db.execute_batch("DROP TABLE heard")?;
        }
        db.execute_batch(LATER)?;
        Ok(())
    }

    /// Forgets the keys of all rooms, but not what is known about them. `sync` enters them anew.
    fn leave_keys_behind(&self) -> Result<()> {
        let p = Provider::new(&self.db);
        for room in self.room_ids("1")? {
            self.hold(&room)?;
            if let Some(mut group) = MlsGroup::load(p.storage(), &group_id(&room))? {
                group.delete(p.storage()).map_err(mls)?;
            }
        }
        self.db.execute("DELETE FROM changes", [])?;
        self.db.execute("UPDATE rooms SET before = coalesce(cursor, before), cursor = NULL, cut_off = 0", [])?;
        Ok(())
    }

    /// Lets a test act at this point, or stop here as if killed. Does nothing in release builds.
    fn at(&self, _point: &str) -> Result<()> {
        #[cfg(debug_assertions)]
        {
            let hook = self.hook.borrow_mut().take();
            if let Some(mut h) = hook {
                let stop = h(_point);
                *self.hook.borrow_mut() = Some(h);
                if stop {
                    return Err(Error::Stopped);
                }
            }
        }
        Ok(())
    }

    fn prepare(db: Connection) -> Result<Connection> {
        db.busy_timeout(Duration::from_secs(20))?;
        // Old keys must not survive in free pages.
        db.execute_batch("PRAGMA secure_delete = ON; PRAGMA synchronous = FULL;")?;
        // Survives a power cut too, but is slow. The tests kill programs, not the computer.
        db.pragma_update(None, "fullfsync", !cfg!(debug_assertions))?;
        Ok(db)
    }

    /// Locks the file for one step. Everything in `f` is saved together or not at all.
    fn writing<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        self.finish(f())
    }

    /// The same for a step that may need somebody's newest device list. The app writes to the same
    /// file, so it must not have to wait for the server: the step is undone, and repeated with the list.
    fn writing_with_lists<T>(&self, f: impl Fn() -> Result<T>) -> Result<T> {
        self.fetched.borrow_mut().clear();
        loop {
            match self.writing(&f) {
                Err(Error::NeedList(account, version, mark)) => self.fetch_for_step(&account, version, mark)?,
                done => return done,
            }
        }
    }

    fn fetch_for_step(&self, account: &str, version: u64, mark: [u8; 32]) -> Result<()> {
        self.fetch(account, &Seen { version, mark, here: true })?;
        self.fetched.borrow_mut().insert(account.into());
        Ok(())
    }

    /// Reads of one moment. A group is stored in many pieces, which the other process may change.
    fn reading<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.db.execute_batch("BEGIN")?;
        self.finish(f())
    }

    fn finish<T>(&self, done: Result<T>) -> Result<T> {
        let done = done.and_then(|v| Ok(self.db.execute_batch("COMMIT").map(|()| v)?));
        if done.is_err() && !self.db.is_autocommit() {
            self.db.execute_batch("ROLLBACK")?;
        }
        done
    }

    fn signer(&self) -> Result<SignatureKeyPair> {
        Ok(serde_json::from_str(&self.db.query_row("SELECT device FROM me", [], |r| r.get::<_, String>(0))?)?)
    }

    /// The owner's public key.
    pub fn person(&self) -> Result<Vec<u8>> {
        Ok(self.db.query_row("SELECT person FROM me", [], |r| r.get(0))?)
    }

    fn credential(&self) -> Result<CredentialWithKey> {
        let badge = Badge { account: self.account.clone(), person: self.person()? };
        Ok(CredentialWithKey { credential: BasicCredential::new(serde_json::to_vec(&badge)?).into(), signature_key: self.key.clone().into() })
    }

    // ---- people and their devices ----

    /// Approves another device of the same owner, or removes one, in this device's name.
    pub fn set_listed(&mut self, device: &[u8], listed: bool) -> Result<()> {
        let key = self.signer()?;
        self.edit_list(&key, device, listed)
    }

    /// Approves a device with the owner's own key, when there is no other device to do it.
    pub fn approve(&mut self, person: &SignatureKeyPair, device: &[u8]) -> Result<()> {
        self.edit_list(person, device, true)
    }

    fn edit_list(&mut self, key: &SignatureKeyPair, device: &[u8], listed: bool) -> Result<()> {
        for _ in 0..ATTEMPTS {
            let list = match self.refresh(&self.account.clone()) {
                Err(Error::NoList(_)) => DeviceList::new(&self.account, &self.person()?),
                l => l?,
            };
            if list.is_active(device) == listed {
                return Ok(());
            }
            if listed && list.knows(device) {
                return Err(Error::NotAllowed("a removed device needs new keys"));
            }
            let list = list.with(key, device, !listed)?;
            // Published first. After a crash the server's list is simply read again.
            if self.server.put_list(&list)? {
                return match self.accept_list(&list) {
                    Err(Error::OldList(_)) => Ok(()), // The other process has already stored a newer one.
                    done => done,
                };
            }
        }
        Err(Error::Busy)
    }

    /// The newest device list seen of someone.
    pub fn known_list(&self, account: &str) -> Result<Option<DeviceList>> {
        self.stored_list(account)
    }

    /// Everyone whose key matters here, this person included.
    pub fn known_people(&self) -> Result<BTreeSet<String>> {
        let mut q = self.db.prepare("SELECT account FROM lists")?;
        let mut all = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<BTreeSet<String>>>()?;
        all.extend(self.pins.keys().cloned());
        Ok(all)
    }

    /// Takes a list that came another way. Refused like any other if it does not fit what is known.
    pub fn learn(&self, list: &DeviceList) -> Result<()> {
        self.accept_list(list)
    }

    fn stored_list(&self, account: &str) -> Result<Option<DeviceList>> {
        let s: Option<String> = self.db.query_row("SELECT list FROM lists WHERE account = ?1", [account], |r| r.get(0)).optional()?;
        Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    /// Remembers the first key seen for a person. After that a list may only grow.
    fn accept_list(&self, list: &DeviceList) -> Result<()> {
        loop {
            self.is_pinned(list)?;
            let known = self.stored_list(&list.account)?;
            if known.as_ref() == Some(list) {
                return Ok(());
            }
            list.verify()?;
            // Our own owner's key is known from the start, not learned from the server.
            if list.account == self.account && list.person != self.person()? {
                return Err(Error::KeyChanged(list.account.clone()));
            }
            if let Some(k) = known.as_ref().filter(|_| !self.is_modified()) {
                if k.person != list.person {
                    // Unless the app has learned meanwhile that this is the right key, and the one
                    // that the server gave first was not. Rooms that rest on that one stay closed.
                    if self.pins.get(&list.account) != Some(&list.person) {
                        return Err(Error::KeyChanged(list.account.clone()));
                    }
                } else if k.extends(list) {
                    return Err(Error::OldList(list.account.clone()));
                } else if !list.extends(k) {
                    return Err(Error::SplitList(list.account.clone()));
                }
            }
            let old = known.map(|k| serde_json::to_string(&k)).transpose()?;
            let stored = self.db.execute(
                "INSERT INTO lists VALUES(?1, ?2) ON CONFLICT(account) DO UPDATE SET list = ?2 WHERE list = ?3",
                params![list.account, serde_json::to_string(list)?, old],
            )?;
            if stored == 1 {
                return Ok(());
            }
            // The other process stored one in the meantime. Compare with that.
        }
    }

    fn refresh(&self, account: &str) -> Result<DeviceList> {
        self.fetch(account, &Seen::default())
    }

    /// The server's list, which must contain exactly what the room has already acted on. A different
    /// one is not even stored, so that the right one is still accepted later.
    fn fetch(&self, account: &str, seen: &Seen) -> Result<DeviceList> {
        if !self.db.is_autocommit() {
            // Anyone can write a name into a room. One that nobody can have is no reason to wait.
            if account.is_empty() || !account.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                return Err(Error::NotAllowed("a name that cannot be asked for"));
            }
            if !self.fetched.borrow().contains(account) {
                return Err(Error::NeedList(account.into(), seen.version, seen.mark));
            }
            let list = self.stored_list(account)?.ok_or_else(|| Error::NoList(account.into()))?;
            if list.version() < seen.version && !self.is_modified() {
                return Err(Error::OldList(account.into()));
            }
            return self.agrees(&list, seen).map(|()| list);
        }
        loop {
            let before = self.stored_list(account)?;
            let list = self.server.list(account)?.ok_or_else(|| Error::NoList(account.into()))?;
            self.at("list fetched")?;
            if list.account != account {
                return Err(Error::BadList);
            }
            // A changed key is worse news than a different list, and `accept_list` reports it.
            let is_theirs = before.as_ref().is_none_or(|k| k.person == list.person) || self.pins.get(account) == Some(&list.person);
            if list.version() >= seen.version && is_theirs {
                self.agrees(&list, seen)?;
            }
            match self.accept_list(&list) {
                // The other process stored a newer one while we were asking: no fault of the server.
                Err(Error::OldList(_)) if self.stored_list(account)? != before => {}
                done => done?,
            }
            if list.version() < seen.version && !self.is_modified() {
                return Err(Error::OldList(account.into()));
            }
            self.agrees(&list, seen)?;
            return Ok(list);
        }
    }

    /// The same for the stored list, asking the server only if that one is too old, or under a key
    /// that has turned out to be false.
    fn list_for(&self, account: &str, seen: &Seen) -> Result<DeviceList> {
        match self.stored_list(account)?.filter(|l| l.version() >= seen.version && self.is_pinned(l).is_ok()) {
            Some(l) => self.agrees(&l, seen).map(|()| l),
            None => self.fetch(account, seen),
        }
    }

    fn is_pinned(&self, list: &DeviceList) -> Result<()> {
        match self.pins.get(&list.account) {
            Some(pin) if *pin != list.person => Err(Error::KeyChanged(list.account.clone())),
            _ => Ok(()),
        }
    }

    /// Whether a device came in under a key that is known to be false. What the app knows comes first:
    /// the stored list may still be the false one.
    fn is_false(&self, b: &Badge) -> Result<bool> {
        if self.is_modified() {
            return Ok(false);
        }
        match self.pins.get(&b.account) {
            Some(pin) => Ok(*pin != b.person),
            None => Ok(self.stored_list(&b.account)?.is_some_and(|l| l.person != b.person)),
        }
    }

    /// Whether everyone in the room is who the app knows them as.
    pub fn check_people(&self, room: &str) -> Result<()> {
        let here = self.people(room)?;
        for a in &here {
            if let Some(list) = self.stored_list(a)? {
                self.is_pinned(&list)?;
            }
        }
        // A device of theirs may have come in under a key that has turned out to be false.
        let devices = self.reading(|| {
            let p = Provider::new(&self.db);
            let Some(group) = MlsGroup::load(p.storage(), &group_id(room))? else { return Ok(vec![]) };
            group.members().map(|m| Ok(badge(&m.credential)?)).collect::<Result<Vec<_>>>()
        })?;
        // One whose person is not here goes out before anything is sent: see `change`.
        for b in devices {
            if here.contains(&b.account) && self.is_false(&b)? {
                return Err(Error::KeyChanged(b.account));
            }
        }
        Ok(())
    }

    /// Whether a list that is long enough starts with what the room has acted on.
    fn agrees(&self, list: &DeviceList, seen: &Seen) -> Result<()> {
        self.is_pinned(list)?;
        if self.is_modified() || seen.version == 0 || list.mark(seen.version)? == seen.mark {
            return Ok(());
        }
        Err(Error::SplitList(list.account.clone()))
    }

    /// The list on which this device appears, asking the server only if it is not known yet.
    fn standing(&self, badge: &Badge, device: &[u8]) -> Result<DeviceList> {
        let list = match self.stored_list(&badge.account)? {
            Some(l) if l.knows(device) => l,
            _ => self.refresh(&badge.account)?,
        };
        self.is_pinned(&list)?;
        if list.person != badge.person {
            return Err(Error::KeyChanged(badge.account.clone()));
        }
        if list.knows(device) { Ok(list) } else { Err(Error::Unapproved) }
    }

    /// Whether this device's own checks are switched off.
    fn is_modified(&self) -> bool {
        #[cfg(debug_assertions)]
        return self.modified;
        #[cfg(not(debug_assertions))]
        false
    }

    fn may_be_here(&self, badge: &Badge, device: &[u8], record: &Record) -> Result<()> {
        if self.is_modified() {
            return Ok(());
        }
        // Before anything is looked up, so that a stranger's invented name cannot hold up the room.
        let seen = record.get(&badge.account).filter(|s| s.here).ok_or(Error::NotAllowed("a stranger"))?;
        let list = self.standing(badge, device)?;
        if list.version() >= seen.version {
            self.agrees(&list, seen)?;
        }
        match list.removed_at(device) {
            Some(at) if at <= seen.version => Err(Error::NotAllowed("a removed device tried to return")),
            _ => Ok(()),
        }
    }

    /// Makes someone a friend on this device. Only friends can bring this device into a room.
    pub fn befriend(&mut self, account: &str) -> Result<()> {
        self.refresh(account)?;
        self.db.execute("INSERT OR IGNORE INTO friends VALUES(?1)", [account])?;
        Ok(())
    }

    /// The person has looked at the names and says that these people belong in this room.
    /// Counts for the next time this device enters it, and not after that.
    pub fn confirm(&mut self, room: &str, accounts: &[&str]) -> Result<()> {
        for a in accounts {
            self.db.execute("INSERT OR IGNORE INTO confirmed VALUES(?1, ?2)", [room, a])?;
        }
        Ok(())
    }

    /// Invitations from people this device does not know: the room and who sent it.
    pub fn invitations(&self) -> Result<Vec<(String, String)>> {
        let mut q = self.db.prepare("SELECT room, who FROM invitations ORDER BY room")?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The person does not want to be in this room.
    pub fn decline(&mut self, room: &str) -> Result<()> {
        for (id, r, ..) in self.server.welcomes(&self.key)? {
            if r == room {
                self.drop_welcome(id)?;
            }
        }
        // A yes that was said before does not count for another invitation later.
        for table in ["invitations", "own", "confirmed", "accepted"] {
            self.db.execute(&format!("DELETE FROM {table} WHERE room = ?1"), [room])?;
        }
        Ok(())
    }

    fn drop_welcome(&self, id: i64) -> Result<()> {
        self.server.drop_welcome(id)?;
        self.db.execute("DELETE FROM looks WHERE welcome = ?1", [id])?;
        Ok(())
    }

    fn package_life(&self) -> i64 {
        #[cfg(debug_assertions)]
        return self.package_life.unwrap_or(PACKAGE_LIFE);
        #[cfg(not(debug_assertions))]
        PACKAGE_LIFE
    }

    fn packages_left(&self) -> Result<usize> {
        // Those that expire soon do not count.
        self.server.packages_left(&self.key, now() + self.package_life() / 6)
    }

    /// Keeps enough one-time packages at the server for others to add this device while it is offline.
    pub fn restock(&mut self) -> Result<()> {
        let credential = self.credential()?;
        for _ in self.packages_left()?..PACKAGES {
            let bundle = self.writing(|| {
                KeyPackage::builder()
                    .key_package_lifetime(Lifetime::new(self.package_life() as u64))
                    .leaf_node_capabilities(abilities())
                    .build(SUITE, &Provider::new(&self.db), &self.signer()?, credential.clone())
                    .map_err(mls)
            })?;
            let bytes = MlsMessageOut::from(bundle.key_package().clone()).to_bytes().map_err(mls)?;
            self.server.put_package(&self.account, &self.key, &bytes, now() + self.package_life())?;
        }
        Ok(())
    }

    // ---- receiving ----

    /// Fetches and opens everything new, and finishes what was interrupted. The notification extension
    /// may do less: see `follow`.
    /// Trouble in one place does not hold up the rest. One problem is returned at the end: a failure
    /// of the server if there was any, because trying again soon helps then. Otherwise the first.
    pub fn sync(&mut self) -> Result<()> {
        let mut problem = Ok(());
        let mut note = |r: Result<()>| {
            if problem.is_ok() || (matches!(r, Err(Error::Server(..))) && !matches!(problem, Err(Error::Server(..)))) {
                problem = r;
            }
        };
        self.behind.clear();
        // Being removed while coming back is as quiet as any other removal.
        let quiet = |r: Result<()>| if matches!(r, Err(Error::Refused)) { Ok(()) } else { r };
        // One that another device of ours has left is not entered again, even if the others have not
        // heard of that yet. `left` is cleared as soon as coming back begins.
        for room in self.room_ids("cursor IS NULL AND NOT turned_away AND NOT left")? {
            // The server may already have accepted an interrupted return.
            note(quiet(self.resume_return(&room).map(|_| ())));
        }
        for room in self.room_ids("cursor IS NOT NULL AND NOT left")? {
            match self.sync_room(&room) {
                // Unknown to the server: this person was removed, and nothing more is for them.
                Err(Error::Server(404, _)) => {}
                r => {
                    if r.is_err() {
                        self.behind.insert(room);
                    }
                    note(r);
                }
            }
        }
        // An invitation opens more than coming back does, so it goes first.
        note(self.accept_welcomes(None).1);
        for room in self.room_ids("cursor IS NULL AND NOT turned_away AND NOT left")? {
            let r = quiet(self.come_back_or_ask(&room));
            if self.behind_there(&room) {
                self.behind.insert(room);
            }
            note(r);
        }
        if self.packages_left()? < PACKAGES / 2 {
            note(self.restock());
        }
        problem
    }

    fn behind_there(&self, room: &str) -> bool {
        matches!(self.place(room), Ok(Some((None, _))))
    }

    /// Whether the question about a room is only if this device may come in too.
    pub fn is_own(&self, room: &str) -> Result<bool> {
        Ok(self.db.query_row("SELECT EXISTS(SELECT 1 FROM own WHERE room = ?1)", [room], |r| r.get(0))?)
    }

    /// Lets this device into a room of its owner. If the person has to say something first, it is
    /// listed with the invitations.
    pub fn come_back_or_ask(&mut self, room: &str) -> Result<()> {
        match self.come_back(room) {
            Err(Error::Unconfirmed(who)) => {
                self.db.execute("INSERT OR REPLACE INTO invitations VALUES(?1, ?2)", params![room, who.join(", ")])?;
                Ok(())
            }
            r => r,
        }
    }

    pub fn knows(&self, room: &str) -> Result<bool> {
        Ok(self.place(room)?.is_some())
    }

    /// Uses the invitations that are waiting, in one room or all. True if one let us in.
    /// Asked about one room, it also reports that the person has to confirm something first.
    fn accept_welcomes(&mut self, only: Option<&str>) -> (bool, Result<()>) {
        let (mut joined, mut problem) = (false, Ok(()));
        let done = (|| {
            for (id, room, seq, bytes) in self.server.welcomes(&self.key)? {
                if only.is_some_and(|o| o != room) {
                    continue;
                }
                let next: Option<i64> = self.db.query_row("SELECT next FROM looks WHERE welcome = ?1", [id], |r| r.get(0)).optional()?;
                if only.is_none() && next.is_some_and(|n| n > now()) {
                    continue;
                }
                match self.join(&room, seq, &bytes) {
                    Ok(entered) => {
                        self.drop_welcome(id)?;
                        joined |= entered;
                        if entered && let Err(e) = self.sync_room(&room) && problem.is_ok() {
                            problem = Err(e);
                        }
                    }
                    // Stays at the server until the person decides.
                    Err(Error::Unconfirmed(who)) => {
                        self.db.execute("INSERT OR REPLACE INTO invitations VALUES(?1, ?2)", params![room, who.join(", ")])?;
                        // If the question was about this device only, it still is, whoever invites it now.
                        self.db.execute("DELETE FROM looks WHERE welcome = ?1", [id])?; // It could be judged.
                        if only.is_some() && problem.is_ok() {
                            problem = Err(Error::Unconfirmed(who));
                        }
                    }
                    Err(e @ (Error::Db(_) | Error::Stopped | Error::Server(..))) => return Err(e),
                    Err(e) => {
                        // Anyone can write a friend's name on an invitation, so a wrong one is no alarm.
                        // But the server may only be late with a device list, so look again for a while.
                        let (n, first): (i64, i64) = self.db.query_row(
                            "INSERT INTO looks VALUES(?1, 1, ?2, 0) ON CONFLICT DO UPDATE SET n = n + 1, next = iif(n + 1 >= ?3, ?2 + 3600, 0) RETURNING n, first",
                            params![id, now(), LOOKS], |r| Ok((r.get(0)?, r.get(1)?)),
                        )?;
                        if !e.may_pass() || (n >= LAST_LOOK && now() - first >= PATIENCE) {
                            // If another invitation to this room is waiting, the next look shows it again.
                            self.db.execute("DELETE FROM invitations WHERE room = ?1", [&room])?;
                            self.refuse(&room, seq, &e.to_string())?;
                            self.drop_welcome(id)?;
                        }
                    }
                }
            }
            Ok(())
        })();
        (joined, done.and(problem))
    }

    pub fn rooms(&self) -> Result<Vec<String>> {
        self.room_ids("cursor IS NOT NULL")
    }

    fn room_ids(&self, which: &str) -> Result<Vec<String>> {
        let mut q = self.db.prepare(&format!("SELECT id FROM rooms WHERE {which} ORDER BY id"))?;
        Ok(q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The last envelope dealt with, and whether the room can no longer be followed.
    fn place(&self, room: &str) -> Result<Option<(Option<i64>, bool)>> {
        Ok(self.db.query_row("SELECT cursor, cut_off FROM rooms WHERE id = ?1", [room], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// Reads a room to its end.
    pub fn read(&mut self, room: &str) -> Result<()> {
        self.sync_room(room)?;
        self.behind.remove(room);
        Ok(())
    }

    /// Only reads a room, up to this place or as long as `more` says so. False once this device is
    /// not in it any more. Opening a message uses its key up, so both are saved together, but nothing
    /// is sent or joined. What else follows from it is left for `sync`.
    pub fn follow(&self, room: &str, until: i64, more: impl Fn() -> bool) -> Result<bool> {
        loop {
            let Some((Some(cursor), cut_off)) = self.place(room)? else { return Err(Error::NotInRoom) };
            if cut_off {
                return Err(Error::CutOff);
            }
            // What comes after our removal is not for us. An invitation continues from there.
            if !self.is_active(room)? {
                return Ok(false);
            }
            if cursor >= until || !more() {
                return Ok(true);
            }
            let batch = self.server.after(room, cursor)?;
            if batch.is_empty() {
                return Ok(true);
            }
            // Saving is the slow part, so save several envelopes at a time. Not all of them: the
            // notification extension has little time, and must keep what it has already opened.
            for part in batch.chunks(50) {
                if !self.receive(room, part)? || !more() || part.last().is_some_and(|e| e.seq >= until) {
                    break;
                }
            }
        }
    }

    fn sync_room(&mut self, room: &str) -> Result<()> {
        if !self.follow(room, i64::MAX, || true)? {
            return Ok(());
        }
        // Whoever notices that the server lacks the current public facts supplies them.
        let have = self.server.info_epoch(room)?;
        let info = self.reading(|| {
            let p = Provider::new(&self.db);
            let group = load(&p, room)?;
            let epoch = group.epoch().as_u64() as i64;
            if !group.is_active() || have == Some(epoch) {
                return Ok(None);
            }
            let info = group.export_group_info(p.crypto(), &self.signer()?, true).map_err(mls)?;
            Ok(Some((epoch, info.to_bytes().map_err(mls)?)))
        })?;
        if let Some((epoch, info)) = info {
            self.server.put_info(room, &self.account, &self.key, epoch, &info)?;
        }
        Ok(())
    }

    /// Opens envelopes and saves them together. If one has to wait, those before it are kept.
    /// False if nothing further in this room can be read.
    fn receive(&self, room: &str, envelopes: &[Envelope]) -> Result<bool> {
        self.fetched.borrow_mut().clear();
        loop {
            let mut waiting = Ok(true);
            self.writing(|| {
                for e in envelopes {
                    match self.receive_locked(room, e) {
                        Ok(true) => {}
                        Ok(false) => {
                            waiting = Ok(false);
                            break;
                        }
                        Err(e @ Error::Db(_)) => return Err(e),
                        Err(e) => {
                            waiting = Err(e);
                            break;
                        }
                    }
                }
                Ok(())
            })?;
            match waiting {
                Err(Error::NeedList(account, version, mark)) => self.fetch_for_step(&account, version, mark)?,
                w => return w,
            }
        }
    }

    /// False if nothing further in this room can be read. Repeats are ignored; a skipped one is an error.
    fn receive_locked(&self, room: &str, e: &Envelope) -> Result<bool> {
        let db = &self.db;
        let Some((Some(cursor), cut_off)) = self.place(room)? else { return Err(Error::NotInRoom) };
        if cut_off {
            return Ok(false);
        }
        if e.seq <= cursor {
            return Ok(true);
        }
        if e.seq != cursor + 1 {
            return Err(Error::Gap);
        }
        db.execute_batch("SAVEPOINT envelope")?;
        let done = self.open_envelope(room, e);
        if done.is_err() {
            db.execute_batch("ROLLBACK TO envelope")?;
        }
        db.execute_batch("RELEASE envelope")?;
        let mut lost = false;
        match done {
            Ok(()) => {}
            Err(Error::Evicted) => return Ok(false),
            Err(err) if err.may_pass() => return Err(err),
            Err(err) => {
                self.refuse(room, e.seq, &err.to_string())?;
                // Without this change, nothing sealed after it can be opened. A repeated old one is harmless.
                let now = load(&Provider::new(db), room)?.epoch();
                lost = change_epoch(&e.bytes).is_some_and(|c| c >= now);
                if lost {
                    self.note(room, e.seq, e.at, &self.account, "gap", "")?;
                }
            }
        }
        db.execute("UPDATE rooms SET cursor = ?2, cut_off = ?3 WHERE id = ?1", params![room, e.seq, lost])?;
        // Another device of this person has removed this already, before it was read here.
        db.execute("DELETE FROM opened WHERE room = ?1 AND seq = ?2 AND seq <= (SELECT upto FROM erased WHERE room = ?1)", params![room, e.seq])?;
        if !lost {
            db.execute("UPDATE spans SET hi = ?2 WHERE room = ?1 AND hi = ?2 - 1", params![room, e.seq])?;
        }
        Ok(!lost)
    }

    fn refuse(&self, room: &str, seq: i64, why: &str) -> Result<()> {
        self.db.execute("INSERT OR IGNORE INTO refused VALUES(?1, ?2, ?3)", params![room, seq, why])?;
        Ok(())
    }

    fn open_envelope(&self, room: &str, e: &Envelope) -> Result<()> {
        let db = &self.db;
        let p = Provider::new(db);
        let mut group = load(&p, room)?;
        if !group.is_active() {
            return Err(Error::Evicted);
        }

        // Our own envelopes come back with their place in the order.
        let change: Option<Vec<u8>> = db.query_row("SELECT bytes FROM changes WHERE room = ?1 AND id = ?2", [room, &e.id], |r| r.get(0)).optional()?;
        if let Some(sent) = change {
            if sent != e.bytes {
                return Err(Error::NotAllowed("the server altered our change"));
            }
            let (before, devices) = (record(group.extensions())?, names(&group)?);
            group.merge_pending_commit(&p).map_err(mls)?;
            self.may_count_anew(room, &devices, &group)?;
            db.execute("UPDATE rooms SET renewed = ?2, tell = tell OR EXISTS(SELECT 1 FROM changes WHERE room = ?1 AND devices <> '[]') WHERE id = ?1", params![room, now()])?;
            db.execute("DELETE FROM changes WHERE room = ?1", [room])?;
            let after = record(group.extensions())?;
            self.note_people(room, e, &self.account, &before, &after)?;
            self.remember(room, group.epoch(), &after)?;
            return Ok(());
        }
        let own: Option<Option<Vec<u8>>> = db
            .query_row("SELECT sealed FROM outbox WHERE room = ?1 AND id = ?2", [room, &e.id], |r| r.get(0)).optional()?;
        if let Some(sealed) = own {
            if sealed.as_ref() != Some(&e.bytes) {
                return Err(Error::NotAllowed("the server altered our message"));
            }
            return self.record_sent(room, &e.id, e.seq, e.at);
        }

        let message = MlsMessageIn::tls_deserialize_exact(&e.bytes)?.try_into_protocol_message()?;
        let processed = group.process_message_with_lifetime_policy(&p, message, LeafNodeLifetimePolicy::Skip).map_err(mls)?;
        let sender = processed.sender().clone();
        let from = badge(processed.credential())?;
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(m) => {
                let Sender::Member(leaf) = sender else { return Err(Error::NotAllowed("a message from outside")) };
                let device = group.member_at(leaf).ok_or(Error::NotAllowed("a message from nobody"))?.signature_key;
                // Nothing of it may show up under their name. It is no reason to wait either.
                if self.is_false(&from)? {
                    return Err(Error::NotAllowed("a message under a false key"));
                }
                let body: Body = serde_json::from_slice(&m.into_bytes())?;
                if body.id != e.id {
                    return Err(Error::NotAllowed("the server relabelled a message"));
                }
                // This device's own lines have a colon in their ids. Nobody may take one of those, or
                // one that was used before: it would hide a line, or stop everything after it.
                if body.text.contains('\0') || !body.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return Err(Error::NotAllowed("a malformed message"));
                }
                if db.query_row("SELECT EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND id = ?2 AND seq <> ?3)", params![room, body.id, e.seq], |r| r.get(0))? {
                    return Err(Error::NotAllowed("a repeated message"));
                }
                let last: Option<(i64, bool)> = db.query_row("SELECT n, returned FROM counts WHERE room = ?1 AND device = ?2", params![room, device], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                let missing = match last {
                    // It has entered anew since, perhaps from an older copy of its file.
                    Some((l, true)) if body.n <= l => 0,
                    Some((l, _)) if body.n <= l => return Err(Error::NotAllowed("a message out of order")),
                    Some((l, _)) => (body.n as i128 - l as i128 - 1 - body.void.max(0) as i128).clamp(0, i64::MAX as i128) as i64,
                    None => 0,
                };
                db.execute("INSERT OR REPLACE INTO counts(room, device, n) VALUES(?1, ?2, ?3)", params![room, device, body.n])?;
                if let Some(head) = body.seen.as_ref().filter(|h| h.len() <= 1000) {
                    db.execute("INSERT OR REPLACE INTO heard VALUES(?1, ?2, ?3)", params![from.account, device, head])?;
                }
                self.keep(room, e.seq, e.at, &from.account, &body, missing)?;
            }
            ProcessedMessageContent::StagedCommitMessage(staged) => {
                self.check_change(&group, &sender, &from, &staged)?;
                // Ours lost the race. Whoever wanted it will see that and try again.
                if group.pending_commit().is_some() {
                    group.clear_pending_commit(p.storage()).map_err(mls)?;
                    db.execute("DELETE FROM changes WHERE room = ?1", [room])?;
                }
                if matches!(sender, Sender::NewMemberCommit)
                    && let Some(leaf) = staged.update_path_leaf_node()
                {
                    db.execute("UPDATE counts SET returned = 1 WHERE room = ?1 AND device = ?2", params![room, leaf.signature_key().as_slice()])?;
                    db.execute("UPDATE rooms SET tell = 1 WHERE id = ?1", [room])?;
                }
                let (epoch, before, after) = (staged.group_context().epoch(), record(group.extensions())?, record(staged.group_context().extensions())?);
                let devices = names(&group)?;
                group.merge_staged_commit(&p, *staged).map_err(mls)?;
                self.may_count_anew(room, &devices, &group)?;
                self.note_people(room, e, &from.account, &before, &after)?;
                self.remember(room, epoch, &after)?;
            }
            _ => return Err(Error::NotAllowed("only messages and complete changes are used")),
        }
        Ok(())
    }

    /// A device that comes in may have lost its file since it was here, and with it its count.
    fn may_count_anew(&self, room: &str, before: &[(String, Vec<u8>)], group: &MlsGroup) -> Result<()> {
        for (_, key) in names(group)?.iter().filter(|n| !before.contains(n)) {
            self.db.execute("UPDATE counts SET returned = 1 WHERE room = ?1 AND device = ?2", params![room, key])?;
        }
        Ok(())
    }

    /// Our own message has its place in the order: show it there, and stop sending it.
    fn record_sent(&self, room: &str, id: &str, seq: i64, at: i64) -> Result<()> {
        let body: Option<String> = self.db.query_row("DELETE FROM outbox WHERE room = ?1 AND id = ?2 RETURNING body", [room, id], |r| r.get(0)).optional()?;
        if let Some(body) = body {
            let body: Body = serde_json::from_str(&body)?;
            if body.kind == LEAVE {
                // It has said already that those before it will not follow. It did not know of later ones.
                let mut later = 0;
                let mut q = self.db.prepare("SELECT body FROM outbox WHERE room = ?1 AND held = 0")?;
                for b in q.query_map([room], |r| r.get::<_, String>(0))? {
                    let b: Body = serde_json::from_str(&b?)?;
                    later += if b.n > body.n { 1 + b.void } else { 0 };
                }
                self.db.execute("UPDATE rooms SET void = void + ?2 WHERE id = ?1", params![room, later])?;
                self.db.execute("UPDATE outbox SET held = 1 WHERE room = ?1 AND held = 0", [room])?;
            }
            self.keep(room, seq, at, &self.account, &body, 0)?;
        }
        Ok(())
    }

    fn keep(&self, room: &str, seq: i64, at: i64, from: &str, body: &Body, missing: i64) -> Result<()> {
        let kind = if KINDS.contains(&body.kind.as_str()) { &body.kind } else { "unknown" };
        // Where we noted that something could not be read, or what another device of ours has told us
        // about this place. Opening it here also says the rest: counts, goodbyes, keys.
        self.db.execute("DELETE FROM opened WHERE room = ?1 AND (seq = ?2 OR id = ?3)", params![room, seq, body.id])?;
        let origin = match kind {
            TITLE => seq,
            // It can only repeat what was there before.
            TITLE_AGAIN => body.of.clamp(0, seq - 1),
            _ => 0,
        };
        // Said again with another name than the one known here, it is a change, and shown as one.
        let known = if kind == TITLE_AGAIN { self.titled(room)? } else { None };
        let kind = if known.is_some_and(|(text, at)| origin >= at && text != body.text && !self.was_named_at(room, origin)) { TITLE } else { kind };
        self.db.execute(
            "INSERT INTO opened(room, seq, id, sender, text, missing, kind, origin, at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![room, seq, body.id, from, body.text, missing, kind, origin, at],
        )?;
        match kind {
            TITLE | TITLE_AGAIN => self.db.execute("UPDATE rooms SET tell = 0 WHERE id = ?1", [room])?,
            LEAVE if from == self.account => self.db.execute("UPDATE rooms SET left = 1 WHERE id = ?1", [room])?,
            LEAVE => self.db.execute("INSERT OR IGNORE INTO leaving VALUES(?1, ?2)", [room, from])?,
            _ => 0,
        };
        Ok(())
    }

    /// Whether this device itself saw the group being named there.
    fn was_named_at(&self, room: &str, seq: i64) -> bool {
        self.db.query_row("SELECT EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND seq = ?2 AND origin = ?2 AND kind = 'title')", params![room, seq], |r| r.get(0)).unwrap_or(false)
    }

    /// Writes down who came and who went. Someone who left by themselves was mentioned already.
    fn note_people(&self, room: &str, e: &Envelope, by: &str, before: &Record, after: &Record) -> Result<()> {
        let (old, new): (BTreeSet<_>, BTreeSet<_>) = (here(before).collect(), here(after).collect());
        let mut gone = vec![];
        for a in old.difference(&new) {
            if self.db.execute("DELETE FROM leaving WHERE room = ?1 AND account = ?2", [room, a.as_str()])? == 0 && !(*a == &self.account && self.has_left(room)?) {
                gone.push(a);
            }
        }
        let came: Vec<_> = new.difference(&old).collect();
        if !came.is_empty() || !gone.is_empty() {
            self.note(room, e.seq, e.at, by, "people", &serde_json::json!({ "in": came, "out": gone }).to_string())?;
        }
        Ok(())
    }

    /// A line of this device's own.
    fn note(&self, room: &str, seq: i64, at: i64, by: &str, kind: &str, text: &str) -> Result<()> {
        // Who came and went must never go unmentioned.
        let or = if kind == "people" { "REPLACE" } else { "IGNORE" };
        self.db.execute(
            &format!("INSERT OR {or} INTO opened(room, seq, id, sender, text, missing, kind, at) VALUES(?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)"),
            params![room, seq, format!("{kind}:{seq}"), by, text, kind, at],
        )?;
        Ok(())
    }

    /// Every device checks every change for itself; the server's opinion does not count.
    fn check_change(&self, group: &MlsGroup, sender: &Sender, from: &Badge, staged: &StagedCommit) -> Result<()> {
        let outsider = match sender {
            Sender::Member(_) => false,
            Sender::NewMemberCommit => true,
            _ => return Err(Error::NotAllowed("a change from outside")),
        };
        // Only a further device of someone who belongs here may let itself in.
        let (old, new) = (record(group.extensions())?, record(staged.group_context().extensions())?);
        if outsider && new != old {
            return Err(Error::NotAllowed("a newcomer changed the record"));
        }
        if went_backwards(&old, &new) {
            return Err(Error::NotAllowed("the record went backwards"));
        }
        // Someone who is in here under a false key must not keep the others from following, or nobody
        // could take them out. Nothing is sent here until then: see `check_people`.
        let mut intruders = BTreeSet::new();
        for m in group.members() {
            let b = badge(&m.credential)?;
            if self.is_false(&b)? {
                intruders.insert(b.account);
            }
        }
        // The same if somebody who was shown a false key brings them in. But only against a key that was
        // compared: if ours is the false one, this has to wait until the person corrects it.
        for q in staged.queued_proposals() {
            if let Proposal::Add(a) = q.proposal() {
                let b = badge(a.key_package().leaf_node().credential())?;
                if self.sure.contains(&b.account) && self.is_false(&b)? {
                    intruders.insert(b.account);
                }
            }
        }
        let is_intruder = |b: &Badge| -> Result<bool> { Ok(intruders.contains(&b.account) && self.is_false(b)?) };
        for (a, v) in new.iter().filter(|(a, v)| v.here && old.get(*a) != Some(*v) && !intruders.contains(*a)) {
            // The sender acted on a newer list than we have. Judge by at least that one.
            self.list_for(a, v)?;
        }
        if let Some(leaf) = staged.update_path_leaf_node() {
            if badge(leaf.credential())? != *from {
                return Err(Error::NotAllowed("a device changed its owner"));
            }
            if !is_intruder(from)? {
                self.may_be_here(from, leaf.signature_key().as_slice(), &new)?;
            }
            if let Sender::Member(i) = sender
                && group.member_at(*i).is_none_or(|m| m.signature_key != leaf.signature_key().as_slice())
            {
                return Err(Error::NotAllowed("a device changed its key"));
            }
        } else {
            return Err(Error::NotAllowed("a change without a sender"));
        }
        for q in staged.queued_proposals() {
            match q.proposal() {
                Proposal::Add(a) if !outsider => {
                    let leaf = a.key_package().leaf_node();
                    let added = badge(leaf.credential())?;
                    if !is_intruder(&added)? {
                        self.may_be_here(&added, leaf.signature_key().as_slice(), &new)?;
                    }
                }
                Proposal::GroupContextExtensions(_) if !outsider => {} // Checked above.
                Proposal::Remove(r) => {
                    let gone = group.member_at(r.removed()).ok_or(Error::NotAllowed("nobody to remove"))?;
                    if outsider && badge(&gone.credential)? != *from {
                        return Err(Error::NotAllowed("a newcomer removed someone else"));
                    }
                }
                Proposal::ExternalInit(_) if outsider => {}
                _ => return Err(Error::NotAllowed("an unexpected kind of change")),
            }
        }
        Ok(())
    }

    /// The newest state of the room that this device accepted. Kept apart from the keys.
    fn remember(&self, room: &str, epoch: GroupEpoch, record: &Record) -> Result<()> {
        self.db.execute("UPDATE rooms SET epoch = ?2, record = ?3 WHERE id = ?1", params![room, epoch.as_u64() as i64, serde_json::to_string(record)?])?;
        Ok(())
    }

    fn remembered(&self, room: &str) -> Result<Option<(i64, Record)>> {
        let r: Option<(Option<i64>, Option<String>)> = self.db.query_row("SELECT epoch, record FROM rooms WHERE id = ?1", [room], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((epoch, Some(record))) = r else { return Ok(None) };
        Ok(Some((epoch.unwrap_or(-1), serde_json::from_str(&record)?)))
    }

    /// Whatever way we enter a room, someone else describes it to us. Compares that with everything
    /// this device already knows, and names the people its owner has to confirm.
    fn check_entry(&self, room: &str, group: &MlsGroup, inviter: Option<(&Badge, &[u8])>) -> Result<()> {
        if self.is_modified() {
            return Ok(());
        }
        let record = record(group.extensions())?;
        let last = self.remembered(room)?;
        if let Some((epoch, old)) = &last {
            if group.epoch().as_u64() as i64 <= *epoch {
                return Err(Error::NotAllowed("an older state of the room"));
            }
            if went_backwards(old, &record) {
                return Err(Error::NotAllowed("the record went backwards"));
            }
        }
        // Our own other devices. In a room we know, those who were in it. Otherwise friends.
        let familiar = |a: &str| -> Result<bool> {
            Ok(match &last {
                _ if a == self.account => true,
                Some((_, old)) => old.get(a).is_some_and(|s| s.here),
                None => self.db.query_row("SELECT EXISTS(SELECT 1 FROM friends WHERE account = ?1)", [a], |r| r.get(0))?,
            })
        };
        for a in here(&record) {
            self.list_for(a, &record[a])?;
        }
        // Someone familiar, with a current device, vouches for everyone else.
        let vouched = match inviter {
            Some((b, device)) => self.standing(b, device)?.is_active(device) && familiar(&b.account)?,
            None => false,
        };
        let mut ask = BTreeSet::new();
        for m in group.members() {
            let b = badge(&m.credential)?;
            self.may_be_here(&b, &m.signature_key, &record)?;
            // Removed by its owner, although the room does not know it yet. Who made this room?
            // My own old phone says nothing in a room that my history knows: whoever comes back with the
            // code finds it in every one of them. It is taken out before anything is sent.
            let mine = b.account == self.account && self.db.query_row("SELECT EXISTS(SELECT 1 FROM spans WHERE room = ?1)", [room], |r| r.get(0))?;
            if !vouched && !mine && !self.standing(&b, &m.signature_key)?.is_active(&m.signature_key) {
                ask.insert(b.account);
            }
        }
        let expected: Option<String> = self.db.query_row("SELECT people FROM expected WHERE room = ?1", [room], |r| r.get(0)).optional()?;
        let expected: Option<Vec<String>> = expected.map(|e| serde_json::from_str(&e)).transpose()?;
        for a in here(&record).filter(|a| **a != self.account) {
            let unexpected = expected.as_ref().is_some_and(|e| !e.contains(a));
            if unexpected || (!vouched && (inviter.is_some() || !familiar(a)?)) {
                ask.insert(a.clone());
            }
        }
        let unknown = self.unconfirmed(room, ask)?;
        if unknown.is_empty() { Ok(()) } else { Err(Error::Unconfirmed(unknown)) }
    }

    /// A yes counts for one entry only. `accept`: it answered whether they belong in the chat the
    /// person was opening. A yes to a mere invitation does not answer that.
    fn use_confirmed(&self, room: &str, accept: bool) -> Result<()> {
        if accept {
            self.db.execute("INSERT OR IGNORE INTO accepted SELECT room, account FROM confirmed WHERE room = ?1", [room])?;
        }
        self.db.execute("DELETE FROM confirmed WHERE room = ?1", [room])?;
        Ok(())
    }

    fn unconfirmed(&self, room: &str, accounts: impl IntoIterator<Item = String>) -> Result<Vec<String>> {
        let mut unknown = vec![];
        for a in accounts {
            if !self.db.query_row("SELECT EXISTS(SELECT 1 FROM confirmed WHERE room = ?1 AND account = ?2)", [room, &a], |r| r.get(0))? {
                unknown.push(a);
            }
        }
        Ok(unknown)
    }

    /// True if the invitation let us in, false if it is no longer needed.
    fn join(&mut self, room: &str, seq: i64, bytes: &[u8]) -> Result<bool> {
        // First read what was still meant for us, up to our removal.
        if let Some((Some(cursor), false)) = self.place(room)?
            && cursor < seq
        {
            match self.sync_room(room) {
                Err(Error::CutOff) => {}
                done => done?,
            }
        }
        self.writing_with_lists(|| self.join_locked(room, seq, bytes))
    }

    fn join_locked(&self, room: &str, seq: i64, bytes: &[u8]) -> Result<bool> {
        let p = Provider::new(&self.db);
        let old = self.place(room)?;
        if let Some((Some(cursor), _)) = old
            && cursor >= seq
        {
            return Ok(false); // The other process has already joined, or this is an old invitation.
        }
        if let Some(mut group) = MlsGroup::load(p.storage(), &group_id(room))? {
            // An invitation must never replace a room that still works: it could be anyone's.
            if group.is_active() && matches!(old, Some((Some(_), false))) {
                return Err(Error::NotAllowed("an invitation to a room we are in"));
            }
            group.delete(p.storage()).map_err(mls)?;
        }
        let MlsMessageBodyIn::Welcome(welcome) = MlsMessageIn::tls_deserialize_exact(bytes)?.extract() else {
            return Err(Error::NotAllowed("not an invitation"));
        };
        let staged = StagedWelcome::build_from_welcome(&p, &config(), welcome).map_err(mls)?.skip_lifetime_validation().build().map_err(mls)?;
        let host = staged.welcome_sender().map_err(mls)?;
        let (inviter, device) = (badge(host.credential())?, host.signature_key().as_slice().to_vec());
        let group = staged.into_group(&p).map_err(mls)?;
        if group.group_id() != &group_id(room) {
            return Err(Error::NotAllowed("an invitation to a different room"));
        }
        self.check_entry(room, &group, Some((&inviter, &device)))?;
        // Where we stopped reading: when we were cut off, or before we tried to come back.
        let last: Option<i64> = match old {
            Some((Some(cursor), true)) => Some(cursor),
            Some((None, _)) => self.db.query_row("SELECT before FROM rooms WHERE id = ?1", [room], |r| r.get(0))?,
            _ => None,
        };
        if let Some(last) = last {
            self.note_gap(room, last, seq)?;
        }
        self.hold(room)?;
        let meanwhile = self.changed_meanwhile(room, seq, &record(group.extensions())?)?;
        self.enter(room, Some(seq), &group)?;
        if inviter.account != self.account {
            self.note(room, seq, now() * 1000, &inviter.account, "added", &meanwhile.unwrap_or_default())?;
        } else if let Some(change) = meanwhile {
            self.note(room, seq, now() * 1000, "", "people", &change)?;
        }
        Ok(true)
    }

    /// What was written for the old circle must not go to the new one without asking.
    /// Their numbers are never used again: a later message may have gone out already.
    fn hold(&self, room: &str) -> Result<()> {
        let void = self.waiting_numbers(room)?;
        self.db.execute("UPDATE outbox SET held = 1 WHERE room = ?1 AND held = 0", [room])?;
        self.db.execute("UPDATE rooms SET void = void + ?2 WHERE id = ?1", params![room, void])?;
        Ok(())
    }

    /// How many numbers will never arrive if nothing that waits here is sent.
    fn waiting_numbers(&self, room: &str) -> Result<i64> {
        let mut q = self.db.prepare("SELECT body FROM outbox WHERE room = ?1 AND held = 0")?;
        let bodies: Vec<String> = q.query_map([room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        bodies.iter().map(|b| Ok(1 + serde_json::from_str::<Body>(b)?.void)).sum()
    }

    /// Without a cursor, the server has yet to let us in.
    fn enter(&self, room: &str, cursor: Option<i64>, group: &MlsGroup) -> Result<()> {
        self.db.execute(
            "INSERT INTO rooms(id, cursor) VALUES(?1, ?2)
             ON CONFLICT(id) DO UPDATE SET before = iif(?2 IS NULL, coalesce(cursor, before), NULL), cursor = ?2, cut_off = 0, turned_away = 0, left = 0, tell = 0",
            params![room, cursor],
        )?;
        self.db.execute("UPDATE rooms SET renewed = ?2 WHERE id = ?1", params![room, now()])?;
        // Until the server lets us in, what counts is still the state from before.
        if let Some(cursor) = cursor {
            self.db.execute("INSERT OR IGNORE INTO spans VALUES(?1, ?2, ?2)", params![room, cursor])?;
            self.entered(room, group.epoch(), &record(group.extensions())?)?;
        }
        self.db.execute("DELETE FROM changes WHERE room = ?1", [room])?;
        self.db.execute("DELETE FROM counts WHERE room = ?1", [room])?;
        self.db.execute("DELETE FROM leaving WHERE room = ?1", [room])?;
        self.db.execute("DELETE FROM invitations WHERE room = ?1", [room])?;
        self.db.execute("DELETE FROM own WHERE room = ?1", [room])?;
        Ok(())
    }

    fn entered(&self, room: &str, epoch: GroupEpoch, record: &Record) -> Result<()> {
        let expected = self.db.query_row("SELECT EXISTS(SELECT 1 FROM expected WHERE room = ?1)", [room], |r| r.get(0))?;
        self.use_confirmed(room, expected)?;
        self.db.execute("DELETE FROM expected WHERE room = ?1", [room])?;
        // Others may have come in anew while this device could not see it.
        self.db.execute("UPDATE counts SET returned = 1 WHERE room = ?1", [room])?;
        self.remember(room, epoch, record)
    }

    /// Who came and who went while this device could not follow the room. Nobody can tell who did it.
    /// Someone who said goodbye was mentioned already.
    fn changed_meanwhile(&self, room: &str, seq: i64, new: &Record) -> Result<Option<String>> {
        let came = |a: &String| self.db.execute("INSERT INTO came VALUES(?1, ?2, ?3) ON CONFLICT DO UPDATE SET seq = max(seq, ?3)", params![room, a, seq]);
        let Some((_, old)) = self.remembered(room)? else {
            // Anyone may have come after what this person said there.
            for a in here(new).filter(|a| **a != self.account) {
                came(a)?;
            }
            return Ok(None);
        };
        for a in here(new).filter(|a| **a != self.account && !old.get(*a).is_some_and(|s| s.here)) {
            came(a)?;
        }
        let (old, new): (BTreeSet<_>, BTreeSet<_>) = (here(&old).collect(), here(new).collect());
        let came: Vec<_> = new.difference(&old).filter(|a| ***a != self.account).collect();
        let mut gone = vec![];
        for a in old.difference(&new).filter(|a| ***a != self.account) {
            let said: bool = self.db.query_row(
                "SELECT coalesce(MAX(seq) FILTER (WHERE kind = 'leave' AND sender = ?2), 0) > coalesce(MAX(seq) FILTER (WHERE kind = 'people' AND instr(text, json_quote(?2))), 0) FROM opened WHERE room = ?1",
                params![room, a], |r| r.get(0),
            )?;
            if !said {
                gone.push(a);
            }
        }
        Ok(if came.is_empty() && gone.is_empty() { None } else { Some(serde_json::json!({ "in": came, "out": gone }).to_string()) })
    }

    fn note_gap(&self, room: &str, last: i64, next: i64) -> Result<()> {
        if next - 1 > last {
            self.refuse(room, next - 1, &format!("{} envelopes could not be read", next - 1 - last))?;
            self.note(room, next - 1, now() * 1000, &self.account, "gap", "")?;
        }
        Ok(())
    }

    // ---- changing a room ----

    /// True if the room is ours to fill. False if someone else made it first, or we are no longer in
    /// it: wait for an invitation. If another device of this person made it and is gone, nobody can
    /// send one: use `come_back`. If the room holds anyone but those `with` whom it was meant to be,
    /// the person is asked: now if we are already inside, or else on entering. Safe to repeat.
    pub fn create_room(&mut self, room: &str, with: &[&str]) -> Result<bool> {
        let ours = self.server.create_room(room, &self.account, &self.key)?;
        // What this device already has is compared in any case, whatever the server answers.
        if !ours || self.place(room)?.is_some() {
            let (settled, unknown) = self.writing(|| self.compare_people(room, with))?;
            return if unknown.is_empty() { Ok(ours && settled) } else { Err(Error::Unconfirmed(unknown)) };
        }
        let credential = self.credential()?;
        let mine = Record::from([(self.account.clone(), Seen::of(&self.refresh(&self.account)?)?)]);
        self.writing(|| {
            if self.place(room)?.is_some() {
                return Ok(true);
            }
            let p = Provider::new(&self.db);
            let group = MlsGroup::builder()
                .with_group_id(group_id(room))
                .ciphersuite(SUITE)
                .with_wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
                .padding_size(PADDING)
                .use_ratchet_tree_extension(true)
                .with_capabilities(abilities())
                .with_group_context_extensions(recorded(&mine)?)
                .build(&p, &self.signer()?, credential)
                .map_err(mls)?;
            self.enter(room, Some(0), &group)?;
            Ok(true)
        })
    }

    /// Whether we are inside with working keys, and who is there that was neither meant to be nor
    /// accepted by the person when asked this same question.
    fn compare_people(&self, room: &str, with: &[&str]) -> Result<(bool, Vec<String>)> {
        // Inside, or about to be: a stored return was already checked, and is not checked again.
        let group = MlsGroup::load(Provider::new(&self.db).storage(), &group_id(room))?.filter(|g| g.is_active());
        let settled = group.is_some() && matches!(self.place(room)?, Some((Some(_), false)));
        if !settled {
            self.db.execute("INSERT OR REPLACE INTO expected VALUES(?1, ?2)", params![room, serde_json::to_string(with)?])?;
        }
        let Some(group) = group else { return Ok((false, vec![])) };
        let record = record(group.extensions())?;
        let others: Vec<String> = here(&record).filter(|a| **a != self.account && !with.contains(&a.as_str())).cloned().collect();
        let mut unknown = self.unconfirmed(room, others)?;
        let mut q = self.db.prepare("SELECT account FROM accepted WHERE room = ?1")?;
        let accepted: BTreeSet<String> = q.query_map([room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        unknown.retain(|a| !accepted.contains(a));
        if settled && unknown.is_empty() {
            self.use_confirmed(room, true)?;
        }
        Ok((settled, unknown))
    }

    pub fn members(&self, room: &str) -> Result<Vec<(String, Vec<u8>)>> {
        self.reading(|| names(&load(&Provider::new(&self.db), room)?))
    }

    pub fn is_active(&self, room: &str) -> Result<bool> {
        self.reading(|| Ok(load(&Provider::new(&self.db), room)?.is_active()))
    }

    /// Adds and removes people, brings in their newly approved devices, and drops devices their owners
    /// have removed. If someone else changes the room first, catches up and works it out again.
    pub fn change(&mut self, room: &str, add: &[&str], remove: &[&str]) -> Result<()> {
        for _ in 0..ATTEMPTS {
            self.sync_room(room)?;
            if self.resume_change(room)? {
                continue;
            }
            let (epoch, members, mut record) = self.reading(|| {
                let group = load(&Provider::new(&self.db), room)?;
                if !group.is_active() {
                    return Err(Error::Evicted);
                }
                Ok((group.epoch(), names(&group)?, record(group.extensions())?))
            })?;
            let before = record.clone();
            // Whoever said goodbye goes first. Someone can be added again in the next round.
            let mut q = self.db.prepare("SELECT account FROM leaving WHERE room = ?1")?;
            let mut leaving: BTreeSet<String> = q.query_map([room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            drop(q);
            leaving.retain(|a| record.get(a).is_some_and(|s| s.here));
            let add: Vec<&str> = add.iter().copied().filter(|a| !leaving.contains(*a)).collect();
            for a in &add {
                record.entry(a.to_string()).or_default().here = true;
            }
            for a in remove.iter().copied().chain(leaving.iter().map(String::as_str)) {
                record.entry(a.to_string()).and_modify(|s| s.here = false);
            }
            let people: Vec<String> = here(&record).cloned().collect();
            let (mut wanted, mut packages, mut added) = (BTreeSet::new(), vec![], vec![]);
            // A removal has to be on record even if that device is not in the room, or it could enter.
            let mut unrecorded = false;
            for a in &people {
                let list = self.fetch(a, &record[a])?;
                wanted.extend(list.active().map(|d| (a.clone(), d.to_vec())));
                let seen = record.entry(a.clone()).or_default();
                unrecorded |= list.last_removal() > seen.version;
                if list.version() >= seen.version { // Older only in a modified app.
                    *seen = Seen::of(&list)?;
                }
            }
            for (account, device) in &wanted {
                if members.iter().any(|(_, d)| d == device) {
                    continue;
                }
                // A device that is not ready yet joins at a later change; the others do not wait for it.
                // Nor for one with bad packages. A few are tried, but not all of them used up.
                for _ in 0..3 {
                    let Some(bytes) = self.server.take_package(device)? else { break };
                    match self.open_package(&bytes, account, device) {
                        Ok(package) => {
                            packages.push(package);
                            added.push((account.clone(), device.clone()));
                            break;
                        }
                        Err(e @ (Error::Db(_) | Error::Server(..))) => return Err(e),
                        Err(_) => {}
                    }
                }
            }
            let reachable = |a: &str| members.iter().filter(|m| wanted.contains(*m)).chain(&added).any(|(b, _)| a == b);
            if add.iter().any(|a| !reachable(a)) {
                return Err(Error::NoPackage);
            }
            let gone: Vec<Vec<u8>> = members.iter().filter(|m| !wanted.contains(*m) && !(self.is_modified() && m.1 == self.key)).map(|(_, d)| d.clone()).collect();
            let renewed: i64 = self.db.query_row("SELECT renewed FROM rooms WHERE id = ?1", [room], |r| r.get(0))?;
            if now() - renewed < RENEWAL && packages.is_empty() && gone.is_empty() && !unrecorded && here(&before).eq(&people) {
                return Ok(());
            }
            if gone.contains(&self.key) {
                return Err(Error::NotAllowed("a device cannot remove itself"));
            }
            let added: Vec<Vec<u8>> = added.into_iter().map(|(_, d)| d).collect();
            self.writing(|| self.prepare_change(room, epoch, packages, &added, &gone, &record, &people))?;
            self.resume_change(room)?;
        }
        Err(Error::Busy)
    }

    fn open_package(&self, bytes: &[u8], account: &str, device: &[u8]) -> Result<KeyPackage> {
        let MlsMessageBodyIn::KeyPackage(k) = MlsMessageIn::tls_deserialize_exact(bytes)?.extract() else { return Err(Error::NoPackage) };
        let package = k.validate(&RustCrypto::default(), ProtocolVersion::Mls10).map_err(mls)?;
        let (leaf, badge) = (package.leaf_node(), badge(package.leaf_node().credential())?);
        if leaf.signature_key().as_slice() != device || badge.account != account || !leaf.capabilities().extensions().contains(&ExtensionType::Unknown(RECORD)) {
            return Err(Error::Unapproved);
        }
        self.standing(&badge, device)?;
        Ok(package)
    }

    /// Stores the change before anyone sees it, so that a crash cannot lose track of it.
    #[allow(clippy::too_many_arguments)]
    fn prepare_change(&self, room: &str, epoch: GroupEpoch, packages: Vec<KeyPackage>, added: &[Vec<u8>], gone: &[Vec<u8>], record: &Record, people: &[String]) -> Result<()> {
        if !matches!(self.place(room)?, Some((Some(_), false))) {
            return Ok(()); // The other process is coming back into the room.
        }
        let p = Provider::new(&self.db);
        let mut group = load(&p, room)?;
        if group.pending_commit().is_some() || group.epoch() != epoch {
            return Ok(()); // The other process is changing the room. The caller looks again.
        }
        let leaves: Vec<_> = group.members().filter(|m| gone.contains(&m.signature_key)).map(|m| m.index).collect();
        let bundle = group
            .commit_builder()
            .propose_adds(packages)
            .propose_removals(leaves)
            .propose_group_context_extensions(recorded(record)?)
            .map_err(mls)?
            .force_self_update(true)
            .load_psks(p.storage())
            .map_err(mls)?
            .build(p.rand(), p.crypto(), &self.signer()?, |_| true)
            .map_err(mls)?
            .stage_commit(&p)
            .map_err(mls)?;
        let (commit, welcome, info) = bundle.into_messages();
        let info = info.map(|i| i.to_bytes()).transpose().map_err(mls)?;
        let welcome = welcome.map(|w| w.to_bytes()).transpose().map_err(mls)?;
        self.db.execute(
            "INSERT INTO changes VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![room, new_id(), commit.to_bytes().map_err(mls)?, serde_json::to_string(added)?, welcome, serde_json::to_string(people)?, info],
        )?;
        Ok(())
    }

    /// Sends a stored change, if there is one. Safe to repeat. Never picks up a return.
    fn resume_change(&mut self, room: &str) -> Result<bool> {
        type Row = (String, Vec<u8>, String, Option<Vec<u8>>, String, Option<Vec<u8>>);
        let stored: Option<Row> = self.db
            .query_row("SELECT c.id, bytes, devices, welcome, people, info FROM changes c JOIN rooms r ON r.id = room WHERE room = ?1 AND people IS NOT NULL AND cursor IS NOT NULL", [room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .optional()?;
        let Some((id, bytes, devices, welcome, people, info)) = stored else { return Ok(false) };
        let (devices, people): (Vec<Vec<u8>>, Vec<String>) = (serde_json::from_str(&devices)?, serde_json::from_str(&people)?);
        let posted = self.server.post(&Outgoing {
            room, id: &id, account: &self.account, device: &self.key, bytes: &bytes,
            people: Some(&people), welcome: welcome.as_deref().map(|w| (&*devices, w)), info: info.as_deref(), notify: false, call: None,
        })?;
        self.at("change posted")?;
        match posted {
            Posted::Refused => Err(Error::Refused),
            // Applying the change that beat ours, or our own, clears it.
            Posted::Accepted(_) | Posted::Stale => self.sync_room(room).map(|()| true),
        }
    }

    /// For an approved device of someone already in the room, when no other device is there to add it,
    /// or when it was cut off. If the room contains people this device does not know, nothing is
    /// done and `Unconfirmed` names them: show the names, and call `confirm` if the person agrees.
    pub fn come_back(&mut self, room: &str) -> Result<()> {
        for _ in 0..ATTEMPTS {
            // Read first what the old keys can still open. Often nothing else is needed.
            match self.place(room)? {
                Some((Some(_), _)) => match self.sync_room(room) {
                    Ok(()) => {
                        self.at("caught up")?;
                        let epoch = self.reading(|| {
                            let g = load(&Provider::new(&self.db), room)?;
                            Ok(g.is_active().then(|| g.epoch().as_u64() as i64))
                        })?;
                        if epoch.is_some() {
                            if epoch == self.server.epoch(room)? {
                                return Ok(());
                            }
                            continue; // The room moved on just now. These keys still work.
                        }
                    }
                    Err(Error::CutOff) => {}
                    Err(e) => return Err(e),
                },
                // An earlier attempt was interrupted.
                Some((None, _)) => {
                    if self.resume_return(room)? {
                        return self.sync_room(room);
                    }
                    if matches!(self.place(room)?, Some((Some(_), _))) {
                        continue; // The other process has just finished it. Those keys work.
                    }
                }
                None => {}
            }
            self.at("facts wanted")?;
            let info = self.server.info(room)?;
            // An invitation opens more than coming back does. Any that is older than these facts is
            // already waiting, and a newer one makes the server turn our return down.
            let (joined, problem) = self.accept_welcomes(Some(room));
            problem?;
            if joined {
                continue;
            }
            let (_, info) = info.ok_or(Error::NotInRoom)?;
            let MlsMessageBodyIn::GroupInfo(info) = MlsMessageIn::tls_deserialize_exact(&info)?.extract() else {
                return Err(Error::NotInRoom);
            };
            let prepared = self.writing_with_lists(|| self.prepare_return(room, info.clone()));
            if matches!(prepared, Err(Error::Unconfirmed(_))) {
                self.db.execute("INSERT OR IGNORE INTO own VALUES(?1)", [room])?;
            }
            prepared?;
            self.at("return prepared")?;
        }
        Err(Error::Busy)
    }

    fn prepare_return(&self, room: &str, info: openmls::messages::group_info::VerifiableGroupInfo) -> Result<()> {
        let p = Provider::new(&self.db);
        let place = self.place(room)?;
        let underway: bool = self.db.query_row("SELECT EXISTS(SELECT 1 FROM changes WHERE room = ?1)", [room], |r| r.get(0))?;
        if matches!(place, Some((None, _))) && underway {
            return Ok(()); // The other process is doing the same. The caller helps to finish that one.
        }
        if let Some(mut old) = MlsGroup::load(p.storage(), &group_id(room))? {
            if matches!(place, Some((Some(_), false))) && old.is_active() {
                return Ok(()); // The other process has just finished. Those keys can still read what came since.
            }
            if !old.is_active() {
                self.hold(room)?;
            }
            old.delete(p.storage()).map_err(mls)?;
        }
        let (group, bundle) = MlsGroup::external_commit_builder()
            .with_config(config())
            .skip_lifetime_validation()
            .build_group(&p, info, self.credential()?)
            .map_err(mls)?
            .leaf_node_parameters(LeafNodeParameters::builder().with_capabilities(abilities()).build())
            .load_psks(p.storage())
            .map_err(mls)?
            .build(p.rand(), p.crypto(), &self.signer()?, |_| true)
            .map_err(mls)?
            .finalize(&p)
            .map_err(mls)?;
        if group.group_id() != &group_id(room) {
            return Err(Error::NotAllowed("facts about a different room"));
        }
        // Whoever made the room has not brought this person in yet.
        if !self.is_modified() && !record(group.extensions())?.get(&self.account).is_some_and(|s| s.here) {
            return Err(Error::NotInRoom);
        }
        self.check_entry(room, &group, None)?;
        self.enter(room, None, &group)?;
        let (commit, _, info) = bundle.into_messages();
        let info = info.map(|i| i.to_bytes()).transpose().map_err(mls)?;
        self.db.execute("INSERT INTO changes VALUES(?1, ?2, ?3, '[]', NULL, NULL, ?4)", params![room, new_id(), commit.to_bytes().map_err(mls)?, info])?;
        Ok(())
    }

    /// Sends a stored return, if there is one. False if it came too late and must be made again.
    /// Never picks up an ordinary change, which the other process may have stored since.
    fn resume_return(&mut self, room: &str) -> Result<bool> {
        let stored: Option<(String, Vec<u8>, Option<Vec<u8>>)> = self.db
            .query_row("SELECT c.id, bytes, info FROM changes c JOIN rooms r ON r.id = room WHERE room = ?1 AND people IS NULL AND cursor IS NULL", [room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let Some((id, bytes, info)) = stored else { return Ok(false) };
        let posted = self.server.post(&Outgoing { room, id: &id, account: &self.account, device: &self.key, bytes: &bytes, people: None, welcome: None, info: info.as_deref(), notify: false, call: None })?;
        self.at("return posted")?;
        let refused = posted == Posted::Refused;
        let done = self.writing(|| match posted {
            Posted::Refused => {
                // We no longer belong there. Stop trying, as after any other removal.
                if self.db.execute("DELETE FROM changes WHERE room = ?1 AND id = ?2", [room, &id])? == 1 {
                    let p = Provider::new(&self.db);
                    load(&p, room)?.delete(p.storage()).map_err(mls)?;
                    self.db.execute("UPDATE rooms SET turned_away = 1 WHERE id = ?1", [room])?;
                }
                Ok(false)
            }
            Posted::Stale => {
                self.db.execute("DELETE FROM changes WHERE room = ?1 AND id = ?2", [room, &id])?;
                Ok(false)
            }
            Posted::Accepted(seq) => {
                let before: Option<Option<i64>> = self.db
                    .query_row("SELECT before FROM rooms WHERE id = ?1 AND cursor IS NULL AND EXISTS(SELECT 1 FROM changes c WHERE c.room = ?1 AND c.id = ?2)", [room, &id], |r| r.get(0)).optional()?;
                if let Some(before) = before {
                    if let Some(last) = before {
                        self.note_gap(room, last, seq)?;
                    }
                    self.db.execute("UPDATE rooms SET cursor = ?2, before = NULL WHERE id = ?1", params![room, seq - 1])?;
                    self.db.execute("INSERT OR IGNORE INTO spans VALUES(?1, ?2, ?2)", params![room, seq])?;
                    let group = load(&Provider::new(&self.db), room)?;
                    let now_there = record(group.extensions())?;
                    // Our own entry has no line, so its place is free.
                    if let Some(change) = self.changed_meanwhile(room, seq, &now_there)? {
                        self.note(room, seq, now() * 1000, "", "people", &change)?;
                    }
                    self.entered(room, group.epoch(), &now_there)?;
                }
                Ok(matches!(self.place(room)?, Some((Some(_), _))))
            }
        })?;
        if refused { Err(Error::Refused) } else { Ok(done) }
    }

    // ---- sending ----

    /// Stores the message, then tries to send it. An error means that it was not stored.
    pub fn send(&mut self, room: &str, text: &str) -> Result<Sent> {
        self.send_as(room, &new_id(), "", text)
    }

    /// The same with an id from outside, and for things other than messages. Repeating it is safe.
    pub fn send_as(&mut self, room: &str, id: &str, kind: &str, text: &str) -> Result<Sent> {
        let id = id.to_owned();
        let text = &if self.is_modified() { text.into() } else { text.replace('\0', "") };
        self.writing(|| self.store(room, &id, kind, text, 0))?;
        let waiting = self.at("stored").and_then(|()| self.flush(room)).err();
        // Another process may have entered the room anew in the meantime, which holds it back.
        let held: bool = self.db.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id = ?1)", [&id], |r| r.get(0))?;
        Ok(Sent { id, waiting: waiting.or(held.then_some(Error::Held)) })
    }

    /// Tests only: a message as an attacker's app could make it.
    #[cfg(debug_assertions)]
    pub fn send_forged(&mut self, room: &str, id: &str, kind: &str, text: &str, of: i64) -> Result<()> {
        self.writing(|| self.store(room, id, kind, text, of))?;
        self.flush(room)
    }

    fn store(&self, room: &str, id: &str, kind: &str, text: &str, of: i64) -> Result<()> {
        if self.db.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id = ?1) OR EXISTS(SELECT 1 FROM opened WHERE room = ?2 AND id = ?1)", [id, room], |r| r.get(0))? {
            return Ok(());
        }
        if !load(&Provider::new(&self.db), room)?.is_active() || self.db.query_row("SELECT left FROM rooms WHERE id = ?1", [room], |r| r.get(0))? {
            return Err(Error::Evicted);
        }
        let (n, void): (i64, i64) = self.db.query_row("UPDATE rooms SET sent = sent + 1 WHERE id = ?1 RETURNING sent, void", [room], |r| Ok((r.get(0)?, r.get(1)?)))?;
        self.db.execute("UPDATE rooms SET void = 0 WHERE id = ?1", [room])?;
        let body = serde_json::to_string(&Body { id: id.into(), n, text: text.into(), kind: kind.into(), of, void, seen: self.seen.clone() })?;
        self.db.execute("INSERT INTO outbox(room, id, body) VALUES(?1, ?2, ?3)", params![room, id, body])?;
        Ok(())
    }

    /// Does not try to send this one any more. If it had left already and arrives after all, it is
    /// still shown as sent. True if it is known not to have arrived so far.
    pub fn take_back(&mut self, id: &str) -> Result<bool> {
        if self.accepted.contains(id) {
            return Ok(false);
        }
        self.take_back_but(id, 0)
    }

    /// Whether it may have left this device without having been seen in its room so far.
    pub fn in_doubt(&self, id: &str) -> Result<bool> {
        Ok(self.db.query_row("SELECT EXISTS(SELECT 1 FROM outbox WHERE id = ?1 AND sealed IS NOT NULL)", [id], |r| r.get(0))?)
    }

    /// What it says, if it has arrived.
    pub fn arrived(&self, room: &str, id: &str) -> Result<Option<String>> {
        Ok(self.db.query_row("SELECT text FROM opened WHERE room = ?1 AND id = ?2", [room, id], |r| r.get(0)).optional()?)
    }

    /// `kept`: how many of the numbers it called void will be used after all.
    fn take_back_but(&mut self, id: &str, kept: i64) -> Result<bool> {
        self.writing(|| {
            let held: Option<(String, String, i64)> = self.db.query_row("UPDATE outbox SET held = 2 WHERE id = ?1 AND held = 0 RETURNING room, body, n", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            if let Some((room, body, n)) = held {
                let void = 1 + serde_json::from_str::<Body>(&body)?.void - kept;
                // The next one to arrive says so, which may be waiting already.
                let next: Option<(i64, String)> = self.db.query_row(
                    "SELECT n, body FROM outbox WHERE room = ?1 AND held = 0 AND n > ?2 AND sealed IS NULL ORDER BY n LIMIT 1",
                    params![room, n], |r| Ok((r.get(0)?, r.get(1)?)),
                ).optional()?;
                if let Some((n, body)) = next {
                    let mut body: Body = serde_json::from_str(&body)?;
                    body.void += void;
                    self.db.execute("UPDATE outbox SET body = ?2 WHERE n = ?1", params![n, serde_json::to_string(&body)?])?;
                } else {
                    self.db.execute("UPDATE rooms SET void = void + ?2 WHERE id = ?1", params![room, void])?;
                }
            }
            // Also true if it was taken back before.
            Ok(!self.db.query_row("SELECT EXISTS(SELECT 1 FROM opened WHERE id = ?1)", [id], |r| r.get::<_, bool>(0))?)
        })
    }

    /// What the group is called, as far as this device knows.
    pub fn title(&self, room: &str) -> Result<Option<String>> {
        Ok(self.titled(room)?.map(|(t, _)| t))
    }

    fn titled(&self, room: &str) -> Result<Option<(String, i64)>> {
        Ok(self.db.query_row("SELECT text, origin FROM opened WHERE room = ?1 AND kind IN ('title', 'title_again') ORDER BY origin DESC, seq = origin DESC, seq DESC LIMIT 1", [room], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// Takes out whoever left, tells the group's name to devices that came after it was given, and sends whatever else
    /// was left behind when the app was stopped.
    pub fn catch_up(&mut self) -> Result<()> {
        let mut problem = Ok(());
        for room in self.room_ids("cursor IS NOT NULL AND NOT left AND NOT cut_off AND (tell OR id IN (SELECT room FROM outbox WHERE held = 0) OR id IN (SELECT room FROM leaving))")? {
            let done = self.is_active(&room).and_then(|active| {
                if !active {
                    return Ok(());
                }
                // Until someone does this, the server keeps delivering to whoever left.
                let mut q = self.db.prepare("SELECT account FROM leaving WHERE room = ?1")?;
                let leaving: Vec<String> = q.query_map([&room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                drop(q);
                let people = self.people(&room)?;
                if leaving.iter().any(|a| people.contains(a)) {
                    self.change(&room, &[], &[])?;
                }
                self.writing(|| {
                    if self.db.execute("UPDATE rooms SET tell = 0 WHERE id = ?1 AND tell", [&room])? == 1
                        && let Some((title, of)) = self.titled(&room)?
                    {
                        self.store(&room, &new_id(), TITLE_AGAIN, &title, of)?;
                    }
                    Ok(())
                })?;
                self.flush(&room)
            });
            // That waits until the record can be asked, and is no trouble.
            if problem.is_ok() && !matches!(done, Err(Error::Unproven(_))) {
                problem = done;
            }
        }
        problem
    }

    /// Takes the newest list of this person's own devices, and brings new ones into every room this
    /// device is in, and removed ones out. They trust us, so their owner need not confirm anyone.
    pub fn settle_devices(&mut self, list: &DeviceList) -> Result<()> {
        if list.account != self.account {
            return Err(Error::BadList);
        }
        self.accept_list(list)?;
        let mut problem = Ok(());
        for room in self.room_ids("cursor IS NOT NULL AND NOT left AND NOT cut_off")? {
            let behind = self.remembered(&room)?.is_some_and(|(_, r)| r.get(&self.account).is_some_and(|s| s.here && s.version < list.version()));
            if behind && self.is_active(&room)?
                && let Err(e) = self.change(&room, &[], &[]) && problem.is_ok()
            {
                problem = Err(e);
            }
        }
        problem
    }

    /// Says goodbye. The others then remove this person. It contains nothing secret, so it needs
    /// nobody's newest devices: a doubt about someone there is no reason to have to stay.
    /// If it fails, it is taken back.
    pub fn leave(&mut self, room: &str) -> Result<()> {
        if self.has_left(room)? {
            return Ok(());
        }
        let id = format!("leave-{}", new_id());
        let others = self.writing(|| {
            // Whatever else is still waiting here will not follow, so nobody has to look for it.
            let others = self.waiting_numbers(room)?;
            self.db.execute("UPDATE rooms SET void = void + ?2 WHERE id = ?1", params![room, others])?;
            self.store(room, &id, LEAVE, "", 0)?;
            Ok(others)
        })?;
        match self.post_goodbye(room, &id) {
            Err(e) if self.take_back_but(&id, others)? => Err(e),
            _ => Ok(()),
        }
    }

    fn post_goodbye(&mut self, room: &str, id: &str) -> Result<()> {
        for _ in 0..ATTEMPTS {
            self.sync_room(room)?;
            if self.has_left(room)? {
                return Ok(());
            }
            if !self.is_active(room)? {
                return Err(Error::Evicted);
            }
            if self.resume_change(room)? {
                continue;
            }
            let Some((id, bytes, ..)) = self.writing(|| self.seal(room, Some(id)))? else { return Err(Error::Held) };
            let posted = self.server.post(&Outgoing { room, id: &id, account: &self.account, device: &self.key, bytes: &bytes, people: None, welcome: None, info: None, notify: false, call: None })?;
            self.at("goodbye posted")?;
            match posted {
                Posted::Refused => return Err(Error::Refused),
                Posted::Stale => {}
                Posted::Accepted(seq) => {
                    // It has arrived, whatever happens to the rest.
                    let _ = self.sync_room(room);
                    return self.writing(|| self.record_sent(room, &id, seq, now() * 1000));
                }
            }
        }
        Err(Error::Busy)
    }

    /// The person does not want to be in this room. Kept until the others have been told, which is
    /// what `refuse` does.
    pub fn set_declined(&mut self, room: &str, declined: bool) -> Result<()> {
        self.db.execute(if declined { "INSERT OR IGNORE INTO declined VALUES(?1)" } else { "DELETE FROM declined WHERE room = ?1" }, [room])?;
        Ok(())
    }

    pub fn declined(&self) -> Result<Vec<String>> {
        let mut q = self.db.prepare("SELECT room FROM declined ORDER BY room")?;
        Ok(q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Goes into a declined room only to say goodbye: that is the one way for the others to know that
    /// it really came from this person. Who is there does not matter for that.
    pub fn refuse_room(&mut self, room: &str) -> Result<()> {
        // If this person left before, the others may have let them go and somebody asked anew.
        if self.has_left(room)? {
            match self.sync_room(room) {
                Err(Error::Server(404, _) | Error::CutOff) => {}
                r => r?,
            }
        }
        // Said, and nobody has acted on it yet. In a room that can no longer be read, nobody knows.
        let said = |d: &Self| Ok::<_, Error>(d.has_left(room)? && d.is_active(room)? && !matches!(d.place(room)?, Some((_, true))));
        for _ in 0..5 {
            if self.is_inside(room)? || said(self)? {
                break;
            }
            match self.come_back(room) {
                Err(Error::Unconfirmed(who)) => self.confirm(room, &who.iter().map(String::as_str).collect::<Vec<_>>())?,
                // Taken out in the meantime.
                Err(Error::Refused | Error::Evicted) => break,
                done => done?,
            }
        }
        if !self.is_inside(room)? && !said(self)? && self.server.epoch(room)?.is_some() {
            return Err(Error::NotInRoom); // Still listed there, so try again later.
        }
        match if self.is_inside(room)? { self.leave(room) } else { Ok(()) } {
            Err(Error::Refused | Error::Evicted) | Ok(()) => {}
            e => return e,
        }
        // The server says that it is done. This device cannot see that.
        if self.is_inside(room)? {
            return Err(Error::NotInRoom);
        }
        self.writing(|| {
            for table in ["declined", "invitations", "own", "confirmed", "accepted"] {
                self.db.execute(&format!("DELETE FROM {table} WHERE room = ?1"), [room])?;
            }
            Ok(())
        })
    }

    /// Removes what was said in a room that this person is no longer in. What protects against being
    /// shown an older state of the room stays.
    pub fn forget_room(&mut self, room: &str) -> Result<()> {
        if self.is_inside(room)? {
            return Err(Error::NotAllowed("still in this room"));
        }
        self.writing(|| {
            // The goodbye itself may lie behind what was read.
            self.db.execute(
                "INSERT INTO erased SELECT ?1, max(coalesce((SELECT MAX(hi) FROM spans WHERE room = ?1), 0), coalesce((SELECT MAX(seq) FROM opened WHERE room = ?1), 0))
                 WHERE true ON CONFLICT DO UPDATE SET upto = max(upto, excluded.upto)",
                [room],
            )?;
            for table in ["opened", "outbox"] {
                self.db.execute(&format!("DELETE FROM {table} WHERE room = ?1"), [room])?;
            }
            self.db.execute("UPDATE rooms SET left = 1 WHERE id = ?1", [room])?;
            Ok(())
        })
    }

    /// A change could not be accepted there, so nothing after it can be read until this device enters anew.
    pub fn is_cut_off(&self, room: &str) -> Result<bool> {
        Ok(matches!(self.place(room)?, Some((_, true))) && !self.has_left(room)?)
    }

    /// Of this kind, stored but not known to have arrived: ids and texts.
    /// With `hopeless`, also those that were taken back.
    pub fn pending(&self, room: &str, kind: &str, hopeless: bool) -> Result<Vec<(String, String)>> {
        let mut q = self.db.prepare("SELECT body FROM outbox WHERE room = ?1 AND (held = 0 OR held = 2 AND ?2) ORDER BY n")?;
        let bodies: Vec<String> = q.query_map(params![room, hopeless], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let all = bodies.iter().map(|b| Ok(serde_json::from_str::<Body>(b)?)).collect::<Result<Vec<_>>>()?;
        Ok(all.into_iter().filter(|b| b.kind == kind).map(|b| (b.id, b.text)).collect())
    }

    /// Everyone in the room, by account. Empty if this device is not inside.
    pub fn people(&self, room: &str) -> Result<Vec<String>> {
        if !matches!(self.place(room)?, Some((Some(_), _))) {
            return Ok(vec![]);
        }
        Ok(self.remembered(room)?.map_or(vec![], |(_, r)| here(&r).cloned().collect()))
    }

    /// Whether messages can be sent here now.
    pub fn is_inside(&self, room: &str) -> Result<bool> {
        let open: Option<bool> = self.db.query_row("SELECT cursor IS NOT NULL AND NOT cut_off AND NOT left FROM rooms WHERE id = ?1", [room], |r| r.get(0)).optional()?;
        Ok(open == Some(true) && self.is_active(room)?)
    }

    pub fn has_left(&self, room: &str) -> Result<bool> {
        Ok(self.db.query_row("SELECT left FROM rooms WHERE id = ?1", [room], |r| r.get(0)).optional()?.unwrap_or(false))
    }

    /// The friends of this person. Someone who no longer is one cannot bring this device anywhere.
    pub fn set_friends(&mut self, accounts: &[String]) -> Result<()> {
        let mut q = self.db.prepare("SELECT account FROM friends")?;
        let known: BTreeSet<String> = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        drop(q);
        for gone in known.iter().filter(|k| !accounts.contains(k)) {
            self.db.execute("DELETE FROM friends WHERE account = ?1", [gone])?;
        }
        let mut problem = Ok(());
        for new in accounts.iter().filter(|a| !known.contains(*a)) {
            if let Err(e) = self.befriend(new) && problem.is_ok() {
                problem = Err(e);
            }
        }
        problem
    }

    /// Sends everything that is still waiting, for instance after a crash or without a connection.
    /// One that the server will never take does not hold up the rest. It counts as taken back, and
    /// its error is returned at the end.
    pub fn flush(&mut self, room: &str) -> Result<()> {
        let (mut in_vain, mut hopeless) = (0, Ok(()));
        while in_vain < ATTEMPTS {
            // Never seal anything for a device its owner has removed.
            self.change(room, &[], &[])?;
            if !self.too_old.is_empty() {
                let next: Option<String> = self.db.query_row("SELECT id FROM outbox WHERE room = ?1 AND held = 0 ORDER BY n LIMIT 1", [room], |r| r.get(0)).optional()?;
                if next.is_some_and(|id| self.too_old.contains(&id)) {
                    return Err(Error::Busy);
                }
            }
            let Some((id, bytes, notify, call)) = self.writing(|| self.seal(room, None))? else { return hopeless };
            let posted = match self.server.post(&Outgoing { room, id: &id, account: &self.account, device: &self.key, bytes: &bytes, people: None, welcome: None, info: None, notify, call: call.as_deref() }) {
                Err(e @ Error::Server(400 | 413, _)) => {
                    self.take_back(&id)?;
                    hopeless = Err(e);
                    continue;
                }
                p => p?,
            };
            self.at("message posted")?;
            match posted {
                Posted::Refused => return Err(Error::Refused),
                Posted::Stale => {
                    in_vain += 1;
                    self.sync_room(room)?;
                }
                Posted::Accepted(seq) => {
                    in_vain = 0;
                    self.accepted.insert(id.clone());
                    self.sync_room(room)?;
                    // It normally came back just now. It cannot if we re-entered the room after its place.
                    self.writing(|| match self.place(room)? {
                        Some((Some(cursor), _)) if cursor >= seq => self.record_sent(room, &id, seq, now() * 1000),
                        _ => Ok(()),
                    })?;
                }
            }
        }
        Err(Error::Busy)
    }

    pub fn waiting(&self, room: &str) -> Result<i64> {
        Ok(self.db.query_row("SELECT count(*) FROM outbox WHERE room = ?1 AND held = 0", [room], |r| r.get(0))?)
    }

    /// Written before we were removed and invited again. The person decides whether to send them anew.
    pub fn unsent(&self, room: &str) -> Result<Vec<String>> {
        let mut q = self.db.prepare("SELECT body FROM outbox WHERE room = ?1 AND held = 1 ORDER BY n")?;
        let bodies: Vec<String> = q.query_map([room], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        bodies.iter().map(|b| Ok(serde_json::from_str::<Body>(b)?.text)).collect()
    }

    /// The next one that is waiting, or the one with this id.
    fn seal(&self, room: &str, only: Option<&str>) -> Result<Option<Sealed>> {
        type Row = (String, String, Option<i64>, Option<Vec<u8>>);
        let next: Option<Row> = self.db
            .query_row("SELECT id, body, epoch, sealed FROM outbox WHERE room = ?1 AND held = 0 AND (?2 IS NULL OR id = ?2) ORDER BY n LIMIT 1", params![room, only], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        let Some((id, body, epoch, sealed)) = next else { return Ok(None) };
        // Right here, because somebody may have come in since the person pressed "send".
        if let (Some(gate), None) = (&self.gate, only) {
            for who in self.people(room)? {
                if who != self.account && !keys::is_bot(&who) && gate.get(&who).cloned() != self.known_list(&who)?.map(|l| l.person) {
                    return Err(Error::Unproven(who));
                }
            }
        }
        let said: Body = serde_json::from_str(&body)?;
        let notify = RINGS.contains(&said.kind.as_str());
        let call = (said.kind == "call").then(|| serde_json::from_str::<serde_json::Value>(&said.text).ok()?["call"].as_str().map(str::to_owned)).flatten();
        let p = Provider::new(&self.db);
        let mut group = load(&p, room)?;
        let now = group.epoch().as_u64() as i64;
        if let (Some(e), Some(s)) = (epoch, sealed)
            && e == now
        {
            return Ok(Some((id, s, notify, call)));
        }
        let bytes = group.create_message(&p, &self.signer()?, body.as_bytes()).map_err(mls)?.to_bytes().map_err(mls)?;
        self.db.execute("UPDATE outbox SET epoch = ?2, sealed = ?3 WHERE id = ?1", params![id, now, bytes])?;
        Ok(Some((id, bytes, notify, call)))
    }

    // ---- reading ----

    pub fn messages(&self, room: &str) -> Result<Vec<Message>> {
        let mut q = self.db.prepare("SELECT seq, id, sender, text, missing FROM opened WHERE room = ?1 AND kind = '' ORDER BY seq")?;
        let rows = q.query_map([room], |r| Ok(Message { seq: r.get(0)?, id: r.get(1)?, from: r.get(2)?, text: r.get(3)?, missing: r.get(4)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn refused(&self, room: &str) -> Result<Vec<(i64, String)>> {
        let mut q = self.db.prepare("SELECT seq, why FROM refused WHERE room = ?1 ORDER BY seq")?;
        Ok(q.query_map([room], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }
}
