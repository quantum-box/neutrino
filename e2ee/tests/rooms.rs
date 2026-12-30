mod common;
use common::*;
use e2ee::{Error, device::*, identity::DeviceList};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::types::SignatureScheme;

#[test]
fn five_devices_read_the_same_and_the_server_reads_nothing() {
    let w = World::new();
    let mut all = family(&w);
    let secret = "SECRET-MARK";
    for i in 0..all.len() {
        say(&mut all[i], R, &format!("{secret} {i}"));
    }
    all.iter_mut().for_each(|d| d.sync().unwrap());
    let first = all[0].messages(R).unwrap();
    assert_eq!(first.len(), 5);
    for d in &all {
        assert_eq!(d.messages(R).unwrap(), first);
        assert!(d.refused(R).unwrap().is_empty());
        assert_eq!(d.members(R).unwrap().len(), 5);
    }
    assert!(!contains(&w.server_bytes(), secret));
    // The search itself works: the device's own file does contain it.
    assert!(contains(&std::fs::read(w.path("gran-phone")).unwrap(), secret));
}

#[test]
fn a_lost_phone_reads_nothing_more_even_with_the_servers_help() {
    let w = World::new();
    let [mut lost, mut pad, mut taro, mut mac, mut gran] = family(&w);
    say(&mut taro, R, "before");
    lost.sync().unwrap();
    // Only the list changes. Nobody has removed the phone from the room yet.
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut gran, R, "after");
    lost.sync().unwrap();
    assert_eq!(texts(&lost), ["before"]);
    assert!(!lost.is_active(R).unwrap());
    for d in [&mut pad, &mut taro, &mut mac] {
        d.sync().unwrap();
        assert_eq!(texts(d), ["before", "after"]);
        assert_eq!(d.members(R).unwrap().len(), 4);
    }
    // An honest server lets it neither send nor return.
    assert!(lost.send(R, "hello").is_err());
    assert!(lost.come_back(R).is_err());
    lost.modified = true;
    assert!(matches!(lost.come_back(R), Err(Error::Refused)));
}

/// The server shows everyone the list from before the removal and lets the phone back in.
#[test]
fn a_dishonest_server_letting_the_lost_phone_back_in_gains_nothing() {
    let w = World::new();
    let [mut lost, mut pad, mut taro, ..] = family(&w);
    let mut mallory = w.first("mallory", "mallory");
    mallory.befriend("hanako").unwrap();
    let old = pad.server.list("hanako").unwrap().unwrap();
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut taro, R, "one");
    w.force_list(&old);
    lost.modified = true;
    mallory.modified = true;
    lost.sync().unwrap();
    assert!(!lost.is_active(R).unwrap());
    lost.come_back(R).unwrap();
    lost.change(R, &["mallory"], &[]).unwrap();
    say(&mut lost, R, "I am hanako");
    // Taro has recorded the removal: he follows none of it and shows none of it.
    assert!(matches!(taro.sync(), Ok(()) | Err(Error::CutOff)));
    assert_eq!(texts(&taro), ["one"]);
    assert_eq!(taro.refused(R).unwrap()[0].1, "this change is not allowed: a removed device tried to return");
    assert!(matches!(stays(&mut taro, "two"), Error::CutOff));
    for d in [&mut lost, &mut mallory] {
        let _ = d.sync();
        assert!(!texts(d).iter().any(|t| t == "one" || t == "two"));
    }
}

#[test]
fn an_older_device_list_stops_sending() {
    let w = World::new();
    let [lost, mut pad, mut taro, ..] = family(&w);
    let old = pad.server.list("hanako").unwrap().unwrap();
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut taro, R, "one");
    let honest = pad.server.list("hanako").unwrap().unwrap();
    w.force_list(&old);
    assert!(matches!(stays(&mut taro, "two"), Error::OldList(_)));
    w.force_list(&honest);
    taro.flush(R).unwrap();
    pad.sync().unwrap();
    assert_eq!(texts(&pad), ["one", "two"]);
}

/// The removal is recorded even in a room the phone was not in, or it could still enter there.
#[test]
fn a_removed_device_cannot_enter_a_room_it_was_never_in() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    let mut spare = w.unready(&mut hana, "hana-spare");
    befriend(&mut [&mut spare], &["taro", "gran"]);
    say(&mut hana, R, "zero");
    let old = hana.server.list("hanako").unwrap().unwrap();
    hana.set_listed(&spare.key, false).unwrap();
    say(&mut taro, R, "one");
    w.force_list(&old);
    spare.modified = true;
    spare.come_back(R).unwrap();
    assert!(matches!(taro.sync(), Err(Error::CutOff) | Ok(())));
    assert!(matches!(stays(&mut taro, "two"), Error::CutOff));
    let _ = spare.sync();
    assert!(texts(&spare).is_empty());
}

#[test]
fn a_removed_phone_cannot_approve_devices() {
    let w = World::new();
    let [mut lost, mut pad, mut taro, ..] = family(&w);
    let before = pad.server.list("hanako").unwrap().unwrap();
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut taro, R, "one");
    let thief = Device::create(&w.path("thief"), w.server(), "hanako", &lost.person().unwrap()).unwrap();
    assert!(lost.set_listed(&thief.key, true).is_err());
    // Even if the server hides the removal from the phone, Taro sees two contradicting lists.
    let mut phone = Device::open(&w.path("hana-phone"), w.server()).unwrap();
    let key: String = rusqlite::Connection::open(w.path("hana-phone")).unwrap().query_row("SELECT device FROM me", [], |r| r.get(0)).unwrap();
    let key: SignatureKeyPair = serde_json::from_str(&key).unwrap();
    w.force_list(&before.with(&key, &thief.key, false).unwrap());
    assert!(matches!(stays(&mut taro, "two"), Error::SplitList(_)));
    let _ = phone.sync();
    // The phone holds only the public half of the owner's key.
    assert_eq!(phone.person().unwrap(), before.person);
}

#[test]
fn a_person_whose_only_phone_broke_returns_without_help() {
    let w = World::new();
    let (mut gran, person) = Device::first(&w.path("old"), w.server(), "gran").unwrap();
    let mut taro = w.first("taro", "taro");
    befriend(&mut [&mut gran], &["taro"]);
    taro.create_room(R, &[]).unwrap();
    taro.change(R, &["gran"], &[]).unwrap();
    gran.sync().unwrap();
    say(&mut taro, R, "old");
    // Recovery itself is step 6. Here the owner's key is simply at hand.
    let mut new = Device::create(&w.path("new"), w.server(), "gran", person.public()).unwrap();
    let key = new.key.clone();
    new.approve(&person, &key).unwrap();
    new.set_listed(&gran.key, false).unwrap();
    // Taro speaks before the new phone is ready. Grandmother has no device in the room at all then.
    say(&mut taro, R, "meanwhile");
    assert_eq!(taro.members(R).unwrap().len(), 1);
    // The new phone knows nobody yet, so its owner has to look at the names first.
    assert!(matches!(new.come_back(R), Err(Error::Unconfirmed(who)) if who == ["taro"]));
    new.confirm(R, &["taro"]).unwrap();
    new.come_back(R).unwrap();
    say(&mut new, R, "I am back");
    say(&mut taro, R, "welcome");
    new.sync().unwrap();
    assert_eq!(texts(&new), ["I am back", "welcome"]);
    assert!(taro.refused(R).unwrap().is_empty());
}

#[test]
fn a_stranger_cannot_let_themselves_in() {
    let w = World::new();
    let [_, _, mut taro, ..] = family(&w);
    let mut stranger = w.first("stranger", "stranger");
    stranger.modified = true;
    assert!(matches!(stranger.come_back(R), Err(Error::Refused)));
    say(&mut taro, R, "still fine");
    // A dishonest server can block the room this way, but nothing leaks.
    w.force_into(R, "stranger");
    stranger.come_back(R).unwrap();
    assert!(matches!(stays(&mut taro, "private"), Error::CutOff));
    assert_eq!(taro.members(R).unwrap().len(), 5);
    let _ = stranger.sync();
    assert!(texts(&stranger).is_empty());
}

/// Someone builds their own room with the same name and invites Taro to it.
#[test]
fn an_invitation_never_replaces_a_working_room() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    let elsewhere = World::new();
    let mut mallory = Device::first(&w.path("mallory"), elsewhere.server(), "mallory").unwrap().0;
    // Her own server knows Taro's device and one of his packages.
    elsewhere.force_list(&taro.server.list("taro").unwrap().unwrap());
    let package = taro.server.take_package(&taro.key).unwrap().unwrap();
    mallory.server.put_package("taro", &taro.key, &package, i64::MAX).unwrap();
    mallory.create_room(R, &[]).unwrap();
    mallory.change(R, &["taro"], &[]).unwrap();
    let (_, _, _, welcome) = mallory.server.welcomes(&taro.key).unwrap().remove(0);
    w.force_list(&mallory.server.list("mallory").unwrap().unwrap());
    let invite = |device: &[u8], room: &str, seq: i64| {
        w.server().0.execute("INSERT INTO welcomes(device, room, seq, bytes) VALUES(?1, ?2, ?3, ?4)", rusqlite::params![device, room, seq, welcome]).unwrap();
    };
    invite(&taro.key, R, 99);
    taro.sync().unwrap();
    assert_eq!(taro.members(R).unwrap().len(), 5);
    say(&mut taro, R, "PRIVATE");
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["PRIVATE"]);
}

#[test]
fn an_invitation_from_a_stranger_waits_for_the_person() {
    let w = World::new();
    let mut taro = w.first("taro", "taro");
    let mut other = w.first("other", "other");
    other.create_room("new", &[]).unwrap();
    other.change("new", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    assert_eq!(taro.invitations().unwrap(), [("new".to_string(), "other".to_string())]);
    assert!(taro.rooms().unwrap().is_empty());
    taro.befriend("other").unwrap();
    taro.sync().unwrap();
    assert!(taro.invitations().unwrap().is_empty());
    say(&mut taro, "new", "hello");
}

/// The server supplies made-up facts about the room, naming only a stranger.
#[test]
fn coming_back_into_a_made_up_room_needs_confirmation() {
    let w = World::new();
    let [_, _, _, mut mac, _] = family(&w);
    let mut mallory = w.first("mallory", "mallory");
    // She writes Taro into her room's record, and even adds one of his devices.
    mallory.create_room("trap", &[]).unwrap();
    mallory.change("trap", &["taro"], &[]).unwrap();
    mallory.sync().unwrap();
    assert!(matches!(mac.come_back("trap"), Err(Error::Unconfirmed(who)) if who == ["mallory"]));
    assert_eq!(mac.rooms().unwrap(), [R]);
}

#[test]
fn a_broken_invitation_holds_nothing_up() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    say(&mut taro, R, "hello");
    w.server().0.execute("INSERT INTO welcomes(device, room, seq, bytes) VALUES(?1, 'x', 1, x'00')", [&gran.key]).unwrap();
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["hello"]);
    assert_eq!(gran.refused("x").unwrap().len(), 1);
    assert!(gran.server.welcomes(&gran.key).unwrap().is_empty());
}

/// An outsider's change under a name that does not exist must not hold up reading.
#[test]
fn an_invented_name_holds_up_neither_reading_nor_other_rooms() {
    let w = World::new();
    let [mut hana, _, mut taro, _, mut gran] = family(&w);
    hana.create_room("zoo", &[]).unwrap();
    hana.change("zoo", &["gran"], &[]).unwrap();
    say(&mut taro, R, "hello");
    let mut ghost = w.first("ghost", "ghost");
    ghost.modified = true;
    w.force_into(R, "ghost");
    ghost.come_back(R).unwrap();
    w.server().0.execute("DELETE FROM lists WHERE account = 'ghost'", []).unwrap();
    say(&mut hana, "zoo", "over here");
    let _ = gran.sync();
    let _ = gran.sync();
    assert_eq!(texts(&gran), ["hello"]);
    assert_eq!(gran.messages("zoo").unwrap().len(), 1);
}

/// The server lags behind for a moment: a genuine change waits instead of being thrown away.
#[test]
fn a_late_device_list_delays_but_loses_nothing() {
    let w = World::new();
    let [mut hana, _, mut taro, _, mut gran] = family(&w);
    let old = hana.server.list("hanako").unwrap().unwrap();
    say(&mut taro, R, "before");
    let _spare = w.further(&mut hana, "hana-spare");
    let new = hana.server.list("hanako").unwrap().unwrap();
    say(&mut hana, R, "after");
    w.force_list(&old);
    assert!(matches!(gran.sync(), Err(Error::OldList(_))));
    assert_eq!(texts(&gran), ["before"]);
    w.force_list(&new);
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["before", "after"]);
    assert!(gran.refused(R).unwrap().is_empty());
}

#[test]
fn a_swapped_key_stops_sending() {
    let w = World::new();
    let [_, _, mut taro, ..] = family(&w);
    let elsewhere = World::new();
    let evil = elsewhere.first("gran", "evil");
    w.force_list(&evil.server.list("gran").unwrap().unwrap());
    assert!(matches!(stays(&mut taro, "private"), Error::KeyChanged(a) if a == "gran"));
    assert_eq!(taro.waiting(R).unwrap(), 1);
}

#[test]
fn a_forged_list_is_rejected() {
    let w = World::new();
    let [_, _, mut taro, ..] = family(&w);
    let list = taro.server.list("gran").unwrap().unwrap();
    let forger = SignatureKeyPair::new(SignatureScheme::ED25519).unwrap();
    let forged = list.with(&forger, &[1; 32], false).unwrap();
    assert!(taro.server.put_list(&forged).is_err());
    w.force_list(&forged);
    assert!(matches!(stays(&mut taro, "private"), Error::BadList));
}

/// Two devices edit the list at the same moment, over and over: no edit is lost.
#[test]
fn list_changes_at_once_are_both_kept() {
    let w = World::new();
    let mut phone = w.first("a", "phone");
    let _pad = w.further(&mut phone, "pad");
    for i in 0..20u8 {
        let lost = [i, 0];
        phone.set_listed(&lost, true).unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for (name, device, listed) in [("phone", lost, false), ("pad", [i, 1], true)] {
                let (start, mut d) = (&start, Device::open(&w.path(name), w.server()).unwrap());
                s.spawn(move || {
                    start.wait();
                    d.set_listed(&device, listed).unwrap();
                });
            }
        });
        let list = phone.server.list("a").unwrap().unwrap();
        assert!(!list.is_active(&lost) && list.is_active(&[i, 1]));
    }
}

#[test]
fn a_device_that_is_not_ready_silences_nobody() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    let mut new = w.unready(&mut gran, "gran-new");
    befriend(&mut [&mut new], &["taro", "hanako"]);
    say(&mut taro, R, "one");
    say(&mut gran, R, "two");
    new.restock().unwrap();
    say(&mut taro, R, "three");
    new.sync().unwrap();
    assert_eq!(texts(&new), ["three"]);
}

#[test]
fn a_message_that_could_not_leave_is_sent_once() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    let list = taro.server.list("hanako").unwrap().unwrap();
    w.server().0.execute("DELETE FROM lists WHERE account = 'hanako'", []).unwrap();
    let sent = taro.send(R, "once").unwrap();
    assert!(sent.waiting.is_some());
    w.force_list(&list);
    taro.flush(R).unwrap();
    gran.sync().unwrap();
    let got = gran.messages(R).unwrap();
    assert_eq!((got.len(), &got[0].id), (1, &sent.id));
}

/// Removed and invited again while away: what was sent before the removal is still delivered.
#[test]
fn nothing_is_lost_around_a_removal() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    say(&mut hana, R, "while a member");
    hana.change(R, &[], &["taro"]).unwrap();
    // More than is saved in one go.
    for _ in 0..120 {
        say(&mut hana, R, "without taro");
    }
    hana.change(R, &["taro"], &[]).unwrap();
    say(&mut hana, R, "after");
    taro.sync().unwrap();
    assert_eq!(texts(&taro), ["while a member", "after"]);
    assert!(taro.refused(R).unwrap().is_empty());
}

/// The app touches the room between the removal and reading the new invitation.
#[test]
fn the_invitation_survives_whatever_the_app_does_first() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    let friends = hana.server.list("hanako").unwrap().unwrap();
    // This one is written, but cannot leave before Taro is removed.
    w.server().0.execute("DELETE FROM lists WHERE account = 'hanako'", []).unwrap();
    assert!(taro.send(R, "for the old circle").unwrap().waiting.is_some());
    w.force_list(&friends);
    hana.change(R, &[], &["taro"]).unwrap();
    hana.change(R, &["taro"], &[]).unwrap();
    assert!(taro.flush(R).is_err());
    assert!(matches!(taro.send(R, "x"), Err(Error::Evicted)));
    taro.sync().unwrap();
    assert!(taro.is_active(R).unwrap());
    say(&mut taro, R, "here again");
    hana.sync().unwrap();
    // The old message is not passed on to the new circle by itself.
    assert_eq!(texts(&hana), ["here again"]);
    assert_eq!(hana.messages(R).unwrap()[0].missing, 0);
    assert_eq!(taro.unsent(R).unwrap(), ["for the old circle"]);
}

/// Coming back when nothing is wrong, or twice at once. Crashes half way are in entering.rs.
#[test]
fn coming_back_is_safe_to_repeat() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    say(&mut taro, R, "one");
    gran.come_back(R).unwrap();
    assert_eq!(texts(&gran), ["one"]);
    for i in 0..15 {
        // Forget the keys, as after a broken change.
        let db = rusqlite::Connection::open(w.path("gran-phone")).unwrap();
        db.execute("UPDATE rooms SET cut_off = 1", []).unwrap();
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for _ in 0..2 {
                let (start, mut d) = (&start, Device::open(&w.path("gran-phone"), w.server()).unwrap());
                s.spawn(move || {
                    start.wait();
                    d.come_back(R).unwrap();
                });
            }
        });
        say(&mut taro, R, &format!("t{i}"));
        say(&mut gran, R, &format!("g{i}"));
        taro.sync().unwrap();
        assert!(texts(&gran).ends_with(&[format!("t{i}"), format!("g{i}")]));
        assert!(texts(&taro).ends_with(&[format!("t{i}"), format!("g{i}")]));
        assert!(taro.refused(R).unwrap().is_empty());
        assert_eq!(taro.members(R).unwrap().len(), 5);
    }
}

#[test]
fn a_room_claimed_before_a_crash_can_still_be_made() {
    let w = World::new();
    let (mut a, mut b) = (w.first("a", "a"), w.first("b", "b"));
    befriend(&mut [&mut b], &["a"]);
    let key = a.key.clone();
    assert!(a.server.create_room("a+b", "a", &key).unwrap());
    assert!(!b.create_room("a+b", &["a"]).unwrap());
    assert!(a.create_room("a+b", &[]).unwrap() && a.create_room("a+b", &[]).unwrap());
    a.change("a+b", &["b"], &[]).unwrap();
    b.sync().unwrap();
    say(&mut b, "a+b", "hi");
}

#[test]
fn everyone_changes_the_room_at_once() {
    let w = World::new();
    let mut all = family(&w);
    let names: Vec<String> = (0..5).map(|i| format!("friend{i}")).collect();
    let mut friends: Vec<Device> = names.iter().map(|n| w.first(n, n)).collect();
    befriend(&mut friends.iter_mut().collect::<Vec<_>>(), &["hanako", "taro", "gran"]);
    let paths = ["hana-phone", "hana-pad", "taro-phone", "taro-mac", "gran-phone"];
    std::thread::scope(|s| {
        for (path, name) in paths.iter().zip(&names) {
            let mut d = Device::open(&w.path(path), w.server()).unwrap();
            s.spawn(move || {
                for i in 0..5 {
                    say(&mut d, R, &format!("{path} {i}"));
                    if i == 2 {
                        d.change(R, &[name], &[]).unwrap();
                    }
                }
            });
        }
    });
    all.iter_mut().chain(&mut friends).for_each(|d| d.sync().unwrap());
    let first = all[0].messages(R).unwrap();
    assert_eq!(first.len(), 25);
    for d in &all {
        assert_eq!(d.messages(R).unwrap(), first);
        assert_eq!(d.members(R).unwrap().len(), 10);
        assert!(d.refused(R).unwrap().is_empty(), "{:?}", d.refused(R));
        assert!(d.messages(R).unwrap().iter().all(|m| m.missing == 0));
    }
    // Newcomers see only what was said after they joined.
    for d in &friends {
        assert!(first.ends_with(&d.messages(R).unwrap()));
        assert_eq!(d.members(R).unwrap().len(), 10);
    }
}

#[test]
fn a_removed_person_leaves_with_all_devices_and_can_return() {
    let w = World::new();
    let [mut hana, _, mut taro, mut mac, _] = family(&w);
    hana.change(R, &[], &["taro"]).unwrap();
    say(&mut hana, R, "without taro");
    for d in [&mut taro, &mut mac] {
        d.sync().unwrap();
        assert!(!d.is_active(R).unwrap());
        assert!(texts(d).is_empty());
    }
    hana.change(R, &["taro"], &[]).unwrap();
    say(&mut hana, R, "with taro");
    for d in [&mut taro, &mut mac] {
        d.sync().unwrap();
        assert_eq!(texts(d), ["with taro"]);
    }
}

#[test]
fn a_withheld_or_altered_envelope_is_noticed() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    say(&mut taro, R, "1");
    gran.sync().unwrap();
    say(&mut taro, R, "2");
    say(&mut taro, R, "3");
    let last: i64 = gran.server.0.query_row("SELECT max(seq) FROM log", [], |r| r.get(0)).unwrap();
    // The server drops "2" and closes the gap.
    gran.server.0.execute("DELETE FROM log WHERE seq = ?1", [last - 1]).unwrap();
    gran.server.0.execute("UPDATE log SET seq = ?1 - 1 WHERE seq = ?1", [last]).unwrap();
    gran.sync().unwrap();
    let got = gran.messages(R).unwrap();
    assert_eq!(got.iter().map(|m| (&*m.text, m.missing)).collect::<Vec<_>>(), [("1", 0), ("3", 1)]);
    // It delivers "3" again under another name, and a damaged copy.
    gran.server.0.execute("INSERT INTO log SELECT room, ?1, 'copy', bytes, 1 FROM log WHERE seq = ?1 - 1", [last]).unwrap();
    gran.server.0.execute("INSERT INTO log SELECT room, ?1 + 1, 'bad', CAST(substr(bytes, 1, length(bytes) - 1) || x'00' AS BLOB), 1 FROM log WHERE seq = ?1", [last]).unwrap();
    gran.sync().unwrap();
    assert_eq!(gran.messages(R).unwrap().len(), 2);
    assert_eq!(gran.refused(R).unwrap().len(), 2);
}

#[test]
fn both_make_the_same_room_at_once() {
    let w = World::new();
    let (mut a, mut b) = (w.first("a", "a"), w.first("b", "b"));
    befriend(&mut [&mut b], &["a"]);
    assert!(a.create_room("a+b", &[]).unwrap());
    assert!(!b.create_room("a+b", &["a"]).unwrap());
    a.change("a+b", &["b"], &[]).unwrap();
    b.sync().unwrap();
    say(&mut b, "a+b", "hi");
    a.sync().unwrap();
    assert_eq!(a.messages("a+b").unwrap()[0].text, "hi");
}

#[test]
fn long_offline_devices_catch_up() {
    let w = World::new();
    let [mut hana, mut pad, mut taro, _, mut gran] = family(&w);
    // While Grandmother is away, a phone comes and goes and people talk.
    let mut spare = w.further(&mut hana, "hana-spare");
    befriend(&mut [&mut spare], &["taro", "gran"]);
    hana.change(R, &[], &[]).unwrap();
    spare.sync().unwrap();
    say(&mut spare, R, "from the spare");
    pad.set_listed(&spare.key, false).unwrap();
    for i in 0..200 {
        say(&mut taro, R, &format!("{i}"));
    }
    let t = std::time::Instant::now();
    gran.sync().unwrap();
    println!("caught up on 200 messages in {:?}", t.elapsed());
    assert_eq!(texts(&gran).len(), 201);
    assert!(gran.refused(R).unwrap().is_empty());
}

/// A file in the app's own encrypted form, with keys from outside, put back from an older copy.
#[test]
fn an_older_copy_enters_anew_and_never_uses_its_keys_again() {
    let w = World::new();
    let [mut hana, _, mut taro, mut mac, mut gran] = family(&w);
    let key = SignatureKeyPair::new(SignatureScheme::ED25519).unwrap();
    hana.set_listed(key.public(), true).unwrap();
    let person = hana.person().unwrap();
    let open = |name: &str, fresh: bool| {
        let db = rusqlite::Connection::open(w.path(name)).unwrap();
        db.execute_batch("PRAGMA key = 'test';").unwrap();
        Device::over(db, w.server(), "hanako", &person, &key, fresh).unwrap()
    };
    let mut desk = open("desk", true);
    befriend(&mut [&mut desk], &["taro", "gran"]);
    desk.restock().unwrap();
    hana.change(R, &[], &[]).unwrap();
    desk.sync().unwrap();
    say(&mut desk, R, "one");
    drop(desk);
    std::fs::copy(w.path("desk"), w.path("copy")).unwrap();
    // Opening it in the ordinary way changes nothing.
    let mut desk = open("desk", true);
    say(&mut desk, R, "two");
    say(&mut desk, R, "three");
    say(&mut taro, R, "four");
    drop(desk);
    assert!(!contains(&std::fs::read(w.path("desk")).unwrap(), "three"), "the file is encrypted");

    let mut desk = open("copy", false);
    assert!(desk.members(R).is_err(), "the old keys are gone before anything is sent");
    desk.sync().unwrap();
    say(&mut desk, R, "five");
    say(&mut taro, R, "six");
    say(&mut desk, R, "seven");
    desk.sync().unwrap();
    // What came in between is known to be missing here. Nobody else notices anything.
    assert_eq!(texts(&desk), ["one", "five", "six", "seven"]);
    assert_eq!(desk.refused(R).unwrap().len(), 1);
    for d in [&mut hana, &mut taro, &mut mac, &mut gran] {
        d.sync().unwrap();
        assert_eq!(texts(d), ["one", "two", "three", "four", "five", "six", "seven"]);
        assert!(d.refused(R).unwrap().is_empty());
        assert_eq!(d.members(R).unwrap().len(), 6);
    }
}

/// The server gave a false key first. Taro has let the false device in, and then learned the right key.
/// `before` is what the false device does before that.
fn corrected(w: &World, before: impl FnOnce(&mut Device)) -> (Device, Device, DeviceList) {
    let (mut taro, mut evil) = (w.first("taro", "taro"), w.first("gran", "evil"));
    let elsewhere = World::new();
    let real = elsewhere.first("gran", "gran").server.list("gran").unwrap().unwrap();
    taro.befriend("gran").unwrap();
    evil.befriend("taro").unwrap();
    taro.create_room("a", &[]).unwrap();
    taro.change("a", &["gran"], &[]).unwrap();
    evil.sync().unwrap();
    taro.check_people("a").unwrap();
    before(&mut evil);
    w.force_list(&real);
    assert!(matches!(taro.befriend("gran"), Err(Error::KeyChanged(_))), "not on the server's word");
    taro.pins.insert("gran".into(), real.person.clone());
    taro.befriend("gran").unwrap();
    assert!(matches!(taro.check_people("a"), Err(Error::KeyChanged(_))), "the false device is still in there");
    (taro, evil, real)
}

/// Once the app knows the right key, that counts, and nothing goes to whoever came in under the false one.
#[test]
fn a_corrected_key_replaces_the_false_one() {
    let w = World::new();
    let (mut taro, evil, _) = corrected(&w, |_| {});
    assert!(taro.change("a", &["gran"], &[]).is_err());
    taro.change("a", &[], &["gran"]).unwrap();
    taro.check_people("a").unwrap();
    assert_eq!(taro.members("a").unwrap().len(), 1);
    // Nor does the false list come back.
    w.force_list(&evil.known_list("gran").unwrap().unwrap());
    assert!(matches!(taro.befriend("gran"), Err(Error::KeyChanged(_))));
}

/// What the false device says later never shows up under the name that was just confirmed, and what
/// was waiting here does not go out to it.
#[test]
fn a_false_device_is_neither_heard_nor_told() {
    let w = World::new();
    let (mut taro, mut evil, real) = corrected(&w, |_| {});
    w.force_list(&evil.known_list("gran").unwrap().unwrap());
    evil.send("a", "I am gran").unwrap();
    for (kind, text) in [("title", "mine"), ("leave", "")] {
        evil.send_as("a", kind, kind, text).unwrap();
    }
    assert_eq!(evil.waiting("a").unwrap(), 0);
    w.force_list(&real);
    taro.sync().unwrap();
    assert!(taro.messages("a").unwrap().is_empty());
    assert!(taro.title("a").unwrap().is_none());
    assert_eq!(taro.refused("a").unwrap().len(), 3);
    for list in [&real, &evil.known_list("gran").unwrap().unwrap()] {
        w.force_list(list);
        assert!(taro.send("a", "secret").unwrap().waiting.is_some());
        let _ = taro.sync();
        assert!(taro.waiting("a").unwrap() > 0);
    }
    evil.sync().unwrap();
    assert!(!evil.messages("a").unwrap().iter().any(|m| m.text == "secret"));
}

/// A change by the false device, which cannot be checked any more, does not keep it in.
#[test]
fn a_false_device_cannot_hold_on_to_a_room() {
    let w = World::new();
    let (mut taro, _, _) = corrected(&w, |evil| {
        let _second = w.further(evil, "evil-2");
        evil.change("a", &[], &[]).unwrap();
        assert_eq!(evil.members("a").unwrap().len(), 3);
    });
    taro.sync().unwrap();
    assert!(matches!(taro.check_people("a"), Err(Error::KeyChanged(_))));
    taro.change("a", &[], &["gran"]).unwrap();
    taro.check_people("a").unwrap();
    assert_eq!(taro.members("a").unwrap().len(), 1);
}

/// Taro was shown a false list and knows the right key by now. Others always had the right list.
/// Without asking for it, he can go into a room with the real person.
#[test]
fn an_honest_room_opens_once_the_key_is_known() {
    let w = World::new();
    let (mut taro, mut hana, mut gran) = (w.first("taro", "taro"), w.first("hana", "hana"), w.first("gran", "gran"));
    let real = gran.server.list("gran").unwrap().unwrap();
    let elsewhere = World::new();
    let evil = elsewhere.first("gran", "evil");
    w.force_list(&evil.known_list("gran").unwrap().unwrap());
    taro.befriend("gran").unwrap();
    w.force_list(&real);
    befriend(&mut [&mut hana, &mut gran], &["hana", "taro", "gran"]);
    taro.befriend("hana").unwrap();
    hana.create_room("b", &[]).unwrap();
    hana.change("b", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    taro.pins.insert("gran".into(), real.person.clone());
    hana.change("b", &["gran"], &[]).unwrap();
    say(&mut hana, "b", "hello");
    taro.sync().unwrap();
    assert_eq!(taro.messages("b").unwrap().len(), 1);
    taro.check_people("b").unwrap();
}

fn key_of(w: &World, name: &str) -> SignatureKeyPair {
    let db = rusqlite::Connection::open(w.path(name)).unwrap();
    serde_json::from_str(&db.query_row("SELECT device FROM me", [], |r| r.get::<_, String>(0)).unwrap()).unwrap()
}

/// A list that contradicts the room is not stored in place of the false one, or the right one would
/// be refused for good.
#[test]
fn a_forked_list_does_not_take_the_place_of_a_false_one() {
    let w = World::new();
    let (mut taro, mut hana, mut gran) = (w.first("taro", "taro"), w.first("hana", "hana"), w.first("gran", "gran"));
    let elsewhere = World::new();
    let evil = elsewhere.first("gran", "evil");
    let short = gran.server.list("gran").unwrap().unwrap();
    w.force_list(&evil.known_list("gran").unwrap().unwrap());
    taro.befriend("gran").unwrap();
    w.force_list(&short);
    let fork = short.with(&key_of(&w, "gran"), &[9; 32], true).unwrap();
    gran.set_listed(&[8; 32], true).unwrap();
    let real = gran.server.list("gran").unwrap().unwrap();
    befriend(&mut [&mut hana, &mut gran], &["hana", "taro", "gran"]);
    taro.befriend("hana").unwrap();
    hana.create_room("b", &[]).unwrap();
    hana.change("b", &["gran"], &[]).unwrap();
    hana.change("b", &["taro"], &[]).unwrap();
    taro.pins.insert("gran".into(), real.person.clone());
    w.force_list(&fork);
    let _ = taro.sync();
    assert!(!taro.is_inside("b").unwrap());
    assert_eq!(taro.known_list("gran").unwrap().unwrap().person, evil.known_list("gran").unwrap().unwrap().person);
    w.force_list(&real);
    taro.sync().unwrap();
    assert!(taro.is_inside("b").unwrap());
}

/// Hana still believes the false key and brings the false person in. Taro, who has compared the right
/// one, goes on reading once they are out.
#[test]
fn someone_else_brings_in_a_false_person() {
    let w = World::new();
    let (mut taro, mut hana, mut evil) = (w.first("taro", "taro"), w.first("hana", "hana"), w.first("gran", "evil"));
    let elsewhere = World::new();
    let real = elsewhere.first("gran", "gran").server.list("gran").unwrap().unwrap();
    befriend(&mut [&mut hana, &mut evil], &["hana", "taro", "gran"]);
    taro.befriend("hana").unwrap();
    hana.create_room("b", &[]).unwrap();
    hana.change("b", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    taro.pins.insert("gran".into(), real.person.clone());
    taro.sure.insert("gran".into());
    hana.change("b", &["gran"], &[]).unwrap();
    taro.sync().unwrap();
    assert!(matches!(taro.check_people("b"), Err(Error::KeyChanged(_))));
    evil.sync().unwrap();
    evil.send("b", "I am gran").unwrap();
    w.force_list(&real);
    hana.pins.insert("gran".into(), real.person.clone());
    hana.sync().unwrap();
    hana.befriend("gran").unwrap();
    hana.change("b", &[], &["gran"]).unwrap();
    say(&mut hana, "b", "hello");
    taro.sync().unwrap();
    taro.check_people("b").unwrap();
    let said: Vec<_> = taro.messages("b").unwrap().into_iter().map(|m| (m.from, m.text)).collect();
    assert_eq!(said, [("hana".to_owned(), "hello".to_owned())]);
}

/// The other way round: Taro only knows a false key, from the server. He waits, and has everything
/// once he corrects it.
#[test]
fn a_key_that_was_never_compared_refuses_nobody() {
    let w = World::new();
    let (mut taro, mut hana, mut gran) = (w.first("taro", "taro"), w.first("hana", "hana"), w.first("gran", "gran"));
    befriend(&mut [&mut hana, &mut gran], &["hana", "taro", "gran"]);
    taro.befriend("hana").unwrap();
    hana.create_room("b", &[]).unwrap();
    hana.change("b", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    taro.pins.insert("gran".into(), vec![7; 32]);
    hana.change("b", &["gran"], &[]).unwrap();
    gran.sync().unwrap();
    say(&mut gran, "b", "it is me");
    let _ = taro.sync();
    assert!(taro.refused("b").unwrap().is_empty());
    taro.pins.insert("gran".into(), gran.person().unwrap());
    taro.sure.insert("gran".into());
    taro.sync().unwrap();
    assert_eq!(taro.messages("b").unwrap().len(), 1);
}

/// A false device that says its person is gone, but stays, does not close the room for good.
#[test]
fn a_false_device_without_a_person_goes_out() {
    let w = World::new();
    let (mut taro, mut evil, _) = corrected(&w, |_| {});
    w.force_list(&evil.known_list("gran").unwrap().unwrap());
    evil.modified = true;
    // An honest server does not take that. This one is told that she stays.
    assert!(matches!(evil.change("a", &[], &["gran"]), Err(Error::Refused)));
    let db = rusqlite::Connection::open(w.path("evil")).unwrap();
    assert_eq!(db.execute(r#"UPDATE changes SET people = '["gran","taro"]'"#, []).unwrap(), 1);
    evil.change("a", &[], &["gran"]).unwrap();
    taro.sync().unwrap();
    assert_eq!((taro.people("a").unwrap(), taro.members("a").unwrap().len()), (vec!["taro".to_owned()], 2));
    taro.check_people("a").unwrap();
    say(&mut taro, "a", "secret");
    assert_eq!(taro.members("a").unwrap().len(), 1);
    let _ = evil.sync();
    assert!(!evil.messages("a").unwrap().iter().any(|m| m.text == "secret"));
}
