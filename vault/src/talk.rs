//! Encrypted chats for the app. Every call may ask the server and wait for it, so the app makes
//! them one after another on a thread of its own. Reading messages needs none of this: see `Vault::page`.

use crate::{Error, Result, Vault, calls, cards, desk, history, photos, replies, stickers};
use e2ee::{Error as Trouble, server::Service, device::{Device, TITLE, new_id}, remote::{GetOnly, Remote, Wire}};
use keys::{DeviceList, Key, hex};
use rusqlite::OpenFlags;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashMap, ffi::{CStr, CString, c_char, c_void}, path::Path, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};
use zeroize::Zeroizing;

/// "On my way" must not arrive hours later. After this the person decides again.
const OLD: i64 = 3600 * 1000;

pub struct Talk<W> {
    pub device: Device<Remote<W>>,
    /// How far this person has read, by room.
    pub reads: HashMap<String, i64>,
    /// The same file, for what the app itself keeps there.
    pub(crate) vault: Vault,
    pub(crate) key: Key,
    pub history: history::State,
    /// False for bots. They have one device for good and keep no copy anywhere.
    pub keeps_history: bool,
    /// Whose key in `device.pins` this person has compared, and which comparison of theirs it was.
    pub sure: HashMap<String, i64>,
    /// The room that the server names for the person and the AI.
    pub desk: Option<String>,
    /// The box for the newest recovery code that the app knows of.
    pub code: Option<keys::CodeBox>,
    /// The ID of everybody the app shows, this person included. Empty for bots, who show nobody.
    pub names: HashMap<String, String>,
    pub(crate) friends: Vec<String>,
    /// Whom the last answers left out, and when.
    pub(crate) unanswered: HashMap<String, i64>,
    /// Since when the app has not said by which ID it shows somebody.
    pub(crate) nameless: HashMap<String, i64>,
    /// When the states that others have told of were last compared.
    pub(crate) compared: i64,
    /// Whom this person could write to once, and who is no friend and in no common room now.
    pub(crate) gone: std::collections::BTreeSet<String>,
    /// Whether everybody was looked up in the public record since this began.
    pub(crate) audited: bool,
    /// When the last `sync` began.
    pub(crate) now: i64,
}

fn passes(r: e2ee::Result<()>, problem: &mut Option<Trouble>) -> Result<()> {
    match r {
        Ok(()) => {}
        Err(e @ Trouble::Db(_)) => return Err(e.into()),
        // Only that message waits, and it goes out as soon as the record can be asked.
        Err(Trouble::Unproven(_)) => {}
        // Nothing else will get through either.
        Err(e @ Trouble::Server(0 | 401, _)) => return Err(e.into()),
        // This is what makes the app try again soon, so nothing else may hide it.
        Err(e @ Trouble::Server(..)) if !matches!(problem, Some(Trouble::Server(..))) => *problem = Some(e),
        Err(e) => {
            problem.get_or_insert(e);
        }
    }
    Ok(())
}

/// The server names the chats between two people, and devices name groups. So nobody can later
/// pass one off as the other.
fn is_between_two(room: &str) -> bool {
    room.contains('-')
}

/// Tells the people this person let in about the polls and plans from before.
fn tell<W: Wire>(d: &mut Device<Remote<W>>, vault: &Vault, room: &str, now: i64) -> Result<()> {
    if is_between_two(room) || !d.is_inside(room)? || d.is_cut_off(room)? {
        return Ok(());
    }
    let owed = cards::to_tell(&vault.0, room, &d.account, now)?;
    if owed.is_empty() {
        return Ok(());
    }
    let waiting: Vec<_> = d.pending(room, cards::AGAIN, true)?.iter().filter_map(|(_, text)| cards::told(text)).collect();
    for text in owed {
        if !cards::told(&text).is_some_and(|t| waiting.contains(&t)) {
            // The server sees the id, so it says nothing.
            d.send_as(room, &new_id(), cards::AGAIN, &text)?;
        }
    }
    Ok(())
}

impl<W: Wire> Talk<W> {
    /// The file must have been opened as a `Vault` before, which notices old copies.
    /// The keys of `device` stay in memory for as long as this does.
    pub fn begin(path: &Path, key: &[u8; 32], wire: W, account: &str, person: &[u8], device: &Key) -> Result<Self> {
        let connect = || Vault::connect(path, key, OpenFlags::SQLITE_OPEN_READ_WRITE);
        let vault = Vault(connect()?);
        let anew: bool = vault.0.query_row("SELECT anew FROM state", [], |r| r.get(0))?;
        let own = Key::from_bytes(&device.to_bytes()).map_err(|_| Trouble::Crypto)?;
        let mut device = Device::over(connect()?, Remote::new(wire), account, person, &device.pair, !anew)?;
        device.seen = vault.ledger_head()?.map(|h| serde_json::to_string(&h)).transpose()?;
        vault.0.execute("UPDATE state SET anew = 0", [])?;
        let mut talk = Self {
            device, vault, key: own, history: history::State::Ready, keeps_history: true, sure: HashMap::new(), desk: None, code: None,
            reads: HashMap::new(), names: HashMap::new(), friends: vec![], audited: false, now: 0,
            unanswered: HashMap::new(), nameless: HashMap::new(), compared: 0, gone: Default::default(),
        };
        talk.open_gate()?;
        Ok(talk)
    }

    /// Fetches everything new, and finishes whatever was interrupted. `mine` is this person's own
    /// device list, `direct` whom each chat between two people is with.
    /// Trouble in one room is returned at the end and does not hold up the others.
    pub fn sync(&mut self, friends: &[String], mine: &str, direct: &HashMap<String, String>, now: i64) -> Result<Option<Trouble>> {
        let mut problem = None;
        self.now = now;
        let d = &mut self.device;
        let old = |v: &Vault| Ok::<_, Error>(v.outgoing()?.into_iter().filter(|o| !o.held && now - o.created_at > OLD).collect::<Vec<_>>());
        d.too_old = old(&self.vault)?.into_iter().map(|o| o.id).collect();
        d.keep_pins()?;
        d.server.look()?;
        self.friends = friends.to_vec();
        self.open_gate()?;
        // Whose key has turned out to be false is not let into anything without asking.
        let mut trusted = vec![];
        for friend in friends {
            if !self.is_exposed(friend)? {
                trusted.push(friend.clone());
            }
        }
        let direct: HashMap<String, String> = direct.iter().filter(|(_, other)| !friends.contains(other) || trusted.contains(other)).map(|(r, o)| (r.clone(), o.clone())).collect();
        let d = &mut self.device;
        let (listed, closed) = (d.server.rooms(), d.server.closed());
        let list: DeviceList = serde_json::from_str(mine)?;
        // First what this person's other devices know. Then this one can judge the rooms it enters.
        match self.read_history(&list, now) {
            Ok(state) => self.history = state,
            Err(Error::Talk(e)) => passes(Err(e), &mut problem)?,
            Err(e) => return Err(e),
        }
        if self.history == history::State::Waiting && self.may_wait(now)? {
            return Ok(Some(Trouble::Busy));
        }
        let d = &mut self.device;
        passes(d.set_friends(&trusted), &mut problem)?;
        for (room, other) in direct.iter().filter(|(r, _)| is_between_two(r)) {
            if !d.knows(room)? {
                // It is called after them, so there is nothing to ask, unless somebody else is there.
                d.confirm(room, &[other])?;
            }
        }
        let mut news = None;
        passes(d.sync(), &mut news)?;
        self.vault.settle()?;
        if let Some(news) = news.filter(|n| !matches!(n, Trouble::CutOff)) {
            passes(Err(news), &mut problem)?; // Being cut off is seen to below.
        }
        for item in old(&self.vault)? {
            // Unless its room has been read to the end, it may have arrived.
            if !d.behind.contains(&item.room_id) && d.take_back(&item.id)? {
                self.vault.hold(&item.id)?;
            }
        }
        passes(d.settle_devices(&list), &mut problem)?;
        for room in d.declined()? {
            if is_between_two(&room) {
                d.set_declined(&room, false)?;
            } else if listed.contains(&room) || d.is_inside(&room)? {
                match d.refuse_room(&room) {
                    Err(e @ (Trouble::Db(_) | Trouble::Server(..))) => passes(Err(e), &mut problem)?,
                    // Tried again next time. Until then the room stays closed here.
                    _ => {}
                }
            } else {
                passes(d.decline(&room), &mut problem)?;
                d.set_declined(&room, false)?;
            }
        }
        for (room, _) in d.invitations()? {
            if !listed.contains(&room) {
                // Taken back. The server keeps the invitation, so look whether it is a new one.
                d.server.look()?;
                if !d.server.rooms().contains(&room) {
                    passes(d.decline(&room), &mut problem)?;
                }
            }
        }
        if let Some(room) = self.desk.as_ref().filter(|r| listed.contains(*r) && !is_between_two(r))
            && !d.knows(room)?
        {
            // If another device has made it already, this one goes in below like anywhere else.
            match d.create_room(room, &[]) {
                Ok(_) | Err(Trouble::Unconfirmed(_)) => {}
                Err(e) => passes(Err(e), &mut problem)?,
            }
        }
        for room in &listed {
            if !d.knows(room)? || d.is_cut_off(room)? {
                // Another device of this person is in there. Or nobody has made the keys yet.
                match d.come_back_or_ask(room) {
                    Err(Trouble::NotInRoom | Trouble::Refused) => {}
                    r => passes(r, &mut problem)?,
                }
            }
            if let Some(other) = direct.get(room)
                && is_between_two(room) && d.is_inside(room)? && d.people(room)? == [d.account.clone()]
            {
                // Stopped after making the room and before bringing them in.
                match d.change(room, &[other], &[]) {
                    // No longer friends.
                    Err(Trouble::Server(403, _)) => {}
                    r => passes(r, &mut problem)?,
                }
            }
        }
        for room in &listed {
            // Whoever's account is over cannot say goodbye any more.
            if !is_between_two(room) && d.is_inside(room)? {
                let here = d.people(room)?;
                let gone: Vec<&str> = closed.iter().filter(|c| here.contains(c)).map(String::as_str).collect();
                if !gone.is_empty() {
                    passes(d.change(room, &[], &gone), &mut problem)?;
                }
            }
        }
        for item in old(&self.vault)? {
            // Its room may be readable again by now.
            if d.read(&item.room_id).is_ok() && d.take_back(&item.id)? {
                self.vault.hold(&item.id)?;
            }
        }
        match self.audit(&list, now) {
            Err(Error::Talk(e)) => passes(Err(e), &mut problem)?,
            r => r?,
        }
        // Nothing from before goes to somebody whose key may be a false one.
        let mut proven = vec![];
        for room in &listed {
            let people = self.device.people(room)?;
            if self.unproven(&people)?.is_empty() {
                proven.push(room);
            }
        }
        let d = &mut self.device;
        for room in &proven {
            match tell(d, &self.vault, room, now) {
                Err(Error::Talk(e)) => passes(Err(e), &mut problem)?,
                r => r?,
            }
        }
        passes(d.catch_up(), &mut problem)?;
        self.vault.settle()?;
        for room in &listed {
            match self.resend(room, &list, &closed, now, proven.contains(&room)) {
                Err(Error::Talk(e)) => passes(Err(e), &mut problem)?,
                r => r?,
            }
        }
        // Before it goes into the history: some of it may have been sent again just now.
        self.vault.settle()?;
        self.save(&list, now, &mut problem)?;
        Ok(problem)
    }

    /// Puts what is new into the person's history.
    fn save(&mut self, list: &DeviceList, now: i64, problem: &mut Option<Trouble>) -> Result<()> {
        match self.write_history(list, now) {
            Ok(state) => self.history = state,
            // Never a reason to say that a message did not arrive.
            Err(Error::Talk(e)) => passes(Err(e), problem)?,
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// Right after sending: if this phone breaks now, nobody else has what was just written.
    /// True if everything is in the history.
    pub fn keep_history(&mut self, mine: &str, now: i64) -> Result<bool> {
        let list: DeviceList = serde_json::from_str(mine)?;
        self.history = self.write_history(&list, now)?;
        Ok(self.history == history::State::Ready)
    }

    /// Everything the list of chats shows, from this device alone.
    pub fn overview(&self) -> Result<Value> {
        let mut rooms = serde_json::Map::new();
        let mut query = self.vault.0.prepare("SELECT id FROM rooms")?;
        let ids: Vec<String> = query.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in ids {
            let d = &self.device;
            rooms.insert(id.clone(), json!({
                "title": d.title(&id)?, "people": d.people(&id)?, "inside": d.is_inside(&id)?, "left": d.has_left(&id)?,
                "ask": [], "since": self.vault.since(&id)?, "last": self.vault.last(&id, &d.account)?,
                "own": false, "behind": d.behind.contains(&id), "call": self.vault.open_call(&id, &d.account)?,
                "plans": self.vault.plans(&id)?, "tasks": desk::read(&self.vault.0, &id)?.tasks,
                "unread": self.vault.unread(&id, &d.account, self.reads.get(&id).copied().unwrap_or(0))?,
            }));
        }
        for (room, who) in self.device.invitations()? {
            let own = self.device.is_own(&room)?;
            let view = rooms.entry(room).or_insert_with(|| json!({ "title": null, "people": [], "inside": false, "left": false, "since": null, "last": null, "unread": 0, "plans": [], "tasks": [], "behind": false, "own": false }));
            (view["ask"], view["own"]) = (who.split(", ").collect(), json!(own));
            if view["inside"] == false {
                // Who was there before says nothing about now, nor does having left before.
                (view["left"], view["people"]) = (json!(false), json!([]));
            }
        }
        for room in self.device.declined()? {
            if let Some(view) = rooms.get_mut(&room) {
                (view["ask"], view["left"], view["inside"]) = (json!([]), json!(true), json!(false));
            }
        }
        Ok(Value::Object(rooms))
    }

    /// Gets this device into the chat, making it if nobody has. `with`: the other one of two.
    fn enter(&mut self, room: &str, with: Option<&str>) -> e2ee::Result<()> {
        let d = &mut self.device;
        let Some(other) = with else {
            return if d.is_inside(room)? { Ok(()) } else { Err(Trouble::NotInRoom) };
        };
        if !is_between_two(room) {
            return Err(Trouble::NotAllowed("a group is not a chat between two"));
        }
        // The person chose whom to write to, so an invitation from there needs no further question.
        d.befriend(other)?;
        if !d.create_room(room, &[other])? && !d.is_inside(room)? {
            d.come_back(room)?;
            // Asks who is there, if it is not whom it should be.
            d.create_room(room, &[other])?;
        }
        if !d.people(room)?.iter().any(|p| p == other) {
            d.change(room, &[other], &[])?;
        }
        Ok(())
    }

    /// What is meant for the AI must not land in front of anybody. The server names the room, so it
    /// could name one that somebody else has made, or one from which everybody has gone.
    pub fn check_desk(&mut self, room: &str) -> Result<()> {
        let d = &mut self.device;
        if is_between_two(room) {
            return Err(Trouble::NotAllowed("the desk is not between two").into());
        }
        if !d.is_inside(room)? {
            return Err(Trouble::NotInRoom.into());
        }
        let others: bool = self.vault.0.query_row("SELECT EXISTS(SELECT 1 FROM opened WHERE room = ?1 AND (sender NOT IN ('', ?2) OR kind IN ('title', 'leave')))", [room, &d.account], |r| r.get(0))?;
        if others || d.people(room)? != [d.account.clone()] {
            return Err(Trouble::NotAllowed("somebody else is or was here").into());
        }
        Ok(())
    }

    /// Keys of people that this person's devices know.
    pub fn vault_keys(&self) -> Value {
        self.vault.people_keys().unwrap_or_default()
    }

    /// Safe to repeat with the same id. An error means that it has not left, or that nobody can tell.
    pub fn send(&mut self, id: &str, room: &str, with: Option<&str>, kind: &str, text: &str) -> Result<()> {
        if !cards::is_valid(kind, text) || !desk::is_valid(kind, text) || !photos::is_valid(kind, text) || !stickers::is_valid(kind, text) || !calls::is_valid(kind, text) || !replies::is_valid(kind, text) {
            return Err(Trouble::NotAllowed("nobody could read this").into());
        }
        if kind == replies::UNSEND && !replies::is_mine(&self.vault.0, room, text)? {
            return Err(Trouble::NotAllowed("only whoever said it can take it back").into());
        }
        if kind == TITLE && self.desk.as_deref() == Some(room) {
            // A name is the mark of a group, and `check_desk` would refuse the room from then on.
            return Err(Trouble::NotAllowed("this room has no name").into());
        }
        if let Some(other) = with
            && !self.names.is_empty() && !self.names.contains_key(other) && !keys::is_bot(other) && !self.device.sure.contains(other)
        {
            // The app has not said yet by which ID it shows them, so nobody can look whose that is.
            return Err(Trouble::Unproven(other.into()).into());
        }
        self.enter(room, with)?;
        self.device.check_people(room)?;
        self.prove(room)?;
        let mut waiting = self.device.send_as(room, id, kind, text)?.waiting;
        // Somebody came in, or has a new key, since they were looked up.
        for _ in 0..3 {
            if !matches!(waiting, Some(Trouble::Unproven(_))) {
                break;
            }
            self.prove(room)?;
            waiting = self.device.flush(room).err();
        }
        self.vault.settle()?;
        waiting.map_or(Ok(()), |e| Err(e.into()))
    }

    /// Keeps a message from going out until the person decides. False if it has arrived already.
    pub fn hold(&mut self, id: &str) -> Result<bool> {
        let kept = self.device.take_back(id)?;
        if kept {
            self.vault.hold(id)?;
        }
        Ok(kept)
    }

    /// For what the person was told has failed: it must not go out later after all.
    /// `Error::Unsure` if nobody can tell. Then the next try passes the ids of those before it as
    /// `tried`, and whichever of them arrived counts.
    pub fn now_or_never(&mut self, id: &str, room: &str, with: Option<&str>, kind: &str, text: &str, tried: &[String]) -> Result<()> {
        if tried.iter().map(|t| self.device.in_doubt(t)).collect::<e2ee::Result<Vec<_>>>()?.contains(&true) {
            self.device.read(room)?;
        }
        let mut arrived = vec![];
        for t in tried {
            if let Some(said) = self.device.arrived(room, t)? {
                arrived.push((t, said));
            }
        }
        if [cards::POLL, cards::PLAN].contains(&kind) {
            let live: Vec<String> = cards::all(&self.vault.0, room)?.into_values().filter(|c| !c.cancelled).map(|c| c.id).collect();
            arrived.retain(|(t, _)| live.contains(t));
            let good = arrived.iter().rposition(|(_, said)| said == text).map(|n| arrived.remove(n));
            // The person has corrected those since.
            for (t, _) in arrived {
                self.now_or_never(&new_id(), room, with, cards::CANCEL, &json!({ "card": t }).to_string(), &[])?;
            }
            if good.is_some() {
                return Ok(());
            }
        } else if arrived.last().is_some_and(|(_, said)| said == text) {
            return Ok(()); // An earlier one would not count, because the last one does.
        }
        if kind == cards::SET && cards::is_cancelled(&self.vault.0, room, text)? {
            return Err(Error::Cancelled);
        }
        let Err(e) = self.send(id, room, with, kind, text) else { return Ok(()) };
        if !self.device.take_back(id)? {
            return Ok(());
        }
        if matches!(e, Error::Talk(Trouble::Server(..))) && self.device.in_doubt(id)? {
            if self.device.read(room).is_err() {
                return Err(Error::Unsure);
            }
            if self.device.arrived(room, id)?.is_some() {
                return Ok(());
            }
        }
        Err(e)
    }

    /// Makes a group. Safe to repeat with the same room, also with another name or other people.
    pub fn create(&mut self, room: &str, title: &str, people: &[String]) -> Result<()> {
        let title = title.replace('\0', "");
        // Otherwise there would be a group that nobody can be told the name of.
        self.prove_all(people)?;
        let d = &mut self.device;
        if !d.is_inside(room)? {
            d.create_room(room, &people.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        let here = d.people(room)?;
        let missing: Vec<&str> = people.iter().filter(|p| !here.contains(p)).map(String::as_str).collect();
        let extra: Vec<&str> = here.iter().filter(|p| **p != d.account && !people.contains(p)).map(String::as_str).collect();
        if !missing.is_empty() || !extra.is_empty() {
            d.change(room, &missing, &extra)?;
        }
        let mut id = format!("name-{room}");
        for (old, text) in d.pending(room, TITLE, false)? {
            if text == title {
                return self.send(&old, room, None, TITLE, &title);
            }
            d.take_back(&old)?;
            id = format!("name-{}", new_id());
        }
        if let Some(now) = d.title(room)? {
            if now == title {
                return Ok(());
            }
            id = format!("name-{}", new_id());
        }
        self.send(&id, room, None, TITLE, &title)
    }

    pub fn change(&mut self, room: &str, add: &[String], remove: &[String]) -> Result<()> {
        if self.desk.as_deref() == Some(room) {
            return Err(Trouble::NotAllowed("nobody else belongs there").into());
        }
        let names = |v: &[String]| v.iter().map(String::as_str).map(String::from).collect::<Vec<_>>();
        let (add, remove) = (names(add), names(remove));
        self.device.change(room, &add.iter().map(String::as_str).collect::<Vec<_>>(), &remove.iter().map(String::as_str).collect::<Vec<_>>())?;
        passes(self.device.catch_up(), &mut None)
    }

    /// If something there cannot be read or trusted, the others cannot be told now. This person is
    /// out all the same: the room is closed here, and `sync` goes on trying to tell them.
    pub fn leave(&mut self, room: &str) -> Result<()> {
        use Trouble::*;
        if is_between_two(room) || self.desk.as_deref() == Some(room) {
            return Err(NotAllowed("this chat has no exit").into());
        }
        match self.device.leave(room) {
            Err(e @ (Db(_) | Server(..) | Busy | Held)) => Err(e.into()),
            // Unless they were brought in again, and this device cannot follow yet.
            Err(e @ (Refused | Evicted | NotInRoom)) if self.device.server.epoch(room)?.is_none() => Err(e.into()),
            Err(_) => Ok(self.device.set_declined(room, true)?),
            Ok(()) => Ok(()),
        }
    }

    /// Takes a chat off this device that this person is no longer in.
    pub fn forget(&mut self, room: &str) -> Result<()> {
        self.device.forget_room(room)?;
        self.vault.forget(room)
    }

    /// The person says whether these people belong there. A no is kept, and `sync` repeats it until
    /// the others have heard of it. It never turns into a yes.
    pub fn decide(&mut self, room: &str, who: &[String], yes: bool) -> Result<()> {
        if !yes && is_between_two(room) {
            return Err(Trouble::NotAllowed("a chat between two has no exit").into());
        }
        self.device.set_declined(room, !yes)?;
        if !yes {
            return match self.device.refuse_room(room) {
                Err(e @ Trouble::Db(_)) => Err(e.into()),
                _ => Ok(()),
            };
        }
        self.device.confirm(room, &who.iter().map(String::as_str).collect::<Vec<_>>())?;
        self.device.server.look()?;
        Ok(self.device.come_back(room)?)
    }
}

/// What a notification says, for the extension that runs next to the app or without it: whatever is
/// at place `n` of a room. It only asks the server, and never sends, joins or changes anything else.
/// `message` is null if there is nothing that should ring, or if the person refused the room.
#[allow(clippy::too_many_arguments)]
pub fn glance<W: Wire>(path: &Path, key: &[u8; 32], known: &[String], wire: W, room: &str, n: i64, limit: Duration) -> Result<Value> {
    let start = Instant::now();
    let vault = Vault::beside(path, key, known)?;
    let db = Vault::beside(path, key, known)?.0;
    let d = Device::beside(db, Remote::new(GetOnly(wire)))?.ok_or(Error::Old)?;
    let home = vault.home()?;
    if !d.is_inside(room)? || d.declined()?.iter().any(|r| r == room) {
        return Ok(json!({ "message": null, "title": null, "home": home }));
    }
    let read = d.follow(room, n, || start.elapsed() < limit);
    vault.settle()?;
    let message = vault.ringing(room, n, &d.account)?;
    if message.is_none() {
        read?;
    }
    Ok(json!({ "message": message, "title": d.title(room)?, "home": home }))
}

// ---- for the app ----

type Reply = unsafe extern "C" fn(*mut c_void, *const c_char);
/// Sends one request and answers through `reply(slot, ...)` before it returns: `{"status", "body"}`.
type Ask = unsafe extern "C" fn(ctx: *const c_void, request: *const c_char, slot: *mut c_void, reply: Reply);

/// The app's way to the server, lent for one call.
pub struct AppWire(Cell<Option<(Ask, *const c_void)>>);

// Only used while the lock on its `Talk` is held.
unsafe impl Send for AppWire {}

unsafe extern "C" fn take(slot: *mut c_void, answer: *const c_char) {
    let text = unsafe { CStr::from_ptr(answer) }.to_string_lossy().into_owned();
    unsafe { *slot.cast::<Option<String>>() = Some(text) };
}

impl Wire for AppWire {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let Some((ask, ctx)) = self.0.get() else { return (0, Value::Null) };
        let request = json!({ "method": method, "path": path, "body": body.map(|b| b.to_string()) }).to_string();
        let Ok(request) = CString::new(request) else { return (0, Value::Null) };
        let mut slot: Option<String> = None;
        unsafe { ask(ctx, request.as_ptr(), (&raw mut slot).cast(), take) };
        #[derive(Deserialize)]
        struct Answer {
            status: u16,
            body: String,
        }
        slot.and_then(|s| serde_json::from_str::<Answer>(&s).ok()).map_or((0, Value::Null), |a| (a.status, serde_json::from_str(&a.body).unwrap_or(Value::Null)))
    }
}

type Open = Arc<Mutex<Talk<AppWire>>>;
static OPEN: LazyLock<Mutex<HashMap<String, Open>>> = LazyLock::new(Mutex::default);

#[derive(Deserialize)]
struct Request {
    path: String,
    #[serde(flatten)]
    what: What,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum What {
    Begin { key: String, account: String, person: String, device: String },
    End,
    Glance { key: String, known: Vec<String>, room: String, n: i64, seconds: u64 },
    Sync { friends: Vec<String>, mine: String, direct: HashMap<String, String>, now: i64, pins: HashMap<String, String>, #[serde(default)] sure: HashMap<String, i64>, reads: HashMap<String, i64>, #[serde(default, rename = "box")] code: Option<String>, #[serde(default)] desk: Option<String>, #[serde(default)] names: HashMap<String, String> },
    Overview { reads: HashMap<String, i64> },
    /// `kind` is empty for a message, or `title`, `photo`, `sticker`, or one of those in `cards` and `replies`.
    Send { id: String, room: String, with: Option<String>, kind: String, text: String, #[serde(default)] tried: Vec<String>, #[serde(default)] desk: bool },
    Hold { id: String },
    Create { room: String, title: String, people: Vec<String> },
    Change { room: String, add: Vec<String>, remove: Vec<String> },
    Leave { room: String },
    Forget { room: String },
    Decide { room: String, who: Vec<String>, yes: bool },
    Keep { mine: String, now: i64, #[serde(default, rename = "box")] code: Option<String> },
    /// The person has read these about the public record.
    LedgerRead { ids: Vec<i64> },
    /// Gives up a history that cannot be read.
    KeepAnew { mine: String },
}

/// A call that is still waiting for the server ends by itself.
pub fn forget(path: &str) {
    OPEN.lock().unwrap_or_else(|e| e.into_inner()).remove(path);
}

/// Waits for whoever is still using it.
fn end(path: &str) {
    let gone = OPEN.lock().unwrap_or_else(|e| e.into_inner()).remove(path);
    if let Some(talk) = gone {
        drop(talk.lock());
    }
}

fn answer(r: Request, wire: (Ask, *const c_void)) -> Result<Value> {
    if let What::Begin { key, account, person, device } = &r.what {
        let key = Zeroizing::new(hex::decode(key).unwrap_or_default());
        let device = Zeroizing::new(hex::decode(device).unwrap_or_default());
        let bad = || Error::Talk(Trouble::Crypto);
        end(&r.path);
        let talk = Talk::begin(
            Path::new(&r.path), key[..].try_into().map_err(|_| Error::Unreadable)?, AppWire(Cell::new(None)), account,
            &hex::decode(person).ok_or_else(bad)?, &Key::from_bytes(&device).map_err(|_| bad())?,
        )?;
        OPEN.lock().unwrap_or_else(|e| e.into_inner()).insert(r.path, Arc::new(Mutex::new(talk)));
        return Ok(json!({}));
    }
    if let What::Glance { key, known, room, n, seconds } = &r.what {
        let key = Zeroizing::new(hex::decode(key).unwrap_or_default());
        let key = key[..].try_into().map_err(|_| Error::Unreadable)?;
        return glance(Path::new(&r.path), key, known, AppWire(Cell::new(Some(wire))), room, *n, Duration::from_secs(*seconds));
    }
    if let What::End = r.what {
        end(&r.path);
        return Ok(json!({}));
    }
    let talk = OPEN.lock().unwrap_or_else(|e| e.into_inner()).get(&r.path).cloned().ok_or(Error::Closed)?;
    let mut talk = talk.lock().unwrap_or_else(|e| e.into_inner());
    talk.device.server.wire().0.set(Some(wire));
    let done = act(&mut talk, r.what);
    talk.device.server.wire().0.set(None);
    done
}

fn act(talk: &mut Talk<AppWire>, what: What) -> Result<Value> {
    match what {
        What::Sync { friends, mine, direct, now, pins, sure, reads, code, desk, names } => {
            talk.names = names;
            talk.device.sure = sure.iter().filter(|(_, n)| **n > 0).map(|(a, _)| a.clone()).collect();
            talk.sure = sure;
            talk.desk = desk;
            talk.code = code.and_then(|c| serde_json::from_str(&c).ok());
            talk.reads = reads;
            talk.device.pins = pins.into_iter().filter_map(|(a, k)| Some((a, hex::decode(&k)?))).collect();
            let problem = talk.sync(&friends, &mine, &direct, now)?;
            return Ok(json!({ "rooms": talk.overview()?, "problem": problem.map(|p| word(&Error::Talk(p))), "history": talk.history, "code_n": talk.code_seen()?, "keys": talk.vault.people_keys()?, "ledger": talk.vault.ledger()? }));
        }
        What::Overview { reads } => {
            talk.reads = reads;
            return Ok(json!({ "rooms": talk.overview()?, "ledger": talk.vault.ledger()? }));
        }
        What::Keep { mine, now, code } => {
            talk.code = code.and_then(|c| serde_json::from_str(&c).ok());
            let kept = talk.keep_history(&mine, now)?;
            return Ok(json!({ "kept": kept, "handed": !kept || talk.is_handed_over(&serde_json::from_str(&mine)?)? }));
        }
        What::KeepAnew { mine } => talk.begin_history_anew(&mine)?,
        What::LedgerRead { ids } => talk.vault.ledger_read(&ids)?,
        What::Hold { id } => return Ok(json!({ "held": talk.hold(&id)? })),
        What::Send { ref room, desk: true, .. } if talk.check_desk(room).is_err() => talk.check_desk(room)?,
        // A sticker or a reply waits in the queue like a text, so it may go out later.
        What::Send { id, room, with, kind, text, tried, .. } if !Vault::WAITS.contains(&kind.as_str()) => talk.now_or_never(&id, &room, with.as_deref(), &kind, &text, &tried)?,
        What::Send { id, room, with, kind, text, .. } => talk.send(&id, &room, with.as_deref(), &kind, &text)?,
        What::Create { room, title, people } => talk.create(&room, &title, &people)?,
        What::Change { room, add, remove } => talk.change(&room, &add, &remove)?,
        What::Leave { room } => talk.leave(&room)?,
        What::Forget { room } => talk.forget(&room)?,
        What::Decide { room, who, yes } => talk.decide(&room, &who, yes)?,
        What::Begin { .. } | What::End | What::Glance { .. } => unreachable!("handled above"),
    }
    Ok(json!({}))
}

/// What the app needs to tell apart.
fn word(e: &Error) -> &'static str {
    use Trouble::*;
    match e {
        Error::Unreadable => "unreadable",
        Error::Closed => "closed",
        Error::Old => "old",
        Error::Unsure => "unsure",
        Error::Cancelled => "cancelled",
        Error::Talk(t) => match t {
            Server(..) => "server",
            Unconfirmed(_) => "ask",
            Held => "held",
            // Only this room waits.
            Unproven(_) => "unproven",
            Evicted | Refused => "out",
            // The other side has yet to let us in.
            NotInRoom | CutOff | Gap | Busy | NeedList(..) => "wait",
            NoPackage | NoList(_) => "not_ready",
            KeyChanged(_) | SplitList(_) | OldList(_) | BadList | Unapproved => "changed",
            _ => "trouble",
        },
        _ => "storage",
    }
}

/// # Safety
/// `request` must be a valid C string, `ask` must follow its description, and `ctx` must be good
/// for as long as this runs. The answer must be given to `keys_free` once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn talk_call(request: *const c_char, ask: Ask, ctx: *const c_void) -> *mut c_char {
    let request = unsafe { CStr::from_ptr(request) }.to_str().unwrap_or_default();
    let answer = serde_json::from_str(request).map_err(Error::from).and_then(|r| answer(r, (ask, ctx))).unwrap_or_else(|e| {
        let (status, said) = match &e {
            Error::Talk(Trouble::Server(status, said)) => (*status, said.clone()),
            _ => (0, String::new()),
        };
        json!({ "error": word(&e), "text": e.to_string(), "status": status, "said": said })
    });
    CString::new(answer.to_string()).map_or(std::ptr::null_mut(), CString::into_raw)
}
