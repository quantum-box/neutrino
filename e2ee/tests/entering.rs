//! Entering a room again, by whatever way, with a server or a former member that lies; and being
//! stopped at the worst moments.
mod common;
use common::*;
use e2ee::{Error, device::*, server::Server};
use std::time::Duration;

fn stop_at(d: &mut Device, point: &'static str) {
    *d.hook.borrow_mut() = Some(Box::new(move |p| p == point));
}

/// Does something once, when the device gets to this point.
fn meanwhile(d: &mut Device, point: &'static str, act: impl FnOnce() + Send + 'static) {
    let mut act = Some(act);
    *d.hook.borrow_mut() = Some(Box::new(move |p| {
        if p == point && let Some(a) = act.take() {
            a();
        }
        false
    }));
}


/// The server repeats nothing and invents nothing here: the room simply can no longer be followed.
fn cut_off(w: &World, name: &str) {
    rusqlite::Connection::open(w.path(name)).unwrap().execute("UPDATE rooms SET cut_off = 1", []).unwrap();
}

fn copy_server(from: &World, to: &World) {
    from.server().0.execute("VACUUM INTO ?1", [to.path("server.db").to_str().unwrap()]).unwrap();
}

/// Hanako's lost phone, removed and out of the real room, builds another one with the same name on
/// `elsewhere`, where its removal is unknown, and brings in Taro, Grandmother and Mallory.
fn trap(w: &World, elsewhere: &World, lost: Device) -> (Device, Device) {
    drop(lost);
    {
        let db = rusqlite::Connection::open(w.path("hana-phone")).unwrap();
        db.execute("DELETE FROM rooms", []).unwrap();
        let mut q = db.prepare("SELECT m.name FROM sqlite_master m, pragma_table_info(m.name) c WHERE m.type = 'table' AND c.name = 'group_id'").unwrap();
        let tables: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().map(|t| t.unwrap()).collect();
        assert!(!tables.is_empty());
        tables.iter().for_each(|t| { db.execute(&format!("DELETE FROM {t}"), []).unwrap(); });
    }
    elsewhere.server().0.execute_batch("DELETE FROM rooms; DELETE FROM people; DELETE FROM log; DELETE FROM welcomes").unwrap();
    let mut mallory = elsewhere.first("mallory", "mallory");
    mallory.modified = true;
    let mut lost = Device::open(&w.path("hana-phone"), elsewhere.server()).unwrap();
    lost.modified = true;
    lost.create_room(R, &[]).unwrap();
    // Longer than the real room has existed, so that its age gives nothing away.
    for _ in 0..12 {
        lost.change(R, &["mallory"], &[]).unwrap();
        lost.change(R, &[], &["mallory"]).unwrap();
        mallory.restock().unwrap();
    }
    lost.change(R, &["gran", "taro"], &[]).unwrap();
    (lost, mallory)
}

fn sql_file(w: &World, name: &str, what: &str) {
    rusqlite::Connection::open(w.path(name)).unwrap().execute(what, []).unwrap();
}

#[test]
fn a_removed_phone_cannot_catch_someone_who_was_cut_off() {
    for by_invitation in [false, true] {
        let (w, elsewhere) = (World::new(), World::new());
        let [lost, mut pad, mut taro, _, mut gran] = family(&w);
        copy_server(&w, &elsewhere);
        pad.set_listed(&lost.key, false).unwrap();
        say(&mut taro, R, "real");
        gran.sync().unwrap();
        assert_eq!(gran.members(R).unwrap().len(), 4);
        cut_off(&w, "gran-phone");
        let (mut lost, mut mallory) = trap(&w, &elsewhere, lost);
        if !by_invitation {
            elsewhere.server().0.execute("DELETE FROM welcomes", []).unwrap();
        } else {
            elsewhere.server().0.execute("UPDATE welcomes SET seq = 1000", []).unwrap();
        }
        gran.server = elsewhere.server();
        let _ = gran.sync();
        let why = "the record went backwards";
        if by_invitation {
            assert!(gran.refused(R).unwrap().iter().any(|(_, w)| w.contains(why)), "{:?}", gran.refused(R));
        }
        assert!(matches!(gran.come_back(R), Err(Error::NotAllowed(w)) if w == why));
        assert!(matches!(stays(&mut gran, "PRIVATE"), Error::CutOff));
        let _ = lost.change(R, &["mallory"], &[]);
        for d in [&mut lost, &mut mallory] {
            let _ = d.sync();
            assert!(!texts(d).contains(&"PRIVATE".into()));
        }
        // With an honest server, everything goes on.
        gran.server = w.server();
        gran.come_back(R).unwrap();
        say(&mut gran, R, "still here");
        taro.sync().unwrap();
        assert_eq!(texts(&taro), ["real", "PRIVATE", "still here"]);
    }
}

/// The server shows Taro the room as it was before Grandmother was removed.
#[test]
fn a_removed_person_does_not_return_with_an_older_room() {
    let (w, before) = (World::new(), World::new());
    let [mut hana, _, mut taro, _, mut gran] = family(&w);
    copy_server(&w, &before);
    hana.change(R, &[], &["gran"]).unwrap();
    taro.sync().unwrap();
    cut_off(&w, "taro-phone");
    taro.server = before.server();
    assert!(matches!(taro.come_back(R), Err(Error::NotAllowed("an older state of the room"))));
    // Even if Grandmother's phone, which knows nothing of it, has moved the old room on.
    gran.server = before.server();
    for i in 0..4 {
        let mut spare = before.unready(&mut gran, &format!("spare{i}"));
        gran.server.0.execute("DELETE FROM packages", []).unwrap();
        spare.restock().unwrap();
        say(&mut gran, R, "hello?");
    }
    assert!(matches!(taro.come_back(R), Err(Error::Unconfirmed(who)) if who == ["gran"]));
    taro.server = w.server();
    taro.come_back(R).unwrap();
    assert!(!taro.members(R).unwrap().iter().any(|(a, _)| a == "gran"));
}

/// Mallory is a friend of Taro, but does not belong to the family.
#[test]
fn a_friends_other_room_does_not_replace_ours() {
    let (w, elsewhere) = (World::new(), World::new());
    let [_, _, mut taro, ..] = family(&w);
    copy_server(&w, &elsewhere);
    elsewhere.server().0.execute_batch("DELETE FROM rooms; DELETE FROM people; DELETE FROM log").unwrap();
    let mut mallory = elsewhere.first("mallory", "mallory");
    for _ in 0..5 {
        mallory.create_room(R, &[]).unwrap();
        mallory.set_listed(&[7; 32], true).ok();
        mallory.set_listed(&[7; 32], false).ok();
    }
    mallory.change(R, &["gran"], &[]).unwrap();
    mallory.change(R, &[], &["gran"]).unwrap();
    mallory.change(R, &["gran"], &[]).unwrap();
    mallory.change(R, &["taro"], &[]).unwrap();
    elsewhere.server().0.execute("UPDATE welcomes SET seq = 1000", []).unwrap();
    cut_off(&w, "taro-phone");
    taro.server = elsewhere.server();
    taro.befriend("mallory").unwrap();
    let _ = taro.sync();
    let _ = taro.sync();
    assert!(matches!(stays(&mut taro, "PRIVATE"), Error::CutOff));
}

#[test]
fn someone_elses_claim_to_our_room_is_noticed() {
    let w = World::new();
    let (mut taro, mut gran, mut mallory) = (w.first("taro", "taro"), w.first("gran", "gran"), w.first("mallory", "mallory"));
    befriend(&mut [&mut taro], &["gran", "mallory"]);
    befriend(&mut [&mut gran], &["taro"]);
    mallory.create_room("gran+taro", &[]).unwrap();
    mallory.change("gran+taro", &["taro"], &[]).unwrap();
    assert!(!taro.create_room("gran+taro", &["gran"]).unwrap());
    taro.sync().unwrap();
    assert!(taro.rooms().unwrap().is_empty());
    assert_eq!(taro.invitations().unwrap(), [("gran+taro".to_string(), "mallory".to_string())]);
    taro.decline("gran+taro").unwrap();
    taro.sync().unwrap();
    assert!(taro.invitations().unwrap().is_empty() && taro.rooms().unwrap().is_empty());
}

/// A stranger writes Hanako's name on an invitation. No false alarm, and nothing is held up.
#[test]
fn an_invitation_under_a_borrowed_name_is_no_alarm() {
    let (w, elsewhere) = (World::new(), World::new());
    let [_, _, mut taro, _, mut gran] = family(&w);
    let mut fake = elsewhere.first("hanako", "fake");
    elsewhere.force_list(&taro.server.list("taro").unwrap().unwrap());
    let package = taro.server.take_package(&taro.key).unwrap().unwrap();
    fake.server.put_package("taro", &taro.key, &package, i64::MAX).unwrap();
    fake.create_room("m", &[]).unwrap();
    fake.change("m", &["taro"], &[]).unwrap();
    let (.., welcome) = fake.server.welcomes(&taro.key).unwrap().remove(0);
    w.server().0.execute("INSERT INTO welcomes(device, room, seq, bytes) VALUES(?1, 'm', 1, ?2)", rusqlite::params![taro.key, welcome]).unwrap();
    say(&mut gran, R, "hello");
    for _ in 0..25 {
        taro.sync().unwrap();
    }
    assert_eq!(texts(&taro), ["hello"]);
    assert_eq!(taro.rooms().unwrap(), [R]);
    // After a week it is thrown away.
    sql(&w, "taro-phone", "UPDATE looks SET n = 100, first = 0, next = 0");
    taro.sync().unwrap();
    assert!(taro.server.welcomes(&taro.key).unwrap().is_empty());
}

#[test]
fn a_new_device_knows_its_own_owner() {
    let (w, elsewhere) = (World::new(), World::new());
    let (mut gran, _taro) = (w.first("gran", "gran"), w.first("taro", "taro"));
    let mut pad = w.further(&mut gran, "pad");
    let mut evil = elsewhere.first("gran", "evil");
    let honest = gran.server.list("gran").unwrap().unwrap();
    // A list of its own making, which even names the iPad.
    evil.set_listed(&pad.key, true).unwrap();
    w.force_list(&elsewhere.server().list("gran").unwrap().unwrap());
    w.server().0.execute("INSERT INTO rooms(id, creator, device, epoch) VALUES(?1, 'gran', ?2, 0)", rusqlite::params![R, pad.key]).unwrap();
    assert!(matches!(pad.create_room(R, &[]), Err(Error::KeyChanged(_))));
    w.force_list(&honest);
    assert!(pad.create_room(R, &[]).unwrap());
}

/// The room has recorded the removal, but the server shows a new device the list from before it.
#[test]
fn a_new_device_does_not_bring_the_lost_phone_back() {
    let w = World::new();
    let [mut lost, mut pad, mut taro, _, mut gran] = family(&w);
    let old = pad.server.list("hanako").unwrap().unwrap();
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut taro, R, "one");
    let new = pad.server.list("hanako").unwrap().unwrap();
    let mut second = w.further(&mut gran, "gran-pad");
    befriend(&mut [&mut second], &["taro", "gran"]);
    say(&mut taro, R, "two");
    w.force_list(&old);
    second.sync().unwrap();
    assert!(second.rooms().unwrap().is_empty());
    assert!(second.send(R, "PRIVATE").is_err());
    lost.modified = true;
    let _ = lost.sync();
    assert_eq!(lost.server.welcomes(&lost.key).unwrap().len(), 0);
    // The server was only late: the invitation still works.
    w.force_list(&new);
    second.sync().unwrap();
    assert_eq!(texts(&second), ["two"]);
    // The same for a device that is already inside, but has no list of its own yet.
    sql_file(&w, "gran-pad", "DELETE FROM lists WHERE account = 'hanako'");
    w.force_list(&old);
    assert!(matches!(stays(&mut second, "three"), Error::OldList(_)));
}

/// Replaces a device's packages with some that expire very soon.
fn short_lived(w: &World, d: &mut Device) {
    w.server().0.execute("DELETE FROM packages WHERE device = ?1", [&d.key]).unwrap();
    d.package_life = Some(6);
    d.restock().unwrap();
}

#[test]
fn old_age_shuts_nobody_out() {
    let w = World::new();
    let [mut hana, _, mut taro, _, mut gran] = family(&w);
    let mut kid = w.first("kid", "kid");
    let mut late = w.first("late", "late");
    let mut idle = w.unready(&mut taro, "taro-idle");
    befriend(&mut [&mut kid, &mut late], &["hanako"]);
    short_lived(&w, &mut kid);
    hana.change(R, &["kid"], &[]).unwrap();
    say(&mut hana, R, "hello");
    short_lived(&w, &mut idle);
    assert_eq!(idle.server.packages_left(&idle.key, 0).unwrap(), 20);
    std::thread::sleep(Duration::from_secs(7));
    // Read long afterwards.
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["hello"]);
    // Let in long afterwards, with an invitation and without.
    hana.change(R, &["late"], &[]).unwrap();
    late.sync().unwrap();
    assert!(late.is_active(R).unwrap(), "{:?}", late.refused(R));
    cut_off(&w, "gran-phone");
    // Someone joined whom she has not seen here yet.
    assert!(matches!(gran.come_back(R), Err(Error::Unconfirmed(who)) if who == ["late"]));
    gran.confirm(R, &["late"]).unwrap();
    gran.come_back(R).unwrap();
    // The idle tablet's packages have expired. It silences nobody, and gets new ones.
    say(&mut hana, R, "still talking");
    idle.restock().unwrap();
    assert_eq!(idle.server.packages_left(&idle.key, e2ee::now()).unwrap(), 20);
}

#[test]
fn bad_packages_silence_nobody() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    let mut new = w.unready(&mut taro, "taro-new");
    befriend(&mut [&mut new], &["hanako"]);
    for _ in 0..5 {
        new.server.put_package("taro", &new.key, b"junk", i64::MAX).unwrap();
    }
    new.restock().unwrap();
    say(&mut hana, R, "one");
    say(&mut hana, R, "two");
    new.sync().unwrap();
    assert_eq!(texts(&new), ["two"]);
}

#[test]
fn a_device_gets_new_keys_from_time_to_time() {
    let w = World::new();
    let [mut hana, ..] = family(&w);
    let epoch = |d: &Device| d.server.epoch(R).unwrap().unwrap();
    let before = epoch(&hana);
    say(&mut hana, R, "one");
    assert_eq!(epoch(&hana), before);
    sql_file(&w, "hana-phone", "UPDATE rooms SET renewed = renewed - 31 * 86400");
    say(&mut hana, R, "two");
    say(&mut hana, R, "three");
    assert_eq!(epoch(&hana), before + 1);
}

/// Removed and invited again with someone new. The app asks to come back before it syncs.
#[test]
fn coming_back_uses_the_invitation_and_keeps_old_words_private() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    let mut new = w.first("new", "new");
    befriend(&mut [&mut new], &["hanako"]);
    befriend(&mut [&mut taro], &["new"]);
    let list = hana.server.list("hanako").unwrap().unwrap();
    w.server().0.execute("DELETE FROM lists WHERE account = 'hanako'", []).unwrap();
    assert!(taro.send(R, "FOR THE OLD CIRCLE").unwrap().waiting.is_some());
    w.force_list(&list);
    hana.change(R, &[], &["taro"]).unwrap();
    hana.change(R, &["taro", "new"], &[]).unwrap();
    say(&mut hana, R, "after the invitation");
    taro.come_back(R).unwrap();
    taro.flush(R).unwrap();
    assert_eq!(texts(&taro), ["after the invitation"]);
    assert_eq!(taro.unsent(R).unwrap(), ["FOR THE OLD CIRCLE"]);
    new.sync().unwrap();
    assert_eq!(texts(&new), ["after the invitation"]);
}

#[test]
fn an_interrupted_return_does_not_waste_an_invitation() {
    let w = World::new();
    let [mut hana, mut pad, ..] = family(&w);
    let mut new = w.further(&mut pad, "hana-new");
    befriend(&mut [&mut new], &["hanako", "taro", "gran"]);
    stop_at(&mut new, "return prepared");
    assert!(matches!(new.come_back(R), Err(Error::Stopped)));
    drop(new);
    for i in 0..5 {
        say(&mut hana, R, &format!("m{i}"));
    }
    let mut new = Device::open(&w.path("hana-new"), w.server()).unwrap();
    new.sync().unwrap();
    assert_eq!(texts(&new), ["m0", "m1", "m2", "m3", "m4"]);
}

/// Killed after preparing the return, and after the server accepted it.
#[test]
fn a_return_survives_being_killed() {
    for point in ["return prepared", "return posted"] {
        let w = World::new();
        let [_, _, mut taro, _, mut gran] = family(&w);
        cut_off(&w, "gran-phone");
        stop_at(&mut gran, point);
        assert!(matches!(gran.come_back(R), Err(Error::Stopped)));
        drop(gran);
        say(&mut taro, R, "meanwhile");
        let mut gran = Device::open(&w.path("gran-phone"), w.server()).unwrap();
        gran.sync().unwrap();
        // Read only if we were already back inside by then.
        assert_eq!(texts(&gran).len(), usize::from(point == "return posted"));
        say(&mut taro, R, "hello");
        say(&mut gran, R, "hi");
        taro.sync().unwrap();
        assert!(texts(&gran).ends_with(&["hello".into(), "hi".into()]));
        assert_eq!(texts(&taro), ["meanwhile", "hello", "hi"]);
        assert_eq!(taro.members(R).unwrap().len(), 5);
    }
}

/// The return was accepted. Then she is removed and invited again before her phone runs again.
#[test]
fn nothing_between_a_return_and_a_removal_is_lost() {
    let w = World::new();
    let [mut hana, _, _, _, mut gran] = family(&w);
    cut_off(&w, "gran-phone");
    stop_at(&mut gran, "return posted");
    assert!(gran.come_back(R).is_err());
    drop(gran);
    say(&mut hana, R, "between");
    hana.change(R, &[], &["gran"]).unwrap();
    hana.change(R, &["gran"], &[]).unwrap();
    say(&mut hana, R, "after");
    let mut gran = Device::open(&w.path("gran-phone"), w.server()).unwrap();
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["between", "after"]);
}

/// The room moves on just while a healthy device asks to come back.
#[test]
fn working_keys_are_never_thrown_away() {
    let w = World::new();
    let [hana, _, _, _, mut gran] = family(&w);
    let _friend = w.first("friend", "friend");
    let (path, server) = (w.path("hana-phone"), w.server());
    drop(hana);
    meanwhile(&mut gran, "caught up", move || {
        let mut hana = Device::open(&path, server).unwrap();
        say(&mut hana, R, "LOST?");
        hana.change(R, &["friend"], &[]).unwrap();
    });
    gran.come_back(R).unwrap();
    assert_eq!(texts(&gran), ["LOST?"]);
    assert!(gran.refused(R).unwrap().is_empty());
}

#[test]
fn setup_continues_after_an_interruption() {
    let w = World::new();
    let make = || Device::first(&w.path("a"), w.server(), "a");
    // The notification extension comes first.
    assert!(Device::open(&w.path("a"), w.server()).is_err());
    w.server().0.execute("ALTER TABLE lists RENAME TO gone", []).unwrap();
    // Opening the server makes an empty table again, so take that one away at the worst moment too.
    let server = w.server();
    server.0.execute("DROP TABLE lists", []).unwrap();
    assert!(Device::first(&w.path("a"), server, "a").is_err());
    let (d, key) = make().unwrap();
    assert!(!d.is_set_up().unwrap());
    let (mut d, again) = make().unwrap();
    assert_eq!(key.public(), again.public());
    assert!(d.server.list("a").unwrap().unwrap().is_active(&d.key));
    assert_eq!(d.server.packages_left(&d.key, 0).unwrap(), 20);
    d.finish_setup().unwrap();
    assert!(make().is_err() && Device::create(&w.path("a"), w.server(), "a", key.public()).is_err());
    // Nothing else is left lying around.
    let files = std::fs::read_dir(w.0.path()).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().starts_with("a.")).count();
    assert_eq!(files, 0);
}

/// The extension enters the room anew just after the app has stored a message.
#[test]
fn a_held_message_is_not_reported_as_sent() {
    let w = World::new();
    let [hana, _, mut taro, ..] = family(&w);
    drop(hana);
    let (h, t, s1, s2) = (w.path("hana-phone"), w.path("taro-phone"), w.server(), w.server());
    meanwhile(&mut taro, "stored", move || {
        let mut hana = Device::open(&h, s1).unwrap();
        hana.change(R, &[], &["taro"]).unwrap();
        hana.change(R, &["taro"], &[]).unwrap();
        Device::open(&t, s2).unwrap().sync().unwrap();
    });
    let sent = taro.send(R, "HELD").unwrap();
    assert!(matches!(sent.waiting, Some(Error::Held)));
    assert_eq!(taro.unsent(R).unwrap(), ["HELD"]);
}

/// The last working phone is killed right after its change was accepted, and is then lost.
#[test]
fn a_room_can_be_entered_even_if_its_last_device_dies() {
    let w = World::new();
    let (mut a, a_key) = Device::first(&w.path("a"), w.server(), "a").unwrap();
    let (mut b, b_key) = Device::first(&w.path("b"), w.server(), "b").unwrap();
    a.create_room(R, &["b"]).unwrap();
    befriend(&mut [&mut b], &["a"]);
    a.change(R, &["b"], &[]).unwrap();
    b.sync().unwrap();
    let replace = |name: &str, key: &openmls_basic_credential::SignatureKeyPair, old: &Device| {
        let mut d = Device::create(&w.path(name), w.server(), &old.account, key.public()).unwrap();
        let new = d.key.clone();
        d.approve(key, &new).unwrap();
        d.set_listed(&old.key, false).unwrap();
        d
    };
    let mut b2 = replace("b2", &b_key, &b);
    stop_at(&mut a, "change posted");
    assert!(matches!(a.send(R, "x").unwrap().waiting, Some(Error::Stopped)));
    let mut a2 = replace("a2", &a_key, &a);
    b2.confirm(R, &["a"]).unwrap();
    // Her old phone is still listed inside, although its owner has removed it.
    b2.come_back(R).unwrap();
    a2.confirm(R, &["a", "b"]).unwrap();
    a2.come_back(R).unwrap();
    say(&mut a2, R, "both here");
    b2.sync().unwrap();
    assert_eq!(texts(&b2), ["both here"]);
}

#[test]
fn two_processes_fetching_a_list_raise_no_alarm() {
    let w = World::new();
    let [mut hana, _, _, _, gran] = family(&w);
    drop(gran);
    let (h, g, s1, s2) = (w.path("hana-phone"), w.path("gran-phone"), w.server(), w.server());
    meanwhile(&mut hana, "list fetched", move || {
        Device::open(&g, s1).unwrap().set_listed(&[9; 32], true).unwrap();
        Device::open(&h, s2).unwrap().befriend("gran").unwrap();
    });
    hana.befriend("gran").unwrap();
}

/// Killed after the server took the message. Before the app runs again, its owner is removed and
/// invited anew.
#[test]
fn an_accepted_message_is_never_sent_twice() {
    for again in [false, true] {
        let w = World::new();
        let [mut hana, _, mut taro, ..] = family(&w);
        stop_at(&mut taro, "message posted");
        assert!(matches!(taro.send(R, "once").unwrap().waiting, Some(Error::Stopped)));
        drop(taro);
        if again {
            hana.change(R, &[], &["taro"]).unwrap();
            hana.change(R, &["taro"], &[]).unwrap();
        }
        let mut taro = Device::open(&w.path("taro-phone"), w.server()).unwrap();
        taro.sync().unwrap();
        taro.flush(R).unwrap();
        hana.sync().unwrap();
        assert_eq!((texts(&hana), texts(&taro)), (vec!["once".to_string()], vec!["once".to_string()]));
        assert!(taro.unsent(R).unwrap().is_empty() && taro.waiting(R).unwrap() == 0);
    }
}

/// The same when the keys were lost, and the device came back past its own message.
#[test]
fn coming_back_past_an_accepted_message_does_not_repeat_it() {
    let w = World::new();
    let [mut hana, _, mut taro, ..] = family(&w);
    stop_at(&mut taro, "message posted");
    assert!(taro.send(R, "once").unwrap().waiting.is_some());
    drop(taro);
    cut_off(&w, "taro-phone");
    let mut taro = Device::open(&w.path("taro-phone"), w.server()).unwrap();
    taro.come_back(R).unwrap();
    taro.flush(R).unwrap();
    hana.sync().unwrap();
    assert_eq!((texts(&hana), texts(&taro)), (vec!["once".to_string()], vec!["once".to_string()]));
}

#[test]
fn a_long_queue_leaves_in_one_go() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    let list = taro.server.list("hanako").unwrap().unwrap();
    w.server().0.execute("DELETE FROM lists WHERE account = 'hanako'", []).unwrap();
    for i in 0..60 {
        assert!(taro.send(R, &i.to_string()).unwrap().waiting.is_some());
    }
    w.force_list(&list);
    taro.flush(R).unwrap();
    gran.sync().unwrap();
    assert_eq!(texts(&gran), (0..60).map(|i| i.to_string()).collect::<Vec<_>>());
}

/// The server repeats an old change. That is noticed, and cuts nobody off.
#[test]
fn a_repeated_change_is_harmless() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    w.server().0.execute("INSERT INTO log SELECT room, (SELECT max(seq) + 1 FROM log), 'again', bytes, 0 FROM log WHERE seq = 1", []).unwrap();
    say(&mut taro, R, "hello");
    gran.sync().unwrap();
    assert_eq!(texts(&gran), ["hello"]);
    assert_eq!(gran.refused(R).unwrap().len(), 1);
}

/// One process looks at the room while the other changes it.
#[test]
fn a_room_is_never_read_half_changed() {
    let w = World::new();
    let [hana, _, _, _, mut gran] = family(&w);
    let done = std::sync::atomic::AtomicBool::new(false);
    let (path, server): (_, Server) = (w.path("hana-phone"), w.server());
    drop(hana);
    std::thread::scope(|s| {
        let done = &done;
        let (path2, server2) = (path.clone(), w.server());
        let w = &w;
        s.spawn(move || {
            let mut d = Device::open(&path, server).unwrap();
            for i in 0..40 {
                if i % 8 == 0 {
                    for name in ["taro-phone", "taro-mac"] {
                        Device::open(&w.path(name), w.server()).unwrap().restock().unwrap();
                    }
                }
                if i % 2 == 0 { d.change(R, &[], &["taro"]) } else { d.change(R, &["taro"], &[]) }.unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        for name in ["hana-phone", "hana-phone"] {
            s.spawn(move || {
                let d = Device::open(&w.path(name), w.server()).unwrap();
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    assert!([3, 5].contains(&d.members(R).unwrap().len()));
                }
            });
        }
        let d = Device::open(&path2, server2).unwrap();
        while !done.load(std::sync::atomic::Ordering::SeqCst) {
            assert!([3, 5].contains(&d.members(R).unwrap().len()));
        }
    });
    gran.sync().unwrap();
    assert_eq!(gran.members(R).unwrap().len(), 5);
}

fn sql(w: &World, name: &str, what: &str) {
    rusqlite::Connection::open(w.path(name)).unwrap().execute_batch(what).unwrap();
}

/// After its removal is on record, the lost phone signs a different list of the same length.
#[test]
fn a_different_list_of_the_same_length_stops_sending() {
    let w = World::new();
    let [mut lost, mut pad, mut taro, _, mut gran] = family(&w);
    let before = pad.server.list("hanako").unwrap().unwrap();
    pad.set_listed(&lost.key, false).unwrap();
    say(&mut taro, R, "one");
    let real = pad.server.list("hanako").unwrap().unwrap();
    let key: String = rusqlite::Connection::open(w.path("hana-phone")).unwrap().query_row("SELECT device FROM me", [], |r| r.get(0)).unwrap();
    let key: openmls_basic_credential::SignatureKeyPair = serde_json::from_str(&key).unwrap();
    let mut evil = Device::create(&w.path("evil"), w.server(), "hanako", &before.person).unwrap();
    evil.modified = true;
    evil.restock().unwrap();
    let fork = before.with(&key, &evil.key, false).unwrap();
    assert_eq!(fork.version(), real.version());
    w.force_list(&fork);
    assert!(matches!(gran.sync(), Err(Error::SplitList(_))));
    assert!(matches!(stays(&mut gran, "PRIVATE"), Error::SplitList(_)));
    lost.modified = true;
    let _ = (lost.sync(), evil.sync());
    assert!(!texts(&lost).contains(&"PRIVATE".into()) && evil.rooms().unwrap().is_empty());
    // The wrong list was not kept, so all is well once the server is honest again.
    w.force_list(&real);
    gran.flush(R).unwrap();
    taro.sync().unwrap();
    assert_eq!(texts(&taro), ["one", "PRIVATE"]);
}

/// The extension finishes the return that the app was about to finish, and stores a change.
#[test]
fn a_change_is_never_sent_as_a_return() {
    let w = World::new();
    let [mut hana, _, _, _, mut gran] = family(&w);
    let mut friend = w.first("friend", "friend");
    befriend(&mut [&mut friend], &["hanako", "taro", "gran"]);
    hana.create_room("a", &[]).unwrap();
    hana.change("a", &["gran"], &[]).unwrap();
    let mut new = w.unready(&mut gran, "gran-new");
    befriend(&mut [&mut new], &["hanako", "taro", "gran", "friend"]);
    stop_at(&mut new, "return prepared");
    for r in ["a", R] {
        assert!(matches!(new.come_back(r), Err(Error::Stopped)));
    }
    let (path, server) = (w.path("gran-new"), w.server());
    meanwhile(&mut new, "return posted", move || {
        let mut other = Device::open(&path, server).unwrap();
        other.sync().unwrap();
        other.server.0.execute_batch("CREATE TEMP TRIGGER off BEFORE INSERT ON main.log BEGIN SELECT RAISE(ABORT, 'offline'); END").unwrap();
        assert!(other.change(R, &["friend"], &[]).is_err());
    });
    new.sync().unwrap();
    new.change(R, &["friend"], &[]).unwrap();
    friend.sync().unwrap();
    hana.sync().unwrap();
    say(&mut hana, R, "welcome");
    friend.sync().unwrap();
    assert_eq!(texts(&friend), ["welcome"]);
}

/// The extension begins to come back while the app is preparing a change.
#[test]
fn a_return_is_never_sent_as_a_change() {
    let w = World::new();
    let [_, _, mut taro, _, mut gran] = family(&w);
    w.first("friend", "friend");
    gran.befriend("friend").unwrap();
    let (path, server) = (w.path("gran-phone"), w.server());
    meanwhile(&mut gran, "list fetched", move || {
        rusqlite::Connection::open(&path).unwrap().execute("UPDATE rooms SET cut_off = 1", []).unwrap();
        let mut other = Device::open(&path, server).unwrap();
        stop_at(&mut other, "return prepared");
        assert!(matches!(other.come_back(R), Err(Error::Stopped)));
    });
    // Stopped here already, not only by the server.
    assert!(matches!(gran.change(R, &["friend"], &[]), Err(Error::NotInRoom)));
    let people: i64 = w.server().0.query_row("SELECT count(*) FROM people WHERE room = ?1", [R], |r| r.get(0)).unwrap();
    assert_eq!(people, 3);
    say(&mut taro, R, "still here");
    gran.sync().unwrap();
    say(&mut gran, R, "me too");
}

/// The invitation was taken in the background, before Taro opened the chat with Grandmother.
#[test]
fn a_claimed_room_we_already_entered_is_noticed_too() {
    let w = World::new();
    let (mut taro, _gran, mut mallory) = (w.first("taro", "taro"), w.first("gran", "gran"), w.first("mallory", "mallory"));
    befriend(&mut [&mut taro], &["gran", "mallory"]);
    mallory.create_room("gran+taro", &[]).unwrap();
    mallory.change("gran+taro", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    assert!(matches!(taro.create_room("gran+taro", &["gran"]), Err(Error::Unconfirmed(who)) if who == ["mallory"]));
    taro.confirm("gran+taro", &["mallory"]).unwrap();
    // Asked once, not every time the chat is opened.
    for _ in 0..3 {
        assert!(!taro.create_room("gran+taro", &["gran"]).unwrap());
    }
}

#[test]
fn declining_takes_back_an_earlier_yes() {
    let w = World::new();
    let (mut taro, mut mallory, _zed) = (w.first("taro", "taro"), w.first("mallory", "mallory"), w.first("zed", "zed"));
    mallory.create_room("m", &[]).unwrap();
    mallory.change("m", &["taro", "zed"], &[]).unwrap();
    taro.confirm("m", &["mallory"]).unwrap();
    taro.sync().unwrap();
    assert_eq!(taro.invitations().unwrap().len(), 1);
    taro.decline("m").unwrap();
    mallory.change("m", &[], &["taro", "zed"]).unwrap();
    mallory.change("m", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    assert!(taro.rooms().unwrap().is_empty() && taro.invitations().unwrap().len() == 1);
}

/// Every notification makes the device look, so many looks can pass in a minute.
#[test]
fn a_late_device_list_does_not_waste_an_invitation() {
    let w = World::new();
    let (mut hana, mut taro) = (w.first("hanako", "hana"), w.first("taro", "taro"));
    hana.create_room(R, &[]).unwrap();
    hana.create_room("b", &[]).unwrap();
    taro.befriend("hanako").unwrap();
    // Taro has not seen Hanako's newest device yet, and the server is late with it.
    let old = w.server().list("hanako").unwrap().unwrap();
    let mut pad = w.further(&mut hana, "pad");
    hana.change(R, &["taro"], &[]).unwrap();
    let new = w.server().list("hanako").unwrap().unwrap();
    w.force_list(&old);
    for _ in 0..30 {
        taro.sync().unwrap();
    }
    w.force_list(&new);
    sql(&w, "taro", "UPDATE looks SET next = 0");
    pad.sync().unwrap();
    say(&mut hana, R, "hello");
    taro.sync().unwrap();
    assert_eq!(texts(&taro), ["hello"]);
    // A later invitation starts counting afresh.
    let looks: i64 = rusqlite::Connection::open(w.path("taro")).unwrap().query_row("SELECT count(*) FROM looks", [], |r| r.get(0)).unwrap();
    assert_eq!(looks, 0);
    let last: i64 = w.server().0.query_row("SELECT seq FROM sqlite_sequence WHERE name = 'welcomes'", [], |r| r.get(0)).unwrap();
    hana.change("b", &["taro"], &[]).unwrap();
    assert!(w.server().welcomes(&taro.key).unwrap()[0].0 > last);
}

/// Killed while coming back, and removed by the others before the app runs again.
#[test]
fn a_return_that_is_no_longer_wanted_ends_quietly() {
    let w = World::new();
    let [mut hana, _, _, _, mut gran] = family(&w);
    let mut new = w.unready(&mut gran, "gran-new");
    befriend(&mut [&mut new], &["hanako", "taro"]);
    stop_at(&mut new, "return prepared");
    assert!(new.come_back(R).is_err());
    *new.hook.borrow_mut() = None;
    hana.change(R, &[], &["gran"]).unwrap();
    for _ in 0..3 {
        new.sync().unwrap();
    }
    assert!(new.rooms().unwrap().is_empty() && new.come_back(R).is_err());
    // Being asked in again works as usual.
    new.restock().unwrap();
    hana.change(R, &["gran"], &[]).unwrap();
    new.sync().unwrap();
    say(&mut hana, R, "back again");
    new.sync().unwrap();
    assert_eq!(texts(&new), ["back again"]);
}

/// The first maker's phone broke before anyone else was added. Its other devices enter that same
/// room, one of them with a return prepared before the phone was removed.
#[test]
fn a_room_whose_maker_is_gone_is_not_made_twice() {
    let w = World::new();
    let mut a = w.first("a", "a");
    a.create_room("n", &[]).unwrap();
    say(&mut a, "n", "a note");
    let (mut a2, mut a3) = (w.further(&mut a, "a2"), w.unready(&mut a, "a3"));
    stop_at(&mut a3, "return prepared");
    assert!(a3.come_back("n").is_err());
    *a3.hook.borrow_mut() = None;
    a2.set_listed(&a.key, false).unwrap();
    assert!(!a2.create_room("n", &[]).unwrap());
    a2.confirm("n", &["a"]).unwrap();
    a2.come_back("n").unwrap();
    a3.sync().unwrap();
    say(&mut a2, "n", "new");
    a3.sync().unwrap();
    say(&mut a3, "n", "too");
    a2.sync().unwrap();
    assert_eq!(a2.messages("n").unwrap().len(), 2);
}

#[test]
fn an_interrupted_setup_leaves_no_second_copy() {
    let w = World::new();
    drop(w.first("a", "a"));
    let stray = w.path(&format!("a.{}", new_id()));
    std::fs::hard_link(w.path("a"), &stray).unwrap();
    std::fs::write(w.path("a.txt"), "someone else's").unwrap();
    // One that another process is writing now, and one from long ago.
    let (new, old) = (w.path(&format!("a.{}", new_id())), w.path(&format!("a.{}", new_id())));
    std::fs::write(&new, "").unwrap();
    std::fs::File::create(&old).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(7200)).unwrap();
    Device::open(&w.path("a"), w.server()).unwrap();
    assert!(!stray.exists() && !old.exists() && new.exists() && w.path("a.txt").exists());
}

/// A double tap, or the app in two windows.
#[test]
fn two_setups_at_once_give_one_device() {
    for round in 0..10 {
        let w = World::new();
        let keys: Vec<Vec<u8>> = std::thread::scope(|s| {
            let all: Vec<_> = (0..4u64).map(|i| {
                let w = &w;
                s.spawn(move || {
                    std::thread::sleep(Duration::from_millis(i * (round % 3)));
                    Device::first(&w.path("a"), w.server(), "a").unwrap().0.key
                })
            }).collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(keys.iter().all(|k| *k == keys[0]));
    }
}

/// The phone was off for a week between two late answers.
#[test]
fn two_late_answers_a_week_apart_lose_no_invitation() {
    let w = World::new();
    let (mut hana, mut taro) = (w.first("hanako", "hana"), w.first("taro", "taro"));
    hana.create_room(R, &[]).unwrap();
    taro.befriend("hanako").unwrap();
    let old = w.server().list("hanako").unwrap().unwrap();
    w.further(&mut hana, "pad");
    hana.change(R, &["taro"], &[]).unwrap();
    let new = w.server().list("hanako").unwrap().unwrap();
    w.force_list(&old);
    taro.sync().unwrap();
    sql(&w, "taro", "UPDATE looks SET first = 0");
    taro.sync().unwrap();
    w.force_list(&new);
    taro.sync().unwrap();
    assert_eq!(taro.rooms().unwrap(), [R]);
}

/// The room of two holds someone else, and this device is just coming into it, or was once removed.
#[test]
fn a_claimed_room_is_noticed_while_coming_back() {
    let w = World::new();
    let (mut taro, _gran, mut mallory) = (w.first("taro", "taro"), w.first("gran", "gran"), w.first("mallory", "mallory"));
    let mut pad = w.unready(&mut taro, "pad");
    befriend(&mut [&mut taro, &mut pad], &["gran", "mallory"]);
    mallory.create_room("gt", &[]).unwrap();
    mallory.change("gt", &["taro"], &[]).unwrap();
    stop_at(&mut pad, "return prepared");
    assert!(pad.come_back("gt").is_err());
    *pad.hook.borrow_mut() = None;
    assert!(matches!(pad.create_room("gt", &["gran"]), Err(Error::Unconfirmed(who)) if who == ["mallory"]));

    taro.sync().unwrap();
    mallory.change("gt", &[], &["taro"]).unwrap();
    taro.sync().unwrap();
    assert!(!taro.create_room("gt", &["gran"]).unwrap());
    mallory.change("gt", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    assert_eq!(taro.invitations().unwrap(), [("gt".to_string(), "mallory".to_string())]);
}

/// A yes to an invitation says nothing about the chat with someone else that is opened later.
#[test]
fn a_yes_to_an_invitation_does_not_answer_another_question() {
    let w = World::new();
    let (mut taro, _gran, mut mallory) = (w.first("taro", "taro"), w.first("gran", "gran"), w.first("mallory", "mallory"));
    mallory.create_room("gt", &[]).unwrap();
    mallory.change("gt", &["taro"], &[]).unwrap();
    taro.confirm("gt", &["mallory"]).unwrap();
    taro.sync().unwrap();
    assert_eq!(taro.rooms().unwrap(), ["gt"]);
    assert!(matches!(taro.create_room("gt", &["gran"]), Err(Error::Unconfirmed(who)) if who == ["mallory"]));
}

/// The maker is asked too when others changed who is in the room.
#[test]
fn the_maker_of_a_room_notices_others_in_it() {
    let w = World::new();
    let (mut taro, mut gran, mut mallory) = (w.first("taro", "taro"), w.first("gran", "gran"), w.first("mallory", "mallory"));
    befriend(&mut [&mut taro, &mut gran, &mut mallory], &["taro", "gran", "mallory"]);
    assert!(taro.create_room("gt", &["gran"]).unwrap());
    taro.change("gt", &["gran"], &[]).unwrap();
    assert!(taro.create_room("gt", &["gran"]).unwrap());
    gran.sync().unwrap();
    gran.change("gt", &["mallory"], &[]).unwrap();
    taro.sync().unwrap();
    assert!(matches!(taro.create_room("gt", &["gran"]), Err(Error::Unconfirmed(who)) if who == ["mallory"]));
    mallory.sync().unwrap();
    mallory.change("gt", &[], &["taro", "gran"]).unwrap();
    taro.sync().unwrap();
    assert!(!taro.create_room("gt", &["gran"]).unwrap());
    mallory.change("gt", &["taro"], &[]).unwrap();
    taro.sync().unwrap();
    assert_eq!(taro.invitations().unwrap().len(), 1);
}

/// The extension finishes the return just before the app would begin another, and the room moves on.
#[test]
fn keys_from_a_return_that_just_finished_are_kept() {
    let w = World::new();
    let [mut hana, _, _, _, mut gran] = family(&w);
    cut_off(&w, "gran-phone");
    let (path, server) = (w.path("gran-phone"), w.server());
    meanwhile(&mut gran, "facts wanted", move || {
        Device::open(&path, server).unwrap().come_back(R).unwrap();
        say(&mut hana, R, "in between");
        hana.change(R, &[], &["gran"]).unwrap();
    });
    let _ = gran.come_back(R);
    assert_eq!(texts(&gran), ["in between"]);
    assert!(gran.refused(R).unwrap().is_empty());
}
