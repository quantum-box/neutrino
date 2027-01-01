//! The app's chat operations against the real server. Build ../server first.
#[path = "../../e2ee/tests/harness/mod.rs"]
mod harness;
use e2ee::{Error as Trouble, device::new_id, remote::Wire};
use harness::*;
use keys::{DeviceList, Key, hex};
use serde_json::{Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
use vault::{Error, Found, Vault, talk::Talk};

const KEY: [u8; 32] = [7; 32];

/// When the tests began. The server's record says when it was made, so this has to be the truth.
fn start_time() -> i64 {
    static AT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *AT.get_or_init(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64)
}

/// One phone with the app.
struct App {
    a: Account,
    file: PathBuf,
    stamp: usize,
    vault: Option<Vault>,
    talk: Option<Talk<Http>>,
    friends: Vec<String>,
    direct: HashMap<String, String>,
    names: HashMap<String, String>,
    /// Set where the server cheats. Otherwise its record of keys must never look wrong.
    cheated: bool,
    /// The server does not say who is in the rooms.
    unlisted: bool,
}

impl App {
    fn new(w: &Server, handle: &str, phone: &str) -> Self {
        let a = w.sign_up(handle, phone);
        let mut app = Self { a, file: w.dir.path().join(handle), stamp: 0, vault: None, talk: None, friends: vec![], direct: HashMap::new(), names: HashMap::new(), cheated: false, unlisted: false };
        app.names.insert(app.a.id.clone(), handle.into());
        assert_eq!(app.start(), Found::New);
        assert!(app.sync().is_none());
        app
    }

    fn start(&mut self) -> Found {
        self.stop();
        let known = [self.stamp.to_string()];
        self.stamp += 1;
        let (vault, found) = Vault::open(&self.file, &KEY, &known, &self.stamp.to_string()).unwrap();
        self.vault = Some(vault);
        self.begin();
        found
    }

    fn begin(&mut self) {
        let key = Key::from_bytes(&hex::decode(&self.a.secret).unwrap()).unwrap();
        self.talk = Some(Talk::begin(&self.file, &KEY, self.a.http.clone(), &self.a.id, &self.a.list.person, &key).unwrap());
    }

    fn stop(&mut self) {
        (self.vault, self.talk) = (None, None);
    }

    fn sync(&mut self) -> Option<Trouble> {
        self.sync_at(start_time())
    }

    /// The app knows people's IDs from its home screen.
    fn meet(&mut self) {
        if !self.unlisted {
            let own = Http { twist: Default::default(), seen: Default::default(), ..self.a.http.clone() };
            let home = own.call("GET", "/v1/home", None).1;
            let rooms = home["rooms"].as_array().into_iter().flatten().flat_map(|r| r["members"].as_array().unwrap());
            for who in rooms.chain(home["friends"].as_array().into_iter().flatten()) {
                self.names.entry(s(&who["id"])).or_insert(s(&who["handle"]));
            }
        }
        self.talk().names = self.names.clone();
    }

    fn sync_at(&mut self, now: i64) -> Option<Trouble> {
        let mine = serde_json::to_string(&self.a.list).unwrap();
        self.meet();
        let problem = self.talk.as_mut().unwrap().sync(&self.friends, &mine, &self.direct, now).unwrap();
        if let Some(p) = &problem {
            eprintln!("problem: {p}");
        }
        assert!(self.cheated || self.faults().is_empty(), "{:?}", self.faults());
        problem
    }

    fn faults(&mut self) -> Vec<String> {
        vault::audit::describe(&self.vault().ledger().unwrap())
    }

    fn talk(&mut self) -> &mut Talk<Http> {
        self.talk.as_mut().unwrap()
    }

    fn vault(&mut self) -> &mut Vault {
        self.vault.as_mut().unwrap()
    }

    fn write(&mut self, room: &str, id: &str, text: &str) -> vault::Result<()> {
        self.vault().queue(id, room, text, start_time()).unwrap();
        let with = self.direct.get(room).cloned();
        self.meet();
        self.talk().send(id, room, with.as_deref(), "", text)
    }

    /// What is on screen: messages as they are, everything else by its kind.
    fn screen(&mut self, room: &str) -> Vec<String> {
        let page = self.vault().page(room, 1000).unwrap().0;
        page.iter().map(|m| if m["kind"] == "" { s(&m["body"]) } else { format!("[{}]", s(&m["kind"])) }).collect()
    }

    fn room(&mut self, room: &str) -> Value {
        self.talk().overview().unwrap()[room].clone()
    }
}

fn befriend(w: &Server, x: &mut App, y: &mut App, y_handle: &str) -> String {
    w.ok(&x.a.http.token, "POST", "/v1/friends", json!({ "handle": y_handle }));
    w.ok(&y.a.http.token, "POST", &format!("/v1/friends/{}/accept", x.a.id), json!({}));
    x.friends.push(y.a.id.clone());
    y.friends.push(x.a.id.clone());
    x.names.insert(y.a.id.clone(), y_handle.into());
    y.names.insert(x.a.id.clone(), x.names[&x.a.id].clone());
    (x.talk().names, y.talk().names) = (x.names.clone(), y.names.clone());
    let home = w.ok(&x.a.http.token, "GET", "/v1/home", Value::Null);
    let with = |r: &&Value| r["kind"] == "direct" && r["members"].as_array().unwrap().iter().any(|m| m["id"] == y.a.id.as_str());
    let room = s(&home["rooms"].as_array().unwrap().iter().find(with).unwrap()["id"]);
    x.direct.insert(room.clone(), y.a.id.clone());
    y.direct.insert(room.clone(), x.a.id.clone());
    room
}

#[test]
fn two_people_chat() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    assert!(hana.vault().outgoing().unwrap().is_empty());
    // The first thing Taro does is to write, before he has seen that there is a chat.
    taro.write(&room, "2", "もう起きてる？").unwrap();
    assert!(hana.sync().is_none() && taro.sync().is_none());
    for p in [&mut hana, &mut taro] {
        assert_eq!(p.screen(&room).into_iter().filter(|t| !t.starts_with('[')).collect::<Vec<_>>(), ["おはよう", "もう起きてる？"]);
        assert_eq!(p.room(&room)["inside"], true);
    }
    // The server counts what is unread without knowing what it says.
    let home = w.ok(&hana.a.http.token, "GET", "/v1/home", Value::Null);
    let seen = home["rooms"].as_array().unwrap().iter().find(|r| r["id"] == room.as_str()).unwrap().clone();
    assert_eq!((&seen["unread"], &seen["last_message"]), (&json!(1), &Value::Null));
}

/// The message about a photo is sealed, counted, kept and told again like any other.
#[test]
fn a_photo_is_said_like_anything_else_and_keeps_its_key_to_itself() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let (photo, sealed) = vault::photos::seal(b"\xff\xd8\xff MARK", 1600, 1200).unwrap();
    let text = serde_json::to_string(&photo).unwrap();
    let with = hana.direct.get(&room).cloned();
    hana.write(&room, "0", "見て").unwrap();
    hana.talk().now_or_never("1", &room, with.as_deref(), "photo", &text, &[]).unwrap();
    // The answer got lost, so she taps again.
    hana.talk().now_or_never("2", &room, with.as_deref(), "photo", &text, &["1".into()]).unwrap();
    assert!(hana.talk().now_or_never("3", &room, with.as_deref(), "photo", r#"{"file":"x"}"#, &[]).is_err(), "nobody could show it");
    assert!(taro.sync().is_none());
    assert_eq!(taro.screen(&room).into_iter().filter(|t| t != "[added]").collect::<Vec<_>>(), ["見て", "[photo]"]);
    let last = taro.room(&room)["last"].clone();
    assert_eq!((&last["body"], &taro.room(&room)["unread"]), (&json!(""), &json!(2)));
    let got: vault::photos::Photo = serde_json::from_value(last["photo"].clone()).unwrap();
    let at = |file: &str| format!("{}/v1/mls/rooms/{room}/files/{file}", hana.a.http.base);
    let bytes = {
        let (hers, his) = (&hana.a.http, &taro.a.http);
        assert_eq!(his.client.get(at(&got.file)).bearer_auth(&his.token).send().unwrap().status(), 404, "not there yet");
        for _ in 0..2 {
            assert_eq!(hers.client.put(at(&photo.file)).bearer_auth(&hers.token).body(sealed.clone()).send().unwrap().status(), 200);
        }
        his.client.get(at(&got.file)).bearer_auth(&his.token).send().unwrap().bytes().unwrap()
    };
    assert_eq!(&vault::photos::open(&got, &bytes).unwrap()[..], b"\xff\xd8\xff MARK");
    // The server heard neither the key nor which file it is.
    let log = std::fs::read_to_string(w.dir.path().join("log")).unwrap();
    assert!(!log.contains(&hex::encode(&photo.key)) && !log.contains(&photo.file));

    // Another device of hers has it from the history.
    hana.sync();
    let mut pad = another(&w, &hana, "pad", None, &[]);
    relist(&w, &mut hana);
    pad.sync();
    hana.sync();
    assert!(pad.sync().is_none());
    assert_eq!(pad.room(&room)["last"]["photo"], last["photo"]);
}

/// It says only which one it is, and waits in the queue like a text.
#[test]
fn a_sticker_is_said_like_anything_else() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let with = hana.direct.get(&room).cloned();
    let text = r#"{"id":"thanks"}"#;
    hana.write(&room, "0", "着いたよ").unwrap();
    hana.vault().queue_as("1", &room, "sticker", text, start_time()).unwrap();
    // The answer got lost, so the app sends it again.
    for _ in 0..2 {
        hana.talk().send("1", &room, with.as_deref(), "sticker", text).unwrap();
    }
    assert!(hana.vault().outgoing().unwrap().is_empty());
    assert!(hana.talk().send("2", &room, with.as_deref(), "sticker", r#"{"id":"<b>"}"#).is_err());
    assert!(taro.sync().is_none());
    assert_eq!(taro.screen(&room).into_iter().filter(|t| t != "[added]").collect::<Vec<_>>(), ["着いたよ", "[sticker]"]);
    let seen = taro.room(&room);
    assert_eq!((&seen["last"]["sticker"], &seen["last"]["body"], &seen["unread"]), (&json!("thanks"), &json!(""), &json!(2)));
}

/// One that somebody has made brings the words on it, and where its picture is.
#[test]
fn a_sticker_of_my_own_says_where_its_picture_is() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let with = hana.direct.get(&room).cloned();
    let picture = json!({ "file": "0123456789abcdef0123456789abcdef", "key": "00".repeat(32), "hash": "11".repeat(32), "w": 512, "h": 480 });
    let own = |title: &str, picture: &serde_json::Value| json!({ "id": "own", "title": title, "picture": picture }).to_string();
    hana.talk().send("1", &room, with.as_deref(), "sticker", &own("ねむい", &picture)).unwrap();
    let mut large = picture.clone();
    large["w"] = json!(5000);
    for bad in [r#"{"id":"own"}"#.to_string(), own("ねむい", &large), own(&"あ".repeat(21), &picture)] {
        assert!(hana.talk().send("2", &room, with.as_deref(), "sticker", &bad).is_err(), "{bad}");
    }
    assert!(taro.sync().is_none());
    let last = taro.room(&room)["last"].clone();
    assert_eq!((&last["sticker"], &last["drawn"], &last["body"]), (&json!("own"), &json!({ "title": "ねむい", "picture": picture }), &json!("")));
    let about = json!({ "to": last["client_id"], "of": last["sender_id"], "text": "かわいい" }).to_string();
    let with = taro.direct.get(&room).cloned();
    taro.talk().send("3", &room, with.as_deref(), "reply", &about).unwrap();
    hana.sync();
    let quote = &hana.room(&room)["last"]["reply"];
    assert_eq!((&quote["kind"], &quote["body"], &quote["title"]), (&json!("sticker"), &json!("own"), &json!("ねむい")));
}

/// Everywhere but in what it is about, a reply is a text. The words it answers are never the sender's to choose.
#[test]
fn a_reply_shows_what_it_is_about_as_this_device_knows_it() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "何時に着く？").unwrap();
    assert!(taro.sync().is_none());
    let (h, t) = (hana.a.id.clone(), taro.a.id.clone());
    let reply = |to: &str, of: &str, text: &str| json!({ "to": to, "of": of, "text": text }).to_string();
    let with = taro.direct.get(&room).cloned();
    taro.vault().draft(&room, "7時").unwrap();
    taro.vault().queue_as("2", &room, "reply", &reply("1", &h, "7時"), start_time()).unwrap();
    assert_eq!(taro.vault().drafts().unwrap(), json!({}));
    taro.talk().send("2", &room, with.as_deref(), "reply", &reply("1", &h, "7時")).unwrap();
    assert!(taro.vault().outgoing().unwrap().is_empty());
    // One that names the wrong person, and one about nothing.
    taro.talk().send("3", &room, with.as_deref(), "reply", &reply("1", &t, "うそ")).unwrap();
    assert!(taro.talk().send("4", &room, with.as_deref(), "reply", &reply("1", &h, " ")).is_err());
    assert!(hana.sync().is_none());
    let page = hana.vault().page(&room, 10).unwrap().0;
    let (good, bad) = (&page[page.len() - 2], &page[page.len() - 1]);
    assert_eq!((&good["kind"], &good["body"]), (&json!(""), &json!("7時")));
    assert_eq!((&good["reply"]["kind"], &good["reply"]["body"], &good["reply"]["of"]), (&json!(""), &json!("何時に着く？"), &json!(h)));
    assert_eq!((&bad["reply"]["seq"], &bad["reply"]["body"]), (&Value::Null, &json!("")));
    assert_eq!(hana.room(&room)["unread"], 2);
}

#[test]
fn the_last_reaction_of_a_person_counts_and_rings_nowhere() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "合格した！").unwrap();
    assert!(taro.sync().is_none());
    let (h, t) = (hana.a.id.clone(), taro.a.id.clone());
    let react = |emoji: Option<&str>| json!({ "to": "1", "of": h, "emoji": emoji }).to_string();
    let seen = |a: &mut App| a.vault().page(&room, 10).unwrap().0.iter().find(|m| m["client_id"] == "1").unwrap()["reactions"].clone();
    let (to_hana, to_taro) = (taro.direct.get(&room).cloned(), hana.direct.get(&room).cloned());
    taro.talk().now_or_never("2", &room, to_hana.as_deref(), "react", &react(Some("👍")), &[]).unwrap();
    hana.talk().now_or_never("3", &room, to_taro.as_deref(), "react", &react(Some("❤️")), &[]).unwrap();
    assert!(hana.sync().is_none() && taro.sync().is_none());
    for a in [&mut hana, &mut taro] {
        assert_eq!(seen(a), json!([{ "emoji": "👍", "who": [t] }, { "emoji": "❤️", "who": [h] }]));
        assert_eq!(a.room(&room)["last"]["body"], "合格した！", "it is not what was said last");
    }
    assert_eq!(hana.room(&room)["unread"], 0);
    let home = w.ok(&hana.a.http.token, "GET", "/v1/home", Value::Null);
    assert!(home["rooms"].as_array().unwrap().iter().all(|r| r["unread"] == 0));
    taro.talk().now_or_never("4", &room, to_hana.as_deref(), "react", &react(Some("❤️")), &[]).unwrap();
    hana.talk().now_or_never("5", &room, to_taro.as_deref(), "react", &react(None), &[]).unwrap();
    assert!(hana.sync().is_none() && taro.sync().is_none());
    for a in [&mut hana, &mut taro] {
        assert_eq!(seen(a), json!([{ "emoji": "❤️", "who": [t] }]));
    }
    for bad in ["", "ok", "<b>", "いいね", "👍 👍"] {
        assert!(taro.talk().send("6", &room, to_hana.as_deref(), "react", &react(Some(bad))).is_err(), "{bad}");
    }
}

#[test]
fn what_is_taken_back_is_erased_on_every_device() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "まちがえた").unwrap();
    hana.write(&room, "2", "こっち").unwrap();
    assert!(taro.sync().is_none());
    let h = hana.a.id.clone();
    let (to_hana, to_taro) = (taro.direct.get(&room).cloned(), hana.direct.get(&room).cloned());
    taro.talk().send("3", &room, to_hana.as_deref(), "reply", &json!({ "to": "1", "of": h, "text": "え？" }).to_string()).unwrap();
    taro.talk().send("4", &room, to_hana.as_deref(), "react", &json!({ "to": "1", "of": h, "emoji": "😂" }).to_string()).unwrap();
    let back = r#"{"to":"1"}"#;
    assert!(taro.talk().send("5", &room, to_hana.as_deref(), "unsend", back).is_err(), "it is not his");
    assert!(hana.sync().is_none());
    assert_eq!(taro.room(&room)["unread"], 2);
    // The answer got lost, so the app tries again under another id.
    hana.talk().now_or_never("6", &room, to_taro.as_deref(), "unsend", back, &[]).unwrap();
    hana.talk().now_or_never("7", &room, to_taro.as_deref(), "unsend", back, &["6".into()]).unwrap();
    assert!(hana.sync().is_none() && taro.sync().is_none());
    for a in [&mut hana, &mut taro] {
        assert_eq!(a.screen(&room).into_iter().filter(|t| t != "[added]" && t != "[people]").collect::<Vec<_>>(), ["[unsent]", "こっち", "え？"]);
        let page = a.vault().page(&room, 10).unwrap().0;
        assert_eq!(page.last().unwrap()["reply"]["kind"], "unsent");
        assert!(page.iter().all(|m| m["reactions"].is_null()));
        assert!(!serde_json::to_string(&page).unwrap().contains("まちがえた"));
        assert!(a.vault().search("まちがえ", &[], 10).unwrap().is_empty());
    }
    assert_eq!(taro.room(&room)["unread"], 1);
}

#[test]
fn what_was_said_is_found_however_it_is_written() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let long = format!("{}Café のコーヒー{}", "あ".repeat(100), "い".repeat(300));
    for (id, text) in [("1", "がっこうの前で"), ("2", long.as_str()), ("3", "ＡＢＣ商店")] {
        hana.write(&room, id, text).unwrap();
    }
    assert!(taro.sync().is_none());
    let mut find = |words: &str| taro.vault().search(words, &[], 10).unwrap().into_iter().map(|h| h.body).collect::<Vec<_>>();
    assert_eq!(find("ガッコウ"), ["がっこうの前で"]);
    assert_eq!(find("前　がっこう"), ["がっこうの前で"], "in any order");
    assert_eq!(find("abc"), ["ＡＢＣ商店"]);
    assert_eq!(find("ｺｰﾋｰ").len(), 1);
    let hit = &find("cafe")[0];
    assert!(hit.starts_with("…") && hit.ends_with("…") && hit.contains("Café のコーヒー") && hit.chars().count() < 130, "{hit}");
    assert!(find(" ").is_empty() && find("学校").is_empty());
    assert!(taro.vault().search("abc", &[room.clone()], 10).unwrap().is_empty());
    // Far back, everything up to there comes with it.
    let seq = taro.vault().search("がっこう", &[], 10).unwrap()[0].seq;
    let page = taro.vault().page_from(&room, 1, Some(seq)).unwrap().0;
    assert!(page.iter().any(|m| m["seq"] == seq) && page.last().unwrap()["body"] == "ＡＢＣ商店");
}

#[test]
fn a_message_that_waited_too_long_is_not_sent() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    // Without a connection, then the app is closed.
    let http = hana.a.http.clone();
    hana.a.http.base = "http://127.0.0.1:1".into();
    hana.start();
    assert!(matches!(hana.write(&room, "2", "今から行く"), Err(Error::Talk(Trouble::Server(0, _)))));
    hana.a.http = http;
    hana.start();
    assert!(hana.sync_at(start_time() + 2 * 3600 * 1000).is_none());
    let left = hana.vault().outgoing().unwrap();
    assert_eq!((left.len(), left[0].held), (1, true));
    // The person sends it after all.
    hana.vault().renew("2", "2b", start_time() + 2 * 3600 * 1000).unwrap();
    hana.talk().send("2b", &room, None, "", "今から行く").unwrap();
    taro.sync();
    assert_eq!(taro.screen(&room).last().unwrap(), "今から行く");
    assert!(taro.vault().page(&room, 1).unwrap().0[0]["missing"] == 0);
}

#[test]
fn a_group_from_beginning_to_end() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    let mut taro = App::new(&w, "taro", "09000000002");
    let mut gran = App::new(&w, "gran", "09000000003");
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let (room, everyone) = (new_id(), [taro.a.id.clone(), gran.a.id.clone()]);
    for _ in 0..2 {
        hana.talk().create(&room, "MARK-春の旅行", &everyone).unwrap();
    }
    taro.write(&room, "1", "行きたい").unwrap_err();
    taro.sync();
    // Kept from before, and sent now.
    taro.talk().send("1", &room, None, "", "行きたい").unwrap();
    for p in [&mut hana, &mut gran] {
        assert!(p.sync().is_none());
        assert_eq!(p.room(&room)["title"], "MARK-春の旅行");
        assert_eq!(p.screen(&room).last().unwrap(), "行きたい");
    }
    assert_eq!(gran.screen(&room), ["[added]", "[title]", "行きたい"]);
    let home = w.ok(&hana.a.http.token, "GET", "/v1/home", Value::Null).to_string();
    assert!(!home.contains("MARK"));

    gran.talk().leave(&room).unwrap();
    hana.sync();
    // Hearing of it is enough: the server stops delivering to her before anyone writes again.
    assert_eq!(hana.room(&room)["people"].as_array().unwrap().len(), 2);
    assert!(!w.ok(&gran.a.http.token, "GET", "/v1/home", Value::Null).to_string().contains(&room));
    hana.talk().send("2", &room, None, "", "二人だね").unwrap();
    taro.sync();
    assert_eq!(taro.screen(&room)[2..], ["行きたい", "[leave]", "二人だね"]);
    assert_eq!(taro.room(&room)["people"].as_array().unwrap().len(), 2);
    assert_eq!((gran.sync().is_none(), gran.room(&room)["left"].clone(), gran.screen(&room).len()), (true, json!(true), 4));

    // Back again. Nobody is said to have removed her, and her goodbye is not the latest news.
    hana.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    gran.sync();
    assert_eq!(gran.screen(&room)[3..], ["[leave]", "[added]"]);
    assert_eq!(gran.room(&room)["last"]["body"], "行きたい");

    // Removed by someone else: the past stays, nothing new comes, nothing can be sent.
    hana.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    taro.sync();
    assert_eq!(taro.screen(&room).last().unwrap(), "[people]");
    assert_eq!(taro.room(&room)["inside"], false);
    assert!(taro.write(&room, "3", "あれ？").is_err());
}

/// Someone brings a person into a group with people who are strangers to both.
#[test]
fn an_invitation_from_a_stranger_waits_and_can_be_declined() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    // This device does not know her as a friend yet, or not any more.
    taro.friends.clear();
    taro.sync();
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    let view = taro.room(&room);
    let asked: Vec<String> = serde_json::from_value(view["ask"].clone()).unwrap();
    assert!(asked.contains(&hana.a.id) && view["inside"] == false, "{view}");
    taro.talk().decide(&room, &asked, false).unwrap();
    assert!(taro.sync().is_none());
    assert_eq!(taro.room(&room)["left"], true);
    hana.sync();
    assert_eq!(hana.screen(&room).last().unwrap(), "[leave]");
}

/// An older copy of the file, or one that had to be rescued, never uses its keys again.
#[test]
fn an_old_or_damaged_file_goes_on_with_new_keys() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    taro.sync();
    hana.stop();
    let copy = std::fs::read(&hana.file).unwrap();
    hana.start();
    hana.write(&room, "2", "two").unwrap();
    hana.stop();
    std::fs::write(&hana.file, copy).unwrap();
    assert_eq!(hana.start(), Found::Restored);
    assert!(hana.sync().is_none());
    hana.write(&room, "3", "three").unwrap();
    taro.sync();
    taro.write(&room, "4", "four").unwrap();
    hana.sync();
    let said = |p: &mut App| p.screen(&room).into_iter().filter(|t| !t.starts_with('[')).collect::<Vec<_>>();
    assert_eq!(said(&mut taro), ["one", "two", "three", "four"]);
    // What came in between was sealed for the keys that are gone. That is said, not hidden.
    assert_eq!(hana.screen(&room).iter().filter(|t| *t == "[gap]").count(), 1);
    assert_eq!(said(&mut hana), ["one", "three", "four"]);

    // Now it is damaged: a new file takes over the texts, and the room is entered again.
    hana.stop();
    let broken = hana.file.with_extension("broken");
    std::fs::rename(&hana.file, &broken).unwrap();
    hana.vault = Some(Vault::open(&hana.file, &KEY, &[], "x").unwrap().0);
    hana.vault().salvage(&broken, &KEY).unwrap();
    hana.stamp = 0;
    hana.begin();
    assert!(hana.sync().is_none());
    hana.write(&room, "5", "five").unwrap();
    taro.sync();
    assert_eq!(said(&mut taro).last().unwrap(), "five");
    assert_eq!(said(&mut hana), ["one", "three", "four", "five"]);
}

#[test]
fn nothing_is_sent_to_someone_with_another_key_than_the_app_knows() {
    let w = Server::start();
    let (mut hana, mut taro, mut jiro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "jiro", "09000000003"));
    let (with_taro, with_jiro) = (befriend(&w, &mut hana, &mut taro, "taro"), befriend(&w, &mut hana, &mut jiro, "jiro"));
    hana.write(&with_taro, "1", "おはよう").unwrap();
    // The app compared codes and found that their keys are others than the server told the chats.
    let wrong = jiro.a.list.person.clone();
    hana.talk().device.pins = [&taro, &jiro].map(|p| (p.a.id.clone(), if p.a.id == taro.a.id { wrong.clone() } else { vec![9; 32] })).into();
    for (room, id) in [(&with_taro, "2"), (&with_jiro, "3")] {
        assert!(matches!(hana.write(room, id, "秘密"), Err(Error::Talk(Trouble::KeyChanged(_)))), "{id}");
    }
    let pins = [&taro, &jiro].map(|p| (p.a.id.clone(), p.a.list.person.clone())).into();
    hana.talk().device.pins = pins;
    hana.talk().send("2", &with_taro, Some(&taro.a.id), "", "秘密").unwrap();
    assert!(taro.sync().is_none() && jiro.sync().is_none());
    assert_eq!((taro.room(&with_taro)["unread"].as_i64(), taro.room(&with_taro)["last"]["body"].as_str()), (Some(2), Some("秘密")));
    let read = taro.room(&with_taro)["last"]["seq"].as_i64().unwrap();
    taro.talk().reads = [(with_taro.clone(), read)].into();
    assert_eq!(taro.room(&with_taro)["unread"], 0);
    assert_eq!(hana.room(&with_taro)["unread"], 0, "my own do not count");
}

/// Nothing that a member of a group sends can hide a line, stop the others, or damage their files.
#[test]
fn forged_messages_are_skipped() {
    let w = Server::start();
    let (mut hana, mut mal, mut jiro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "mal", "09000000002"), App::new(&w, "jiro", "09000000003"));
    let direct = befriend(&w, &mut mal, &mut hana, "hana");
    befriend(&w, &mut mal, &mut jiro, "jiro");
    mal.write(&direct, "1", "やあ").unwrap();
    hana.sync();
    let room = new_id();
    mal.talk().create(&room, "家族", &[hana.a.id.clone()]).unwrap();
    assert!(hana.sync().is_none());
    let d = &mut mal.talk().device;
    // Ids of lines that a device writes itself, now and later, and one that was used before.
    for n in 1..12 {
        d.send_forged(&room, &format!("people:{n}"), "", "x", 0).unwrap();
    }
    d.modified = true;
    d.send_forged(&room, "nul", "", "a\0b", 0).unwrap();
    d.modified = false;
    // Another name for the group, passed off as an old one.
    d.send_forged(&room, "again", "title_again", "偽の名前", 1_000_000).unwrap();
    d.change(&room, &[&jiro.a.id], &[]).unwrap();
    mal.write(&room, "end", "おわり").unwrap();
    assert!(hana.sync().is_none());
    assert_eq!(hana.screen(&room), ["[added]", "[title]", "[title]", "[people]", "おわり"]);
    // Hana writes and leaves as usual, and other chats go on.
    hana.write(&room, "h1", "はい").unwrap();
    hana.write(&direct, "h2", "うん").unwrap();
    hana.talk().leave(&room).unwrap();
}

/// The server calls a group a chat with Mal, who then must not be brought in.
#[test]
fn a_group_cannot_be_passed_off_as_a_chat_between_two() {
    let w = Server::start();
    let (mut hana, mut taro, mut mal) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "mal", "09000000003"));
    let with_taro = befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut mal, "mal");
    let room = new_id();
    hana.talk().create(&room, "家族", &[taro.a.id.clone()]).unwrap();
    hana.write(&with_taro, "1", "やあ").unwrap();
    for r in [&room, &with_taro] {
        hana.direct.insert(r.clone(), mal.a.id.clone());
        hana.sync();
        assert!(hana.write(r, &new_id(), "秘密").is_err());
        assert!(!hana.talk().device.people(r).unwrap().contains(&mal.a.id), "{r}");
    }
}

#[test]
fn a_no_without_a_connection_stays_a_no() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    taro.friends.clear();
    taro.sync();
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    let asked: Vec<String> = serde_json::from_value(taro.room(&room)["ask"].clone()).unwrap();
    let http = std::mem::replace(&mut taro.a.http.base, "http://127.0.0.1:1".into());
    taro.start();
    let _ = taro.talk().decide(&room, &asked, false);
    assert_eq!((taro.room(&room)["left"].clone(), taro.room(&room)["ask"].clone()), (json!(true), json!([])));
    taro.a.http.base = http;
    taro.start();
    assert!(taro.sync().is_none());
    assert_eq!((taro.room(&room)["left"].clone(), taro.room(&room)["inside"].clone()), (json!(true), json!(false)));
    hana.sync();
    assert_eq!(hana.screen(&room).last().unwrap(), "[leave]");
    // A yes to a later invitation counts again.
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    let asked: Vec<String> = serde_json::from_value(taro.room(&room)["ask"].clone()).unwrap();
    taro.talk().decide(&room, &asked, true).unwrap();
    assert!(taro.sync().is_none());
    assert_eq!(taro.room(&room)["inside"], true);
}

#[test]
fn leaving_works_while_someone_there_is_in_doubt() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone(), gran.a.id.clone()]).unwrap();
    taro.sync();
    taro.talk().device.pins = [(gran.a.id.clone(), vec![9; 32])].into();
    assert!(taro.write(&room, "1", "秘密").is_err());
    taro.talk().leave(&room).unwrap();
    assert_eq!(taro.room(&room)["left"], true);
    hana.sync();
    assert_eq!(hana.screen(&room).last().unwrap(), "[leave]");

    // Without a connection it fails, and does not happen later by itself.
    hana.a.http.base = "http://127.0.0.1:1".into();
    let good = gran.a.http.base.clone();
    hana.start();
    assert!(hana.talk().leave(&room).is_err());
    hana.a.http.base = good;
    hana.start();
    assert!(hana.sync().is_none());
    assert_eq!(hana.room(&room)["inside"], true);
    hana.write(&room, "2", "まだいるよ").unwrap();
    gran.sync();
    assert_eq!((gran.screen(&room).last().unwrap().as_str(), gran.room(&room)["last"]["missing"].as_i64()), ("まだいるよ", Some(0)));

    // Taken out: the past can be removed from this device, and stays away.
    hana.talk().change(&room, &[], &[gran.a.id.clone()]).unwrap();
    gran.sync();
    assert!(hana.talk().forget(&room).is_err());
    gran.talk().forget(&room).unwrap();
    gran.sync();
    assert_eq!((gran.room(&room)["left"].clone(), gran.screen(&room).len()), (json!(true), 0));
}

#[test]
fn a_group_can_be_finished_with_another_name_and_other_people() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = new_id();
    hana.talk().create(&room, "前の名前", &[gran.a.id.clone()]).unwrap();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    assert_eq!((taro.room(&room)["title"].as_str(), taro.room(&room)["people"].as_array().unwrap().len()), (Some("旅行"), 2));
    assert_eq!(hana.screen(&room).iter().filter(|t| *t == "[title]").count(), 2);
}

/// After a change that had to be refused, the chat comes back by itself, also for someone who only reads.
#[test]
fn a_chat_that_was_cut_off_is_entered_again() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    taro.sync();
    taro.stop();
    let db = rusqlite::Connection::open(&taro.file).unwrap();
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\"; UPDATE rooms SET cut_off = 1;", hex::encode(&KEY))).unwrap();
    drop(db);
    taro.start();
    taro.sync();
    hana.write(&room, "2", "two").unwrap();
    assert!(taro.sync().is_none());
    assert_eq!((taro.screen(&room).last().unwrap().as_str(), taro.room(&room)["inside"].clone()), ("two", json!(true)));
}

/// What a card shows: its title, the votes per choice, when, and whether it was cancelled.
fn card(app: &mut App, room: &str, id: &str) -> Value {
    let page = app.vault().page(room, 1000).unwrap().0;
    let Some(m) = page.iter().find(|m| m["card"]["id"] == id) else { return Value::Null };
    let c = &m["card"];
    let votes: Vec<usize> = c["options"].as_array().unwrap().iter().map(|o| o["voters"].as_array().unwrap().len()).collect();
    json!([c["title"], votes, c["at"], c["cancelled"]])
}

fn act(app: &mut App, room: &str, kind: &str, what: Value) {
    app.talk().send(&new_id(), room, None, kind, &what.to_string()).unwrap();
}

fn poll(app: &mut App, room: &str, id: &str, title: &str) {
    app.talk().send(id, room, None, "poll", &json!({ "title": title, "options": ["そば", "うどん"] }).to_string()).unwrap();
}

#[test]
fn everyone_counts_the_same_and_only_the_maker_can_change_it() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    let mut taro = App::new(&w, "taro", "09000000002");
    let mut gran = App::new(&w, "gran", "09000000003");
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = new_id();
    hana.talk().create(&room, "昼", &[taro.a.id.clone(), gran.a.id.clone()]).unwrap();
    poll(&mut hana, &room, "p1", "MARK-お昼");
    for p in [&mut taro, &mut gran] {
        assert!(p.sync().is_none());
        assert_eq!(p.room(&room)["unread"], 1);
    }
    let vote = |c: Value| json!({ "card": "p1", "choice": c });
    act(&mut hana, &room, "vote", vote(json!(0)));
    act(&mut taro, &room, "vote", vote(json!(0)));
    act(&mut gran, &room, "vote", vote(json!(1)));
    act(&mut taro, &room, "vote", vote(json!(1)));
    act(&mut hana, &room, "vote", vote(Value::Null));
    // Not hers to change, and choices that do not exist.
    act(&mut taro, &room, "plan_set", json!({ "card": "p1", "title": "うそ", "at": start_time() }));
    act(&mut taro, &room, "card_cancel", json!({ "card": "p1" }));
    act(&mut gran, &room, "vote", vote(json!(7)));
    act(&mut gran, &room, "vote", vote(json!(-1)));
    let taros = taro.a.id.clone();
    // Told by someone who let nobody in.
    act(&mut taro, &room, "card_again", json!({ "upto": 0, "card": { "id": "p1", "by": taros, "title": "うそ", "at": start_time() } }));
    assert!(taro.talk().send("bad", &room, None, "poll", &json!({ "title": "", "options": [] }).to_string()).is_err());
    taro.talk().device.send_forged(&room, "bad", "poll", &json!({ "title": "", "options": [] }).to_string(), 0).unwrap();
    for p in [&mut hana, &mut taro, &mut gran] {
        assert!(p.sync().is_none());
        assert_eq!(card(p, &room, "p1"), json!(["MARK-お昼", [0, 2], null, false]));
        assert_eq!(p.screen(&room).iter().filter(|x| ["[vote]", "[card_again]", "[plan_set]"].contains(&x.as_str())).count(), 0);
        assert_eq!(p.screen(&room).last().unwrap(), "[unknown]");
    }
    // It turns into a plan where it is, and votes after that change nothing.
    act(&mut hana, &room, "plan_set", json!({ "card": "p1", "title": "お昼はうどん", "at": start_time() + 1000 }));
    act(&mut taro, &room, "vote", vote(json!(0)));
    for p in [&mut hana, &mut taro, &mut gran] {
        p.sync();
        assert_eq!(card(p, &room, "p1"), json!(["お昼はうどん", [0, 2], start_time() + 1000, false]));
        assert_eq!(p.room(&room)["plans"][0]["title"], "お昼はうどん");
    }
    act(&mut hana, &room, "card_cancel", json!({ "card": "p1" }));
    act(&mut hana, &room, "plan_set", json!({ "card": "p1", "title": "やっぱり", "at": start_time() }));
    for p in [&mut hana, &mut taro, &mut gran] {
        p.sync();
        assert_eq!(card(p, &room, "p1"), json!(["お昼はうどん", [0, 2], start_time() + 1000, true]));
        assert_eq!(p.room(&room)["plans"], json!([]));
    }
    let home = w.ok(&hana.a.http.token, "GET", "/v1/home", Value::Null).to_string();
    assert!(!home.contains("MARK"));
}

#[test]
fn whoever_comes_or_returns_hears_about_the_cards() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    let mut taro = App::new(&w, "taro", "09000000002");
    let mut gran = App::new(&w, "gran", "09000000003");
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let (room, taros, grans) = (new_id(), taro.a.id.clone(), gran.a.id.clone());
    hana.talk().create(&room, "旅行", &[taros.clone()]).unwrap();
    for (id, title) in [("p1", "どこ"), ("p2", "秘密の話"), ("p3", "いつ")] {
        poll(&mut hana, &room, id, title);
    }
    taro.sync();
    act(&mut taro, &room, "vote", json!({ "card": "p1", "choice": 0 }));
    act(&mut hana, &room, "card_cancel", json!({ "card": "p2" }));
    act(&mut hana, &room, "plan_set", json!({ "card": "p3", "title": "土曜", "at": start_time() + 5000 }));
    hana.talk().change(&room, &[grans.clone()], &[]).unwrap();
    hana.sync();
    let told = hana.vault().page(&room, 1000).unwrap().0.len();
    hana.sync();
    assert_eq!(hana.vault().page(&room, 1000).unwrap().0.len(), told);
    gran.sync();
    assert_eq!(card(&mut gran, &room, "p1"), json!(["どこ", [1, 0], null, false]));
    assert_eq!(card(&mut gran, &room, "p3"), json!(["土曜", [0, 0], start_time() + 5000, false]));
    assert_eq!(card(&mut gran, &room, "p2"), Value::Null);
    let page = gran.vault().page(&room, 1000).unwrap().0;
    assert!(!page.iter().any(|m| m.to_string().contains("秘密")));
    assert_eq!(page.iter().find(|m| m["card"]["id"] == "p1").unwrap()["card"]["told_by"], hana.a.id.as_str());
    act(&mut gran, &room, "vote", json!({ "card": "p1", "choice": 1 }));

    // Taro is away while things change.
    hana.talk().change(&room, &[], &[taros.clone()]).unwrap();
    act(&mut hana, &room, "card_cancel", json!({ "card": "p3" }));
    act(&mut gran, &room, "vote", json!({ "card": "p1", "choice": 0 }));
    hana.sync();
    hana.talk().change(&room, &[taros], &[]).unwrap();
    hana.sync();
    for p in [&mut hana, &mut taro, &mut gran] {
        p.sync();
        assert_eq!(card(p, &room, "p1"), json!(["どこ", [2, 0], null, false]), "{}", p.a.id);
    }
    assert_eq!(card(&mut taro, &room, "p3")[3], true);
    assert_eq!(taro.room(&room)["plans"], json!([]));
}

fn twist(app: &App, f: impl FnMut(&str, &str, &mut Option<Value>) -> Option<(u16, Value)> + Send + 'static) {
    *app.a.http.twist.lock().unwrap() = Some(Box::new(f));
}

fn untwist(app: &App) {
    *app.a.http.twist.lock().unwrap() = None;
}

fn asked(app: &mut App, room: &str) -> Vec<String> {
    serde_json::from_value(app.room(room)["ask"].clone()).unwrap()
}

/// Whatever the server answers to the goodbye, the chat never opens for someone who said no.
#[test]
fn a_no_that_the_server_swallows_stays_a_no() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    taro.friends.clear();
    for answer in [(200, json!({ "result": "refused" })), (500, Value::Null)] {
        taro.sync();
        let room = new_id();
        hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
        taro.sync();
        let who = asked(&mut taro, &room);
        let hide = room.clone();
        twist(&taro, move |m, p, _| (m == "POST" && p.ends_with("/envelopes") && p.contains(&hide)).then(|| answer.clone()));
        let _ = taro.talk().decide(&room, &who, false);
        taro.sync();
        let view = taro.room(&room);
        assert_eq!((&view["left"], &view["inside"], &view["ask"]), (&json!(true), &json!(false), &json!([])));
        untwist(&taro);
        taro.sync();
        assert_eq!(taro.room(&room)["left"], true);
        hana.sync();
        assert_eq!(hana.screen(&room).last().unwrap(), "[leave]");
    }
}

/// A member takes someone out with a change that nobody can read.
#[test]
fn nobody_disappears_without_a_line() {
    let w = Server::start();
    let (mut hana, mut taro, mut mal) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "mal", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut mal, "mal");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone(), mal.a.id.clone()]).unwrap();
    mal.sync();
    twist(&mal, |m, p, body| {
        if m == "POST" && p.ends_with("/envelopes") && let Some(b) = body {
            let text = b["bytes"].as_str().unwrap().to_owned();
            let at = text.len() - 40;
            let other = if &text[at..=at] == "A" { "B" } else { "A" };
            b["bytes"] = format!("{}{other}{}", &text[..at], &text[at + 1..]).into();
        }
        None
    });
    let _ = mal.talk().change(&room, &[], &[taro.a.id.clone()]);
    hana.sync();
    hana.sync();
    assert_eq!(hana.room(&room)["people"].as_array().unwrap().len(), 2);
    let page = hana.vault().page(&room, 100).unwrap().0;
    let gone = page.iter().find(|m| m["kind"] == "people" && m["sender_id"] == "").expect("a line");
    assert_eq!(serde_json::from_str::<Value>(gone["body"].as_str().unwrap()).unwrap(), json!({ "in": [], "out": [taro.a.id] }));
}

/// Something in the group can never be checked. That must not keep anybody in it.
#[test]
fn a_group_that_cannot_be_read_can_be_left() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    let list = format!("/people/{}/list", gran.a.id);
    twist(&taro, move |_, p, _| p.ends_with(&list).then(|| (404, Value::Null)));
    hana.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    assert!(matches!(taro.sync(), Some(Trouble::NoList(_))));
    assert_eq!(taro.room(&room)["behind"], true);
    taro.talk().leave(&room).unwrap();
    for _ in 0..2 {
        taro.sync();
        assert_eq!((taro.room(&room)["left"].clone(), taro.room(&room)["inside"].clone()), (json!(true), json!(false)));
    }
    hana.write(&direct, "1", "やあ").unwrap();
    taro.sync();
    assert_eq!(taro.screen(&direct).last().unwrap(), "やあ");
    // Once it can be read, the others hear of it.
    untwist(&taro);
    taro.sync();
    hana.sync();
    assert_eq!(hana.screen(&room).iter().filter(|t| *t == "[leave]").count(), 1);
}

#[test]
fn nothing_is_lost_or_reported_lost_after_leaving_and_taking_back() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    let fail = |t: &App| twist(t, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (500, Value::Null)));
    // Several are taken back in a row.
    fail(&taro);
    for id in ["a", "b", "c"] {
        assert!(taro.write(&room, id, id).is_err() && taro.talk().hold(id).unwrap());
    }
    // One waits, and a goodbye fails.
    assert!(taro.write(&room, "d", "d").is_err());
    assert!(taro.talk().leave(&room).is_err());
    untwist(&taro);
    taro.sync();
    // Another waits while the person leaves.
    fail(&taro);
    assert!(taro.write(&room, "one", "one").is_err());
    untwist(&taro);
    taro.talk().leave(&room).unwrap();
    hana.sync();
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    for t in ["two", "three"] {
        taro.write(&room, t, t).unwrap();
    }
    hana.sync();
    assert_eq!(hana.screen(&room)[2..], ["d", "[leave]", "[people]", "two", "three"]);
    let page = hana.vault().page(&room, 100).unwrap().0;
    assert!(page.iter().all(|m| m["missing"] == 0), "{page:?}");
}

/// Someone who came later brings a person back who had left.
#[test]
fn a_new_invitation_after_leaving_is_shown_and_can_be_declined() {
    let w = Server::start();
    let (mut hana, mut taro, mut jiro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "jiro", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut jiro, "jiro");
    befriend(&w, &mut jiro, &mut taro, "taro");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.friends.retain(|f| *f == hana.a.id);
    taro.sync();
    taro.talk().leave(&room).unwrap();
    hana.sync();
    hana.talk().change(&room, &[jiro.a.id.clone()], &[]).unwrap();
    jiro.sync();
    jiro.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    let (view, who) = (taro.room(&room), asked(&mut taro, &room));
    assert!(view["left"] == false && view["own"] == false && !who.is_empty(), "{view}");
    taro.talk().decide(&room, &who, false).unwrap();
    taro.sync();
    assert_eq!(taro.room(&room)["left"], true);
    jiro.sync();
    assert_eq!(jiro.screen(&room).last().unwrap(), "[leave]");
}

#[test]
fn the_first_words_wait_until_the_other_one_has_opened_the_chat() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    twist(&hana, |_, p, _| p.ends_with("/package").then(|| (404, Value::Null)));
    assert!(matches!(hana.write(&room, "1", "one"), Err(Error::Talk(Trouble::NoPackage))));
    assert!(taro.sync().is_none());
    assert!(matches!(taro.write(&room, "2", "two"), Err(Error::Talk(Trouble::NotInRoom))));
    untwist(&hana);
    hana.sync();
    assert!(taro.sync().is_none());
    taro.talk().send("2", &room, Some(&hana.a.id), "", "two").unwrap();
    hana.sync();
    assert_eq!(hana.screen(&room).last().unwrap(), "two");
}

/// A trouble that lasts must not make a message from another chat look unsent.
#[test]
fn an_old_message_stays_undecided_until_its_chat_was_read() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    // It arrives, but the answer does not, and reading fails too.
    let http = hana.a.http.clone();
    let (real, mut arrived) = (w.http(&http.token), false);
    twist(&hana, move |m, p, body| {
        use e2ee::remote::Wire;
        if m == "POST" && p.ends_with("/envelopes") {
            real.call(m, p, body.clone());
            arrived = true;
            return Some((500, Value::Null));
        }
        (arrived && p.contains("/envelopes?")).then(|| (500, Value::Null))
    });
    assert!(hana.write(&room, "2", "two").is_err());
    assert!(matches!(hana.sync_at(start_time() + 7_200_000), Some(Trouble::Server(..))));
    assert!(!hana.vault().outgoing().unwrap()[0].held);
    untwist(&hana);
    hana.sync_at(start_time() + 7_200_000);
    assert!(hana.vault().outgoing().unwrap().is_empty());
}

/// Someone who left, came back and was taken out is let in once more.
#[test]
fn whoever_comes_for_the_third_time_hears_about_the_cards() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    let (room, taros) = (new_id(), taro.a.id.clone());
    hana.talk().create(&room, "旅行", &[taros.clone()]).unwrap();
    taro.sync();
    taro.talk().leave(&room).unwrap();
    hana.sync();
    hana.talk().change(&room, &[taros.clone()], &[]).unwrap();
    hana.sync();
    taro.sync();
    hana.write(&room, "1", "one").unwrap();
    hana.talk().change(&room, &[], &[taros.clone()]).unwrap();
    hana.sync();
    taro.sync();
    // As long as the ids of the app.
    let p = "DEEE2785-182E-406E-B36D-CA8EC7D403D0";
    poll(&mut hana, &room, p, "どこ");
    act(&mut hana, &room, "vote", json!({ "card": p, "choice": 0 }));
    hana.talk().change(&room, &[taros], &[]).unwrap();
    assert!(hana.sync().is_none());
    assert_eq!(hana.talk().device.waiting(&room).unwrap(), 0);
    taro.sync();
    assert_eq!(card(&mut taro, &room, p), json!(["どこ", [1, 0], null, false]));
}

/// The server will never take one of them. The rest goes out all the same, and nobody looks for it.
#[test]
fn a_hopeless_message_does_not_hold_up_the_rest() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let long = "x".repeat(65);
    assert!(matches!(hana.write(&room, &long, "one"), Err(Error::Talk(Trouble::Server(400, _)))));
    assert!(hana.talk().hold(&long).unwrap());
    hana.write(&room, "2", "two").unwrap();
    taro.sync();
    let page = taro.vault().page(&room, 100).unwrap().0;
    assert_eq!(page.iter().map(|m| (m["body"].as_str().unwrap(), m["missing"].as_i64().unwrap())).collect::<Vec<_>>()[1..], [("two", 0)]);
}

/// One of several that wait is taken back. Nobody looks for it, whatever was written after it.
#[test]
fn what_is_taken_back_in_the_middle_is_not_missed() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "0", "0").unwrap();
    twist(&hana, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (500, Value::Null)));
    for id in ["a", "b", "c", "d", "e"] {
        assert!(hana.write(&room, id, id).is_err());
    }
    for id in ["a", "c", "b"] {
        assert!(hana.talk().hold(id).unwrap());
    }
    untwist(&hana);
    hana.sync();
    hana.write(&room, "f", "f").unwrap();
    taro.sync();
    let page = taro.vault().page(&room, 100).unwrap().0;
    let said: Vec<_> = page[1..].iter().map(|m| (m["body"].as_str().unwrap(), m["missing"].as_i64().unwrap())).collect();
    assert_eq!(said, [("0", 0), ("d", 0), ("e", 0), ("f", 0)]);
}

// ---- found in the review of polls and plans ----

fn group(w: &Server, hana: &mut App, others: &mut [(&mut App, &str)]) -> String {
    let room = new_id();
    for (o, handle) in others.iter_mut() {
        befriend(w, hana, o, handle);
    }
    let ids: Vec<_> = others.iter().map(|(o, _)| o.a.id.clone()).collect();
    hana.talk().create(&room, "旅行", &ids).unwrap();
    for (o, _) in others {
        o.sync();
    }
    room
}

/// The server takes what is posted, but its answer is lost. `then`: whether reading works afterwards.
fn lose_answers(app: &App, w: &Server, then: bool) {
    let (real, mut lost) = (w.http(&app.a.http.token), false);
    twist(app, move |m, p, body| {
        use e2ee::remote::Wire;
        if m == "POST" && p.ends_with("/envelopes") {
            real.call(m, p, body.clone());
            lost = true;
            return Some((502, Value::Null));
        }
        (lost && !then && p.contains("/envelopes")).then(|| (502, Value::Null))
    });
}

#[test]
fn a_poll_whose_answer_got_lost_appears_once() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    let text = |t: &str| json!({ "title": t, "options": ["a", "b"] }).to_string();
    // It can still look, so it knows.
    lose_answers(&hana, &w, true);
    hana.talk().now_or_never("p1", &room, None, "poll", &text("one"), &[]).unwrap();
    // It cannot, so it says so.
    lose_answers(&hana, &w, false);
    assert!(matches!(hana.talk().now_or_never("p2", &room, None, "poll", &text("two"), &[]), Err(Error::Unsure)));
    assert!(hana.talk().now_or_never("p3", &room, None, "poll", &text("two"), &["p2".into()]).is_err());
    untwist(&hana);
    hana.talk().now_or_never("p4", &room, None, "poll", &text("two"), &["p2".into(), "p3".into()]).unwrap();
    // Corrected before trying again.
    lose_answers(&hana, &w, false);
    assert!(hana.talk().now_or_never("p5", &room, None, "poll", &text("thre"), &[]).is_err());
    untwist(&hana);
    hana.talk().now_or_never("p6", &room, None, "poll", &text("three"), &["p5".into()]).unwrap();
    // Without any connection nothing left, and it can go out later.
    twist(&hana, |_, _, _| Some((0, Value::Null)));
    assert!(matches!(hana.talk().now_or_never("p7", &room, None, "poll", &text("four"), &[]), Err(Error::Talk(Trouble::Server(0, _)))));
    untwist(&hana);
    hana.sync();
    taro.sync();
    for p in [&mut hana, &mut taro] {
        let page = p.vault().page(&room, 100).unwrap().0;
        let polls: Vec<_> = page.iter().filter(|m| m["card"] != Value::Null).map(|m| (s(&m["card"]["title"]), m["card"]["cancelled"] == true)).collect();
        assert_eq!(polls, [("one".into(), false), ("two".into(), false), ("thre".into(), true), ("three".into(), false)]);
    }
}

#[test]
fn an_accepted_poll_is_no_failure() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    let mut posted = false;
    twist(&hana, move |m, p, _| {
        let fails = posted.then(|| (0, Value::Null));
        posted |= m == "POST" && p.ends_with("/envelopes");
        fails
    });
    hana.talk().now_or_never("p1", &room, None, "plan", &json!({ "title": "x", "at": start_time() }).to_string(), &[]).unwrap();
    untwist(&hana);
    hana.sync();
    taro.sync();
    assert_eq!(card(&mut taro, &room, "p1")[0], "x");
}

/// Its room cannot be read at first, and then it can.
#[test]
fn an_old_message_never_goes_out_by_itself() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    twist(&hana, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (0, Value::Null)));
    assert!(hana.write(&room, "2", "on my way").is_err());
    let mut n = 0;
    twist(&hana, move |_, p, _| {
        n += usize::from(p.contains("/envelopes?"));
        (n == 1 && p.contains("/envelopes?")).then(|| (502, Value::Null))
    });
    hana.sync_at(start_time() + 5 * 3_600_000);
    untwist(&hana);
    assert!(hana.vault().outgoing().unwrap()[0].held);
    hana.write(&room, "3", "three").unwrap();
    taro.sync();
    let page = taro.vault().page(&room, 100).unwrap().0;
    assert!(!page.iter().any(|m| m["body"] == "on my way") && page.iter().all(|m| m["missing"] == 0), "{page:?}");
}

/// Its file is gone, but its key is not.
#[test]
fn a_device_that_starts_counting_anew_is_still_heard() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro"), (&mut gran, "gran")]);
    for id in ["1", "2", "3", "4"] {
        taro.write(&room, id, id).unwrap();
    }
    for p in [&mut hana, &mut gran] {
        p.sync();
    }
    hana.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    taro.stop();
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", taro.file.display()));
    }
    assert_eq!(taro.start(), Found::New);
    taro.sync();
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    // The new file does not know yet who belongs there.
    let who = asked(&mut taro, &room);
    if !who.is_empty() {
        taro.talk().decide(&room, &who, true).unwrap();
    }
    taro.write(&room, "5", "five").unwrap();
    for p in [&mut hana, &mut gran] {
        p.sync();
        assert_eq!(p.screen(&room).last().unwrap(), "five");
    }
}

#[test]
fn a_goodbye_whose_answer_got_lost_leaves_no_gap() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    taro.write(&room, "a", "a").unwrap();
    lose_answers(&taro, &w, false);
    assert!(taro.talk().leave(&room).is_err());
    assert!(taro.write(&room, "b", "b").is_err());
    untwist(&taro);
    taro.sync();
    hana.sync();
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    taro.write(&room, "c", "c").unwrap();
    hana.sync();
    let page = hana.vault().page(&room, 100).unwrap().0;
    assert_eq!(page.last().unwrap()["body"], "c");
    assert!(page.iter().all(|m| m["missing"] == 0), "{page:?}");
}

#[test]
fn an_invitation_that_was_taken_back_asks_nothing() {
    let w = Server::start();
    let (mut hana, mut taro, mut jiro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "jiro", "09000000003"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    befriend(&w, &mut hana, &mut jiro, "jiro");
    befriend(&w, &mut jiro, &mut taro, "taro");
    taro.friends.retain(|f| *f == hana.a.id);
    taro.sync();
    taro.talk().leave(&room).unwrap();
    hana.sync();
    hana.talk().change(&room, &[jiro.a.id.clone()], &[]).unwrap();
    jiro.sync();
    jiro.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    assert!(!asked(&mut taro, &room).is_empty());
    jiro.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    for _ in 0..2 {
        taro.sync();
        assert!(asked(&mut taro, &room).is_empty() && taro.room(&room)["left"] == true);
    }
    // A later one is a new question.
    jiro.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    assert!(!asked(&mut taro, &room).is_empty());
}

/// Taken out and brought in again, together with somebody whose devices cannot be checked.
#[test]
fn an_invitation_that_cannot_be_checked_can_be_left() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    befriend(&w, &mut hana, &mut gran, "gran");
    hana.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    taro.sync();
    assert!(taro.talk().leave(&room).is_err());
    let list = format!("/people/{}/list", gran.a.id);
    twist(&taro, move |_, p, _| p.ends_with(&list).then(|| (404, Value::Null)));
    hana.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    taro.sync();
    taro.talk().leave(&room).unwrap();
    taro.sync();
    assert_eq!(taro.room(&room)["left"], true);
    untwist(&taro);
    taro.sync();
    hana.sync();
    assert_eq!(hana.screen(&room).last().unwrap(), "[leave]");
}

/// Someone returns through a person who does not know about the plans from before.
#[test]
fn a_plan_that_may_have_changed_is_not_shown_as_agreed() {
    let w = Server::start();
    let (mut hana, mut taro, mut jiro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "jiro", "09000000003"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    befriend(&w, &mut hana, &mut jiro, "jiro");
    befriend(&w, &mut jiro, &mut taro, "taro");
    for id in ["dinner", "lunch"] {
        act(&mut hana, &room, "plan", json!({ "title": id, "at": start_time() + 1000 }));
    }
    taro.sync();
    assert_eq!(taro.room(&room)["plans"].as_array().unwrap().len(), 2);
    let ids: Vec<_> = taro.room(&room)["plans"].as_array().unwrap().iter().map(|p| s(&p["id"])).collect();
    hana.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    act(&mut hana, &room, "card_cancel", json!({ "card": ids[0] }));
    // Past by now, so nobody mentions it.
    act(&mut hana, &room, "plan_set", json!({ "card": ids[1], "title": "lunch", "at": start_time() - 1000 }));
    hana.talk().change(&room, &[jiro.a.id.clone()], &[]).unwrap();
    hana.sync();
    jiro.sync();
    jiro.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    jiro.sync();
    taro.sync();
    let screen = taro.screen(&room);
    assert_eq!(taro.room(&room)["plans"], json!([]), "{screen:?} {}", taro.room(&room));
    let who = asked(&mut taro, &room);
    if !who.is_empty() {
        taro.talk().decide(&room, &who, true).unwrap();
    }
    assert_eq!((taro.room(&room)["inside"].clone(), taro.room(&room)["plans"].clone()), (json!(true), json!([])));
    let page = taro.vault().page(&room, 100).unwrap().0;
    assert_eq!(page.iter().filter(|m| m["card"]["unsure"] == true).count(), 2);
    // Whoever made it settles it.
    act(&mut hana, &room, "plan_set", json!({ "card": ids[1], "title": "lunch", "at": start_time() + 2000 }));
    taro.sync();
    assert_eq!(taro.room(&room)["plans"][0]["at"], start_time() + 2000);
    assert_eq!(taro.vault().plans(&room).unwrap().len(), 1);
}

/// What was meant for one newcomer arrives after the next one came.
#[test]
fn a_late_word_about_a_plan_does_not_bring_it_back() {
    let w = Server::start();
    let (mut hana, mut taro, mut jiro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "jiro", "09000000003"), App::new(&w, "gran", "09000000004"));
    let room = group(&w, &mut hana, &mut [(&mut gran, "gran")]);
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut jiro, "jiro");
    act(&mut gran, &room, "plan", json!({ "title": "dinner", "at": start_time() + 1000 }));
    act(&mut gran, &room, "plan", json!({ "title": "lunch", "at": start_time() + 2000 }));
    hana.sync();
    let id = s(&hana.room(&room)["plans"][0]["id"]);
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    twist(&hana, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (500, Value::Null)));
    hana.sync();
    untwist(&hana);
    gran.sync();
    act(&mut gran, &room, "card_cancel", json!({ "card": id }));
    hana.talk().change(&room, &[jiro.a.id.clone()], &[]).unwrap();
    hana.sync();
    jiro.sync();
    let plans = jiro.room(&room)["plans"].clone();
    assert_eq!((plans.as_array().unwrap().len(), &plans[0]["title"]), (1, &json!("lunch")));
}

/// What comes right after the loss has no line of its own.
#[test]
fn a_loss_before_a_vote_is_shown() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    poll(&mut hana, &room, "p1", "どこ");
    taro.sync();
    taro.write(&room, "a", "a").unwrap();
    hana.sync();
    let garble = |a: &App| twist(a, {
        let real = w.http(&a.a.http.token);
        move |m, p, body| {
            use e2ee::remote::Wire;
            if m != "GET" || !p.contains("/envelopes?") {
                return None;
            }
            let (status, v) = real.call(m, p, body.clone());
            Some((status, serde_json::from_str(&v.to_string().replace("\"important\"", "\"important-\"")).unwrap()))
        }
    });
    garble(&hana);
    taro.write(&room, "important", "important").unwrap();
    act(&mut taro, &room, "vote", json!({ "card": "p1", "choice": 0 }));
    taro.write(&room, "b", "b").unwrap();
    hana.sync();
    let page = hana.vault().page(&room, 100).unwrap().0;
    let end: Vec<_> = page.iter().rev().take(3).map(|m| (s(&m["kind"]), s(&m["body"]), m["missing"].as_i64().unwrap())).collect();
    assert_eq!(end, [("".into(), "b".into(), 0), ("lost".into(), "".into(), 1), ("".into(), "a".into(), 0)]);
    assert_eq!(hana.room(&room)["last"]["body"], "b");
}

/// Every answer gets lost, and the person changes their mind twice.
#[test]
fn going_back_to_the_first_wording_counts() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    let plan = |at: i64| json!({ "title": "x", "at": start_time() + at }).to_string();
    let ids = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let lost = |h: &mut App, id: &str, kind: &str, text: &str, tried: &[&str]| {
        lose_answers(h, &w, false);
        let r = h.talk().now_or_never(id, &room, None, kind, text, &ids(tried));
        untwist(h);
        assert!(r.is_err());
    };
    lost(&mut hana, "p1", "plan", &plan(1), &[]);
    hana.talk().now_or_never("p2", &room, None, "plan", &plan(2), &ids(&["p1"])).unwrap();
    hana.talk().now_or_never("p3", &room, None, "plan", &plan(1), &ids(&["p1", "p2"])).unwrap();
    let ats = |p: &mut App| p.room(&room)["plans"].as_array().unwrap().iter().map(|c| c["at"].as_i64().unwrap() - start_time()).collect::<Vec<_>>();
    taro.sync();
    assert_eq!((ats(&mut hana), ats(&mut taro)), (vec![1], vec![1]));
    let set = |at: i64| json!({ "card": "p3", "title": "x", "at": start_time() + at }).to_string();
    lost(&mut hana, "s1", "plan_set", &set(10), &[]);
    hana.sync();
    lost(&mut hana, "s2", "plan_set", &set(11), &[]);
    hana.sync();
    hana.talk().now_or_never("s3", &room, None, "plan_set", &set(10), &ids(&["s1", "s2"])).unwrap();
    taro.sync();
    assert_eq!((ats(&mut hana), ats(&mut taro)), (vec![10], vec![10]));
    act(&mut hana, &room, "card_cancel", json!({ "card": "p3" }));
    assert!(matches!(hana.talk().now_or_never("s4", &room, None, "plan_set", &set(12), &[]), Err(Error::Cancelled)));
}

/// The maker changed it on a device that had not heard of the cancellation.
#[test]
fn a_cancellation_is_final_for_whoever_returns() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    hana.talk().send("p1", &room, None, "plan", &json!({ "title": "x", "at": start_time() + 1 }).to_string()).unwrap();
    taro.sync();
    hana.talk().change(&room, &[], &[taro.a.id.clone()]).unwrap();
    act(&mut hana, &room, "card_cancel", json!({ "card": "p1" }));
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    act(&mut hana, &room, "plan_set", json!({ "card": "p1", "title": "x", "at": start_time() + 5 }));
    hana.sync();
    taro.sync();
    assert_eq!((card(&mut taro, &room, "p1")[3].clone(), taro.room(&room)["plans"].clone()), (json!(true), json!([])));
}

/// It was written before something that this device could not read.
#[test]
fn a_word_from_before_a_gap_is_not_certain() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let room = group(&w, &mut hana, &mut [(&mut gran, "gran")]);
    befriend(&w, &mut hana, &mut taro, "taro");
    gran.talk().send("p1", &room, None, "plan", &json!({ "title": "x", "at": start_time() + 1 }).to_string()).unwrap();
    hana.sync();
    hana.talk().change(&room, &[taro.a.id.clone()], &[]).unwrap();
    twist(&hana, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (500, Value::Null)));
    hana.sync();
    untwist(&hana);
    taro.sync();
    cut_off(&mut taro, &room);
    gran.sync();
    act(&mut gran, &room, "card_cancel", json!({ "card": "p1" }));
    taro.sync();
    hana.sync();
    taro.sync();
    assert!(taro.screen(&room).contains(&"[gap]".into()), "{:?}", taro.screen(&room));
    assert_eq!(taro.room(&room)["plans"], json!([]));
}

#[test]
fn nothing_is_reported_missing_after_a_damaged_file() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    twist(&hana, |m, p, _| (m == "POST" && p.ends_with("/envelopes")).then(|| (500, Value::Null)));
    for t in ["2", "3", "4"] {
        assert!(hana.write(&room, t, t).is_err());
    }
    assert!(hana.talk().hold("4").unwrap());
    untwist(&hana);
    hana.stop();
    let broken = hana.file.with_extension("broken");
    std::fs::rename(&hana.file, &broken).unwrap();
    hana.start();
    hana.vault().salvage(&broken, &KEY).unwrap();
    hana.begin();
    hana.sync();
    for t in ["2", "3"] {
        hana.vault().renew(t, &format!("{t}b"), start_time()).unwrap();
        hana.talk().send(&format!("{t}b"), &room, None, "", t).unwrap();
    }
    taro.sync();
    let page = taro.vault().page(&room, 100).unwrap().0;
    let said: Vec<_> = page.iter().filter(|m| m["kind"] == "").map(|m| (s(&m["body"]), m["missing"].as_i64().unwrap())).collect();
    assert_eq!(said, [("one".into(), 0), ("2".into(), 0), ("3".into(), 0)]);
}

fn cut_off(app: &mut App, room: &str) {
    app.stop();
    let db = rusqlite::Connection::open(&app.file).unwrap();
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\"; UPDATE rooms SET cut_off = 1 WHERE id = '{room}';", hex::encode(&KEY))).unwrap();
    drop(db);
    app.start();
}

// ---- the history ----

/// A new phone of the same person, let in by `old` or by the recovery code.
fn another(w: &Server, old: &App, name: &str, code: Option<&Value>, remove: &[&App]) -> App {
    let (ticket, device) = (w.ticket(&old.a.phone), ask(json!({ "op": "device" })));
    let signed = ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
    let v = w.ok("", "POST", "/v1/signin", json!({ "ticket": ticket["ticket"], "device": signed["public"], "signature": signed["signature"], "device_name": name }));
    let http = w.http(&s(&v["token"]));
    let keys = w.ok(&http.token, "GET", "/v1/keys", Value::Null);
    let gone: Vec<_> = remove.iter().map(|r| ask(json!({ "op": "sign_in", "device": r.a.secret, "ticket": "x" }))["public"].clone()).collect();
    let (by, new) = match code {
        Some(rec) => {
            let parcel = keys["code_parcel"].as_str().map(|p| serde_json::from_str::<Value>(p).unwrap());
            (&http, ask(json!({ "op": "recover", "account": old.a.id, "list": keys["list"], "device": device["secret"], "code": rec["code"], "sealed": keys["sealed"], "remove": gone, "parcel": parcel })))
        }
        None => (&old.a.http, ask(json!({ "op": "change", "account": old.a.id, "list": keys["list"], "device": old.a.secret, "add": [signed["public"]], "remove": gone }))),
    };
    assert!(new["error"].is_null(), "{new}");
    let parcel = new.get("parcel").filter(|p| !p.is_null()).map(|p| p.to_string());
    w.ok(&by.token, "PUT", "/v1/keys/list", json!({ "list": new["list"], "parcel": parcel }));
    let a = Account { id: old.a.id.clone(), phone: old.a.phone.clone(), http, list: serde_json::from_str(&s(&new["list"])).unwrap(), secret: s(&device["secret"]), recovery: old.a.recovery.clone() };
    let mut app = App { a, file: w.dir.path().join(name), stamp: 0, vault: None, talk: None, names: old.names.clone(), cheated: false, unlisted: false, friends: old.friends.clone(), direct: old.direct.clone() };
    app.start();
    app
}

fn relist(w: &Server, app: &mut App) {
    app.a.list = serde_json::from_str(&s(&w.ok(&app.a.http.token, "GET", "/v1/keys", Value::Null)["list"])).unwrap();
}

fn chunks(w: &Server) -> i64 {
    let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
    db.query_row("SELECT COUNT(*) FROM history_chunks", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_second_phone_shows_everything_from_before_without_questions() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut taro, &mut gran, "gran");
    hana.write(&direct, "1", "MARKER-hi").unwrap();
    // Taro makes a group with someone hana does not know.
    let room = new_id();
    taro.sync();
    taro.talk().create(&room, "旅行", &[hana.a.id.clone(), gran.a.id.clone()]).unwrap();
    hana.sync();
    gran.sync();
    gran.write(&room, "g", "いいね").unwrap();
    let (hanas, plan) = (hana.a.id.clone(), json!({ "title": "昼", "at": start_time() + 1 }).to_string());
    taro.talk().now_or_never("plan", &room, None, "plan", &plan, &[]).unwrap();
    hana.sync();
    let mut pad = another(&w, &hana, "pad", None, &[]);
    relist(&w, &mut hana);
    assert!(pad.sync().is_some(), "it waits for the key");
    assert!(pad.screen(&room).is_empty());
    hana.sync();
    assert!(pad.sync().is_none());
    assert_eq!(pad.screen(&direct), hana.screen(&direct));
    assert_eq!(pad.screen(&room), hana.screen(&room));
    assert_eq!(pad.room(&room)["ask"], json!([]), "gran is no surprise");
    assert_eq!((pad.room(&room)["plans"].as_array().unwrap().len(), pad.room(&room)["title"].clone()), (1, json!("旅行")));
    assert_eq!(pad.talk().device.people(&room).unwrap(), hana.talk().device.people(&room).unwrap());
    // From here on both go on by themselves, and nothing goes round in circles.
    pad.write(&direct, "2", "from the pad").unwrap();
    taro.write(&direct, "3", "three").unwrap();
    for _ in 0..3 { hana.sync(); pad.sync(); }
    let n = chunks(&w);
    for _ in 0..3 { hana.sync(); pad.sync(); }
    assert_eq!(chunks(&w), n);
    assert_eq!(pad.screen(&direct), ["[people]", "MARKER-hi", "from the pad", "three"]);
    assert_eq!(pad.screen(&direct), hana.screen(&direct));
    for file in std::fs::read_dir(w.dir.path()).unwrap().map(|f| f.unwrap().path()).filter(|f| f.file_name().unwrap().to_str().unwrap().starts_with("server.db")) {
        assert!(!std::fs::read(file).unwrap().windows(6).any(|x| x == b"MARKER"));
    }
    assert_ne!(hanas, taro.a.id);
}

#[test]
fn the_code_brings_everything_back_and_friends_say_the_rest_again() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut taro, &mut gran, "gran");
    let room = new_id();
    hana.sync();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    hana.write(&direct, "1", "before").unwrap();
    hana.sync(); // The code's box and everything are at the server.
    let code = hana.a.recovery.clone();
    hana.stop(); // The phone breaks.
    for n in 0..10 {
        taro.write(&direct, &format!("m{n}"), &format!("while {n}")).unwrap();
        taro.write(&room, &format!("r{n}"), &format!("MARK {n}")).unwrap();
    }
    // Someone who comes later must not learn from it what was said before.
    taro.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    gran.sync();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    let old = hex::decode(&s(&ask(json!({ "op": "sign_in", "device": hana.a.secret, "ticket": "x" }))["public"])).unwrap();
    for r in [&direct, &room] {
        // Someone she does not know came meanwhile. Her own old phone is no surprise.
        let who = new.room(r)["ask"].clone();
        assert_eq!(who, if r == &room { json!([gran.a.id]) } else { json!([]) });
        if r == &room {
            new.talk().decide(r, &[gran.a.id.clone()], true).unwrap();
            new.sync();
        }
        assert!(!new.talk().device.members(r).unwrap().iter().any(|(_, d)| *d == old), "nothing is sent while it is there");
    }
    assert_eq!(new.screen(&direct), ["[people]", "before", "[gap]"]);
    let hole = |a: &mut App, r: &str| a.vault().page(r, 100).unwrap().0.into_iter().find(|m| m["kind"] == "gap").map(|m| m["hole"].clone());
    let wait = hole(&mut new, &direct).unwrap();
    assert_eq!((&wait["waits"], &wait["from"], &wait["lost"]), (&json!(10), &json!([taro.a.id]), &json!(0)));
    gran.sync();
    taro.sync(); // Taro opens the app.
    gran.sync();
    new.sync();
    let all: Vec<String> = ["[people]".to_string(), "before".into()].into_iter().chain((0..10).map(|n| format!("while {n}"))).collect();
    assert_eq!(new.screen(&direct), all);
    assert_eq!(new.screen(&room).iter().filter(|t| t.starts_with("MARK")).count(), 10);
    assert_eq!(hole(&mut new, &room), None);
    assert!(new.vault().page(&direct, 100).unwrap().0[4]["again"] == true);
    // Gran's phone has the answer, but cannot open it.
    gran.stop();
    let db = rusqlite::Connection::open(&gran.file).unwrap();
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\"", hex::encode(&KEY))).unwrap();
    let (answers, marks): (i64, i64) = db.query_row("SELECT COUNT(*) FILTER (WHERE kind = 'again'), COUNT(*) FILTER (WHERE instr(text, 'MARK')) FROM opened", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!((answers > 0, marks), (true, 0));
    // The next device gets it from the history, and asks nobody.
    new.sync();
    let mut pad = another(&w, &new, "pad", None, &[]);
    relist(&w, &mut new);
    pad.sync();
    new.sync();
    pad.sync();
    assert_eq!(pad.screen(&direct), all);
    assert_eq!(pad.screen(&room), new.screen(&room));
}

#[test]
fn what_nobody_can_say_again_is_said_to_be_lost() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "before").unwrap();
    hana.sync();
    let code = hana.a.recovery.clone();
    taro.sync();
    // The phone breaks right after sending, before the history has it.
    hana.write(&direct, "2", "my own").unwrap();
    hana.stop();
    taro.write(&direct, "3", "his").unwrap();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    assert_eq!(new.room(&direct)["ask"], json!([]));
    taro.sync();
    new.sync();
    let page = new.vault().page(&direct, 100).unwrap().0;
    let gap: Vec<_> = page.iter().filter(|m| m["kind"] == "gap").collect();
    assert_eq!((gap.len(), &gap[0]["hole"]["waits"], &gap[0]["hole"]["lost"]), (1, &json!(0), &json!(1)), "{page:?}");
    assert!(page.iter().any(|m| m["body"] == "his"));
}

#[test]
fn a_removed_phone_learns_nothing_more_and_a_deleted_chat_stays_deleted() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    hana.write(&room, "s", "secret plan").unwrap();
    hana.sync();
    let mut pad = another(&w, &hana, "pad", None, &[]);
    relist(&w, &mut hana);
    pad.sync(); // Says where to send the key.
    hana.sync();
    pad.sync();
    assert!(pad.screen(&room).contains(&"secret plan".into()));
    // Hana leaves the group and removes the chat on her phone.
    hana.talk().leave(&room).unwrap();
    hana.talk().forget(&room).unwrap();
    hana.sync();
    for _ in 0..2 { pad.sync(); hana.sync(); }
    assert_eq!((hana.screen(&room), pad.screen(&room)), (vec![], vec![]));

    // The pad is lost. Its key opens nothing that is written from now on.
    let before = w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null);
    let keys = w.ok(&hana.a.http.token, "GET", "/v1/keys", Value::Null);
    let public = ask(json!({ "op": "sign_in", "device": pad.a.secret, "ticket": "x" }))["public"].clone();
    let without = ask(json!({ "op": "change", "account": hana.a.id, "list": keys["list"], "device": hana.a.secret, "add": [], "remove": [public] }));
    w.ok(&hana.a.http.token, "PUT", "/v1/keys/list", json!({ "list": without["list"] }));
    relist(&w, &mut hana);
    hana.sync();
    let after = w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null);
    assert_ne!(before["log"], after["log"]);
    assert_eq!(after["have"].as_array().unwrap().len(), 2, "the phone and the code");
    assert_eq!(hana.screen(&direct), ["[people]", "one"]);
}

#[test]
fn a_server_that_goes_back_or_makes_things_up_is_noticed() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let before = w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null);
    hana.write(&direct, "2", "two").unwrap();
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
    let n = chunks(&w);
    for (what, value) in [("n", before["n"].clone()), ("log", json!("ab".repeat(16))), ("log", Value::Null), ("gen", json!(0))] {
        let before = before.clone();
        twist(&hana, move |m, p, _| (m == "GET" && p.starts_with("/v1/history?")).then(|| {
            let mut v = before.clone();
            v[what] = value.clone();
            (200, v)
        }));
        hana.sync();
        assert_eq!(hana.talk().history, vault::history::State::Wrong, "{what}");
        untwist(&hana);
    }
    assert_eq!(chunks(&w), n, "nothing was handed out");
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
    // A key that the server made up is not taken.
    let mut pad = another(&w, &hana, "pad", None, &[]);
    relist(&w, &mut hana);
    hana.sync();
    let mine = keys_of(&hana);
    twist(&pad, move |m, p, _| (m == "GET" && p.starts_with("/v1/history?")).then(|| {
        let (key, about) = (Key::generate().unwrap(), mine.clone());
        let parcel = key.send("nobody", &key.mailbox("nobody").unwrap(), &about, &[1; 32]).unwrap();
        (200, json!({ "log": "ab".repeat(16), "gen": 1, "n": 1, "boxes": [], "code": null, "have": [], "parcel": serde_json::to_string(&parcel).unwrap() }))
    }));
    pad.sync();
    assert_eq!(pad.talk().history, vault::history::State::Wrong);
}

fn keys_of(a: &App) -> String {
    json!({ "log": "ab".repeat(16), "gen_": 1, "version": 1, "mark": hex::encode(&a.a.list.mark(1).unwrap()), "code_n": 1 }).to_string()
}

// ---- found in the review of the history ----

/// Looks into the app's file, or changes it, as nothing in the app does.
fn sql<T: rusqlite::types::FromSql>(app: &App, query: &str) -> Option<T> {
    use rusqlite::OptionalExtension;
    let db = rusqlite::Connection::open(&app.file).unwrap();
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\"", hex::encode(&KEY))).unwrap();
    db.query_row(query, [], |r| r.get(0)).optional().unwrap()
}

/// A second device that has the whole history.
fn pad_of(w: &Server, hana: &mut App) -> App {
    let mut pad = another(w, hana, "pad", None, &[]);
    relist(w, hana);
    pad.sync();
    hana.sync();
    assert!(pad.sync().is_none());
    pad
}

fn throw_out(w: &Server, by: &mut App, who: &App) {
    let list = w.ok(&by.a.http.token, "GET", "/v1/keys", Value::Null)["list"].clone();
    let public = ask(json!({ "op": "sign_in", "device": who.a.secret, "ticket": "x" }))["public"].clone();
    let new = ask(json!({ "op": "change", "account": by.a.id, "list": list, "device": by.a.secret, "remove": [public] }));
    w.ok(&by.a.http.token, "PUT", "/v1/keys/list", json!({ "list": new["list"] }));
    relist(w, by);
}

#[test]
fn what_another_device_wrote_down_first_does_not_get_in_the_way() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    let mut pad = pad_of(&w, &mut hana);
    // The answer to the phone is lost, and the pad logs the message before the phone looks again.
    lose_answers(&hana, &w, false);
    assert!(hana.write(&room, "lost", "届いた？").is_err());
    untwist(&hana);
    pad.sync();
    for _ in 0..2 { assert!(hana.sync().is_none()); }
    assert!(hana.vault().outgoing().unwrap().is_empty());
    hana.write(&room, "next", "まだ動く").unwrap();
    // Nothing is reported missing that the pad has read and logged first.
    taro.sync();
    for n in 0..5 { taro.write(&room, &format!("t{n}"), &format!("{n}")).unwrap(); }
    pad.sync();
    hana.sync();
    taro.write(&room, "t5", "5").unwrap();
    hana.sync();
    assert!(hana.vault().page(&room, 100).unwrap().0.iter().all(|m| m["missing"] == 0));
    assert_eq!(hana.screen(&room).last().unwrap(), "5");
    // Leaving on one is leaving on the other, and nobody is said to have done it.
    hana.talk().leave(&room).unwrap();
    hana.sync();
    taro.sync();
    for _ in 0..2 { pad.sync(); }
    assert_eq!((pad.room(&room)["left"].clone(), pad.screen(&room).last().unwrap().clone()), (json!(true), "[leave]".into()));
}

#[test]
fn a_device_that_does_not_know_does_not_say_that_it_is_lost() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "before").unwrap();
    taro.sync();
    hana.sync();
    let code = hana.a.recovery.clone();
    hana.stop();
    for n in 0..3 { taro.write(&direct, &format!("m{n}"), &format!("while {n}")).unwrap(); }
    // Taro's new tablet goes into the chat before anyone has given it the history.
    let mut tablet = another(&w, &taro, "tablet", None, &[]);
    tablet.sync();
    tablet.sync_at(start_time() + 200_000);
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    tablet.sync_at(start_time() + 200_000);
    new.sync();
    relist(&w, &mut taro);
    taro.sync();
    new.sync();
    assert_eq!(new.screen(&direct), ["[people]", "before", "while 0", "while 1", "while 2"]);
}

#[test]
fn a_group_that_was_left_survives_the_code_and_the_next_device() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    hana.write(&room, "1", "思い出").unwrap();
    hana.talk().leave(&room).unwrap();
    hana.sync();
    let code = hana.a.recovery.clone();
    hana.stop();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    for _ in 0..2 { new.sync(); }
    let pad = &mut pad_of(&w, &mut new);
    for p in [&mut new, pad] {
        assert_eq!(p.room(&room)["left"], true, "{}", p.file.display());
        assert!(p.screen(&room).contains(&"思い出".into()));
    }
}

#[test]
fn the_time_outside_a_group_is_no_loss() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    hana.write(&room, "1", "one").unwrap();
    hana.talk().leave(&room).unwrap();
    hana.talk().forget(&room).unwrap();
    hana.sync();
    taro.sync();
    for n in 0..3 { taro.write(&room, &format!("t{n}"), "without her").unwrap(); }
    taro.talk().change(&room, &[hana.a.id.clone()], &[]).unwrap();
    for _ in 0..2 { hana.sync(); taro.sync(); }
    let shown = hana.screen(&room);
    hana.stop();
    let state: String = sql(&hana, "SELECT (SELECT group_concat(lo || '-' || hi) FROM spans) || ' erased ' || (SELECT group_concat(upto) FROM erased) || ' ' || (SELECT group_concat(seq || kind) FROM opened)").unwrap();
    assert_eq!(shown, ["[added]"], "{state}");
}

/// Alice's phone breaks, someone comes, and only then does she return with the code.
#[test]
fn whoever_came_later_is_not_told_what_was_said_before() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut taro, &mut gran, "gran");
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    hana.write(&room, "1", "MARK").unwrap();
    hana.sync();
    let code = hana.a.recovery.clone();
    hana.stop();
    taro.sync();
    taro.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    gran.sync();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    new.talk().decide(&room, &[gran.a.id.clone()], true).unwrap();
    new.sync();
    let mut pad = pad_of(&w, &mut new);
    // Her app has been changed to ask for everything.
    let key = Key::from_bytes(&hex::decode(&gran.a.secret).unwrap()).unwrap();
    let ask = json!({ "lo": 1, "hi": 9, "to": key.mailbox(&gran.a.id).unwrap() }).to_string();
    gran.sync();
    gran.talk().device.send_as(&room, &new_id(), "ask_again", &ask).unwrap();
    for p in [&mut new, &mut pad] {
        p.sync();
        p.sync_at(start_time() + 700_000); // The pad gives the other one a while to tell it more.
        p.stop();
        assert_eq!(sql::<i64>(p, &format!("SELECT COUNT(*) FROM seen_again s JOIN opened o ON o.id = s.id WHERE o.kind = 'ask_again' AND o.sender = '{}'", gran.a.id)).unwrap(), 1, "it was dealt with");
    }
    gran.sync();
    gran.stop();
    let texts: String = sql(&gran, "SELECT json_group_array(json(text)) FROM opened WHERE kind = 'again' AND json_valid(text)").unwrap();
    let answers: Vec<Value> = serde_json::from_str(&texts).unwrap();
    // The others are for Hana's new phone.
    let said: Vec<String> = answers.iter().filter_map(|v| key.receive(&gran.a.id, &serde_json::from_value(v["parcel"].clone()).unwrap()).ok()).map(|d| String::from_utf8(d.to_vec()).unwrap()).collect();
    assert!(said.len() >= 2, "both of her devices answered");
    assert!(said.iter().all(|t| !t.contains("MARK")), "{said:?}");
}

#[test]
fn a_gap_that_the_server_hushes_up_stays_visible() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "before").unwrap();
    hana.sync();
    taro.sync();
    let code = hana.a.recovery.clone();
    hana.stop();
    for n in 0..3 { taro.write(&direct, &format!("m{n}"), "hidden").unwrap(); }
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    let real = w.http(&new.a.http.token);
    twist(&new, move |m, p, body| {
        use e2ee::remote::Wire;
        if m != "GET" || !p.contains("/envelopes?") { return None }
        let (status, mut v) = real.call(m, p, body.clone());
        // It says nothing about the second message.
        let list = v.as_array_mut()?;
        list.retain(|e| e["id"] != "m1");
        Some((status, v))
    });
    new.sync();
    taro.sync();
    new.sync();
    let page = new.vault().page(&direct, 100).unwrap().0;
    let gap = page.iter().find(|m| m["kind"] == "gap").expect("the line stays");
    assert_eq!(gap["hole"]["lost"], 1);
    assert_eq!(page.iter().filter(|m| m["body"] == "hidden").count(), 2);
}

#[test]
fn a_request_that_was_not_stored_goes_out_later() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "before").unwrap();
    hana.sync();
    taro.sync();
    let code = hana.a.recovery.clone();
    hana.stop();
    taro.write(&direct, "2", "while").unwrap();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    // The app is killed after noting that it asks: the request itself is nowhere.
    let http = w.http(&new.a.http.token);
    twist(&new, move |m, p, body| {
        use e2ee::remote::Wire;
        (m == "POST" && p.ends_with("/envelopes") && body.as_ref().is_some_and(|b| b["notify"] == false && b["info"].is_null())).then(|| { let _ = &http; let _: fn(&Http, &str, &str, Option<Value>) -> (u16, Value) = Wire::call; (0, Value::Null) })
    });
    let mine = serde_json::to_string(&new.a.list).unwrap();
    let (friends, partners) = (new.friends.clone(), new.direct.clone());
    let _ = new.talk().sync(&friends, &mine, &partners, start_time());
    untwist(&new);
    new.stop();
    let request: String = sql(&new, "SELECT request FROM asked WHERE request <> ''").expect("it meant to ask");
    let gone: Option<i64> = sql(&new, &format!("DELETE FROM outbox WHERE id = '{request}' RETURNING 1"));
    assert_eq!(gone, Some(1));
    new.start();
    new.sync();
    taro.sync();
    new.sync();
    assert!(new.screen(&direct).contains(&"while".into()));
}

#[test]
fn a_device_that_was_thrown_out_cannot_replace_the_history() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    // The thief writes a log of their own, with the key for nobody, just before the pad is taken off.
    let (log, before) = ("ab".repeat(16), w.ok(&pad.a.http.token, "GET", "/v1/history?to=x", Value::Null));
    w.ok(&pad.a.http.token, "POST", &format!("/v1/history/{log}"), json!({}));
    w.ok(&pad.a.http.token, "POST", &format!("/v1/history/{log}/switch"), json!({ "from": before["log"], "n": before["n"], "gen": before["gen"].as_i64().unwrap() + 1, "parcels": [] }));
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Waiting);
    pad.stop();
    throw_out(&w, &mut hana, &pad);
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
    let good = w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null);
    assert!(good["log"] != log.as_str() && good["n"].as_i64().unwrap() > 0);

    // Later the server helps the thief with a log signed as if the pad were still there.
    let (thief, id) = (Key::from_bytes(&hex::decode(&pad.a.secret).unwrap()).unwrap(), hana.a.id.clone());
    let mine = Key::from_bytes(&hex::decode(&hana.a.secret).unwrap()).unwrap();
    let version = hana.a.list.version() - 1;
    let about = json!({ "log": log, "gen_": 99, "version": version, "mark": hex::encode(&hana.a.list.mark(version).unwrap()), "code_n": 1 }).to_string();
    let parcel = serde_json::to_string(&thief.send(&id, &mine.mailbox(&id).unwrap(), &about, &[1; 32]).unwrap()).unwrap();
    twist(&hana, move |m, p, _| (m == "GET" && p.starts_with("/v1/history?")).then(|| (200, json!({ "log": log, "gen": 99, "n": 0, "boxes": [], "code": null, "have": [], "parcel": parcel }))));
    hana.sync();
    assert_ne!(hana.talk().history, vault::history::State::Ready);
    untwist(&hana);
    hana.sync();
    assert_eq!((hana.talk().history, hana.screen(&direct)), (vault::history::State::Ready, vec!["[people]".into(), "one".into()]));
}

#[test]
fn nothing_goes_into_the_box_of_an_old_code() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let old = w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null)["code"].clone();
    // A new code, as when a phone was lost. The server goes on showing the first box.
    let keys = w.ok(&hana.a.http.token, "GET", "/v1/keys", Value::Null);
    let new = ask(json!({ "op": "new_code", "account": hana.a.id, "list": keys["list"], "code": hana.a.recovery["code"], "sealed": keys["sealed"], "device": hana.a.secret, "n": keys["code_n"] }));
    w.ok(&hana.a.http.token, "PUT", "/v1/keys/sealed", json!({ "sealed": new["sealed"], "old": new["old"], "signature": new["signature"], "box": new["box"] }));
    let real = w.http(&hana.a.http.token);
    let shown = old.clone();
    twist(&hana, move |m, p, body| {
        use e2ee::remote::Wire;
        (m == "GET" && p.starts_with("/v1/history?")).then(|| {
            let (status, mut v) = real.call(m, p, body.clone());
            v["code"] = shown.clone();
            (status, v)
        })
    });
    let made: keys::CodeBox = serde_json::from_str(&s(&new["box"])).unwrap();
    let first: keys::CodeBox = serde_json::from_str(&s(&old)).unwrap();
    hana.talk().code = Some(made.clone());
    for _ in 0..2 { hana.sync(); }
    let have = |app: &App| w.ok(&app.a.http.token, "GET", "/v1/history?to=x", Value::Null);
    let now = have(&hana);
    assert!(!now["have"].as_array().unwrap().contains(&json!(hex::encode(&first.public))));
    untwist(&hana);
    hana.sync();
    let later = have(&hana);
    assert_eq!(later["log"], now["log"], "it was not written again and again");
    assert!(later["have"].as_array().unwrap().contains(&json!(hex::encode(&made.public))));
}

/// A thief who signs the stolen device out by itself gets no further than one who is thrown out.
#[test]
fn a_device_that_signed_itself_out_cannot_go_on_writing() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    let me = ask(json!({ "op": "sign_in", "device": pad.a.secret, "ticket": "x" }))["public"].clone();
    let list = w.ok(&pad.a.http.token, "GET", "/v1/keys", Value::Null)["list"].clone();
    let new = ask(json!({ "op": "change", "account": pad.a.id, "list": list, "device": pad.a.secret, "remove": [me] }));
    w.ok(&pad.a.http.token, "PUT", "/v1/keys/list", json!({ "list": new["list"] }));
    pad.stop();
    relist(&w, &mut hana);
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
    let (thief, id) = (Key::from_bytes(&hex::decode(&pad.a.secret).unwrap()).unwrap(), hana.a.id.clone());
    let mine = Key::from_bytes(&hex::decode(&hana.a.secret).unwrap()).unwrap();
    let (log, version) = ("ab".repeat(16), hana.a.list.version() - 1);
    let about = json!({ "log": log, "gen_": 99, "version": version, "mark": hex::encode(&hana.a.list.mark(version).unwrap()), "code_n": 1 }).to_string();
    let parcel = serde_json::to_string(&thief.send(&id, &mine.mailbox(&id).unwrap(), &about, &[1; 32]).unwrap()).unwrap();
    twist(&hana, move |m, p, _| (m == "GET" && p.starts_with("/v1/history?")).then(|| (200, json!({ "log": log, "gen": 99, "n": 0, "boxes": [], "code": null, "have": [], "parcel": parcel }))));
    hana.sync();
    assert_ne!(hana.talk().history, vault::history::State::Ready);
    untwist(&hana);
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
}

#[test]
fn a_device_that_cannot_judge_leaves_the_answer_to_another() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    hana.write(&room, "1", "MARK").unwrap();
    hana.sync();
    taro.sync();
    // Let in with the code, while her old phone stays in use.
    let code = hana.a.recovery.clone();
    let mut new = another(&w, &hana, "new", Some(&code), &[]);
    relist(&w, &mut hana);
    new.sync();
    if !asked(&mut new, &room).is_empty() { new.talk().decide(&room, &[taro.a.id.clone()], true).unwrap(); }
    new.sync();
    let key = Key::from_bytes(&hex::decode(&taro.a.secret).unwrap()).unwrap();
    let text = json!({ "lo": 1, "hi": 4, "to": key.mailbox(&taro.a.id).unwrap() }).to_string();
    taro.sync();
    taro.talk().device.send_as(&room, &new_id(), "ask_again", &text).unwrap();
    new.sync();
    hana.sync();
    hana.sync_at(start_time() + 700_000);
    taro.sync();
    taro.stop();
    let texts: String = sql(&taro, "SELECT json_group_array(json(text)) FROM opened WHERE kind = 'again' AND json_valid(text)").unwrap();
    let said: Vec<String> = serde_json::from_str::<Vec<Value>>(&texts).unwrap().iter().filter_map(|v| key.receive(&taro.a.id, &serde_json::from_value(v["parcel"].clone()).unwrap()).ok()).map(|d| String::from_utf8(d.to_vec()).unwrap()).collect();
    assert!(said.iter().any(|t| t.contains("MARK")), "{said:?} {texts}");
}

#[test]
fn coming_back_at_once_does_not_hide_later_gaps() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE spans(room, lo, hi); CREATE TABLE erased(room, upto); CREATE TABLE me(account); CREATE TABLE opened(room, seq, sender, kind, text);
        INSERT INTO me VALUES ('hana'); INSERT INTO spans VALUES ('r', 1, 50), ('r', 51, 80), ('r', 91, 95);
        INSERT INTO opened VALUES ('r', 50, 'taro', 'people', '{\"in\":[],\"out\":[\"hana\"]}');").unwrap();
    assert_eq!(vault::history::holes(&db, "r").unwrap(), [(81, 90)]);
    // While she was still out, nothing was missed.
    db.execute_batch("DELETE FROM spans; INSERT INTO spans VALUES ('r', 1, 50), ('r', 61, 95);").unwrap();
    assert_eq!(vault::history::holes(&db, "r").unwrap(), []);
}

#[test]
fn a_log_whose_acceptance_got_lost_is_still_its_own() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    pad.stop();
    throw_out(&w, &mut hana, &pad);
    let real = w.http(&hana.a.http.token);
    twist(&hana, move |m, p, body| {
        use e2ee::remote::Wire;
        (m == "POST" && p.ends_with("/switch")).then(|| { real.call(m, p, body.clone()); (502, Value::Null) })
    });
    hana.sync();
    untwist(&hana);
    hana.sync();
    assert_eq!(hana.talk().history, vault::history::State::Ready);
    hana.stop();
    assert_eq!(sql::<bool>(&hana, "SELECT trusted FROM history"), Some(true));
    // With the code it is another matter.
    let code = hana.a.recovery.clone();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    new.stop();
    assert_eq!(sql::<bool>(&new, "SELECT trusted FROM history"), Some(false));
}

#[test]
fn a_stolen_phone_cannot_block_the_way_back() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&direct, "1", "one").unwrap();
    hana.sync();
    let log = s(&w.ok(&hana.a.http.token, "GET", "/v1/history?to=x", Value::Null)["log"]);
    let (thief, id) = (Key::from_bytes(&hex::decode(&hana.a.secret).unwrap()).unwrap(), hana.a.id.clone());
    use e2ee::remote::Wire;
    let http = w.http(&hana.a.http.token);
    let mut refused = false;
    for _ in 0..70 {
        let nobody = Key::generate().unwrap().mailbox(&id).unwrap();
        let parcel = serde_json::to_string(&thief.send(&id, &nobody, &json!({ "log": log }).to_string(), &[1; 32]).unwrap()).unwrap();
        refused |= http.call("PUT", &format!("/v1/history/{log}/parcels"), Some(json!({ "parcels": [parcel] }))).0 == 400;
    }
    assert!(refused, "there is an end to it");
    let code = hana.a.recovery.clone();
    let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
    new.sync();
    assert!(new.screen(&direct).contains(&"one".to_string()));
}

// ---- the desk ----

/// Lets the app know which room the server names for the secretary, as the home screen does.
fn sit_down(w: &Server, app: &mut App) -> String {
    let home = w.ok(&app.a.http.token, "GET", "/v1/home", Value::Null);
    let desk = home["rooms"].as_array().unwrap().iter().find(|r| r["kind"] == "secretary").unwrap()["id"].as_str().unwrap().to_owned();
    app.talk().desk = Some(desk.clone());
    assert!(app.sync().is_none());
    desk
}

fn tasks(app: &mut App, room: &str) -> Vec<(String, String)> {
    app.room(room)["tasks"].as_array().unwrap().iter().map(|t| (t["id"].as_str().unwrap().into(), t["title"].as_str().unwrap().into())).collect()
}

#[test]
fn all_my_devices_share_what_i_ask_the_ai() {
    let w = Server::start();
    let mut a = App::new(&w, "aoi", "08000000001");
    let desk = sit_down(&w, &mut a);
    a.talk().check_desk(&desk).unwrap();
    a.write(&desk, "q1", "目印の頼み").unwrap();
    let say = |app: &mut App, id: &str, what: Value| app.talk().now_or_never(id, &desk, None, "answer", &what.to_string(), &[]).unwrap();
    say(&mut a, "r0", json!({ "to": "q1", "text": "どのトークですか", "wants_chat": true }));
    say(&mut a, "r1", json!({ "to": "q1", "text": "入れました", "tasks": [{ "title": "牛乳", "due_at": null }, { "title": "歯医者", "due_at": 5 }] }));
    // Asked twice, for example on two devices: the first one counts.
    say(&mut a, "r2", json!({ "to": "q1", "text": "もう一つの返事", "tasks": [{ "title": "二重", "due_at": null }] }));
    assert_eq!(tasks(&mut a, &desk), [("r1:1".into(), "歯医者".into()), ("r1:0".into(), "牛乳".into())]);
    let (page, _) = a.vault().page(&desk, 50).unwrap();
    assert_eq!(page.iter().filter_map(|m| m["answer"]["text"].as_str()).collect::<Vec<_>>(), ["どのトークですか", "入れました"]);
    assert_eq!(a.room(&desk)["unread"], 0);

    a.talk().now_or_never("t1", &desk, None, "task_done", &json!({ "task": "r1:0", "done": true }).to_string(), &[]).unwrap();
    assert_eq!(tasks(&mut a, &desk).len(), 1);
    a.talk().now_or_never("t2", &desk, None, "task_done", &json!({ "task": "r1:0", "done": false }).to_string(), &[]).unwrap();
    say(&mut a, "r3", json!({ "to": "q2", "text": "済みにしました", "done": ["r1:0"] }));
    assert_eq!(tasks(&mut a, &desk), [("r1:1".into(), "歯医者".into())]);
    let newest = |a: &mut App| a.vault().page(&desk, 1).unwrap().0[0]["answer"].clone();
    assert_eq!(newest(&mut a)["done"], json!([{ "id": "r1:0", "title": "牛乳", "due_at": null, "state": "done" }]));

    // What comes of a chat that others wrote in changes nothing until the person says so.
    let tick = |a: &mut App, id: &str, task: &str, done: bool| a.talk().now_or_never(id, &desk, None, "task_done", &json!({ "task": task, "done": done }).to_string(), &[]).unwrap();
    say(&mut a, "r5", json!({ "to": "q5", "text": "候補です", "done": ["r1:1"], "tasks": [{ "title": "振り込む", "due_at": 9 }], "used": { "room": "x", "count": 3 } }));
    assert_eq!(tasks(&mut a, &desk), [("r1:1".into(), "歯医者".into())]);
    assert_eq!((&newest(&mut a)["done"], &newest(&mut a)["tasks"][0]["state"]), (&json!([]), &json!("proposed")));
    say(&mut a, "r6", json!({ "to": "q6", "text": "済みに", "done": ["r5:0"] }));
    assert_eq!(newest(&mut a)["done"], json!([]), "nobody has taken it yet");
    tick(&mut a, "t3", "r5:0", false);
    assert_eq!(tasks(&mut a, &desk).len(), 2);
    tick(&mut a, "t4", "r5:0", true);
    assert_eq!(tasks(&mut a, &desk).len(), 1);
    // Nor does what follows from its own words about that chat.
    say(&mut a, "r7", json!({ "to": "q7", "text": "済みに", "done": ["r1:1"], "tasks": [{ "title": "返す", "due_at": null }], "heard": true }));
    assert_eq!(tasks(&mut a, &desk), [("r1:1".into(), "歯医者".into())]);
    assert_eq!((&newest(&mut a)["done"], &newest(&mut a)["tasks"][0]["state"]), (&json!([]), &json!("proposed")));

    // My other device finds all of it, adds to it, and is not asked about anything.
    let mut pad = pad_of(&w, &mut a);
    assert_eq!(sit_down(&w, &mut pad), desk);
    pad.talk().check_desk(&desk).unwrap();
    assert_eq!(tasks(&mut pad, &desk).len(), 1);
    pad.write(&desk, "q4", "パンも").unwrap();
    say(&mut pad, "r4", json!({ "to": "q4", "text": "入れました", "tasks": [{ "title": "パン", "due_at": null }] }));
    assert!(a.sync().is_none());
    assert_eq!(tasks(&mut a, &desk).iter().map(|t| &*t.1).collect::<Vec<_>>(), ["歯医者", "パン"]);
    a.talk().check_desk(&desk).unwrap();

    // Nothing that nobody could show goes out.
    for bad in [json!({ "to": "q3", "text": "" }), json!({ "to": "q3", "text": "x", "tasks": [{ "title": "", "due_at": null }] })] {
        assert!(a.talk().now_or_never("x", &desk, None, "answer", &bad.to_string(), &[]).is_err());
    }
}

#[test]
fn nobody_else_gets_near_the_desk() {
    let w = Server::start();
    let (mut a, mut b) = (App::new(&w, "aoi", "08000000001"), App::new(&w, "haru", "08000000002"));
    let direct = befriend(&w, &mut a, &mut b, "haru");
    let desk = sit_down(&w, &mut a);
    let friend = b.a.id.clone();
    assert!(a.talk().change(&desk, &[friend.clone()], &[]).is_err());
    assert!(a.talk().leave(&desk).is_err());
    assert!(a.talk().send("n", &desk, None, "title", "旅行").is_err());
    a.talk().check_desk(&desk).unwrap();
    // The server names another room: a chat with somebody, a group, or one that they have left.
    assert!(a.talk().check_desk(&direct).is_err());
    let group = "0123456789abcdef0123456789abcdef";
    a.talk().create(group, "旅行", &[friend.clone()]).unwrap();
    assert!(a.talk().check_desk(group).is_err());
    a.talk().change(group, &[], &[friend]).unwrap();
    assert!(a.talk().check_desk(group).is_err());
    // What somebody else says is an answer is not one.
    b.talk().now_or_never("r1", &direct, Some(&a.a.id), "answer", &json!({ "to": "q", "text": "x", "tasks": [{ "title": "振り込む", "due_at": null }] }).to_string(), &[]).unwrap();
    assert!(a.sync().is_none());
    assert_eq!(tasks(&mut a, &direct), []);
    assert!(a.vault().page(&direct, 50).unwrap().0.iter().all(|m| m["kind"] != "answer"));
}

#[test]
fn the_desk_opens_after_a_loss_without_any_history() {
    let w = Server::start();
    let mut old = App::new(&w, "aoi", "08000000001");
    let desk = sit_down(&w, &mut old);
    old.write(&desk, "q0", "前の頼み").unwrap();
    let code = old.a.recovery.clone();
    old.stop();
    let mut new = another(&w, &old, "new", Some(&code), &[&old]);
    // The code brought back the account, but nobody ever put the key of the history behind it.
    let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
    db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
    db.execute("DELETE FROM history_parcels", []).unwrap();
    new.talk().desk = Some(desk.clone());
    new.sync();
    new.sync_at(start_time() + 200_000);
    // Only my own lost phone was in there, and only I can say that this is right.
    let room = new.room(&desk);
    assert_eq!((&room["ask"], &room["own"], &room["inside"]), (&json!([new.a.id.clone()]), &json!(true), &json!(false)));
    let me = new.a.id.clone();
    new.talk().decide(&desk, &[me], true).unwrap();
    new.sync_at(start_time() + 200_001);
    new.talk().check_desk(&desk).unwrap();
    new.write(&desk, "q1", "牛乳").unwrap();
}

// ---- notifications ----

fn glance_with(app: &App, known: &[String], room: &str, n: i64) -> vault::Result<Value> {
    vault::talk::glance(&app.file, &KEY, known, app.a.http.clone(), room, n, Duration::from_secs(20))
}

fn glance(app: &App, room: &str, n: i64) -> vault::Result<Value> {
    glance_with(app, &[app.stamp.to_string()], room, n)
}

/// The newest place in a room, as the server would name it.
fn newest(app: &App, room: &str) -> i64 {
    use e2ee::remote::Wire;
    app.a.http.call("GET", "/v1/mls/look", None).1["rooms"][room]["n"].as_i64().unwrap()
}

/// Everything in the file that belongs to the app alone.
fn marks(app: &App) -> Vec<String> {
    ["json_array(stamp, anew, home) FROM state", "json_group_array(json_array(id, body, held)) FROM outgoing", "json_group_array(json_array(room, text)) FROM drafts",
     "json_group_array(json_array(account, device)) FROM me", "json_group_array(people) FROM pins", "json_group_array(json_array(room, who)) FROM invitations",
     "json_group_array(item) FROM logged", "json_group_array(id) FROM outbox"]
        .iter().map(|q| sql::<String>(app, &format!("SELECT {q}")).unwrap()).collect()
}

#[test]
fn a_notification_shows_one_message_and_only_asks() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let direct = befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut gran, &mut taro, "taro");
    let group = new_id();
    hana.write(&direct, "1", "おはよう").unwrap();
    hana.talk().create(&group, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    taro.vault().draft(&direct, "書きかけ").unwrap();
    taro.vault().keep_home("the last screen").unwrap();

    // While the app is closed. An invitation is waiting too, and packages have run low.
    taro.stop();
    let packages = |w: &Server| {
        let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        (db.query_row("SELECT COUNT(*) FROM packages WHERE user_id = ?", [&taro.a.id], |r| r.get::<_, i64>(0)).unwrap(), db.query_row("SELECT COUNT(*) FROM welcomes", [], |r| r.get::<_, i64>(0)).unwrap())
    };
    let other = new_id();
    gran.talk().create(&other, "別の旅行", &[taro.a.id.clone()]).unwrap();
    let (before, waiting) = (marks(&taro), packages(&w));
    hana.write(&direct, "2", "駅に着いたよ").unwrap();
    let n = newest(&hana, &direct);
    let asked = Arc::new(Mutex::new(vec![]));
    let log = asked.clone();
    twist(&taro, move |m, p, _| { log.lock().unwrap().push(format!("{m} {p}")); None });
    let v = glance(&taro, &direct, n).unwrap();
    assert_eq!((v["message"]["body"].as_str(), v["message"]["sender_id"].as_str(), v["home"].as_str()), (Some("駅に着いたよ"), Some(&*hana.a.id), Some("the last screen")));
    // Shown again, it is read from the file.
    let so_far = asked.lock().unwrap().len();
    assert_eq!(glance(&taro, &direct, n).unwrap()["message"]["body"], "駅に着いたよ");
    assert_eq!(asked.lock().unwrap().len(), so_far);

    hana.talk().send("p", &group, None, "poll", &json!({ "title": "いつ？", "options": ["土", "日"] }).to_string()).unwrap();
    let v = glance(&taro, &group, newest(&hana, &group)).unwrap();
    assert_eq!((v["title"].as_str(), v["message"]["kind"].as_str(), v["message"]["card"]["title"].as_str()), (Some("旅行"), Some("poll"), Some("いつ？")));
    hana.talk().send("v", &group, None, "vote", &json!({ "card": "p", "choice": 0 }).to_string()).unwrap();
    assert_eq!(glance(&taro, &group, newest(&hana, &group)).unwrap()["message"], Value::Null, "a vote says nothing");
    // A room that this device has yet to enter.
    assert!(matches!(glance(&taro, &other, 1), Ok(v) if v["message"].is_null()));
    assert!(asked.lock().unwrap().iter().all(|a| a.starts_with("GET ")), "{:?}", asked.lock().unwrap());
    assert_eq!((marks(&taro), packages(&w)), (before, waiting));

    // The app then finds everything in place, and does what was left.
    untwist(&taro);
    taro.start();
    assert!(taro.sync().is_none());
    assert_eq!(taro.screen(&direct).last().unwrap(), "駅に着いたよ");
    assert_eq!(asked_and_missing(&mut taro, &direct), 0);
    taro.write(&direct, "3", "今行く").unwrap();
    // My own words are no news.
    assert_eq!(glance(&taro, &direct, newest(&hana, &direct)).unwrap()["message"], Value::Null);
}

fn asked_and_missing(app: &mut App, room: &str) -> i64 {
    app.vault().page(room, 1000).unwrap().0.iter().map(|m| m["missing"].as_i64().unwrap()).sum()
}

#[test]
fn what_the_server_counts_as_unread_is_what_rings() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    hana.talk().send("p", &room, None, "poll", &json!({ "title": "いつ？", "options": ["土", "日"] }).to_string()).unwrap();
    hana.talk().send("q", &room, None, "plan", &json!({ "title": "映画", "at": start_time() + 1000 }).to_string()).unwrap();
    for i in 0..10 {
        hana.talk().send(&format!("v{i}"), &room, None, "vote", &json!({ "card": "p", "choice": i % 2 }).to_string()).unwrap();
    }
    hana.talk().send("c", &room, None, "card_cancel", &json!({ "card": "q" }).to_string()).unwrap();
    taro.sync();
    let home = w.ok(&taro.a.http.token, "GET", "/v1/home", Value::Null);
    let there = home["rooms"].as_array().unwrap().iter().find(|r| r["id"] == room.as_str()).unwrap()["unread"].as_i64();
    assert_eq!((there, taro.room(&room)["unread"].as_i64()), (Some(3), Some(3)));
}

#[test]
fn a_notification_never_uses_an_old_copy_or_unknown_keys() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "one").unwrap();
    taro.sync();
    taro.stop();
    let copy = w.dir.path().join("copy");
    std::fs::copy(&taro.file, &copy).unwrap();
    hana.write(&room, "2", "two").unwrap();
    let n = newest(&hana, &room);
    let old = |r: vault::Result<Value>| assert!(matches!(r, Err(Error::Old)), "{r:?}");

    // The mark changes while the app opens the file: it is enough to know one of them.
    let known = [taro.stamp.to_string(), (taro.stamp + 1).to_string()];
    old(glance_with(&taro, &["another".into()], &room, n));
    taro.start();
    taro.stop();
    old(glance_with(&taro, &known[..1], &room, n));
    assert_eq!(glance_with(&taro, &known, &room, n).unwrap()["message"]["body"], "two");

    // An old copy, first untouched and then opened by an app that was killed before it could go on.
    std::fs::copy(&copy, &taro.file).unwrap();
    old(glance(&taro, &room, n));
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&taro.file).unwrap());
    let next = taro.stamp + 1;
    assert_eq!(Vault::open(&taro.file, &KEY, &[taro.stamp.to_string()], &next.to_string()).unwrap().1, Found::Restored);
    taro.stamp = next;
    old(glance(&taro, &room, n));
    taro.start();
    taro.sync();
    // What was only on the lost copy is said again by her.
    hana.sync();
    taro.sync();
    assert!(taro.screen(&room).contains(&"two".into()));
    taro.stop();

    // Not saying by which keys people are known is not the same as knowing nobody.
    assert!(glance(&taro, &room, n).is_ok());
    sql::<i64>(&taro, "DELETE FROM pins RETURNING 1").unwrap();
    old(glance(&taro, &room, n));
    // And no file is made where there is none.
    let gone = App { file: w.dir.path().join("nothing"), a: w.sign_up("jiro", "09000000004"), names: HashMap::new(), cheated: false, unlisted: false, stamp: 1, vault: None, talk: None, friends: vec![], direct: HashMap::new() };
    assert!(glance(&gone, &room, n).is_err() && !gone.file.exists());
}

#[test]
fn a_notification_says_nothing_about_a_chat_that_was_refused() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    // The goodbye does not get through.
    twist(&taro, |m, _, _| (m == "POST").then_some((0, Value::Null)));
    let _ = taro.talk().leave(&room);
    taro.talk().device.set_declined(&room, true).unwrap();
    hana.write(&room, "1", "聞こえる？").unwrap();
    assert_eq!(glance(&taro, &room, newest(&hana, &room)).unwrap()["message"], Value::Null);
}

#[test]
fn a_notification_judges_people_like_the_app() {
    let w = Server::start();
    let (mut hana, mut taro, gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    let mut gran = gran;
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = new_id();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    // Taro has met her, and the server now shows somebody with another key.
    taro.talk().device.pins = [(gran.a.id.clone(), vec![9; 32])].into();
    taro.sync();
    taro.stop();
    hana.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    hana.write(&room, "1", "三人だね").unwrap();
    let r = glance(&taro, &room, newest(&hana, &room));
    assert!(!matches!(&r, Ok(v) if !v["message"].is_null()), "{r:?}");
    let stored: Option<String> = sql(&taro, &format!("SELECT list FROM lists WHERE account = '{}'", gran.a.id));
    assert_eq!(stored, None);
}

/// Runs only as the child of the next test: the extension, again and again.
#[test]
#[ignore]
fn glancing_child() {
    let v = |n: &str| std::env::var(n).unwrap();
    let client = reqwest::blocking::Client::new();
    let http = Http { base: v("BASE"), token: v("TOKEN"), client, seen: Arc::default(), twist: Arc::default() };
    for n in 1.. {
        // Each time the newest there is.
        use e2ee::remote::Wire;
        let to = http.call("GET", "/v1/mls/look", None).1["rooms"][v("ROOM")]["n"].as_i64().unwrap_or(1);
        match vault::talk::glance(Path::new(&v("FILE")), &KEY, &[v("STAMP")], http.clone(), &v("ROOM"), to, Duration::from_secs(20)) {
            Ok(_) => println!("read {n}"),
            Err(e) => println!("failed {e}"),
        }
    }
}

#[test]
fn the_app_and_notifications_share_a_file_and_either_may_be_killed() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "0", "はじめ").unwrap();
    taro.sync();
    let (mut sent, mut read) = (1, 0);
    for round in 0..12u64 {
        let mut children: Vec<_> = (0..2).map(|_| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "glancing_child", "--nocapture"])
                .env("BASE", &w.base).env("TOKEN", &taro.a.http.token).env("ROOM", &room).env("FILE", &taro.file).env("STAMP", taro.stamp.to_string())
                .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap()
        }).collect();
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(500 + round * 37) {
            hana.write(&room, &format!("h{sent}"), "ねえ").unwrap();
            taro.write(&room, &format!("t{sent}"), "なに").unwrap();
            assert!(taro.sync().is_none());
            sent += 1;
        }
        for c in &mut children {
            c.kill().unwrap();
        }
        for c in children {
            let said = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
            assert!(!said.contains("failed"), "{said}");
            read += said.matches("read").count();
        }
        // The app is closed at any moment as well.
        taro.start();
    }
    hana.sync();
    assert!(taro.sync().is_none());
    assert!(read > 20, "only {read}");
    for p in [&mut hana, &mut taro] {
        let said: Vec<String> = p.screen(&room).into_iter().filter(|t| t == "ねえ" || t == "なに").collect();
        assert_eq!((said.len(), asked_and_missing(p, &room)), (2 * (sent - 1), 0));
    }
    assert_eq!(sql::<i64>(&taro, "SELECT COUNT(*) FROM refused"), Some(0));
    assert!(taro.vault().outgoing().unwrap().is_empty());
}

/// The key of "gran" that this device tells the app, and which comparison it comes from.
fn told(a: &mut App) -> (u8, i64) {
    let k = &a.talk().vault_keys()["gran"];
    (hex::decode(k["person"].as_str().unwrap()).unwrap()[0], k["count"].as_i64().unwrap())
}

/// The app knows gran by this key. `count`: which comparison by the person it comes from, if any.
fn knows(a: &mut App, key: u8, count: i64) {
    a.talk().device.pins = [("gran".to_owned(), vec![key; 32])].into();
    a.talk().sure = [("gran".to_owned(), count)].into_iter().filter(|(_, n)| *n > 0).collect();
}

/// Whoever compared a key in person knows better than the device that met it first.
#[test]
fn a_compared_key_replaces_one_that_was_only_seen() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    knows(&mut hana, 7, 0);
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    pad.sync();
    assert_eq!(told(&mut pad), (7, 0));
    // Another key that was only seen changes nothing.
    knows(&mut pad, 6, 0);
    pad.sync();
    hana.sync();
    pad.sync();
    assert_eq!(told(&mut pad), (7, 0));
    knows(&mut hana, 8, 1);
    hana.sync();
    pad.sync();
    assert_eq!(told(&mut pad), (8, 1));
}

/// Also when it goes back to a key from before. Two devices that disagree do not go on writing.
#[test]
fn the_last_comparison_of_a_key_counts() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    for (key, count) in [(1, 1), (2, 2), (1, 3)] {
        let (a, b) = if count == 2 { (&mut pad, &mut hana) } else { (&mut hana, &mut pad) };
        knows(a, key, count);
        a.sync();
        b.sync();
        assert_eq!((told(a), told(b)), ((key, count), (key, count)));
    }
    // The same number on both: whoever comes later finds the other one, and the app asks the person.
    knows(&mut pad, 5, 3);
    let mut size = None;
    for _ in 0..3 {
        pad.sync();
        hana.sync();
        assert_eq!((told(&mut pad), told(&mut hana)), ((1, 3), (1, 3)));
        let now = sql::<i64>(&hana, "SELECT n FROM history");
        assert!(size.is_none_or(|before| before == now), "nothing more is written");
        size = Some(now);
    }
}

/// Whoever writes the log anew may be the one who was wrong before.
#[test]
fn a_new_log_keeps_the_last_comparison() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    knows(&mut hana, 2, 1);
    hana.sync();
    knows(&mut pad, 1, 2);
    pad.sync();
    hana.sync();
    let mine = serde_json::to_string(&hana.a.list).unwrap();
    hana.talk().begin_history_anew(&mine).unwrap();
    let mut third = another(&w, &mut hana, "third", None, &[]);
    relist(&w, &mut hana);
    third.sync();
    hana.sync();
    third.sync();
    assert_eq!((told(&mut hana), told(&mut third)), ((1, 2), (1, 2)));
}

/// A stolen device cannot write a number that the person can never go beyond.
#[test]
fn no_comparison_is_the_last_word() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    hana.sync();
    let mut pad = pad_of(&w, &mut hana);
    knows(&mut hana, 9, i64::MAX);
    hana.sync();
    pad.sync();
    assert!(pad.talk().vault_keys()["gran"].is_null());
    for n in 1..=3 {
        knows(&mut hana, 9, n * 1_000_000);
        hana.sync();
        pad.sync();
        assert_eq!(told(&mut pad), (9, n * 1_000_000));
    }
    let mine = serde_json::to_string(&hana.a.list).unwrap();
    hana.talk().begin_history_anew(&mine).unwrap();
    let mut third = another(&w, &mut hana, "third", None, &[]);
    relist(&w, &mut hana);
    third.sync();
    hana.sync();
    third.sync();
    assert_eq!(told(&mut third), (9, 3_000_000));
    knows(&mut third, 1, 3_000_001);
    third.sync();
    hana.sync();
    assert_eq!(told(&mut hana), (1, 3_000_001));
}

// ---- the public record of keys ----

fn db(w: &Server) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(w.dir.path().join("server.db")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db
}

/// What a dishonest server can do: write any list into its record, properly.
fn record(w: &Server, list: &DeviceList) {
    use keys::ledger::*;
    let mut db = db(w);
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).unwrap();
    let digest = |b: Vec<u8>| Digest(b.try_into().unwrap());
    let (n, map): (i64, Vec<u8>) = tx.query_row("SELECT n, map FROM ledger_states ORDER BY n DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let (leaf, mut walk, mut at) = (Leaf::of(list).unwrap(), Walk::default(), Some(digest(map)));
    while let Some(d) = at {
        let (a, version, b): (Vec<u8>, Option<i64>, Vec<u8>) = tx.query_row("SELECT a, version, b FROM ledger_nodes WHERE digest = ?", [d.0.to_vec()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        let (a, b) = (digest(a), digest(b));
        at = walk.next(&leaf.place, version.map_or(Node::Fork(a, b), |v| Node::Leaf(Leaf { place: a, version: v as u64, mark: b })));
    }
    let mut top = Digest::default();
    for node in walk.put(leaf) {
        top = node.digest();
        let (a, version, b) = match node {
            Node::Fork(l, r) => (l, None, r),
            Node::Leaf(l) => (l.place, Some(l.version as i64), l.mark),
        };
        tx.execute("INSERT OR IGNORE INTO ledger_nodes VALUES (?, ?, ?, ?)", rusqlite::params![top.0.to_vec(), a.0.to_vec(), version, b.0.to_vec()]).unwrap();
    }
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    tx.execute("INSERT INTO ledger_states VALUES (?, ?, ?)", rusqlite::params![n + 1, top.0.to_vec(), at]).unwrap();
    let (mut height, mut i, mut now) = (0, n, state(n as u64 + 1, &top, at));
    loop {
        tx.execute("INSERT INTO ledger_parts VALUES (?, ?, ?)", rusqlite::params![height, i, now.0.to_vec()]).unwrap();
        if i % 2 == 0 {
            break;
        }
        let left: Vec<u8> = tx.query_row("SELECT digest FROM ledger_parts WHERE height = ? AND i = ?", [height, i - 1], |r| r.get(0)).unwrap();
        now = pair(&digest(left), &now);
        (height, i) = (height + 1, i / 2);
    }
    tx.commit().unwrap();
}

/// What everybody is shown as this person's list.
fn show(w: &Server, list: &DeviceList) {
    db(w).execute("UPDATE lists SET list = ? WHERE user_id = ?", [&serde_json::to_string(list).unwrap(), &list.account]).unwrap();
}

fn false_list(account: &str) -> DeviceList {
    let (person, device) = (Key::generate().unwrap(), Key::generate().unwrap());
    DeviceList::new(account, person.public()).with(&person.pair, device.public(), false).unwrap()
}

#[test]
fn nothing_goes_to_a_false_key_that_is_not_in_the_record() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    (hana.cheated, taro.cheated) = (true, true);
    show(&w, &false_list(&hana.a.id));
    // Taro has never seen her key, so only the record can tell.
    assert!(taro.write(&room, "1", "MARK").is_err());
    let sent: i64 = db(&w).query_row("SELECT COUNT(*) FROM envelopes WHERE notify = 1", [], |r| r.get(0)).unwrap();
    assert_eq!(sent, 0);
    taro.sync();
    let state = taro.vault().ledger().unwrap();
    assert!(taro.faults().contains(&format!("person {}", hana.a.id)), "{state}");
    // Reading about it takes it off the screen, but not out of the way.
    let ids: Vec<i64> = state["faults"].as_array().unwrap().iter().map(|f| f["id"].as_i64().unwrap()).collect();
    taro.vault().ledger_read(&ids[1..]).unwrap();
    assert_eq!(taro.faults().len(), 1, "only what was on the screen counts as read");
    taro.vault().ledger_read(&ids).unwrap();
    assert!(taro.faults().is_empty() && taro.write(&room, "2", "MARK").is_err());
    // Neither does closing the app, nor the server going back to the truth: the false key is known by now.
    show(&w, &hana.a.list);
    taro.start();
    assert!(taro.write(&room, "3", "MARK").is_err());
}

#[test]
fn whoever_is_impersonated_in_the_record_finds_out_even_if_it_was_only_for_a_moment() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut hana, &mut taro, "taro");
    assert!(hana.sync().is_none() && hana.faults().is_empty());
    (hana.cheated, taro.cheated) = (true, true);
    let fake = false_list(&hana.a.id);
    show(&w, &fake);
    record(&w, &fake);
    // For Taro everything looks right.
    taro.sync();
    assert!(taro.faults().is_empty());
    // The truth is back before she looks again.
    show(&w, &hana.a.list);
    record(&w, &hana.a.list);
    hana.sync_at(start_time() + 11 * 60_000);
    taro.sync_at(start_time() + 7 * 3_600_000);
    // She sees it unless later changes have moved past it, and then he does.
    assert_eq!(taro.faults(), [format!("swap {}", hana.a.id)]);
    let hers = hana.faults();
    assert!(hers.iter().all(|f| *f == format!("own {}", hana.a.id)), "{hers:?}");
    // It stays, also after both have looked again.
    taro.start();
    taro.sync_at(start_time() + 14 * 3_600_000);
    assert_eq!(taro.faults(), [format!("swap {}", hana.a.id)]);
}

#[test]
fn a_false_key_that_stays_is_seen_by_its_owner() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    hana.cheated = true;
    record(&w, &false_list(&hana.a.id));
    // Not at every moment, but after ten minutes at the latest, and whenever the app starts.
    hana.sync_at(start_time() + 11 * 60_000);
    assert_eq!(hana.faults(), [format!("own {}", hana.a.id)]);
    hana.start();
    hana.sync_at(start_time() + 12 * 60_000);
    assert_eq!(hana.faults().len(), 1);
}

#[test]
fn two_records_give_themselves_away_as_soon_as_friends_write() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    taro.sync();
    taro.write(&room, "2", "おはよう").unwrap();
    assert!(hana.sync().is_none() && taro.sync().is_none());
    // From here on Taro is shown a record of his own, and in each of them something else happens.
    let other = w.fork();
    w.sign_up("one", "09000000003");
    other.sign_up("two", "09000000004");
    let (own, token) = (other.http(&taro.a.http.token), "/v1/ledger");
    twist(&taro, move |m, p, b| (p == token).then(|| own.call(m, p, b.take())));
    (hana.cheated, taro.cheated) = (true, true);
    let later = start_time() + 7 * 3_600_000;
    hana.sync_at(later);
    taro.sync_at(later);
    assert!(hana.faults().is_empty() && taro.faults().is_empty(), "each of them is in order by itself");
    hana.talk().send("3", &room, None, "", "見えてる？").unwrap();
    taro.sync_at(later);
    assert_eq!(taro.faults(), [format!("split {}", hana.a.id)]);
    taro.talk().send("4", &room, None, "", "うん").unwrap();
    hana.sync_at(later);
    assert_eq!(hana.faults(), [format!("split {}", taro.a.id)]);
}

#[test]
fn a_record_that_was_put_back_is_noticed_and_a_friend_cannot_make_trouble() {
    let w = Server::start();
    let mut hana = App::new(&w, "hana", "09000000001");
    let old = w.fork();
    let mut taro = App::new(&w, "taro", "09000000002");
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    taro.sync();
    // Nobody but the server can sign a state, so an invented one says nothing about it.
    let bad = keys::ledger::Head::sign(3, Default::default(), &Key::generate().unwrap()).unwrap();
    for (i, made_up) in ["{}".to_string(), "x".repeat(900), json!({ "n": 9, "log": "00".repeat(32), "key": hex::encode(&bad.key), "signature": "00" }).to_string()].into_iter().enumerate() {
        taro.talk().device.seen = Some(made_up.clone());
        let id = new_id();
        taro.talk().send(&id, &room, None, "", "ねえ").unwrap();
        // Not more than once a minute.
        assert!(hana.sync_at(start_time() + (i as i64 + 1) * 61_000).is_none());
        assert_eq!(sql::<i64>(&hana, "SELECT COUNT(*) FROM heard"), Some(0));
    }
    // Neither does one that is signed properly, but by somebody else.
    taro.talk().device.seen = Some(serde_json::to_string(&bad).unwrap());
    taro.talk().send(&new_id(), &room, None, "", "ねえ").unwrap();
    assert!(hana.sync().is_none() && hana.faults().is_empty());
    // An old copy of the server's data.
    let http = old.http(&hana.a.http.token);
    twist(&hana, move |m, p, b| (p == "/v1/ledger").then(|| http.call(m, p, b.take())));
    hana.cheated = true;
    hana.sync_at(start_time() + 7 * 3_600_000);
    assert_eq!(hana.faults(), [format!("split {}", hana.a.id)]);
}

#[test]
fn without_an_answer_only_new_friends_have_to_wait() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let mut gran = App::new(&w, "gran", "09000000003");
    let old = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&old, "1", "おはよう").unwrap();
    let new = befriend(&w, &mut hana, &mut gran, "gran");
    for answer in [(500, Value::Null), (200, json!({})), (404, Value::Null)] {
        twist(&hana, move |_, p, _| (p == "/v1/ledger").then(|| answer.clone()));
        hana.sync_at(start_time() + 7 * 3_600_000);
        assert!(matches!(hana.talk().send("2", &new, Some(&gran.a.id.clone()), "", "こんにちは"), Err(Error::Talk(Trouble::Server(..)))));
        assert!(hana.faults().is_empty());
        // The app shows for how long nobody could tell.
        assert_eq!(hana.vault().ledger().unwrap()["at"], start_time());
    }
    hana.talk().send("3", &old, None, "", "元気？").unwrap();
    untwist(&hana);
    hana.talk().send("2", &new, Some(&gran.a.id.clone()), "", "こんにちは").unwrap();
    gran.sync();
    assert_eq!(gran.screen(&new).last().unwrap(), "こんにちは");
}

/// Lets a request through, and changes the answer.
fn bend(app: &App, path: &'static str, f: impl Fn(&mut Value) + Send + Sync + 'static) {
    let http = app.a.http.clone();
    let own = Http { twist: Default::default(), ..http };
    twist(app, move |m, p, b| {
        (p == path).then(|| {
            let (code, mut v) = own.call(m, p, b.take());
            f(&mut v);
            (code, v)
        })
    });
}

#[test]
fn an_id_cannot_lead_to_an_account_that_the_server_made_up() {
    let w = Server::start();
    let (mut hana, mut taro, mut fake) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "fake", "09000000003"));
    // Asked for @hana, the server answers with an account of its own, whose key is in the record.
    let room = befriend(&w, &mut taro, &mut fake, "fake");
    taro.names.insert(fake.a.id.clone(), "hana".into());
    taro.cheated = true;
    taro.sync();
    assert!(matches!(taro.write(&room, "1", "MARK"), Err(Error::Talk(Trouble::Unproven(who))) if who == fake.a.id));
    let sent: i64 = db(&w).query_row("SELECT COUNT(*) FROM envelopes WHERE notify = 1", [], |r| r.get(0)).unwrap();
    assert_eq!(sent, 0);
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([fake.a.id]));
    // An ID that nobody can have is no way around it.
    taro.names.insert(fake.a.id.clone(), "~x".into());
    taro.sync();
    assert!(taro.write(&room, "2", "MARK").is_err());
    // The right one is.
    let real = befriend(&w, &mut taro, &mut hana, "hana");
    taro.sync();
    taro.write(&real, "3", "やあ").unwrap();
}

#[test]
fn nothing_is_sealed_for_somebody_who_came_in_unproven() {
    let w = Server::start();
    let (mut hana, mut taro, mut gran) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut gran, "gran");
    let room = "ab".repeat(16);
    hana.sync();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone()]).unwrap();
    taro.sync();
    taro.write(&room, "1", "行こう").unwrap();
    // Hana brings Gran in while Taro cannot ask the record.
    hana.sync();
    hana.talk().change(&room, &[gran.a.id.clone()], &[]).unwrap();
    twist(&taro, |_, p, _| (p == "/v1/ledger").then(|| (500, Value::Null)));
    let count = |w: &Server| db(w).query_row("SELECT COUNT(*) FROM envelopes WHERE notify = 1", [], |r| r.get::<_, i64>(0)).unwrap();
    let before = count(&w);
    assert!(matches!(taro.write(&room, "2", "MARK"), Err(Error::Talk(Trouble::Unproven(_) | Trouble::Server(..)))));
    taro.sync();
    assert_eq!(count(&w), before, "not by the way either");
    // It goes out by itself as soon as the answer is there.
    untwist(&taro);
    assert!(taro.sync().is_none());
    assert_eq!(count(&w), before + 1);
    gran.sync();
    // She is no friend of his, but he has written to her. The server cannot end the watch over her.
    assert_eq!(sql::<i64>(&taro, &format!("SELECT COUNT(*) FROM ledger_watched WHERE account = '{}'", gran.a.id)), Some(1));
    let gone = gran.a.id.clone();
    bend(&taro, "/v1/ledger", move |v| {
        if let Some(p) = v["people"].as_object_mut() {
            p.remove(&gone);
        }
    });
    taro.sync_at(start_time() + 8 * 24 * 3_600_000);
    assert!(taro.vault().ledger().unwrap()["late"].as_array().unwrap().contains(&json!(gran.a.id)));
}

#[test]
fn a_proof_does_not_last_for_ever() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "1", "おはよう").unwrap();
    let day = 24 * 3_600_000;
    let friend = taro.a.id.clone();
    // The server goes on answering, but no longer says anything about Taro.
    bend(&hana, "/v1/ledger", move |v| {
        if let Some(p) = v["people"].as_object_mut() {
            p.remove(&friend);
        }
    });
    hana.sync_at(start_time() + 6 * day);
    let state = hana.vault().ledger().unwrap();
    assert_eq!((&state["at"], &state["late"]), (&json!(start_time()), &json!([])));
    hana.talk().send("2", &room, None, "", "元気？").unwrap();
    hana.sync_at(start_time() + 8 * day);
    assert_eq!(hana.vault().ledger().unwrap()["late"], json!([taro.a.id]));
    assert!(matches!(hana.talk().send("3", &room, None, "", "MARK"), Err(Error::Talk(Trouble::Unproven(_)))));
    // Compared in person, nobody else has to say anything.
    hana.talk().device.sure.insert(taro.a.id.clone());
    hana.talk().send("4", &room, None, "", "元気！").unwrap();
}

/// Whoever had a false account in its hands would say this next, so that nobody looks any more.
#[test]
fn the_word_that_an_account_is_over_does_not_end_the_watch() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut taro, &mut hana, "hana");
    taro.write(&room, "1", "やあ").unwrap();
    let (gone, answers) = (hana.a.id.clone(), Arc::new(Mutex::new(true)));
    let (open, own) = (answers.clone(), Http { twist: Default::default(), ..taro.a.http.clone() });
    twist(&taro, move |m, p, b| {
        if p != "/v1/mls/look" && p != "/v1/ledger" {
            return None;
        }
        let (code, mut v) = own.call(m, p, b.take());
        if p == "/v1/mls/look" {
            v["closed"] = json!([gone]);
        } else if !*open.lock().unwrap() {
            v["people"].as_object_mut().unwrap().remove(&gone);
        }
        Some((code, v))
    });
    let day = 24 * 3_600_000;
    taro.sync();
    assert!(taro.talk().send("2", &room, None, "", "MARK").is_err(), "nothing is said to them any more");
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([]));
    *answers.lock().unwrap() = false;
    taro.sync_at(start_time() + 8 * day);
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([hana.a.id]));
}

#[test]
fn an_account_that_is_really_over_worries_nobody() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut taro, &mut hana, "hana");
    taro.write(&room, "1", "やあ").unwrap();
    // Her ID is free, and somebody else takes it.
    db(&w).execute("UPDATE users SET handle = '~' || id, closed_at = 1 WHERE id = ?", [&hana.a.id]).unwrap();
    db(&w).execute("DELETE FROM friends", []).unwrap();
    w.sign_up("hana", "09000000003");
    taro.friends.clear();
    taro.start();
    taro.sync();
    let state = taro.vault().ledger().unwrap();
    assert_eq!((&state["late"], &state["faults"], &state["at"]), (&json!([]), &json!([]), &json!(start_time())));
    let n: i64 = sql(&taro, "SELECT COUNT(*) FROM ledger_over").unwrap();
    assert_eq!(n, 1, "it was seen to have moved on");
}

#[test]
fn nothing_is_sealed_for_a_member_without_an_id() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut taro, &mut hana, "hana");
    let room = "cd".repeat(16);
    taro.sync();
    taro.talk().create(&room, "旅行", &[hana.a.id.clone()]).unwrap();
    // The server no longer lists her anywhere.
    let name = taro.names.remove(&hana.a.id).unwrap();
    taro.unlisted = true;
    taro.sync();
    assert!(matches!(taro.write(&room, "1", "MARK"), Err(Error::Talk(Trouble::Unproven(_)))));
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([]), "perhaps the app has only not heard yet");
    taro.sync_at(start_time() + 61_000);
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([hana.a.id]));
    taro.names.insert(hana.a.id.clone(), name);
    taro.sync();
    taro.write(&room, "2", "やあ").unwrap();
}

#[test]
fn a_group_is_not_made_with_somebody_unproven() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    befriend(&w, &mut taro, &mut hana, "hana");
    taro.sync();
    taro.talk().names.insert(hana.a.id.clone(), "nobody".into());
    let room = "ef".repeat(16);
    assert!(matches!(taro.talk().create(&room, "旅行", &[hana.a.id.clone()]), Err(Error::Talk(Trouble::Unproven(_)))));
    assert!(!taro.talk().device.is_inside(&room).unwrap(), "no group without a name is left behind");
}

#[test]
fn the_record_is_not_asked_all_the_time() {
    let w = Server::start();
    let (mut hana, mut taro, stranger) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    let room = befriend(&w, &mut taro, &mut hana, "hana");
    // Known from a code that was read, but never asked to be friends.
    taro.talk().device.pins.insert(stranger.a.id.clone(), stranger.a.list.person.clone());
    taro.sync();
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    twist(&taro, move |_, p, _| {
        *count.lock().unwrap() += (p == "/v1/ledger") as i32;
        None
    });
    for i in 0..5 {
        hana.write(&room, &format!("h{i}"), "ねえ").unwrap();
        taro.sync();
    }
    assert!(*asked.lock().unwrap() <= 1, "{asked:?}");
    taro.sync_at(start_time() + 120_000);
    let left: i64 = sql(&taro, "SELECT COUNT(*) FROM heard").unwrap();
    assert_eq!(left, 0, "what others told is compared all the same");
}

/// Taken out of the group by this very device, because the server said once that the account is over.
#[test]
fn whoever_is_gone_from_a_group_is_watched_further() {
    let w = Server::start();
    let (mut hana, mut taro, mut fake) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"), App::new(&w, "gran", "09000000003"));
    befriend(&w, &mut hana, &mut taro, "taro");
    befriend(&w, &mut hana, &mut fake, "gran");
    let room = "ab".repeat(16);
    hana.sync();
    hana.talk().create(&room, "旅行", &[taro.a.id.clone(), fake.a.id.clone()]).unwrap();
    taro.sync();
    taro.write(&room, "1", "行こう").unwrap();
    let gone = fake.a.id.clone();
    bend(&taro, "/v1/mls/look", move |v| v["closed"] = json!([gone]));
    taro.sync();
    assert!(!taro.talk().device.people(&room).unwrap().contains(&fake.a.id));
    // It is not said again, and an honest server can go on answering.
    untwist(&taro);
    let day = 24 * 3_600_000;
    taro.names.remove(&fake.a.id);
    taro.unlisted = true;
    taro.sync_at(start_time() + day);
    assert_eq!(taro.vault().ledger().unwrap()["late"], json!([]));
    assert_eq!(sql::<i64>(&taro, "SELECT COUNT(*) FROM ledger_watched"), Some(2));
    // This one does not.
    let gone = fake.a.id.clone();
    bend(&taro, "/v1/ledger", move |v| {
        v["people"].as_object_mut().unwrap().remove(&gone);
    });
    taro.sync_at(start_time() + 9 * day);
    // The test's record is as old as that for everybody, so the others are late too.
    assert!(taro.vault().ledger().unwrap()["late"].as_array().unwrap().contains(&json!(fake.a.id)));
}

#[test]
fn what_was_said_again_is_taken_in_even_if_the_account_is_over() {
    for answered in [true, false] {
        let w = Server::start();
        let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
        let direct = befriend(&w, &mut hana, &mut taro, "taro");
        hana.write(&direct, "1", "before").unwrap();
        hana.sync();
        let code = hana.a.recovery.clone();
        hana.stop(); // The phone breaks.
        taro.write(&direct, "2", "while").unwrap();
        let mut new = another(&w, &hana, "new", Some(&code), &[&hana]);
        new.sync();
        assert_eq!(new.screen(&direct), ["[people]", "before", "[gap]"]);
        if answered {
            taro.sync();
        }
        // Before she looks again, his account is over.
        let gone = taro.a.id.clone();
        bend(&new, "/v1/mls/look", move |v| v["closed"] = json!([gone]));
        new.sync();
        if answered {
            assert_eq!(new.screen(&direct), ["[people]", "before", "while"]);
        } else {
            let gap = new.vault().page(&direct, 100).unwrap().0.into_iter().find(|m| m["kind"] == "gap").unwrap();
            assert_eq!((&gap["hole"]["waits"], &gap["hole"]["lost"]), (&json!(0), &json!(1)), "nobody waits for him any more");
        }
    }
}

/// The server need not remember a request that came to nothing.
#[test]
fn whoever_was_only_asked_is_not_watched_for_good() {
    let w = Server::start();
    let (mut hana, taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    w.ok(&hana.a.http.token, "POST", "/v1/friends", json!({ "handle": "taro" }));
    // She has looked at his link meanwhile.
    hana.talk().device.pins.insert(taro.a.id.clone(), taro.a.list.person.clone());
    hana.sync();
    assert_eq!(sql::<i64>(&hana, &format!("SELECT COUNT(*) FROM ledger_people WHERE account = '{}'", taro.a.id)), Some(1), "he was looked up");
    w.ok(&taro.a.http.token, "DELETE", &format!("/v1/friends/{}", hana.a.id), Value::Null);
    hana.talk().device.pins.remove(&taro.a.id);
    hana.sync();
    assert_eq!(sql::<i64>(&hana, "SELECT COUNT(*) FROM ledger_watched"), Some(0));
    assert_eq!(hana.vault().ledger().unwrap()["late"], json!([]));
}

/// Somebody else took him out first, so this device never hears that his account is over.
#[test]
fn nobody_waits_for_whoever_is_not_there_any_more() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = group(&w, &mut hana, &mut [(&mut taro, "taro")]);
    let id = new_id();
    for (n, notify) in [(900, 1), (901, 0)] {
        sql::<i64>(&hana, &format!("INSERT INTO wanted VALUES ('{room}', {n}, 'x{n}', '{id}', 0, {notify}, 0) RETURNING 1"));
        sql::<i64>(&hana, &format!("INSERT INTO asked(room, lo, hi, since, request) VALUES ('{room}', {n}, {n}, 0, 'r{n}') RETURNING 1"));
    }
    hana.sync();
    assert_eq!(sql::<i64>(&hana, "SELECT COUNT(*) FROM wanted WHERE state = 2 AND seq >= 900"), Some(2));
    let read = |n: i64| sql::<i64>(&hana, &format!("SELECT COUNT(*) FROM spans WHERE room = '{room}' AND {n} BETWEEN lo AND hi"));
    // What nobody would have seen leaves no gap.
    assert_eq!((read(900), read(901)), (Some(0), Some(1)));
}

/// The call itself needs two phones: see calls.rs. Here is what stays of it in the chat.
#[test]
fn a_call_rings_and_the_chat_remembers_how_it_ended() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let with = hana.direct.get(&room).cloned();
    hana.write(&room, "0", "電話していい？").unwrap();
    let call = "0123456789abcdef0123456789abcdef";
    let invite = json!({ "call": call, "key": "ab".repeat(32), "from": call, "video": true }).to_string();
    hana.talk().now_or_never("1", &room, with.as_deref(), "call", &invite, &[]).unwrap();
    assert!(hana.talk().now_or_never("2", &room, with.as_deref(), "call", "{}", &[]).is_err());
    assert!(taro.sync().is_none() && hana.sync().is_none());
    let open = taro.room(&room)["call"].clone();
    assert_eq!((&open["text"], &open["room"], &open["sender"]), (&json!(invite), &json!(room), &json!(hana.a.id)));
    assert_eq!(hana.room(&room)["call"], Value::Null, "nobody's own phones ring");
    assert_eq!(taro.room(&room)["unread"], 2);
    let last = taro.room(&room)["last"].clone();
    assert_eq!((&last["kind"], &last["call"]), (&json!("call"), &json!({ "video": true, "how": null, "secs": 0 })));
    assert!(!last.to_string().contains("abab"), "the key is no text for anybody");

    // Taro cannot say for her how it ended.
    let end = json!({ "call": call, "how": "answered", "secs": 65 }).to_string();
    let back = taro.direct.get(&room).cloned();
    taro.talk().now_or_never("3", &room, back.as_deref(), "call_end", &json!({ "call": call, "how": "missed", "secs": 0 }).to_string(), &[]).unwrap();
    assert!(!taro.room(&room)["call"].is_null());
    hana.talk().now_or_never("4", &room, with.as_deref(), "call_end", &end, &[]).unwrap();
    assert!(taro.sync().is_none() && hana.sync().is_none());
    for p in [&mut hana, &mut taro] {
        assert_eq!(p.screen(&room).into_iter().filter(|t| t != "[added]" && t != "[people]").collect::<Vec<_>>(), ["電話していい？", "[call]"]);
        let view = p.room(&room);
        assert_eq!((&view["last"]["call"], &view["call"]), (&json!({ "video": true, "how": "answered", "secs": 65 }), &Value::Null));
    }
    assert_eq!(taro.room(&room)["unread"], 2, "that it is over is no news");

    // Another device of hers has it from the history.
    let mut pad = another(&w, &hana, "pad", None, &[]);
    relist(&w, &mut hana);
    pad.sync();
    hana.sync();
    assert!(pad.sync().is_none());
    assert_eq!(pad.room(&room)["last"]["call"]["secs"], 65);
}

/// Whichever server it is: what a phone says about a call reaches the phones of the other one, and only those.
#[test]
fn what_is_said_about_a_call_arrives_live() {
    use tungstenite::{Message, client::IntoClientRequest, stream::MaybeTlsStream};
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    let mut lines = [&hana, &taro].map(|p| {
        let mut request = format!("{}/v1/ws", p.a.http.base.replacen("http", "ws", 1)).into_client_request().unwrap();
        request.headers_mut().insert("authorization", format!("Bearer {}", p.a.http.token).parse().unwrap());
        let (mut line, _) = tungstenite::connect(request).unwrap();
        // It begins with a word from the server, and from then on hears everything.
        line.read().unwrap();
        let MaybeTlsStream::Plain(tcp) = line.get_ref() else { unreachable!() };
        tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        line
    });
    let call = "0123456789abcdef0123456789abcdef";
    w.ok(&hana.a.http.token, "POST", &format!("/v1/mls/rooms/{room}/signals"), json!({ "call": call, "bytes": "c2VhbGVk" }));
    let [at_hana, at_taro] = lines.each_mut().map(|line| {
        std::iter::from_fn(|| line.read().ok()).filter_map(|m| match m {
            Message::Text(t) => serde_json::from_str::<Value>(&t).ok(),
            _ => None,
        }).find(|e| e["type"] == "signal")
    });
    assert_eq!(at_taro, Some(json!({ "type": "signal", "room_id": room, "call": call, "bytes": "c2VhbGVk" })));
    assert_eq!(at_hana, None, "it knows what it said");
    assert!(w.ok(&hana.a.http.token, "GET", "/v1/calls/servers", Value::Null).to_string().contains("stun:"));
}

/// Both tap before they have heard of the other's call. Each has to see the other's, whichever came last.
#[test]
fn when_both_call_at_once_each_sees_the_call_of_the_other() {
    let w = Server::start();
    let (mut hana, mut taro) = (App::new(&w, "hana", "09000000001"), App::new(&w, "taro", "09000000002"));
    let room = befriend(&w, &mut hana, &mut taro, "taro");
    hana.write(&room, "0", "電話していい？").unwrap();
    assert!(taro.sync().is_none() && hana.sync().is_none());
    let invite = |c: &str| json!({ "call": c.repeat(32), "key": "ab".repeat(32), "from": c.repeat(32), "video": false }).to_string();
    for (p, c) in [(&mut hana, "1"), (&mut taro, "2")] {
        let with = p.direct.get(&room).cloned();
        p.talk().now_or_never(c, &room, with.as_deref(), "call", &invite(c), &[]).unwrap();
    }
    assert!(taro.sync().is_none() && hana.sync().is_none());
    assert_eq!((&hana.room(&room)["call"]["text"], &taro.room(&room)["call"]["text"]), (&json!(invite("2")), &json!(invite("1"))));
}
