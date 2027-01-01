//! Calls between two people. The invitation is a message in their encrypted chat and holds a key.
//! With it, their devices seal what they tell each other for a call, `Beat`, which the server only
//! passes on. That includes the fingerprints of the keys for voice and picture, so neither the
//! server nor a relay can get in between.
//!
//! This part decides who rings, who has answered and when it is over, and is the same on every
//! phone. The app shows what `View` says, does what `Act` says, and reports back with `Event`.
//!
//! - Every device repeats all that it has to say until the call stands. So nothing has to arrive.
//! - Nobody's address is told to the other before the call was answered.
//! - The caller's device alone decides which device has answered, and writes down how it ended.

use crate::{Result, Vault};
use keys::{hex, open_with, seal_with};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

pub const CALL: &str = "call";
/// How a call ended, for the chat. Has no line of its own.
pub const END: &str = "call_end";

/// How long somebody's phone rings.
const RINGS: i64 = 45_000;
/// An invitation that took longer than this to get here is no reason to ring.
const FRESH: i64 = 60_000;
/// Without a word from the caller for so long, they are not calling any more.
const SILENCE: i64 = 15_000;
/// How long two devices try to reach each other, at first and once they have lost each other.
const LINKING: i64 = 30_000;
/// After this without a connection, they look for a new way. Most gaps are shorter.
const GAP: i64 = 3_000;
const RETRY: i64 = 8_000;
/// How often a device repeats what it has to say: until the call stands, and from then on.
const BEAT: i64 = 2_000;
const SLOW_BEAT: i64 = 10_000;
/// Addresses come one by one in quick succession. They go out together.
const GATHER: i64 = 150;
/// How often a goodbye is said, and how long the app shows that it is over.
const GOODBYES: u32 = 4;
const SHOWN: i64 = 3_000;
const MOST_CANDIDATES: usize = 60;
/// What is sent is filled up to a multiple of this, so that its size says little.
const STEP: usize = 4 << 10;

fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // Without random numbers nothing else in this app works either.
    getrandom::fill(&mut bytes).expect("random numbers");
    bytes
}

fn new_id() -> String {
    hex::encode(&random::<16>())
}

// ---- in the chat ----

/// What the message in the chat says.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub call: String,
    #[serde(with = "hex")]
    pub key: Vec<u8>,
    /// The caller's device, by a number that is only for this call.
    pub from: String,
    pub video: bool,
}

impl Invite {
    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok().filter(|i: &Self| is_id(&i.call) && is_id(&i.from) && i.key.len() == 32)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// They have talked.
    Answered,
    Declined,
    /// Nobody answered.
    Missed,
    /// The caller gave up first.
    Cancelled,
    Busy,
    /// Answered, but the two devices never reached each other.
    Failed,
    /// Another device of this person has it. Only ever on this one.
    Elsewhere,
    /// They have talked, until the connection was gone. In the chat that is `Answered`.
    Lost,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct End {
    call: String,
    how: How,
    /// How long they have talked.
    secs: i64,
}

impl End {
    fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok().filter(|e: &Self| is_id(&e.call) && (0..=100 * 24 * 3600).contains(&e.secs) && !matches!(e.how, How::Elsewhere | How::Lost))
    }
}

/// Whether others can make sense of it.
pub fn is_valid(kind: &str, text: &str) -> bool {
    match kind {
        CALL => Invite::read(text).is_some(),
        END => End::read(text).is_some(),
        _ => true,
    }
}

impl Vault {
    fn end_of(&self, room: &str, seq: i64, sender: &str, call: &str) -> Result<Option<End>> {
        // Only the caller's word counts, and the first one.
        let text: Option<String> = self
            .0
            .prepare_cached("SELECT text FROM opened WHERE room = ? AND kind = 'call_end' AND sender = ? AND seq > ? AND instr(text, ?) > 0 ORDER BY seq LIMIT 1")?
            .query_row(params![room, sender, seq, call], |r| r.get(0))
            .optional()?;
        Ok(text.and_then(|t| End::read(&t)).filter(|e| e.call == call))
    }

    /// What the chat shows about a call. Its key is not part of that.
    pub(crate) fn call_line(&self, room: &str, seq: i64, sender: &str, text: &str) -> Result<Option<Value>> {
        let Some(invite) = Invite::read(text) else { return Ok(None) };
        let end = self.end_of(room, seq, sender, &invite.call)?;
        Ok(Some(json!({ "video": invite.video, "how": end.as_ref().map(|e| e.how), "secs": end.map_or(0, |e| e.secs) })))
    }

    /// The newest call that somebody else has begun there, if they have not said that it is over. One of
    /// my own does not hide it: when both call at once, both have to see the other's.
    pub(crate) fn open_call(&self, room: &str, me: &str) -> Result<Option<Value>> {
        let found: Option<(i64, String, String, i64)> = self
            .0
            .prepare_cached("SELECT seq, sender, text, at FROM opened WHERE room = ? AND kind = 'call' AND sender != ? ORDER BY seq DESC LIMIT 1")?
            .query_row([room, me], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        let Some((seq, sender, text, at)) = found else { return Ok(None) };
        let Some(invite) = Invite::read(&text) else { return Ok(None) };
        let is_over = self.end_of(room, seq, &sender, &invite.call)?.is_some();
        Ok((!is_over).then(|| json!({ "room": room, "sender": sender, "at": at, "text": text })))
    }
}

// ---- between the devices ----

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Say {
    /// The caller, until somebody answers.
    Calling,
    /// The caller, to the device `by`, which was the first to answer.
    Taken,
    Ringing,
    Accepted,
    Declined,
    Busy,
    Over,
}

/// How to reach a device, in the words of WebRTC. `turn`: the first way that they try is 1, and
/// each later one is a higher number.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Way {
    turn: u32,
    sdp: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub candidate: String,
    #[serde(default)]
    pub mid: Option<String>,
    pub line: i32,
}

impl Candidate {
    /// The other device tries one address after another, which takes seconds if most are dead: a
    /// phone or a Mac has many networks that lead nowhere. So these are not told. Addresses that hold
    /// for one cable only, such as those of VPNs and of AirDrop. And TCP, which two phones hardly
    /// ever reach each other by. A relay is always told, as UDP, however this device gets there.
    fn is_of_use(&self) -> bool {
        let words: Vec<&str> = self.candidate.split_ascii_whitespace().collect();
        let (Some(how), Some(address)) = (words.get(2), words.get(4)) else { return true };
        let is_near = match address.parse() {
            Ok(std::net::IpAddr::V4(a)) => a.is_link_local() || a.is_loopback(),
            Ok(std::net::IpAddr::V6(a)) => a.is_unicast_link_local() || a.is_loopback(),
            Err(_) => false,
        };
        !how.eq_ignore_ascii_case("tcp") && !is_near
    }
}

/// Everything that a device has to say at one moment.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Beat {
    from: String,
    /// Goes up. What arrives late is of no interest any more.
    n: u64,
    say: Say,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    how: Option<How>,
    #[serde(default)]
    camera: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    way: Option<Way>,
    /// Those of `turn`.
    #[serde(default)]
    turn: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<Candidate>,
    /// The other one would like the caller to begin this turn, because the last way is gone.
    #[serde(default)]
    want: u32,
}

/// Seals for one call. Separate from the call itself, because the goodbye outlives it.
#[derive(Clone)]
struct Line {
    room: String,
    call: String,
    key: [u8; 32],
    me: String,
    n: u64,
}

impl Line {
    fn about(&self) -> Vec<u8> {
        format!("call-v1:{}:{}", self.room, self.call).into_bytes()
    }

    fn seal(&mut self, mut beat: Beat) -> Act {
        self.n += 1;
        beat.n = self.n;
        beat.from = self.me.clone();
        let mut text = serde_json::to_vec(&beat).unwrap_or_default();
        text.resize(text.len().next_multiple_of(STEP), b' ');
        let bytes = seal_with(&self.key, &self.about(), &text).unwrap_or_default();
        Act::Signal { room: self.room.clone(), call: self.call.clone(), bytes: base64(&bytes) }
    }

    fn open(&self, bytes: &str) -> Option<Beat> {
        use base64::{Engine, prelude::BASE64_STANDARD};
        let text = open_with(&self.key, &self.about(), &BASE64_STANDARD.decode(bytes).ok()?).ok()?;
        serde_json::from_slice(&text).ok().filter(|b: &Beat| is_id(&b.from) && b.from != self.me)
    }
}

fn base64(bytes: &[u8]) -> String {
    use base64::{Engine, prelude::BASE64_STANDARD};
    BASE64_STANDARD.encode(bytes)
}

// ---- for the app ----

#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Event {
    /// The person calls whoever is in this chat with them.
    Place { room: String, video: bool },
    /// What became of `Act::Invite`.
    Placed { call: String, ok: bool },
    /// The `call` of every chat in the overview, after every look at it.
    Open { calls: Vec<Open> },
    Accept,
    /// Declines, gives up or ends, whichever it is.
    Hang,
    Mute { on: bool },
    Camera { on: bool },
    /// From the server: something that another device has sealed.
    Heard { call: String, bytes: String },
    /// `Act::Offer` or `Act::Answer` is done, and this is the description that was made and set.
    Made { call: String, turn: u32, sdp: String },
    /// `Act::Take` is done.
    Took { call: String, turn: u32 },
    Found { call: String, candidate: Candidate },
    /// The state of the connection.
    Link { call: String, up: bool },
    /// Microphone, camera or connection cannot be used at all.
    Broken { call: String },
    /// Several times a second while there is anything in `View` or `busy` is true.
    Tick,
    /// Signed out. Nothing of it stays.
    Reset,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Open {
    room: String,
    /// When it got to the server.
    at: i64,
    text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    /// Send this message of the kind `call`, then say `Placed`.
    Invite { room: String, call: String, text: String },
    /// Send this message of the kind `call_end`.
    Record { room: String, id: String, text: String },
    /// To the server, for the other devices. If that fails, it is said again anyway.
    Signal { room: String, call: String, bytes: String },
    /// Begin a connection, with microphone and camera.
    Start { call: String },
    /// Make and set an offer, anew from the second turn on, then say `Made`.
    Offer { call: String, turn: u32 },
    /// Set this offer, make and set an answer, then say `Made`.
    Answer { call: String, turn: u32, sdp: String },
    /// Set this answer, then say `Took`.
    Take { call: String, turn: u32, sdp: String },
    /// Only ever after the description that it belongs to was set.
    Candidate { call: String, #[serde(flatten)] candidate: Candidate },
    /// The connection is of no more use.
    Stop { call: String },
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// I am calling.
    Calling,
    /// Somebody is calling me.
    Ringing,
    /// Answered, and the devices are looking for each other.
    Linking,
    Talking,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Shown {
    pub call: String,
    pub room: String,
    pub video: bool,
    pub outgoing: bool,
    pub phase: Phase,
    /// The other person's phone rings.
    pub reached: bool,
    /// For how long they have talked.
    pub secs: i64,
    /// The connection is gone for the moment.
    pub lost: bool,
    pub camera: bool,
    pub muted: bool,
    pub their_camera: bool,
    pub their_mute: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Ended {
    pub call: String,
    pub room: String,
    pub outgoing: bool,
    pub video: bool,
    pub how: How,
    pub secs: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct View {
    pub now: Option<Shown>,
    /// For a moment after it.
    pub ended: Option<Ended>,
    /// Whether to go on with `Tick`.
    pub busy: bool,
}

struct Call {
    line: Line,
    /// The caller's device.
    caller: String,
    outgoing: bool,
    /// The invitation is at the server.
    placed: bool,
    video: bool,
    camera: bool,
    muted: bool,
    phase: Phase,
    /// Since when it is in this phase, and when the other side was last heard.
    began: i64,
    heard: i64,
    since: Option<i64>,
    lost: Option<i64>,
    /// When to look for another way.
    retry: i64,
    reached: bool,
    /// The device at the other end, once that is settled.
    peer: Option<String>,
    their_camera: bool,
    their_mute: bool,
    turn: u32,
    /// What this device has made for `turn`.
    way: Option<Way>,
    candidates: Vec<Candidate>,
    /// The turn for which their description is being set, and whether it is.
    given: u32,
    is_set: bool,
    /// Theirs for that turn, and how many the app has.
    theirs: Vec<Candidate>,
    passed: usize,
    want: u32,
    /// The highest `n` of each device.
    last: HashMap<String, u64>,
    due: i64,
}

struct Goodbye {
    line: Line,
    say: Say,
    how: How,
    left: u32,
    due: i64,
}

/// All calls of this device. There is one at a time.
#[derive(Default)]
pub struct Calls {
    call: Option<Call>,
    ended: Option<(i64, Ended)>,
    goodbyes: Vec<Goodbye>,
    /// Given up before the invitation had left.
    dropped: Vec<(String, String)>,
    /// Never ring twice for one call.
    known: VecDeque<String>,
}

impl Calls {
    /// `now` only ever goes up. `clock` is the time of day, both in milliseconds.
    pub fn handle(&mut self, event: Event, now: i64, clock: i64) -> Vec<Act> {
        let mut acts = vec![];
        match event {
            Event::Place { room, video } => self.place(room, video, now, &mut acts),
            Event::Placed { call, ok } => self.placed(&call, ok, now, &mut acts),
            Event::Open { calls } => self.look(calls, now, clock, &mut acts),
            Event::Accept => self.accept(now, &mut acts),
            Event::Hang => self.hang(now, &mut acts),
            Event::Mute { on } => self.change(|c| c.muted = on, now),
            Event::Camera { on } => self.change(|c| c.camera = on, now),
            Event::Heard { call, bytes } => self.hear(&call, &bytes, now, &mut acts),
            Event::Made { call, turn, sdp } => {
                if let Some(c) = self.this(&call).filter(|c| c.turn == turn) {
                    c.way = Some(Way { turn, sdp });
                    c.due = now;
                    if !c.outgoing {
                        c.is_set = true;
                        c.pass(&mut acts);
                    }
                }
            }
            Event::Took { call, turn } => {
                if let Some(c) = self.this(&call).filter(|c| c.given == turn) {
                    c.is_set = true;
                    c.pass(&mut acts);
                }
            }
            Event::Found { call, candidate } => {
                if let Some(c) = self.this(&call).filter(|c| c.candidates.len() < MOST_CANDIDATES && candidate.is_of_use()) {
                    c.candidates.push(candidate);
                    c.due = c.due.min(now + GATHER);
                }
            }
            Event::Link { call, up } => {
                if let Some(c) = self.this(&call).filter(|c| matches!(c.phase, Phase::Linking | Phase::Talking)) {
                    if up {
                        (c.lost, c.want) = (None, 0);
                        if c.phase == Phase::Linking {
                            (c.phase, c.began, c.since, c.due) = (Phase::Talking, now, Some(now), now);
                        }
                    } else if c.phase == Phase::Talking && c.lost.is_none() {
                        (c.lost, c.retry) = (Some(now), now + GAP);
                    }
                }
            }
            Event::Broken { call } => {
                if self.this(&call).is_some() {
                    let how = self.how_now(How::Failed);
                    self.over(how, Say::Over, now, &mut acts);
                }
            }
            Event::Tick => {}
            Event::Reset => {
                if self.call.is_some() {
                    self.hang(now, &mut acts);
                }
                *self = Self::default();
                return acts;
            }
        }
        self.tick(now, &mut acts);
        acts
    }

    pub fn view(&self, now: i64) -> View {
        let shown = self.call.as_ref().map(|c| Shown {
            call: c.line.call.clone(), room: c.line.room.clone(), video: c.video, outgoing: c.outgoing, phase: c.phase, reached: c.reached,
            secs: c.since.map_or(0, |s| (now - s) / 1000), lost: c.lost.is_some_and(|l| now - l >= 1000),
            camera: c.camera, muted: c.muted, their_camera: c.their_camera, their_mute: c.their_mute,
        });
        View { busy: shown.is_some() || self.ended.is_some() || !self.goodbyes.is_empty(), now: shown, ended: self.ended.as_ref().map(|(_, e)| e.clone()) }
    }

    fn this(&mut self, call: &str) -> Option<&mut Call> {
        self.call.as_mut().filter(|c| c.line.call == call)
    }

    fn change(&mut self, change: impl FnOnce(&mut Call), now: i64) {
        if let Some(c) = &mut self.call {
            change(c);
            c.due = now;
        }
    }

    fn know(&mut self, call: &str) -> bool {
        if self.known.iter().any(|k| k == call) {
            return true;
        }
        self.known.push_back(call.into());
        if self.known.len() > 200 {
            self.known.pop_front();
        }
        false
    }

    // ---- what the person does ----

    fn place(&mut self, room: String, video: bool, now: i64, acts: &mut Vec<Act>) {
        if self.call.is_some() {
            return;
        }
        let line = Line { room: room.clone(), call: new_id(), key: random(), me: new_id(), n: 0 };
        let invite = Invite { call: line.call.clone(), key: line.key.to_vec(), from: line.me.clone(), video };
        acts.push(Act::Invite { room, call: line.call.clone(), text: serde_json::to_string(&invite).unwrap_or_default() });
        self.know(&line.call);
        self.ended = None;
        self.call = Some(Call::new(line.clone(), line.me, true, video, now));
    }

    fn placed(&mut self, call: &str, ok: bool, now: i64, acts: &mut Vec<Act>) {
        if let Some(i) = self.dropped.iter().position(|(c, _)| c == call) {
            let (call, room) = self.dropped.remove(i);
            if ok {
                acts.push(record(&room, &call, How::Cancelled, 0));
            }
        } else if let Some(c) = self.this(call).filter(|c| c.outgoing && !c.placed) {
            if ok {
                (c.placed, c.began, c.due) = (true, now, now);
            } else {
                // There is nothing in the chat that could be over.
                self.over(How::Failed, Say::Over, now, acts);
                self.dropped.retain(|(c, _)| c != call);
            }
        }
    }

    fn accept(&mut self, now: i64, acts: &mut Vec<Act>) {
        let Some(c) = self.call.as_mut().filter(|c| c.phase == Phase::Ringing) else { return };
        (c.phase, c.began, c.due) = (Phase::Linking, now, now);
        acts.push(Act::Start { call: c.line.call.clone() });
    }

    fn hang(&mut self, now: i64, acts: &mut Vec<Act>) {
        let Some(c) = &self.call else { return };
        match c.phase {
            Phase::Ringing => self.over(How::Declined, Say::Declined, now, acts),
            _ => {
                let how = self.how_now(How::Cancelled);
                self.over(how, Say::Over, now, acts);
            }
        }
    }

    /// `otherwise`: if they have not talked.
    fn how_now(&self, otherwise: How) -> How {
        if self.call.as_ref().is_some_and(|c| c.since.is_some()) { How::Answered } else { otherwise }
    }

    // ---- what comes from others ----

    fn look(&mut self, open: Vec<Open>, now: i64, clock: i64, acts: &mut Vec<Act>) {
        let open: Vec<(Open, Invite)> = open.into_iter().filter_map(|o| Invite::read(&o.text).map(|i| (o, i))).collect();
        if let Some(c) = &self.call
            && c.phase == Phase::Ringing && !open.iter().any(|(_, i)| i.call == c.line.call)
        {
            self.over(How::Missed, Say::Over, now, acts);
        }
        for (o, invite) in open {
            if clock - o.at > FRESH || self.know(&invite.call) {
                continue;
            }
            let Ok(key) = invite.key[..].try_into() else { continue };
            let mut line = Line { room: o.room, call: invite.call, key, me: new_id(), n: 0 };
            let mut answers = false;
            if let Some(c) = &self.call {
                let both = c.outgoing && c.phase == Phase::Calling && c.line.room == line.room;
                if both && line.call > c.line.call {
                    // We call each other. Their device sees the same and takes mine.
                    continue;
                } else if both {
                    let camera = c.camera;
                    self.over(How::Cancelled, Say::Over, now, acts);
                    answers = camera || !invite.video;
                } else {
                    acts.push(line.seal(goodbye(Say::Busy, How::Busy)));
                    self.goodbyes.push(Goodbye { line, say: Say::Busy, how: How::Busy, left: GOODBYES - 1, due: now + BEAT });
                    continue;
                }
            }
            self.ended = None;
            self.call = Some(Call::new(line, invite.from, false, invite.video, now));
            if answers {
                self.accept(now, acts);
            }
        }
    }

    fn hear(&mut self, call: &str, bytes: &str, now: i64, acts: &mut Vec<Act>) {
        let Some(c) = self.this(call) else { return };
        let Some(beat) = c.line.open(bytes) else { return };
        let last = c.last.get(&beat.from).copied().unwrap_or(0);
        if beat.n <= last || (last == 0 && c.last.len() >= 50) {
            return;
        }
        c.last.insert(beat.from.clone(), beat.n);
        if c.outgoing { self.hear_as_caller(beat, now, acts) } else { self.hear_as_called(beat, now, acts) }
    }

    fn hear_as_caller(&mut self, beat: Beat, now: i64, acts: &mut Vec<Act>) {
        let Some(c) = &mut self.call else { return };
        if c.phase == Phase::Calling {
            match beat.say {
                Say::Ringing => c.reached = true,
                Say::Declined => self.over(How::Declined, Say::Over, now, acts),
                Say::Busy => self.over(How::Busy, Say::Over, now, acts),
                Say::Accepted => {
                    // It can only know of this call from the invitation.
                    c.placed = true;
                    (c.phase, c.began, c.peer, c.reached) = (Phase::Linking, now, Some(beat.from.clone()), true);
                    acts.push(Act::Start { call: c.line.call.clone() });
                    c.offer(now, acts);
                    c.follow(beat, acts);
                }
                _ => {}
            }
            return;
        }
        if c.peer.as_ref() != Some(&beat.from) {
            return;
        }
        if beat.say == Say::Over {
            let how = self.how_now(How::Failed);
            return self.over(how, Say::Over, now, acts);
        }
        // Only a way that both have tried can be the one that is gone.
        if beat.want == c.turn + 1 && c.is_set && c.given == c.turn {
            c.offer(now, acts);
        }
        if let Some(way) = beat.way.as_ref().filter(|w| w.turn == c.turn && c.given < w.turn && c.way.is_some()) {
            (c.given, c.is_set, c.passed) = (way.turn, false, 0);
            c.theirs.clear();
            acts.push(Act::Take { call: c.line.call.clone(), turn: way.turn, sdp: way.sdp.clone() });
        }
        c.follow(beat, acts);
    }

    fn hear_as_called(&mut self, beat: Beat, now: i64, acts: &mut Vec<Act>) {
        let Some(c) = &mut self.call else { return };
        // My own other devices have nothing to say here.
        if beat.from != c.caller {
            return;
        }
        c.heard = now;
        match beat.say {
            Say::Over => {
                let how = match (c.phase, beat.how) {
                    // By me, on another device.
                    (Phase::Ringing, Some(How::Declined)) => How::Elsewhere,
                    (Phase::Ringing, _) => How::Missed,
                    _ => self.how_now(How::Failed),
                };
                self.over(how, Say::Over, now, acts);
            }
            Say::Taken if beat.by.as_ref() != Some(&c.line.me) => self.over(How::Elsewhere, Say::Over, now, acts),
            Say::Taken if c.phase != Phase::Ringing => {
                c.peer = Some(beat.from.clone());
                if let Some(way) = beat.way.as_ref().filter(|w| w.turn > c.given) {
                    (c.given, c.is_set, c.passed, c.turn) = (way.turn, false, 0, way.turn);
                    (c.way, c.want) = (None, 0);
                    c.theirs.clear();
                    c.candidates.clear();
                    acts.push(Act::Answer { call: c.line.call.clone(), turn: way.turn, sdp: way.sdp.clone() });
                }
                c.follow(beat, acts);
            }
            _ => {}
        }
    }

    // ---- time ----

    fn tick(&mut self, now: i64, acts: &mut Vec<Act>) {
        if self.ended.as_ref().is_some_and(|(at, _)| now - at > SHOWN) {
            self.ended = None;
        }
        for g in &mut self.goodbyes {
            if now >= g.due {
                acts.push(g.line.seal(goodbye(g.say, g.how)));
                (g.left, g.due) = (g.left - 1, now + BEAT);
            }
        }
        self.goodbyes.retain(|g| g.left > 0);
        let Some(c) = &mut self.call else { return };
        let age = now - c.began;
        let end = match c.phase {
            Phase::Calling if age > RINGS => Some(if c.placed { How::Missed } else { How::Failed }),
            Phase::Ringing if now - c.heard > SILENCE || age > RINGS + SILENCE => Some(How::Missed),
            Phase::Linking if age > LINKING => Some(How::Failed),
            Phase::Talking if c.lost.is_some_and(|l| now - l > LINKING) => Some(How::Lost),
            _ => None,
        };
        if let Some(how) = end {
            return self.over(how, Say::Over, now, acts);
        }
        if c.lost.is_some() && now >= c.retry {
            c.retry = now + RETRY;
            if c.outgoing {
                c.offer(now, acts);
            } else {
                (c.want, c.due) = (c.turn + 1, now);
            }
        }
        // Before the invitation is there, nobody could open it.
        if now >= c.due && (c.placed || !c.outgoing) {
            c.due = now + if c.phase == Phase::Talking && c.lost.is_none() { SLOW_BEAT } else { BEAT };
            let beat = c.beat();
            acts.push(c.line.seal(beat));
        }
    }

    fn over(&mut self, how: How, say: Say, now: i64, acts: &mut Vec<Act>) {
        let Some(mut c) = self.call.take() else { return };
        let (call, room) = (c.line.call.clone(), c.line.room.clone());
        let secs = c.since.map_or(0, |s| (now - s) / 1000);
        if matches!(c.phase, Phase::Linking | Phase::Talking) {
            acts.push(Act::Stop { call: call.clone() });
        }
        let (outgoing, placed) = (c.outgoing, c.placed);
        let video = c.video;
        // Said before it is written down: only this tells a phone that rings why it stops.
        // For the others of my own, the caller has said it already.
        if how != How::Elsewhere {
            acts.push(c.line.seal(goodbye(say, how)));
            self.goodbyes.push(Goodbye { line: c.line, say, how, left: GOODBYES - 1, due: now + BEAT / 2 });
        }
        if outgoing {
            if placed {
                acts.push(record(&room, &call, if how == How::Lost { How::Answered } else { how }, secs));
            } else {
                self.dropped.push((call.clone(), room.clone()));
            }
        }
        self.ended = Some((now, Ended { call, room, outgoing, video, how, secs }));
    }
}

fn record(room: &str, call: &str, how: How, secs: i64) -> Act {
    let end = End { call: call.into(), how, secs };
    // Always the same id for the same call, so that it is never there twice.
    Act::Record { room: room.into(), id: format!("end-{}", &hex::encode(&keys::sha256(call.as_bytes()).unwrap_or_default())[..32]), text: serde_json::to_string(&end).unwrap_or_default() }
}

fn goodbye(say: Say, how: How) -> Beat {
    Beat { from: String::new(), n: 0, say, by: None, how: Some(how), camera: false, muted: false, way: None, turn: 0, candidates: vec![], want: 0 }
}

impl Call {
    fn new(line: Line, caller: String, outgoing: bool, video: bool, now: i64) -> Self {
        Self {
            line, caller, outgoing, placed: false, video, camera: video, muted: false, phase: if outgoing { Phase::Calling } else { Phase::Ringing },
            began: now, heard: now, since: None, lost: None, retry: 0, reached: false, peer: None, their_camera: video, their_mute: false,
            turn: 0, way: None, candidates: vec![], given: 0, is_set: false, theirs: vec![], passed: 0, want: 0, last: HashMap::new(), due: now,
        }
    }

    /// The caller begins another turn.
    fn offer(&mut self, now: i64, acts: &mut Vec<Act>) {
        self.turn += 1;
        (self.way, self.due) = (None, now + BEAT);
        self.candidates.clear();
        acts.push(Act::Offer { call: self.line.call.clone(), turn: self.turn });
    }

    /// What the device at the other end says about itself.
    fn follow(&mut self, beat: Beat, acts: &mut Vec<Act>) {
        (self.their_camera, self.their_mute) = (beat.camera, beat.muted);
        if beat.turn == self.given && beat.candidates.len() > self.theirs.len() && beat.candidates.len() <= MOST_CANDIDATES {
            self.theirs = beat.candidates;
            self.pass(acts);
        }
    }

    fn pass(&mut self, acts: &mut Vec<Act>) {
        if self.is_set {
            acts.extend(self.theirs[self.passed..].iter().map(|c| Act::Candidate { call: self.line.call.clone(), candidate: c.clone() }));
            self.passed = self.theirs.len();
        }
    }

    fn beat(&self) -> Beat {
        let say = match (self.outgoing, self.phase) {
            (true, Phase::Calling | Phase::Ringing) => Say::Calling,
            (true, _) => Say::Taken,
            (false, Phase::Calling | Phase::Ringing) => Say::Ringing,
            (false, _) => Say::Accepted,
        };
        // Those that belong to a description which is not made yet would come too early.
        let candidates = if self.way.is_some() { self.candidates.clone() } else { vec![] };
        Beat {
            from: String::new(), n: 0, say, by: self.peer.clone().filter(|_| self.outgoing), how: None, camera: self.camera, muted: self.muted,
            way: self.way.clone(), turn: self.turn, candidates, want: self.want,
        }
    }
}
