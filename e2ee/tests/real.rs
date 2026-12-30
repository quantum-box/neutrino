//! The same devices against the real server, over HTTP. Build ../server first.
mod harness;
use e2ee::{Error, remote::{Remote, Wire}};
use harness::*;
use keys::hex;
use serde_json::Value;

fn say(p: &mut Person, room: &str, text: &str) {
    let sent = p.d.send(room, text).unwrap();
    assert!(sent.waiting.is_none(), "{:?}", sent.waiting);
}

fn texts(p: &mut Person, room: &str) -> Vec<String> {
    p.d.server.look().unwrap();
    p.d.sync().unwrap();
    assert!(p.d.refused(room).unwrap().is_empty(), "{:?}", p.d.refused(room));
    p.d.messages(room).unwrap().into_iter().map(|m| m.text).collect()
}

const MARK: &str = "SECRET-MARK-7f3a";

#[test]
fn a_family_talks_and_the_server_reads_nothing() {
    let w = Server::start();
    let mut hana = w.join("hana", "09000000001");
    let mut taro = w.join("taro", "09000000002");
    let mut gran = w.join("gran", "09000000003");
    let mut pad = w.further(&mut hana, "hana-pad");
    w.befriend(&mut hana, &mut taro, "taro");
    w.befriend(&mut hana, &mut gran, "gran");
    pad.d.befriend(&taro.id).unwrap();
    pad.d.befriend(&gran.id).unwrap();

    let room = e2ee::device::new_id();
    assert!(hana.d.create_room(&room, &[]).unwrap());
    let (t, g) = (taro.id.clone(), gran.id.clone());
    hana.d.change(&room, &[&t, &g], &[]).unwrap();
    for p in [&mut pad, &mut taro, &mut gran] {
        assert!(texts(p, &room).is_empty());
    }
    let mut said = vec![];
    for (i, p) in [&mut hana, &mut pad, &mut taro, &mut gran].into_iter().enumerate() {
        said.push(format!("{MARK} {i}"));
        say(p, &room, &said[i]);
    }
    for p in [&mut hana, &mut pad, &mut taro, &mut gran] {
        assert_eq!(texts(p, &room), said);
        assert_eq!(p.d.members(&room).unwrap().len(), 4);
    }

    // Nothing new: one question, however many rooms there are.
    let before = taro.http.seen.lock().unwrap().1;
    texts(&mut taro, &room);
    assert_eq!(taro.http.seen.lock().unwrap().1 - before, 1);

    // The phone is lost. Taken off the list, it is signed out and reads nothing more.
    pad.d.set_listed(&hana.d.key.clone(), false).unwrap();
    say(&mut taro, &room, &format!("{MARK} after"));
    assert!(matches!(hana.d.sync(), Err(Error::Server(401, _))));
    assert_eq!(hana.d.messages(&room).unwrap().len(), 4);
    assert_eq!(texts(&mut pad, &room).len(), 5);

    // Someone who is removed learns of it, and reads nothing that comes later.
    pad.d.change(&room, &[], &[&g]).unwrap();
    say(&mut taro, &room, &format!("{MARK} without her"));
    assert_eq!(texts(&mut gran, &room).len(), 5);
    assert!(!gran.d.is_active(&room).unwrap());
    let all = gran.http.call("GET", &format!("/v1/mls/rooms/{room}/envelopes?after=0"), None).1;
    let taros = taro.http.call("GET", &format!("/v1/mls/rooms/{room}/envelopes?after=0"), None).1;
    assert_eq!(all.as_array().unwrap().len() + 1, taros.as_array().unwrap().len());

    // Strangers get nowhere.
    let mut eve = w.join("eve", "09000000004");
    for (method, path) in [("GET", format!("/v1/mls/rooms/{room}/envelopes?after=0")), ("GET", format!("/v1/mls/rooms/{room}/info")),
        ("POST", format!("/v1/mls/rooms/{room}")), ("GET", format!("/v1/mls/people/{t}/list")), ("POST", format!("/v1/mls/devices/{}/package", hex::encode(&taro.d.key)))] {
        assert_eq!(eve.http.call(method, &path, None).0, 404, "{path}");
    }
    let own = e2ee::device::new_id();
    assert!(eve.d.create_room(&own, &[]).unwrap());
    assert!(eve.d.change(&own, &[&t], &[]).is_err(), "only friends can be brought in");

    // Not in the database, not in any answer, and not in a log that writes down everything.
    let mut held = vec![("log", std::fs::read(w.dir.path().join("log")).unwrap())];
    // The Worker has it elsewhere, behind a link.
    let db = std::fs::canonicalize(w.dir.path().join("server.db")).unwrap();
    for end in ["", "-wal"] {
        held.push(("database", std::fs::read(format!("{}{end}", db.display())).unwrap_or_default()));
    }
    for p in [&hana, &pad, &taro, &gran] {
        held.push(("answers", p.http.seen.lock().unwrap().0.clone().into_bytes()));
    }
    for (what, bytes) in &held {
        assert!(!bytes.windows(MARK.len()).any(|x| x == MARK.as_bytes()), "found in {what}");
    }
    assert!(held[0].1.len() > 10_000 && held[1].1.len() + held[2].1.len() > 10_000 && held[3].1.len() > 1000);
}

/// Both open the chat at once. One makes the keys, the other is let in, whoever is first.
#[test]
fn two_friends_open_their_chat_at_the_same_time() {
    let w = Server::start();
    let mut a = w.join("aaa", "09000000011");
    let mut b = w.join("bbb", "09000000012");
    w.befriend(&mut a, &mut b, "bbb");
    let room = w.direct(&a);
    assert_eq!(room, w.direct(&b));
    let (x, y) = (a.id.clone(), b.id.clone());
    let ours = std::thread::scope(|t| {
        let one = t.spawn(|| a.d.create_room(&room, &[&y]).unwrap());
        let two = t.spawn(|| b.d.create_room(&room, &[&x]).unwrap());
        (one.join().unwrap(), two.join().unwrap())
    });
    assert!(ours.0 != ours.1, "{ours:?}");
    let (first, second, other) = if ours.0 { (&mut a, &mut b, y) } else { (&mut b, &mut a, x) };
    first.d.change(&room, &[&other], &[]).unwrap();
    say(first, &room, "one");
    assert_eq!(texts(second, &room), ["one"]);
    say(second, &room, "two");
    assert_eq!(texts(first, &room), ["one", "two"]);
    // Both write at once, again and again.
    std::thread::scope(|t| {
        for p in [&mut a, &mut b] {
            let room = &room;
            t.spawn(move || (0..30).for_each(|i| say(p, room, &format!("{i}"))));
        }
    });
    let seen = texts(&mut a, &room);
    assert_eq!(seen.len(), 62);
    assert_eq!(seen, texts(&mut b, &room));
}

/// Names, goodbyes and messages that are taken back.
#[test]
fn a_group_has_a_name_and_people_can_leave() {
    use e2ee::device::{LEAVE, TITLE, new_id};
    let w = Server::start();
    let mut hana = w.join("hana", "09000000021");
    let mut taro = w.join("taro", "09000000022");
    let mut gran = w.join("gran", "09000000023");
    w.befriend(&mut hana, &mut taro, "taro");
    w.befriend(&mut hana, &mut gran, "gran");
    let (t, g) = (taro.id.clone(), gran.id.clone());
    let room = new_id();
    hana.d.create_room(&room, &[]).unwrap();
    hana.d.change(&room, &[&t], &[]).unwrap();
    // The answer got lost, so it is sent again. It arrives once.
    for _ in 0..2 {
        assert!(hana.d.send_as(&room, "name-1", TITLE, "SECRET-MARK 旅行").unwrap().waiting.is_none());
    }
    texts(&mut taro, &room);
    assert_eq!(taro.d.title(&room).unwrap().as_deref(), Some("SECRET-MARK 旅行"));

    // Whoever comes later learns the name too, and an old name does not come back with it.
    taro.d.send_as(&room, "name-2", TITLE, "春の旅行").unwrap();
    texts(&mut hana, &room);
    hana.d.change(&room, &[&g], &[]).unwrap();
    hana.d.catch_up().unwrap();
    texts(&mut gran, &room);
    texts(&mut taro, &room);
    for p in [&hana, &taro, &gran] {
        assert_eq!(p.d.title(&room).unwrap().as_deref(), Some("春の旅行"));
        assert_eq!(p.d.people(&room).unwrap().len(), 3);
    }
    let pad = w.further(&mut gran, "gran-pad");
    let mut pad = pad;
    // Alone, it would have to ask about people it has never heard of. Her phone vouches for them.
    assert!(matches!(pad.d.come_back(&room), Err(Error::Unconfirmed(_))));
    let list = w.ok(&gran.http.token, "GET", "/v1/keys", Value::Null)["list"].as_str().unwrap().to_owned();
    gran.d.settle_devices(&serde_json::from_str(&list).unwrap()).unwrap();
    gran.d.catch_up().unwrap();
    texts(&mut pad, &room);
    assert_eq!(pad.d.title(&room).unwrap().as_deref(), Some("春の旅行"));

    // Grandmother leaves with one device. Both are out before the next message is sealed.
    gran.d.send_as(&room, "bye", LEAVE, "").unwrap();
    assert!(gran.d.has_left(&room).unwrap() && !gran.d.is_inside(&room).unwrap());
    assert!(gran.d.send(&room, "still here?").is_err());
    texts(&mut taro, &room);
    say(&mut taro, &room, "only us now");
    assert_eq!(texts(&mut hana, &room), ["only us now"]);
    assert_eq!(hana.d.people(&room).unwrap().len(), 2);
    assert!(texts(&mut pad, &room).is_empty());
    assert!(!pad.d.is_inside(&room).unwrap());
    // And can be invited again.
    hana.d.change(&room, &[&g], &[]).unwrap();
    say(&mut hana, &room, "welcome back");
    assert_eq!(texts(&mut gran, &room), ["welcome back"]);
    assert!(gran.d.is_inside(&room).unwrap());

    // Taken back without a connection: never arrives, and nobody is told that one is missing.
    let base = std::mem::replace(&mut taro.d.server, Remote::new(Http { base: "http://127.0.0.1:1".into(), ..taro.http.clone() }));
    assert!(matches!(taro.d.send_as(&room, "late", "", "on my way").unwrap().waiting, Some(Error::Server(0, _))));
    taro.d.server = base;
    assert!(taro.d.take_back("late").unwrap());
    say(&mut taro, &room, "at home");
    texts(&mut hana, &room);
    let last = hana.d.messages(&room).unwrap().pop().unwrap();
    assert_eq!((last.text.as_str(), last.missing), ("at home", 0));
}

/// Friends no more, they cannot write to each other. But a new device must still get into the chat,
/// or it would hold up everything else.
#[test]
fn an_ended_friendship_does_not_stop_a_new_device() {
    let w = Server::start();
    let mut hana = w.join("hana", "09000000031");
    let mut taro = w.join("taro", "09000000032");
    w.befriend(&mut hana, &mut taro, "taro");
    let room = w.direct(&hana);
    let t = taro.id.clone();
    hana.d.create_room(&room, &[&t]).unwrap();
    hana.d.change(&room, &[&t], &[]).unwrap();
    say(&mut hana, &room, "one");
    w.ok(&hana.http.token, "DELETE", &format!("/v1/friends/{t}"), Value::Null);
    let mut pad = w.further(&mut hana, "hana-pad");
    let list = w.ok(&hana.http.token, "GET", "/v1/keys", Value::Null)["list"].as_str().unwrap().to_owned();
    hana.d.settle_devices(&serde_json::from_str(&list).unwrap()).unwrap();
    assert!(texts(&mut pad, &room).is_empty());
    assert!(pad.d.is_inside(&room).unwrap());
    assert!(matches!(pad.d.send(&room, "two").unwrap().waiting, Some(Error::Server(403, _))));
    assert_eq!(texts(&mut taro, &room), ["one"]);
}
