//! Calls among a few phones, without any network or time of their own. The connection itself is
//! only pretended here: it stands once both sides have each other's newest description.
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use std::collections::VecDeque;
use vault::calls::{Act, Calls, Candidate, Event, How, Invite, Phase, View, is_valid};

const ROOM: &str = "room-1";
const CLOCK: i64 = 1_800_000_000_000;

#[derive(Default)]
struct Phone {
    calls: Calls,
    acts: Vec<Act>,
    /// The descriptions that are set: mine and theirs.
    set: (String, String),
    candidates: Vec<String>,
    started: usize,
    stopped: usize,
    /// It hears nothing, and nothing that it says gets out.
    deaf: bool,
}

struct World {
    now: i64,
    phones: Vec<Phone>,
    /// What is in the chat: who sent it, its kind, its text and when.
    chat: Vec<(usize, &'static str, String, i64)>,
    /// To which person each phone belongs.
    owners: Vec<usize>,
    /// How many of a hundred signals are lost, in no order but always the same ones.
    loses: usize,
    sent: usize,
    twice: bool,
    seen: Vec<String>,
}

impl World {
    fn new(owners: &[usize]) -> Self {
        Self { now: 0, phones: owners.iter().map(|_| Phone::default()).collect(), chat: vec![], owners: owners.to_vec(), loses: 0, sent: 0, twice: false, seen: vec![] }
    }

    fn tell(&mut self, who: usize, event: Value) {
        self.give(who, serde_json::from_value(event).unwrap());
    }

    fn give(&mut self, who: usize, event: Event) {
        let mut queue = VecDeque::from([(who, event)]);
        while let Some((who, event)) = queue.pop_front() {
            let clock = CLOCK + self.now;
            let acts = self.phones[who].calls.handle(event, self.now, clock);
            for act in acts {
                self.phones[who].acts.push(act.clone());
                let p = &mut self.phones[who];
                match act {
                    Act::Invite { room, call, text } => {
                        assert!(is_valid("call", &text) && room == ROOM);
                        let ok = !p.deaf;
                        if ok {
                            self.chat.push((who, "call", text, clock));
                        }
                        queue.push_back((who, Event::Placed { call, ok }));
                        self.look(&mut queue);
                    }
                    Act::Record { text, id, .. } => {
                        assert!(is_valid("call_end", &text) && id.len() < 64, "{text}");
                        self.chat.push((who, "call_end", text, clock));
                        self.look(&mut queue);
                    }
                    Act::Signal { call, bytes, .. } => {
                        self.sent += 1;
                        self.seen.push(bytes.clone());
                        if p.deaf || self.sent * 7919 % 101 % 100 < self.loses {
                            continue;
                        }
                        for other in (0..self.phones.len()).filter(|o| *o != who && !self.phones[*o].deaf) {
                            for _ in 0..1 + self.twice as usize {
                                queue.push_back((other, Event::Heard { call: call.clone(), bytes: bytes.clone() }));
                            }
                        }
                    }
                    Act::Start { .. } => p.started += 1,
                    Act::Stop { .. } => p.stopped += 1,
                    Act::Offer { call, turn } => {
                        p.set.0 = format!("offer {turn}");
                        queue.push_back((who, found(&call, who, turn)));
                        queue.push_back((who, Event::Made { call: call.clone(), turn, sdp: format!("offer {turn}") }));
                    }
                    Act::Answer { call, turn, sdp } => {
                        assert_eq!(sdp, format!("offer {turn}"));
                        p.set = (format!("answer {turn}"), sdp);
                        queue.push_back((who, Event::Made { call: call.clone(), turn, sdp: format!("answer {turn}") }));
                        queue.push_back((who, found(&call, who, turn)));
                    }
                    Act::Take { call, turn, sdp } => {
                        assert_eq!((sdp.as_str(), p.set.0.as_str()), (&*format!("answer {turn}"), &*format!("offer {turn}")));
                        p.set.1 = sdp;
                        queue.push_back((who, Event::Took { call, turn }));
                    }
                    Act::Candidate { candidate, .. } => {
                        assert!(!p.set.1.is_empty(), "too early");
                        p.candidates.push(candidate.candidate);
                    }
                }
            }
        }
    }

    /// Every phone looks at the chat, as the app does after each sync.
    fn look(&self, queue: &mut VecDeque<(usize, Event)>) {
        for who in (0..self.phones.len()).filter(|w| !self.phones[*w].deaf) {
            queue.push_back((who, serde_json::from_value(json!({ "is": "open", "calls": self.open(who) })).unwrap()));
        }
    }

    /// As `Vault::open_call` finds it.
    fn open(&self, who: usize) -> Vec<Value> {
        let Some(at) = self.chat.iter().rposition(|(by, kind, ..)| *kind == "call" && self.owners[*by] != self.owners[who]) else { return vec![] };
        let (by, _, text, time) = &self.chat[at];
        let call = Invite::read(text).unwrap().call;
        let over = self.chat[at..].iter().any(|(b, kind, t, _)| b == by && *kind == "call_end" && t.contains(&call));
        if over { vec![] } else { vec![json!({ "room": ROOM, "sender": "x", "at": time, "text": text })] }
    }

    fn wait(&mut self, ms: i64) {
        let end = self.now + ms;
        while self.now < end {
            self.now += 250;
            for who in 0..self.phones.len() {
                self.give(who, Event::Tick);
            }
        }
    }

    fn view(&self, who: usize) -> View {
        self.phones[who].calls.view(self.now)
    }
    fn phase(&self, who: usize) -> Option<Phase> {
        self.view(who).now.map(|c| c.phase)
    }
    fn how(&self, who: usize) -> Option<How> {
        self.view(who).ended.map(|e| e.how)
    }
    fn call(&self, who: usize) -> String {
        self.view(who).now.unwrap().call
    }
    fn link(&mut self, who: usize, up: bool) {
        let call = self.call(who);
        self.give(who, Event::Link { call, up });
    }
    /// How it ended, as the chat says.
    fn ends(&self) -> Vec<Value> {
        self.chat.iter().filter(|(_, kind, ..)| *kind == "call_end").map(|(_, _, t, _)| serde_json::from_str::<Value>(t).unwrap()).collect()
    }

    /// Two people talk, on these phones.
    fn talk(&mut self, a: usize, b: usize) {
        self.tell(a, json!({ "is": "place", "room": ROOM, "video": false }));
        self.wait(1000);
        assert_eq!((self.phase(a), self.phase(b)), (Some(Phase::Calling), Some(Phase::Ringing)));
        self.tell(b, json!({ "is": "accept" }));
        self.wait(12_000);
        for (me, other) in [(a, b), (b, a)] {
            assert_eq!(self.phase(me), Some(Phase::Linking));
            assert!(!self.phones[me].set.1.is_empty() && self.phones[me].candidates == [format!("from {other} for 1")], "{:?}", self.phones[me].candidates);
            self.link(me, true);
        }
    }
}

fn found(call: &str, who: usize, turn: u32) -> Event {
    Event::Found { call: call.into(), candidate: Candidate { candidate: format!("from {who} for {turn}"), mid: Some("0".into()), line: 0 } }
}

#[test]
fn two_people_talk_and_the_chat_says_for_how_long() {
    let mut w = World::new(&[0, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": true }));
    // It goes nowhere before somebody answers.
    w.wait(3000);
    assert_eq!((w.phones[0].started, w.phones[1].started), (0, 0));
    assert!(w.view(0).now.unwrap().reached && w.view(1).now.unwrap().video);
    w.tell(1, json!({ "is": "accept" }));
    w.wait(1000);
    w.link(0, true);
    w.link(1, true);
    w.wait(65_000);
    assert_eq!((w.phase(0), w.view(1).now.unwrap().secs), (Some(Phase::Talking), 65));
    w.tell(1, json!({ "is": "hang" }));
    assert_eq!((w.how(0), w.how(1)), (Some(How::Answered), Some(How::Answered)));
    assert_eq!((w.phones[0].stopped, w.phones[1].stopped), (1, 1));
    assert_eq!(w.ends().iter().map(|e| (e["how"].clone(), e["secs"].clone())).collect::<Vec<_>>(), [(json!("answered"), json!(65))]);
    // Then everything rests.
    w.wait(10_000);
    let sent = w.sent;
    w.wait(60_000);
    assert_eq!(w.sent, sent);
    assert!(!w.view(0).busy && !w.view(1).busy && w.view(0).ended.is_none());
}

#[test]
fn it_stands_although_much_is_lost_or_comes_twice() {
    for loses in [10, 25, 40] {
        let mut w = World::new(&[0, 1]);
        (w.loses, w.twice) = (loses, true);
        w.talk(0, 1);
        w.wait(20_000);
        w.tell(0, json!({ "is": "hang" }));
        w.wait(8000);
        assert_eq!((w.phase(0), w.phase(1)), (None, None), "{loses}");
        assert_eq!(w.ends().len(), 1);
    }
}

#[test]
fn only_one_phone_of_a_person_has_the_call() {
    // Both of the second person's phones ring, and none of the caller's other ones.
    let mut w = World::new(&[0, 0, 1, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(2000);
    assert_eq!([1, 2, 3].map(|p| w.phase(p)), [None, Some(Phase::Ringing), Some(Phase::Ringing)]);
    // Both are tapped at the same moment.
    w.phones[2].deaf = true;
    w.tell(3, json!({ "is": "accept" }));
    w.tell(2, json!({ "is": "accept" }));
    w.phones[2].deaf = false;
    w.wait(3000);
    assert_eq!([0, 1, 2, 3].map(|p| w.phase(p)), [Some(Phase::Linking), None, None, Some(Phase::Linking)]);
    assert_eq!((w.phones[2].started, w.phones[2].stopped, w.phones[0].started), (1, 1, 1));

    // Declined on one, it ends on both.
    let mut w = World::new(&[0, 1, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(1000);
    w.tell(1, json!({ "is": "hang" }));
    assert_eq!([0, 1, 2].map(|p| w.how(p)), [Some(How::Declined), Some(How::Declined), Some(How::Elsewhere)]);
    assert_eq!(w.ends()[0]["how"], "declined");
}

#[test]
fn nobody_answers_or_the_caller_gives_up() {
    let mut w = World::new(&[0, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(46_000);
    assert_eq!((w.how(0), w.how(1), &w.ends()[0]["how"]), (Some(How::Missed), Some(How::Missed), &json!("missed")));
    // It rang once. Looking again later changes nothing.
    w.wait(5000);
    let open = w.open(1);
    w.tell(1, json!({ "is": "open", "calls": open }));
    assert_eq!(w.phase(1), None);

    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(1000);
    w.tell(0, json!({ "is": "hang" }));
    assert_eq!((w.phase(1), w.how(1), &w.ends()[1]["how"]), (None, Some(How::Missed), &json!("cancelled")));
}

#[test]
fn a_caller_who_is_gone_does_not_let_the_phone_ring_on() {
    let mut w = World::new(&[0, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(1000);
    w.phones[0].deaf = true;
    w.wait(13_000);
    assert_eq!(w.phase(1), Some(Phase::Ringing));
    w.wait(4000);
    assert_eq!(w.how(1), Some(How::Missed));

    // A phone that was off hears of it too late.
    let mut w = World::new(&[0, 1]);
    w.phones[1].deaf = true;
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.wait(2000);
    let open = w.open(1).pop().unwrap();
    w.now += 70_000;
    w.tell(1, json!({ "is": "open", "calls": [open] }));
    assert_eq!(w.phase(1), None);
}

#[test]
fn whoever_talks_is_busy_for_others() {
    let mut w = World::new(&[0, 1]);
    w.talk(0, 1);
    let mut other = Calls::default();
    let acts = other.handle(Event::Place { room: "room-2".into(), video: false }, 0, CLOCK);
    let Act::Invite { text, call, .. } = &acts[0] else { panic!() };
    other.handle(Event::Placed { call: call.clone(), ok: true }, 0, CLOCK);
    let before = w.phones[1].acts.len();
    let clock = CLOCK + w.now;
    w.tell(1, json!({ "is": "open", "calls": [{ "room": "room-2", "at": clock, "text": text }] }));
    assert_eq!(w.phase(1), Some(Phase::Talking));
    let Act::Signal { bytes, call, .. } = &w.phones[1].acts[before] else { panic!() };
    other.handle(Event::Heard { call: call.clone(), bytes: bytes.clone() }, 100, CLOCK);
    assert_eq!(other.view(100).ended.unwrap().how, How::Busy);
}

#[test]
fn two_who_call_each_other_are_connected() {
    let mut w = World::new(&[0, 1]);
    // Neither has heard of the other's call when they tap.
    let place = Event::Place { room: ROOM.into(), video: false };
    let mut texts = vec![];
    for who in 0..2 {
        let acts = w.phones[who].calls.handle(place.clone(), 0, CLOCK);
        let Act::Invite { text, call, .. } = &acts[0] else { panic!() };
        texts.push((text.clone(), call.clone()));
    }
    for who in 0..2 {
        w.give(who, Event::Placed { call: texts[who].1.clone(), ok: true });
    }
    for who in 0..2 {
        w.tell(who, json!({ "is": "open", "calls": [{ "room": ROOM, "at": CLOCK, "text": texts[1 - who].0 }] }));
    }
    w.wait(3000);
    assert_eq!((w.phase(0), w.phase(1)), (Some(Phase::Linking), Some(Phase::Linking)));
    assert_eq!(w.call(0), w.call(1));
}

#[test]
fn a_lost_connection_is_looked_for_and_then_given_up() {
    let mut w = World::new(&[0, 1]);
    w.talk(0, 1);
    // A short gap is no reason for anything.
    w.link(1, false);
    w.wait(2000);
    w.link(1, true);
    w.wait(5000);
    assert_eq!(w.phones[0].set.0, "offer 1");

    // Only the one who was called notices, and the caller begins anew.
    w.link(1, false);
    w.wait(6000);
    assert_eq!((w.phones[0].set.clone(), w.phones[1].set.0.as_str()), (("offer 2".into(), "answer 2".into()), "answer 2"));
    assert_eq!(w.phones[1].candidates.last().unwrap(), "from 0 for 2");
    w.link(1, true);
    w.wait(40_000);
    assert_eq!((w.phase(0), w.phones[0].set.0.as_str()), (Some(Phase::Talking), "offer 2"));

    // For good.
    w.link(0, false);
    w.link(1, false);
    w.phones[1].deaf = true;
    w.wait(31_000);
    assert_eq!((w.how(0), w.how(1)), (Some(How::Lost), Some(How::Lost)));
    assert_eq!((w.ends().len(), &w.ends()[0]["how"]), (1, &json!("answered")));
}

#[test]
fn devices_that_never_reach_each_other_say_so() {
    let mut w = World::new(&[0, 1]);
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    w.tell(1, json!({ "is": "accept" }));
    w.wait(31_000);
    assert_eq!((w.how(0), w.how(1), &w.ends()[0]["how"]), (Some(How::Failed), Some(How::Failed), &json!("failed")));
}

#[test]
fn without_a_connection_no_call_begins() {
    let mut w = World::new(&[0, 1]);
    w.phones[0].deaf = true;
    w.tell(0, json!({ "is": "place", "room": ROOM, "video": false }));
    assert_eq!((w.how(0), w.ends().len()), (Some(How::Failed), 0));

    // Given up while the invitation was still on its way: the chat says so once it is there.
    let mut calls = Calls::default();
    let acts = calls.handle(Event::Place { room: ROOM.into(), video: false }, 0, CLOCK);
    let Act::Invite { call, .. } = &acts[0] else { panic!() };
    let acts = calls.handle(Event::Hang, 10, CLOCK);
    assert!(!acts.iter().any(|a| matches!(a, Act::Record { .. })));
    let acts = calls.handle(Event::Placed { call: call.clone(), ok: true }, 20, CLOCK);
    assert!(acts.iter().any(|a| matches!(a, Act::Record { text, .. } if text.contains("cancelled"))));
}

#[test]
fn camera_and_microphone_are_shown_to_the_other() {
    let mut w = World::new(&[0, 1]);
    w.talk(0, 1);
    w.tell(0, json!({ "is": "camera", "on": true }));
    w.tell(1, json!({ "is": "mute", "on": true }));
    assert!(w.view(1).now.unwrap().their_camera && w.view(0).now.unwrap().their_mute);
    assert!(!w.view(0).now.unwrap().their_camera);
}

#[test]
fn whoever_passes_it_on_learns_nothing_and_changes_nothing() {
    let mut w = World::new(&[0, 1]);
    w.talk(0, 1);
    for bytes in w.seen.clone() {
        let sealed = BASE64_STANDARD.decode(&bytes).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("offer") && sealed.len() % 4096 < 64, "always one of a few sizes");
    }
    let call = w.call(1);
    // What was said before, what a device said itself, and what somebody has changed.
    let all = w.seen.clone();
    let state = (w.phones[0].set.clone(), w.phones[1].set.clone());
    for bytes in all {
        let mut other = BASE64_STANDARD.decode(&bytes).unwrap();
        other[40] ^= 1;
        for (who, bytes) in [(0, bytes.clone()), (1, bytes), (0, BASE64_STANDARD.encode(&other)), (1, BASE64_STANDARD.encode(&other)), (0, "?".into()), (1, String::new())] {
            w.give(who, Event::Heard { call: call.clone(), bytes });
        }
    }
    assert_eq!((w.phase(0), w.phase(1)), (Some(Phase::Talking), Some(Phase::Talking)));
    assert_eq!((w.phones[0].set.clone(), w.phones[1].set.clone()), state);
}

#[test]
fn what_nobody_could_use_is_refused() {
    let id = "0123456789abcdef0123456789abcdef";
    let good = json!({ "call": id, "key": "00".repeat(32), "from": id, "video": true });
    assert!(is_valid("call", &good.to_string()));
    for (field, value) in [("call", json!("x")), ("key", json!("00")), ("from", json!("")), ("video", json!(1))] {
        let mut bad = good.clone();
        bad[field] = value;
        assert!(!is_valid("call", &bad.to_string()), "{field}");
    }
    assert!(is_valid("call_end", &json!({ "call": id, "how": "missed", "secs": 0 }).to_string()));
    for how in ["elsewhere", "lost", "?"] {
        assert!(!is_valid("call_end", &json!({ "call": id, "how": how, "secs": 0 }).to_string()));
    }
    assert!(!is_valid("call_end", &json!({ "call": id, "how": "answered", "secs": -1 }).to_string()));
}

/// Trying dead addresses takes the other device seconds.
#[test]
fn addresses_that_lead_nowhere_are_not_told() {
    let mut w = World::new(&[0, 1]);
    w.talk(0, 1);
    let call = w.call(0);
    let line = |how: &str, address: &str, kind: &str| format!("candidate:1 1 {how} 2122260223 {address} 50000 typ {kind} generation 0");
    let good = [line("udp", "192.168.1.5", "host"), line("udp", "2001:db8::5", "host"), line("UDP", "a1b2.local", "host"), line("udp", "203.0.113.9", "srflx raddr 0.0.0.0 rport 0"), line("udp", "198.51.100.7", "relay")];
    let dead = [line("tcp", "192.168.1.5", "host tcptype active"), line("udp", "fe80::1c2b", "host"), line("udp", "169.254.10.1", "host"), line("udp", "127.0.0.1", "host"), line("udp", "::1", "host")];
    for candidate in dead.iter().chain(&good).cloned() {
        w.give(0, Event::Found { call: call.clone(), candidate: Candidate { candidate, mid: Some("0".into()), line: 0 } });
    }
    w.wait(1000);
    assert_eq!(w.phones[1].candidates[1..], good);
}
